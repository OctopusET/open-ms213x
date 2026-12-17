// SPDX-License-Identifier: GPL-2.0-only

//! Strictly read-only SPI flash reading and firmware dumping (`0xF4`, `0xF5`, `0xF7`,
//! optional `0xE7`+Report 3 auto-probe with automatic fallback, and `0xFD` disarm).

use serde::{Deserialize, Serialize};

use crate::hid::Transport;
use crate::proto::chip::ChipFamily;
use crate::proto::image::{
    HEADER_LEN, ImageReport, MagicClass, OSD_SLOT0_OFFSET, OSD_SLOT0_PADDED_END, OSD_SLOT1_OFFSET,
    OSD_SLOT1_PADDED_END, TRAILER_LEN, V3_TRAILER_END, parse_header, parse_image,
};
use crate::proto::regs::{PIN_MUX_SPI_BIT, REG_PIN_MUX, SFR_SPIM_CFG, SPIM_CFG_ENABLE_MASK};
use crate::proto::wire::{
    BULK_CHUNK_MAX, BULK_REPORT_LEN, FLASH_BURST_MAX, Framing, ReadOnlyCmd, decode_erase_pending,
    decode_flash_size_compat, encode_feature_report, reply_payload,
};

use crate::chip::device::Device;
use crate::chip::error::ChipError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DumpScope {
    /// Dump the entire SPI NOR flash capacity reported by `0xF4`.
    FullFlash,
    /// Dump only the firmware container (and V3b OSD slots if populated).
    ImageOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlashReadMethod {
    /// Numbered Report 1 `0xE7` arm + Report ID 3 (4095 B/chunk), cross-checked against 8-byte ref.
    BulkReport3,
    /// `0xF7` 4 KiB burst fill + 8-byte drain.
    Burst4kF7,
    /// `0xF5` direct 8-byte flash read.
    Direct8F5,
    /// Stock non-S `345f:0001` atomic `0xE7` (len=8) + `GET_REPORT(1, 9)` 8-byte read.
    UnshiftedE7Report1,
}

impl FlashReadMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BulkReport3 => "0xE7+Report3",
            Self::Burst4kF7 => "0xF7-burst",
            Self::Direct8F5 => "0xF5-8byte",
            Self::UnshiftedE7Report1 => "0xE7+Report1-8byte",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirmwareDump {
    pub offset: u32,
    pub length: u32,
    pub reported_flash_size: u32,
    pub pin_mux: u8,
    pub spi_mux_enabled: bool,
    pub spim_cfg: u8,
    pub method_used: FlashReadMethod,
    pub warnings: Vec<String>,
    pub image: Option<ImageReport>,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

impl<T: Transport> Device<T> {
    /// Pre-flight safety guard run before ANY SPI opcode (`0xF4`, `0xF5`, `0xF7`, `0xE7`).
    ///
    /// Reads live `PIN_MUX` (`0xF01F`) via `0xB5` and `SPIM_CFG` (`SFR 0xC7`) via `0xC5`.
    /// Refuses with `ChipError::SpiGated` before issuing any SPI command if:
    /// - `SPIM_CFG & 0xD0 != 0xD0` (SPI master uninitialized; e.g. fresh-boot `MS2130S` where
    ///   stock firmware spins forever in `while (!SPIM_DONE);` inside EP0 `SET_REPORT`), or
    /// - `PIN_MUX & 0x10 == 0` (SPI pads not muxed to flash in strict read-only mode).
    fn check_spi_ready(&mut self) -> Result<(u8, u8), ChipError> {
        if self.info.family == ChipFamily::V1 {
            return Err(ChipError::Unsupported(
                "SPI flash access is only supported on V2/V3 MS213x devices",
            ));
        }
        let pin_mux = self.read_xdata_u8(REG_PIN_MUX)?;
        let spim_cfg = self.read_sfr(SFR_SPIM_CFG)?;
        let spim_enabled = (spim_cfg & SPIM_CFG_ENABLE_MASK) == SPIM_CFG_ENABLE_MASK;
        let spi_mux_enabled = (pin_mux & PIN_MUX_SPI_BIT) != 0;
        if !spim_enabled || !spi_mux_enabled {
            return Err(ChipError::SpiGated { pin_mux, spim_cfg });
        }
        Ok((pin_mux, spim_cfg))
    }

    pub(crate) fn read_flash_size_unchecked(&mut self) -> Result<u32, ChipError> {
        let req = encode_feature_report(ReadOnlyCmd::FlashSize, self.info.framing)?;
        let rep = self.transport.xfer8(&req)?;
        let payload = reply_payload(&rep);
        Ok(decode_flash_size_compat(
            self.info.family,
            self.info.unshifted_report1,
            &payload,
        )?)
    }

    /// Query SPI NOR flash size in bytes via `0xF4` (handles V2 vs V3 1-byte reply shift).
    pub fn read_flash_size(&mut self) -> Result<u32, ChipError> {
        let _ = self.check_spi_ready()?;
        self.read_flash_size_unchecked()
    }

    /// Query `erase_pending` status (`0xFD`) and reset `hid_spi_todo = 0`.
    pub fn disarm_bulk_read(&mut self) -> Result<bool, ChipError> {
        let req = encode_feature_report(ReadOnlyCmd::ErasePendingGet, self.info.framing)?;
        let rep = self.transport.xfer8(&req)?;
        let payload = reply_payload(&rep);
        Ok(decode_erase_pending(&payload)?)
    }

    pub(crate) fn read_flash_8_unchecked(&mut self, offset: u32) -> Result<[u8; 8], ChipError> {
        if self.info.unshifted_report1 {
            return Ok(self.transport.read_flash_8_unshifted(offset)?);
        }
        let req = encode_feature_report(ReadOnlyCmd::ReadFlash8 { offset }, self.info.framing)?;
        let rep = self.transport.xfer8(&req)?;
        Ok(reply_payload(&rep))
    }

    /// Read 8 bytes directly from SPI flash using `0xF5`.
    pub fn read_flash_8(&mut self, offset: u32) -> Result<[u8; 8], ChipError> {
        let _ = self.check_spi_ready()?;
        self.read_flash_8_unchecked(offset)
    }

    fn read_flash_f7_chunk_unchecked(
        &mut self,
        offset: u32,
        len: u16,
    ) -> Result<Vec<u8>, ChipError> {
        let fill_req = encode_feature_report(
            ReadOnlyCmd::FlashBurstFill { offset, len },
            self.info.framing,
        )?;
        let _ = self.transport.xfer8(&fill_req)?;

        let mut out = Vec::with_capacity(usize::from(len));
        let mut ofs = 0u16;
        while ofs < len {
            let drain_ofs = if usize::from(ofs) + 8 <= usize::from(FLASH_BURST_MAX) {
                ofs
            } else {
                FLASH_BURST_MAX - 8
            };
            let drain_req = encode_feature_report(
                ReadOnlyCmd::FlashBurstDrain { offset: drain_ofs },
                self.info.framing,
            )?;
            let rep = self.transport.xfer8(&drain_req)?;
            let payload = reply_payload(&rep);

            let start_lane = usize::from(ofs - drain_ofs);
            let take = usize::from(len - ofs).min(8 - start_lane);
            out.extend_from_slice(&payload[start_lane..start_lane + take]);
            ofs += take as u16;
        }
        Ok(out)
    }

    fn try_bulk_report3_chunk_unchecked(
        &mut self,
        offset: u32,
        chunk_len: u16,
        buf: &mut [u8; BULK_REPORT_LEN],
    ) -> Result<usize, ChipError> {
        let arm = encode_feature_report(
            ReadOnlyCmd::BulkFlashArm {
                offset,
                len: chunk_len,
            },
            self.info.framing,
        )?;
        match self.transport.bulk_read_flash_chunk(&arm, buf) {
            Ok(n) if n >= usize::from(chunk_len) => Ok(usize::from(chunk_len)),
            Ok(n) => {
                let _ = self.disarm_bulk_read();
                Err(ChipError::Transport(
                    crate::hid::TransportError::ShortTransfer {
                        expected: usize::from(chunk_len),
                        actual: n,
                    },
                ))
            }
            Err(e) => {
                let _ = self.disarm_bulk_read();
                Err(ChipError::Transport(e))
            }
        }
    }

    pub(crate) fn read_flash_checked<F: FnMut(u32, u32)>(
        &mut self,
        offset: u32,
        len: u32,
        mut progress: F,
    ) -> Result<(Vec<u8>, FlashReadMethod, Vec<String>), ChipError> {
        let end = offset
            .checked_add(len)
            .ok_or(ChipError::FlashRangeOverflow { offset, len })?;
        if end > 0x0100_0000 {
            return Err(ChipError::FlashRangeOverflow { offset, len });
        }
        let fallback_method = if self.info.unshifted_report1 {
            FlashReadMethod::UnshiftedE7Report1
        } else {
            FlashReadMethod::Direct8F5
        };
        if len == 0 {
            return Ok((Vec::new(), fallback_method, Vec::new()));
        }

        let mut warnings = Vec::new();
        let mut out = Vec::with_capacity(len as usize);
        let mut done = 0u32;
        let mut method = fallback_method;

        // Safe 0xE7 + Report 3 auto-probe on both V2 and V3 numbered Report 1 devices
        // (verified against 8-byte read reference).
        let can_probe_bulk =
            self.info.framing == Framing::NumberedReport1 && self.info.has_bulk_report3 && len >= 8;

        let mut use_bulk = false;
        let mut bulk_buf = [0u8; BULK_REPORT_LEN];

        if can_probe_bulk {
            let first_len = len.min(BULK_CHUNK_MAX as u32) as u16;
            match self.try_bulk_report3_chunk_unchecked(offset, first_len, &mut bulk_buf) {
                Ok(n) => {
                    let check8 = self.read_flash_8_unchecked(offset)?;
                    let head_ok = n >= 8 && bulk_buf[1..9] == check8;
                    let tail_ok = if head_ok && n >= 16 {
                        let tail_ofs = offset + (n as u32) - 8;
                        let tail8 = self.read_flash_8_unchecked(tail_ofs)?;
                        bulk_buf[1 + n - 8..1 + n] == tail8
                    } else {
                        head_ok
                    };
                    if head_ok && tail_ok {
                        out.extend_from_slice(&bulk_buf[1..1 + n]);
                        done += n as u32;
                        progress(done, len);
                        use_bulk = true;
                        method = FlashReadMethod::BulkReport3;
                    } else {
                        warnings.push(if self.info.unshifted_report1 {
                            "Report 3 bulk probe did not match 0xE7+Report1 reference bytes; falling back to 0xE7+Report1"
                                .into()
                        } else {
                            "Report 3 bulk probe did not match 0xF5 reference bytes; falling back to 0xF7/0xF5"
                                .into()
                        });
                    }
                }
                Err(_) => {
                    warnings.push(if self.info.unshifted_report1 {
                        "Report 3 bulk flash read unavailable (active stream or host HID stack); falling back to 0xE7+Report1"
                            .into()
                    } else {
                        "Report 3 bulk flash read unavailable (active stream or host HID stack); falling back to 0xF7/0xF5"
                            .into()
                    });
                }
            }
        }

        if use_bulk {
            while done < len {
                let chunk_len = (len - done).min(BULK_CHUNK_MAX as u32) as u16;
                match self.try_bulk_report3_chunk_unchecked(offset + done, chunk_len, &mut bulk_buf)
                {
                    Ok(n) => {
                        out.extend_from_slice(&bulk_buf[1..1 + n]);
                        done += n as u32;
                        progress(done, len);
                    }
                    Err(_) => {
                        warnings.push(if self.info.unshifted_report1 {
                            "Report 3 transfer interrupted mid-dump; completing remaining bytes with 0xE7+Report1"
                                .into()
                        } else {
                            "Report 3 transfer interrupted mid-dump; completing remaining bytes with 0xF7/0xF5"
                                .into()
                        });
                        break;
                    }
                }
            }
        }

        // Remaining bytes:
        // - Unshifted Report 1 firmware MUST NEVER issue 0xF5 or 0xF7 (byte-0 clobber);
        //   always complete with atomic 0xE7 (len=8) + GET_REPORT(1, 9).
        // - Standard firmware completes with 0xF7 4 KiB burst + 0xF5 short reads.
        while done < len {
            let rem = len - done;
            if self.info.unshifted_report1 {
                let block = self.transport.read_flash_8_unshifted(offset + done)?;
                let take = (rem as usize).min(8);
                out.extend_from_slice(&block[..take]);
                done += take as u32;
            } else if rem >= 16 {
                let chunk_len = rem.min(u32::from(FLASH_BURST_MAX)) as u16;
                let chunk = self.read_flash_f7_chunk_unchecked(offset + done, chunk_len)?;
                out.extend_from_slice(&chunk);
                done += u32::from(chunk_len);
                if method == FlashReadMethod::Direct8F5 {
                    method = FlashReadMethod::Burst4kF7;
                }
            } else {
                let block = self.read_flash_8_unchecked(offset + done)?;
                let take = (rem as usize).min(8);
                out.extend_from_slice(&block[..take]);
                done += take as u32;
            }
            progress(done, len);
        }

        Ok((out, method, warnings))
    }

    /// Read `len` bytes from SPI flash starting at `offset`, invoking `progress(done, total)`.
    ///
    /// Strictly zero-write: verifies `PIN_MUX` (`0xF01F` bit 4) and `SPIM_CFG` (`SFR 0xC7`
    /// bits `0xD0`) without modifying them before sending any SPI opcode.
    /// On V3 HS/SS with Report 3 support, auto-probes chunk 0 against `0xF5` and automatically
    /// falls back to `0xF7` 4 KiB burst / `0xF5` on error or mismatch.
    pub fn read_flash<F: FnMut(u32, u32)>(
        &mut self,
        offset: u32,
        len: u32,
        progress: F,
    ) -> Result<(Vec<u8>, FlashReadMethod, Vec<String>), ChipError> {
        let end = offset
            .checked_add(len)
            .ok_or(ChipError::FlashRangeOverflow { offset, len })?;
        if end > 0x0100_0000 {
            return Err(ChipError::FlashRangeOverflow { offset, len });
        }
        if len == 0 {
            return Ok((Vec::new(), FlashReadMethod::Direct8F5, Vec::new()));
        }
        let _ = self.check_spi_ready()?;
        self.read_flash_checked(offset, len, progress)
    }

    pub(crate) fn resolve_image_only_len_checked(
        &mut self,
        reported_size: u32,
    ) -> Result<u32, ChipError> {
        let (hdr_bytes, _, _) = self.read_flash_checked(0, HEADER_LEN as u32, |_, _| {})?;
        let hdr_arr: [u8; HEADER_LEN] = hdr_bytes
            .try_into()
            .map_err(|_| ChipError::Unsupported("short header read"))?;
        let hdr = parse_header(&hdr_arr)?;

        if hdr.magic_class == MagicClass::SpiFlash3cC3 && hdr.code_len_field == 0x8000 {
            let mut end = V3_TRAILER_END as u32;
            if reported_size == 0 || reported_size >= OSD_SLOT0_PADDED_END as u32 {
                let s0 = self.read_flash_8_unchecked(OSD_SLOT0_OFFSET as u32)?;
                if s0.iter().any(|&b| b != 0xFF) {
                    end = OSD_SLOT0_PADDED_END as u32;
                }
            }
            if reported_size == 0 || reported_size >= OSD_SLOT1_PADDED_END as u32 {
                let s1 = self.read_flash_8_unchecked(OSD_SLOT1_OFFSET as u32)?;
                if s1.iter().any(|&b| b != 0xFF) {
                    end = OSD_SLOT1_PADDED_END as u32;
                }
            }
            return Ok(end);
        }

        Ok((HEADER_LEN + usize::from(hdr.code_len_field) + TRAILER_LEN) as u32)
    }

    /// Read SPI flash twice consecutively and require 100% byte-for-byte equality so transient
    /// SPI/USB read glitches can never be saved silently into a backup image.
    pub(crate) fn read_flash_dual_verified<F: FnMut(&'static str, u32, u32)>(
        &mut self,
        offset: u32,
        len: u32,
        mut progress: F,
    ) -> Result<(Vec<u8>, FlashReadMethod, Vec<String>), ChipError> {
        let (bytes1, method1, mut warnings) =
            self.read_flash_checked(offset, len, |done, total| progress("Reading", done, total))?;
        let (bytes2, _method2, warnings2) = self
            .read_flash_checked(offset, len, |done, total| {
                progress("Verifying backup", done, total);
            })?;
        for w in warnings2 {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        if bytes1 != bytes2 {
            let diff = bytes1
                .iter()
                .zip(bytes2.iter())
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            return Err(ChipError::FlashOp(format!(
                "dual-read backup mismatch at 0x{:06X} (pass1=0x{:02X}, pass2=0x{:02X}); retry dump in recovery mode",
                offset + diff as u32,
                bytes1.get(diff).copied().unwrap_or(0xFF),
                bytes2.get(diff).copied().unwrap_or(0xFF),
            )));
        }
        Ok((bytes1, method1, warnings))
    }

    /// Dump firmware / SPI flash and verify container checksums when starting at offset 0.
    ///
    /// Performs two consecutive full reads and requires a 100% byte-for-byte match before
    /// returning. Verifies `PIN_MUX` (`0xF01F` bit 4) and `SPIM_CFG` (`SFR 0xC7` mask `0xD0`)
    /// BEFORE sending any SPI opcode (`0xF4`/`0xF5`/`0xF7`/`0xE7`), even when `len_override` is set.
    pub fn dump_firmware<F: FnMut(u32, u32)>(
        &mut self,
        scope: DumpScope,
        offset_override: Option<u32>,
        len_override: Option<u32>,
        mut progress: F,
    ) -> Result<FirmwareDump, ChipError> {
        if self.info.family == ChipFamily::V1 {
            return Err(ChipError::Unsupported(
                "SPI flash dumping is only supported on V2/V3 MS213x devices",
            ));
        }

        let (pin_mux, spim_cfg) = self.check_spi_ready()?;
        let spi_mux_enabled = (pin_mux & PIN_MUX_SPI_BIT) != 0;
        let reported_flash_size = self.read_flash_size_unchecked()?;

        let offset = offset_override.unwrap_or(0);
        let length = match len_override {
            Some(explicit) => explicit,
            None => match scope {
                DumpScope::FullFlash => {
                    if reported_flash_size == 0 {
                        return Err(ChipError::FlashUnavailable {
                            pin_mux,
                            spim_cfg,
                            reported_size: 0,
                        });
                    }
                    reported_flash_size.saturating_sub(offset)
                }
                DumpScope::ImageOnly => {
                    if offset != 0 {
                        return Err(ChipError::Unsupported("--image-only requires offset 0"));
                    }
                    if reported_flash_size == 0 {
                        return Err(ChipError::FlashUnavailable {
                            pin_mux,
                            spim_cfg,
                            reported_size: 0,
                        });
                    }
                    self.resolve_image_only_len_checked(reported_flash_size)?
                }
            },
        };

        let total_2x = length.saturating_mul(2);
        let (bytes, method_used, warnings) =
            self.read_flash_dual_verified(offset, length, |phase, done, total| {
                let agg = if phase == "Reading" {
                    done
                } else {
                    total.saturating_add(done)
                };
                progress(agg, total_2x);
            })?;
        let image = if offset == 0 {
            parse_image(&bytes).ok()
        } else {
            None
        };

        Ok(FirmwareDump {
            offset,
            length,
            reported_flash_size,
            pin_mux,
            spi_mux_enabled,
            spim_cfg,
            method_used,
            warnings,
            image,
            bytes,
        })
    }
}
