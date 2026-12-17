// SPDX-License-Identifier: GPL-2.0-only

//! Live telemetry (`read_status`) with bracketed `MD_STS` torn-read retry, and zero-write `read_edid`.

use serde::{Deserialize, Serialize};

use crate::hid::Transport;
use crate::proto::audio::{AudioRegs, AudioStatus, decode_audio};
use crate::proto::chip::{ChipFamily, ChipModel};
use crate::proto::edid::{EdidSummary, scan_edids};
use crate::proto::hdmi::{
    HdmiRxRegs, HdmiRxStatus, HdrStaticMetadata, MD_STS_SYNC_VALID, decode_drm_infoframe,
    decode_hdmi_rx,
};
use crate::proto::regs::{
    EDID_GATE_OPEN_BIT, EDID_XDATA_SCAN_END, EDID_XDATA_SCAN_START, FWDATE_MARK_Z6, REG_ASP_FORMAT,
    REG_AUD_CTRL, REG_AUD_RATE_HZ_V2, REG_AUD_RATE_STS_V2, REG_EDID_GATE, REG_FRAME_BYTES_V2,
    REG_SRC_DETECT, REG_TX_STATUS, REG_V2_MJPEG_BASE, REG_V3_AUD_MIX_COEFF, REG_V3_CLK_EN_1,
    REG_V3_MJPEG_BASE, REG_V3_PATH_FLAGS, REG_V3_SDRAM_FILL_CTRL, REG_V3_UAC_RATE_BASE,
    REG_V3_VIDEO_MUTE, REG_Z6_OSD_ROW_IDX, RX_AFIFO_STS, RX_CLKMON_VAL, RX_HDCP_STS, RX_LINK_STS,
    RX_MUTE_CH01, RX_MUTE_CH2, RX_PKT_ACR_CTS, RX_PKT_ACR_N, RX_PKT_AIF0, RX_PKT_AUD_STS,
    RX_PKT_AVI_DATA, RX_PKT_AVI_HDR, RX_PKT_DRM_HDR, RX_PKT_DRM_LEN, RX_PKT_GCP, RX_PKT_STS,
    RX_PKT_VSI0, RX_TIM_HACT_BLK, RX_TIM_HACT_RAW, RX_TIM_HFP_RAW, RX_TIM_HFP_SYNC, RX_TIM_HPER,
    RX_TIM_HTOT, RX_TIM_STS, RX_TIM_VACT, RX_TIM_VACT_BLK, RX_TIM_VBACK, RX_TIM_VCNT, RX_TIM_VSC,
    RX_TIM_VSYNC, RX_TIM_VTOT, TelemetryExt, TelemetryMirror, V2_MJPEG_BLOCK_LEN,
    V3_MJPEG_BLOCK_LEN, XRAM_TELEMETRY_BASE, XRAM_TELEMETRY_EXT_BASE, XRAM_TELEMETRY_EXT_LEN,
    XRAM_TELEMETRY_LEN, decode_telemetry_ext, decode_telemetry_mirror,
};
use crate::proto::video::{
    HdmiTxStatus, MjpegStatus, OsdStatus, PictureControls, ScalerStatus, XRAM_V3_PATH_MODE,
    decode_hdmi_tx, decode_mjpeg_block, decode_picture_controls, decode_scaler, decode_z6_osd,
    v3_video_clock_gated,
};

use crate::chip::device::Device;
use crate::chip::error::ChipError;

const MAX_TORN_READ_RETRIES: u8 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum EdidReadResult {
    Found {
        source: String,
        xdata_offset: u16,
        summary: EdidSummary,
        #[serde(skip)]
        raw: Vec<u8>,
    },
    Unavailable {
        edid_gate: u8,
        reason: String,
        suggestion: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveStatus {
    pub family: ChipFamily,
    pub model: ChipModel,
    pub hdmi_rx: HdmiRxStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr: Option<HdrStaticMetadata>,
    pub audio: AudioStatus,
    pub picture: Option<PictureControls>,
    pub scaler: Option<ScalerStatus>,
    pub mjpeg: Option<MjpegStatus>,
    pub hdmi_tx: Option<HdmiTxStatus>,
    pub osd: Option<OsdStatus>,
    pub telemetry: Option<TelemetryMirror>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry_ext: Option<TelemetryExt>,
    pub torn_read_retries: u8,
    pub notes: Vec<String>,
}

/// Fast zero-MMIO telemetry snapshot combining the compact `"TM"` (`0x1F20..0x1F3F`) mirror
/// and optional extended `"T2"` (`0x1F40..0x1F5F`) diagnostics block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    #[serde(flatten)]
    pub mirror: TelemetryMirror,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext: Option<TelemetryExt>,
}

impl<T: Transport> Device<T> {
    /// Strictly zero-write live EDID lookup.
    ///
    /// - On loop-out parts (`MS2131`, `MS2131S`), scans XDATA `0x2000..0x2900` for valid
    ///   in-RAM EDID buffers (`edid_ram_img` / `fallback_edid_img` / open `XRAM_EDID_SHADOW`).
    /// - On open-firmware non-loop-out parts (`MS2130`, `MS2130S` with `open_cfg.is_some()`),
    ///   reads the 256-byte `XRAM_EDID_SHADOW` at XDATA `0x2000..0x2100`.
    /// - On stock non-loop-out parts (`MS2130`, `MS2130S` with `open_cfg.is_none()`), never
    ///   writes `0xF062` (`EDID_GATE`); if `0xF062` bit 7 is already open, reads
    ///   `0xF900..0xFAFF`, otherwise returns a clean `EdidReadResult::Unavailable` diagnostic.
    pub fn read_edid(&mut self) -> Result<EdidReadResult, ChipError> {
        if self.info.family == ChipFamily::V1 {
            return Err(ChipError::Unsupported(
                "live EDID reading is only supported on V2/V3 MS213x devices",
            ));
        }

        let edid_gate = self.read_xdata_u8(REG_EDID_GATE).unwrap_or(0);

        // On open-firmware devices (including loop-out models), read the 256 B active
        // shadow at XRAM_EDID_SHADOW (0x2000) first so stale runtime staging bytes at
        // 0x2100 never shadow the active EDID.
        if self.info.open_cfg.is_some() {
            let shadow = self.read_xdata(EDID_XDATA_SCAN_START, 256)?;
            if let Some(best) = scan_edids(&shadow).into_iter().max_by_key(|m| m.raw.len()) {
                return Ok(EdidReadResult::Found {
                    source: "xdata_ram".into(),
                    xdata_offset: EDID_XDATA_SCAN_START + best.offset as u16,
                    summary: best.summary,
                    raw: best.raw,
                });
            }
        }

        if self.info.model.has_loop_out() {
            let scan_len = usize::from(EDID_XDATA_SCAN_END - EDID_XDATA_SCAN_START);
            let ram = self.read_xdata(EDID_XDATA_SCAN_START, scan_len)?;
            let matches = scan_edids(&ram);
            if let Some(best) = matches.into_iter().max_by_key(|m| m.raw.len()) {
                return Ok(EdidReadResult::Found {
                    source: "xdata_ram".into(),
                    xdata_offset: EDID_XDATA_SCAN_START + best.offset as u16,
                    summary: best.summary,
                    raw: best.raw,
                });
            }
        }

        if (edid_gate & EDID_GATE_OPEN_BIT) != 0 {
            let hw_edid = self.read_xdata(0xF900, 512)?;
            if let Some(best) = scan_edids(&hw_edid).into_iter().next() {
                return Ok(EdidReadResult::Found {
                    source: "edid_ram_hw".into(),
                    xdata_offset: 0xF900 + best.offset as u16,
                    summary: best.summary,
                    raw: best.raw,
                });
            }
        }

        Ok(EdidReadResult::Unavailable {
            edid_gate,
            reason: format!(
                "no in-RAM EDID found on {} and hardware EDID_GATE (0xF062=0x{edid_gate:02X}, bit 7) is closed in strict read-only mode",
                self.info.model
            ),
            suggestion: "use `ms213xtool image inspect <firmware.bin>` on a firmware dump to inspect the embedded EDID".into(),
        })
    }

    fn read_hdmi_and_audio_regs_once(
        &mut self,
        src_detect: Option<u8>,
    ) -> Result<(u32, HdmiRxRegs, AudioRegs, u32), ChipError> {
        let md_sts_before = self.read_xdata_u32_le(RX_TIM_STS)?;

        let ckm_result = self.read_xdata_u32_le(RX_CLKMON_VAL)?;
        let vm_cfg_ch_0_1 = self.read_xdata_u32_le(RX_MUTE_CH01)?;
        let vm_cfg_ch_2 = self.read_xdata_u32_le(RX_MUTE_CH2)?;
        let hdmi_sts = self.read_xdata_u32_le(RX_LINK_STS)?;
        let hdcp_sts = self.read_xdata_u32_le(RX_HDCP_STS)?;

        let md_ht0 = self.read_xdata_u32_le(RX_TIM_HPER)?;
        let md_ht1 = self.read_xdata_u32_le(RX_TIM_HTOT)?;
        let md_vsc = self.read_xdata_u32_le(RX_TIM_VSC)?;
        let md_vtc = self.read_xdata_u32_le(RX_TIM_VCNT)?;
        let md_val = self.read_xdata_u32_le(RX_TIM_VACT)?;
        let md_vtl = self.read_xdata_u32_le(RX_TIM_VTOT)?;

        let porch = self.read_xdata(RX_TIM_STS, 32)?;
        let p_u32 = |addr: u16| -> u32 {
            let off = usize::from(addr - RX_TIM_STS);
            u32::from_le_bytes([porch[off], porch[off + 1], porch[off + 2], porch[off + 3]])
        };
        let md_sts = p_u32(RX_TIM_STS);
        let md_htiming1 = p_u32(RX_TIM_HACT_RAW);
        let md_htiming2 = p_u32(RX_TIM_HFP_RAW);
        let md_vtiming1 = p_u32(RX_TIM_VACT_BLK);
        let md_vtiming2 = p_u32(RX_TIM_VSYNC);
        let md_vtiming3 = p_u32(RX_TIM_VBACK);
        let md_htiming1_ll = p_u32(RX_TIM_HACT_BLK);
        let md_htiming2_ll = p_u32(RX_TIM_HFP_SYNC);

        let fifo_sts = self.read_xdata_u32_le(RX_AFIFO_STS)?;
        let pdec_sts = self.read_xdata_u32_le(RX_PKT_STS)?;
        let pdec_aud_sts = self.read_xdata_u32_le(RX_PKT_AUD_STS)?;
        let pdec_vsi_payload0 = self.read_xdata_u32_le(RX_PKT_VSI0)?;
        let pdec_gcp_avmute = self.read_xdata_u32_le(RX_PKT_GCP)?;
        let acr_cts = self.read_xdata_u32_le(RX_PKT_ACR_CTS)?;
        let acr_n = self.read_xdata_u32_le(RX_PKT_ACR_N)?;
        let pdec_avi_hb = self.read_xdata_u32_le(RX_PKT_AVI_HDR)?;
        let pdec_avi_pb = self.read_xdata_u32_le(RX_PKT_AVI_DATA)?;
        let aif_pb0 = self.read_xdata_u32_le(RX_PKT_AIF0)?;

        let md_sts_after = self.read_xdata_u32_le(RX_TIM_STS)?;

        let hdmi_regs = HdmiRxRegs {
            src_detect,
            ckm_result,
            vm_cfg_ch_0_1,
            vm_cfg_ch_2,
            hdmi_sts,
            hdcp_sts,
            md_ht0,
            md_ht1,
            md_vsc,
            md_vtc,
            md_val,
            md_vtl,
            md_sts,
            md_htiming1,
            md_htiming2,
            md_vtiming1,
            md_vtiming2,
            md_vtiming3,
            md_htiming1_ll,
            md_htiming2_ll,
            pdec_sts,
            pdec_vsi_payload0,
            pdec_gcp_avmute,
            pdec_avi_hb,
            pdec_avi_pb,
        };

        let hdmi_decoded = decode_hdmi_rx(&hdmi_regs);
        let aud_ctrl = self.read_xdata_u8(REG_AUD_CTRL).ok();
        let asp_format = self.read_xdata_u8(REG_ASP_FORMAT).ok();
        let (uac_rate_triplet_v3, aud_mixer_coeff_v3) = if self.info.family == ChipFamily::V3 {
            let triplet = self
                .read_xdata(REG_V3_UAC_RATE_BASE, 3)
                .ok()
                .map(|b| [b[0], b[1], b[2]]);
            let coeff = self.read_xdata_u8(REG_V3_AUD_MIX_COEFF).ok();
            (triplet, coeff)
        } else {
            (None, None)
        };
        let (hw_rate_sts_v2, hw_rate_hz_v2) = if self.info.family == ChipFamily::V2 {
            let sts = self.read_xdata_u8(REG_AUD_RATE_STS_V2).ok();
            let hz = self
                .read_xdata(REG_AUD_RATE_HZ_V2, 3)
                .ok()
                .map(|b| u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16));
            (sts, hz)
        } else {
            (None, None)
        };

        let audio_regs = AudioRegs {
            tmds_clock_hz: hdmi_decoded.tmds_clock_hz,
            acr_cts,
            acr_n,
            aif_pb0,
            fifo_sts,
            pdec_aud_sts,
            aud_ctrl,
            asp_format,
            uac_rate_triplet_v3,
            aud_mixer_coeff_v3,
            hw_rate_sts_v2,
            hw_rate_hz_v2,
        };

        Ok((md_sts_before, hdmi_regs, audio_regs, md_sts_after))
    }

    pub fn read_status(&mut self) -> Result<LiveStatus, ChipError> {
        if self.info.family == ChipFamily::V1 {
            return Err(ChipError::Unsupported(
                "live telemetry is only supported on V2/V3 MS213x devices",
            ));
        }

        let src_detect = self.read_xdata_u8(REG_SRC_DETECT).ok();
        let mut retries = 0u8;
        let (hdmi_regs, audio_regs) = loop {
            let (before, hregs, aregs, after) = self.read_hdmi_and_audio_regs_once(src_detect)?;
            let locked = (hregs.md_sts & MD_STS_SYNC_VALID) == MD_STS_SYNC_VALID;
            let coherent = before == after && (!locked || hregs.timing_is_coherent());
            if coherent || retries >= MAX_TORN_READ_RETRIES {
                break (hregs, aregs);
            }
            retries += 1;
        };

        let hdmi_rx = decode_hdmi_rx(&hdmi_regs);
        let audio = decode_audio(&audio_regs);

        let family = self.info.family;
        let (scaler, picture, mjpeg) = match family {
            ChipFamily::V2 => {
                // V2 scaler + picture block lives in 0xF604..0xF6EA, plus FRAME_BYTES at 0xF070.
                let f6_block = self.read_xdata(0xF600, 0xEA)?;
                let mut scaler = decode_scaler(ChipFamily::V2, 0xF600, &f6_block);
                if let Some(ref mut s) = scaler {
                    if let Ok(fb) = self.read_xdata(REG_FRAME_BYTES_V2, 3) {
                        s.frame_bytes_v2 = Some(
                            u32::from(fb[0]) | (u32::from(fb[1]) << 8) | (u32::from(fb[2]) << 16),
                        );
                    }
                }
                let picture = decode_picture_controls(ChipFamily::V2, 0xF600, &f6_block);
                // MJPEG block 0xF800..0xF824 is inside V2 1-byte double-read window (handled by read_xdata).
                let mjpeg_bytes = self.read_xdata(REG_V2_MJPEG_BASE, V2_MJPEG_BLOCK_LEN)?;
                let mjpeg = decode_mjpeg_block(ChipFamily::V2, &mjpeg_bytes);
                (scaler, picture, mjpeg)
            }
            ChipFamily::V3 => {
                // V3 0xF610..=0xF63F covers Stage-1 (0xF610..0xF618), Stage-2 (0xF622..0xF633,
                // including S2_OUT_W/H and 0xF632/0xF633 mode flags), out_fmt, and OTG timing.
                let f6_block = self.read_xdata(0xF610, 0x30)?;
                let mut scaler = decode_scaler(ChipFamily::V3, 0xF610, &f6_block);
                if let Some(ref mut s) = scaler {
                    if let Ok(f06c) = self.read_xdata_u8(REG_V3_PATH_FLAGS) {
                        s.apply_v3_path_flags(f06c);
                    }
                    if self.info.open_cfg.is_some() {
                        if let Ok(pm) = self.read_xdata_u8(XRAM_V3_PATH_MODE) {
                            if pm != 0 {
                                s.apply_v3_path_mode(pm);
                            }
                        }
                    }
                }
                let fc_block = self.read_xdata(0xFC80, 0x3A)?;
                let picture = decode_picture_controls(ChipFamily::V3, 0xFC80, &fc_block);
                // Check V3 video/MJPEG clock gates (0xF004, 0xF00B, 0xF00C) before probing
                // 0xFE00..=0xFE2A: when stopped, 0xFE00..0xFE6F echoes a single latched byte.
                let clk_regs = self.read_xdata(REG_V3_CLK_EN_1, 9)?;
                let mjpeg = if v3_video_clock_gated(clk_regs[0], clk_regs[7], clk_regs[8]) {
                    Some(MjpegStatus::clock_gated())
                } else {
                    let mjpeg_bytes = self.read_xdata(REG_V3_MJPEG_BASE, V3_MJPEG_BLOCK_LEN)?;
                    decode_mjpeg_block(ChipFamily::V3, &mjpeg_bytes)
                };
                (scaler, picture, mjpeg)
            }
            ChipFamily::V1 => (None, None, None),
        };

        let hdmi_tx = if self.info.model.has_loop_out() {
            let tx_bytes = self.read_xdata(REG_TX_STATUS, 7)?;
            decode_hdmi_tx(REG_TX_STATUS, &tx_bytes)
        } else {
            None
        };

        let osd = if family == ChipFamily::V3 {
            let sdram_fill_ctrl = self.read_xdata_u8(REG_V3_SDRAM_FILL_CTRL).unwrap_or(0);
            let video_muted = (self.read_xdata_u8(REG_V3_VIDEO_MUTE).unwrap_or(0) & 0x01) != 0;
            let is_z6 = self
                .info
                .info_block
                .as_ref()
                .is_some_and(|ib| ib.fwdate_mark == FWDATE_MARK_Z6);
            let z6 = if is_z6 {
                self.read_xdata(REG_Z6_OSD_ROW_IDX, 8)
                    .ok()
                    .and_then(|b| decode_z6_osd(REG_Z6_OSD_ROW_IDX, &b))
            } else {
                None
            };
            Some(OsdStatus {
                sdram_fill_ctrl,
                video_muted,
                z6,
            })
        } else {
            None
        };

        let telemetry = self
            .read_xdata(XRAM_TELEMETRY_BASE, XRAM_TELEMETRY_LEN)
            .ok()
            .and_then(|b| <[u8; XRAM_TELEMETRY_LEN]>::try_from(b).ok())
            .and_then(|arr| decode_telemetry_mirror(&arr));

        let telemetry_ext = if telemetry.is_some() {
            self.read_xdata(XRAM_TELEMETRY_EXT_BASE, XRAM_TELEMETRY_EXT_LEN)
                .ok()
                .and_then(|b| <[u8; XRAM_TELEMETRY_EXT_LEN]>::try_from(b).ok())
                .and_then(|arr| decode_telemetry_ext(&arr))
        } else {
            None
        };

        // PDEC 0xE4C0..0xE4DF stays hardware-latched to the last DRM packet after returning to SDR.
        // Open firmware expires TelemetryMirror::hdr_valid cleanly; stock firmware has no mirror, so
        // keep unconditional 0xE4C0..0xE4DF read/decode when timing is locked.
        let hdr = if hdmi_rx.timing_locked && telemetry.as_ref().is_none_or(|tm| tm.hdr_valid) {
            self.read_xdata(RX_PKT_DRM_HDR, RX_PKT_DRM_LEN)
                .ok()
                .and_then(|b| <[u8; RX_PKT_DRM_LEN]>::try_from(b).ok())
                .and_then(|arr| decode_drm_infoframe(&arr))
        } else {
            None
        };

        let notes = Vec::new();

        Ok(LiveStatus {
            family,
            model: self.info.model,
            hdmi_rx,
            hdr,
            audio,
            picture,
            scaler,
            mjpeg,
            hdmi_tx,
            osd,
            telemetry,
            telemetry_ext,
            torn_read_retries: retries,
            notes,
        })
    }

    /// Read only the 32-byte open-firmware XRAM telemetry mirror (`0x1F20..0x1F3F`).
    ///
    /// Performs strictly 8 read-only 4-byte `0xB5` transfers (zero `0xE000..0xEFFF`,
    /// `0xF6xx`, or `0xF8xx` reads) so V2 devices without Report 3 bulk HID can be
    /// polled continuously at 5-10 Hz without saturating the 8051 CPU.
    pub fn read_telemetry_fast(&mut self) -> Result<TelemetryMirror, ChipError> {
        if self.info.family == ChipFamily::V1 {
            return Err(ChipError::Unsupported(
                "live telemetry is only supported on V2/V3 MS213x devices",
            ));
        }

        let raw = self.read_xdata(XRAM_TELEMETRY_BASE, XRAM_TELEMETRY_LEN)?;
        let arr: [u8; XRAM_TELEMETRY_LEN] = raw.try_into().map_err(|_| {
            ChipError::Unsupported(
                "open-firmware 0x1F20 telemetry mirror is not present (device is running stock or older firmware)",
            )
        })?;
        decode_telemetry_mirror(&arr).ok_or(ChipError::Unsupported(
            "open-firmware 0x1F20 telemetry mirror is not present (device is running stock or older firmware)",
        ))
    }

    /// Read the compact (`0x1F20..0x1F3F`) and optional extended (`0x1F40..0x1F5F`) open-firmware
    /// XRAM telemetry mirrors in a single contiguous zero-MMIO read.
    pub fn read_telemetry_snapshot(&mut self) -> Result<TelemetrySnapshot, ChipError> {
        if self.info.family == ChipFamily::V1 {
            return Err(ChipError::Unsupported(
                "live telemetry is only supported on V2/V3 MS213x devices",
            ));
        }

        let total_len = XRAM_TELEMETRY_LEN + XRAM_TELEMETRY_EXT_LEN;
        let raw = self.read_xdata(XRAM_TELEMETRY_BASE, total_len)?;
        let tm_arr: [u8; XRAM_TELEMETRY_LEN] = raw
            .get(0..XRAM_TELEMETRY_LEN)
            .and_then(|s| s.try_into().ok())
            .ok_or(ChipError::Unsupported(
                "open-firmware 0x1F20 telemetry mirror is not present (device is running stock or older firmware)",
            ))?;
        let mirror = decode_telemetry_mirror(&tm_arr).ok_or(ChipError::Unsupported(
            "open-firmware 0x1F20 telemetry mirror is not present (device is running stock or older firmware)",
        ))?;
        let ext = raw
            .get(XRAM_TELEMETRY_LEN..total_len)
            .and_then(|s| <[u8; XRAM_TELEMETRY_EXT_LEN]>::try_from(s).ok())
            .and_then(|arr| decode_telemetry_ext(&arr));
        Ok(TelemetrySnapshot { mirror, ext })
    }
}
