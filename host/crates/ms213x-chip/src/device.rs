// SPDX-License-Identifier: GPL-2.0-only

//! `Device<T: Transport>`: probe, chip info, XDATA/IDATA/SFR reads, and register block dumps.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use ms213x_hid::{DeviceInfo, Transport};
use ms213x_proto::ProtoError;
use ms213x_proto::chip::{ChipFamily, ChipId, ChipModel, refine_model};
use ms213x_proto::regs::{
    INFO_BLOCK_ADDR, INFO_BLOCK_LEN, InfoBlock, REG_CHIP_ID_213X, REG_CHIP_ID_2109, REG_EDID_GATE,
    REG_PIN_MUX, SFR_SPIM_CFG,
};
use ms213x_proto::wire::{
    Framing, OpenCfgInfo, OpenCfgInfo2, ReadOnlyCmd, decode_read_data, decode_read_sfr,
    encode_feature_report, is_sfr_readable, reply_payload, xdata_read_stride,
};

use crate::error::ChipError;

/// Static and probed identity of a connected MacroSilicon device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChipInfo {
    pub usb: DeviceInfo,
    pub chip_id: ChipId,
    pub family: ChipFamily,
    pub model: ChipModel,
    pub pid_agrees: bool,
    pub framing: Framing,
    pub has_bulk_report3: bool,
    pub unshifted_report1: bool,
    pub info_block: Option<InfoBlock>,
    pub pin_mux: Option<u8>,
    pub spim_cfg: Option<u8>,
    pub edid_gate: Option<u8>,
    pub open_cfg: Option<OpenCfgInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_cfg2: Option<OpenCfgInfo2>,
}

impl ChipInfo {
    /// True iff silicon is V3 (S-series) and the running firmware advertised
    /// `CAP2_COLD_RESET` via `0xA0 0x06` (`GET_INFO2`).
    pub const fn supports_cold_reset(&self) -> bool {
        matches!(self.family, ChipFamily::V3)
            && matches!(self.open_cfg2, Some(info2) if info2.caps2.cold_reset)
    }
}

/// High-level strictly read-only MS213x device handle.
#[derive(Debug)]
pub struct Device<T: Transport> {
    pub(crate) transport: T,
    pub(crate) info: ChipInfo,
}

impl<T: Transport> Device<T> {
    /// Probe the connected device, verify its silicon ID signature (never echo-only),
    /// and read its `0x1FC0..0x1FFF` info block.
    pub fn probe(mut transport: T) -> Result<Self, ChipError> {
        let framing = transport.framing();
        let has_bulk_report3 = transport.has_bulk_report3();
        let usb = transport.device_info().clone();

        let id_ff00 = if framing == Framing::NumberedReport1 && !transport.unshifted_report1() {
            let req = encode_feature_report(
                ReadOnlyCmd::ReadData {
                    addr: REG_CHIP_ID_213X,
                },
                framing,
            )?;
            let rep = transport.xfer8(&req)?;
            if rep[0] == 0x01
                && rep[1] == 0xFF
                && rep[2] == 0x00
                && matches!(rep[3], 0xA7 | 0xB7)
                && rep[4] == 0x13
                && rep[5] == 0x0A
            {
                // Stock non-S 345f:0001 overwrites cmd_buf[0] = 0x01 without shifting.
                transport.set_unshifted_report1(true);
                [rep[3], rep[4], rep[5]]
            } else {
                let d = decode_read_data(REG_CHIP_ID_213X, &reply_payload(&rep))?;
                [d[0], d[1], d[2]]
            }
        } else {
            let ff00_raw = Self::read_data4_raw(&mut transport, framing, REG_CHIP_ID_213X)?;
            [ff00_raw[0], ff00_raw[1], ff00_raw[2]]
        };
        let unshifted_report1 = transport.unshifted_report1();

        let id_f800 = if ChipId::is_valid_213x_triple(id_ff00) {
            // Skip 0xF800 on valid MS213x parts: 0xF800..0xF83F is a 1-byte double-read window
            // on V2, so a 4-byte read there returns stale bytes in lanes 1..3.
            [0, 0, 0]
        } else {
            let b = Self::read_data4_raw(&mut transport, framing, REG_CHIP_ID_2109)?;
            [b[0], b[1], b[2]]
        };

        let chip_id = ChipId::from_bytes(id_ff00, id_f800)
            .ok_or(ChipError::UnknownChipId { id_ff00, id_f800 })?;
        let family = chip_id.family;

        let provisional_info = ChipInfo {
            usb: usb.clone(),
            chip_id,
            family,
            model: ChipModel::UnknownV2,
            pid_agrees: false,
            framing,
            has_bulk_report3,
            unshifted_report1,
            info_block: None,
            pin_mux: None,
            spim_cfg: None,
            edid_gate: None,
            open_cfg: None,
            open_cfg2: None,
        };

        let mut dev = Self {
            transport,
            info: provisional_info,
        };

        let (info_block, pin_mux, spim_cfg, edid_gate) =
            if matches!(family, ChipFamily::V2 | ChipFamily::V3) {
                let ib = dev
                    .read_xdata(INFO_BLOCK_ADDR, INFO_BLOCK_LEN)
                    .ok()
                    .and_then(|bytes| <[u8; INFO_BLOCK_LEN]>::try_from(bytes).ok())
                    .map(|arr| InfoBlock::from_bytes(&arr));
                let pm = dev.read_xdata(REG_PIN_MUX, 1).ok().map(|b| b[0]);
                let sc = dev.read_sfr(SFR_SPIM_CFG).ok();
                let eg = dev.read_xdata(REG_EDID_GATE, 1).ok().map(|b| b[0]);
                (ib, pm, sc, eg)
            } else {
                (None, None, None, None)
            };

        let fwdate_mark = info_block.as_ref().map(|b| b.fwdate_mark);
        let (model, pid_agrees) = refine_model(family, usb.vid, usb.pid, fwdate_mark);

        dev.info.model = model;
        dev.info.pid_agrees = pid_agrees;
        dev.info.info_block = info_block;
        dev.info.pin_mux = pin_mux;
        dev.info.spim_cfg = spim_cfg;
        dev.info.edid_gate = edid_gate;
        if matches!(family, ChipFamily::V2 | ChipFamily::V3) {
            dev.info.open_cfg = dev.probe_open_cfg().ok().flatten();
            if dev.info.open_cfg.is_some() {
                dev.info.open_cfg2 = dev.probe_open_cfg2().ok().flatten();
            }
        }

        Ok(dev)
    }

    pub fn info(&self) -> &ChipInfo {
        &self.info
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn into_transport(self) -> T {
        self.transport
    }

    pub(crate) fn read_data4_raw(
        transport: &mut T,
        framing: Framing,
        addr: u16,
    ) -> Result<[u8; 4], ChipError> {
        let req = encode_feature_report(ReadOnlyCmd::ReadData { addr }, framing)?;
        let rep = transport.xfer8(&req)?;
        let payload = reply_payload(&rep);
        Ok(decode_read_data(addr, &payload)?)
    }

    /// Read `len` bytes from XDATA starting at `addr` (`addr >= 0x0100`).
    ///
    /// Automatically honors firmware double-read windows (`0xF300..=0xF4FF`, `0xF800..=0xF83F`
    /// on V2, `0xFE00..=0xFE6F` on V3), V2 `0xF800..=0xF83F` 1-transfer pipeline lag (issuing
    /// two `0xB5` requests per address and keeping byte 0 of the second reply), and 4-byte
    /// aligned word reads in `0xE000..=0xEFFF`.
    pub fn read_xdata(&mut self, addr: u16, len: usize) -> Result<Vec<u8>, ChipError> {
        if addr < 0x0100 {
            return Err(ChipError::Proto(ProtoError::XdataLowRange(addr)));
        }
        let end = usize::from(addr)
            .checked_add(len)
            .ok_or(ChipError::XdataOverflow { addr, len })?;
        if end > 0x1_0000 {
            return Err(ChipError::XdataOverflow { addr, len });
        }

        let mut out = Vec::with_capacity(len);
        let framing = self.info.framing;
        let family = self.info.family;
        let mut cur = usize::from(addr);

        while cur < end {
            let cur_u16 = cur as u16;
            let rem = end - cur;

            // 0xE000..=0xEFFF is 32-bit word-addressed; round down to 4-byte boundary so
            // hardware reads coherent words and never relies on unaligned single-byte lanes.
            if (0xE000..=0xEFFF).contains(&cur_u16) {
                let aligned = cur_u16 & !3;
                let lane = usize::from(cur_u16 & 3);
                let word = Self::read_data4_raw(&mut self.transport, framing, aligned)?;
                let take = (4 - lane).min(rem);
                out.extend_from_slice(&word[lane..lane + take]);
                cur += take;
                continue;
            }

            let stride = usize::from(xdata_read_stride(family, cur_u16)?);
            let mut take = stride.min(rem);

            // Prevent a 4-byte read from spilling across a 1-byte double-read window boundary.
            if stride == 4 && take > 1 {
                for off in 1..take {
                    let next_addr = (cur + off) as u16;
                    if xdata_read_stride(family, next_addr)? == 1
                        || (0xE000..=0xEFFF).contains(&next_addr)
                    {
                        take = off;
                        break;
                    }
                }
            }

            let chunk = if family == ChipFamily::V2 && (0xF800..=0xF83F).contains(&cur_u16) {
                // Stock V2 firmware executes only one MOVX per 0xB5 in 0xF800..=0xF83F,
                // returning the previously latched byte. Read twice per address (idempotent
                // on open firmware) and keep byte 0 of the second reply.
                let _ = Self::read_data4_raw(&mut self.transport, framing, cur_u16)?;
                Self::read_data4_raw(&mut self.transport, framing, cur_u16)?
            } else {
                Self::read_data4_raw(&mut self.transport, framing, cur_u16)?
            };
            out.extend_from_slice(&chunk[..take]);
            cur += take;
        }

        Ok(out)
    }

    /// Read a single XDATA byte (`addr >= 0x0100`).
    pub fn read_xdata_u8(&mut self, addr: u16) -> Result<u8, ChipError> {
        Ok(self.read_xdata(addr, 1)?[0])
    }

    /// Read a 32-bit little-endian register from XDATA.
    pub fn read_xdata_u32_le(&mut self, addr: u16) -> Result<u32, ChipError> {
        let b = self.read_xdata(addr, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Read `len` bytes from 8051 IDATA (`0x00..=0xFF`) using `0xB5` with `aH = 0x00`.
    pub fn read_idata(&mut self, addr: u8, len: usize) -> Result<Vec<u8>, ChipError> {
        let end = usize::from(addr)
            .checked_add(len)
            .ok_or(ChipError::IdataOverflow { addr, len })?;
        if end > 256 {
            return Err(ChipError::IdataOverflow { addr, len });
        }

        let mut out = Vec::with_capacity(len);
        let framing = self.info.framing;
        let mut cur = usize::from(addr);
        while cur < end {
            let take = (end - cur).min(4);
            let chunk = Self::read_data4_raw(&mut self.transport, framing, cur as u16)?;
            out.extend_from_slice(&chunk[..take]);
            cur += take;
        }
        Ok(out)
    }

    /// Read a single whitelisted 8051 SFR (`0xC5`). Rejects non-whitelisted SFRs before
    /// issuing a transfer so silent firmware garbage is never returned.
    pub fn read_sfr(&mut self, sfr: u8) -> Result<u8, ChipError> {
        if !is_sfr_readable(self.info.family, sfr) {
            return Err(ChipError::UnreadableSfr {
                family: self.info.family,
                sfr,
            });
        }
        let req = encode_feature_report(ReadOnlyCmd::ReadSfr { sfr }, self.info.framing)?;
        let rep = self.transport.xfer8(&req)?;
        let payload = reply_payload(&rep);
        Ok(decode_read_sfr(sfr, &payload)?)
    }

    /// Convenience wrapper over `read_xdata` for inclusive register ranges.
    pub fn dump_reg_block(&mut self, range: RangeInclusive<u16>) -> Result<Vec<u8>, ChipError> {
        let start = *range.start();
        let end = *range.end();
        if start > end {
            return Ok(Vec::new());
        }
        let len = usize::from(end - start) + 1;
        self.read_xdata(start, len)
    }
}
