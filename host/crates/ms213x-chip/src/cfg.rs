// SPDX-License-Identifier: GPL-2.0-only

//! Open-firmware volatile RAM configuration over HID opcode `0xA0` (subcommands `0x00..=0x0A`).
//!
//! Safety invariant: EVERY mutating call (`set_cfg_key`, `reset_ram_cfg`, `apply_cfg_profile`,
//! `upload_runtime_edid`, `restore_runtime_edid`, `pulse_hpd`, `set_mixer_param`, `reset_mixer`)
//! performs a mandatory read-only `probe_open_cfg()` (`0xA0 0x00`) pre-flight check and refuses
//! with `ChipError::StockFirmwareConfigRefused` on stock firmware or `ChipError::OpenCfgRecoveryMode`
//! in recovery mode BEFORE ever transmitting any mutating command.

use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use ms213x_hid::{Transport, TransportError, TransportKind};
use ms213x_proto::ProtoError;
use ms213x_proto::audio::{MixerMonitorSource, MixerParam, MixerState};
use ms213x_proto::cfg::{
    AspectMode, CfgKey, EdidRuntimeAction, MSCF_BODY_LEN, MSCF_SCHEMA_VER, MscfBody, MscfProfile,
    MscfSource, OsdLiveAction, TestgenMode, XRAM_EDID_STAGE_LEN, edid_hold_ms_to_ticks,
    prepare_runtime_edid, validate_cfg_key_value,
};
use ms213x_proto::chip::ChipFamily;
use ms213x_proto::edid::EdidSummary;
use ms213x_proto::image::OSD_LOGO_RAW_LEN;
use ms213x_proto::wire::{
    BULK_CHUNK_MAX, BULK_REPORT_ID, OSD_LIVE_REPORT2_CHUNK_MAX, OSD_LIVE_REPORT2_ID,
    OSD_LIVE_STREAM_CHUNK_MAX, OpenCfgInfo, OpenCfgInfo2, OsdLiveState, TestgenState,
    cfg_edid_cmd_req, cfg_get_default_req, cfg_get_info_req, cfg_get_info2_req, cfg_get_live_req,
    cfg_mixer_get_req, cfg_mixer_set_req, cfg_osd_cmd_req, cfg_reset_ram_req, cfg_set_key_req,
    cfg_testgen_get_req, cfg_testgen_set_req, decode_cfg_edid_cmd, decode_cfg_get_default,
    decode_cfg_get_info, decode_cfg_get_info2, decode_cfg_get_live, decode_cfg_mixer_get,
    decode_cfg_mixer_set, decode_cfg_osd_cmd, decode_cfg_reset_ram, decode_cfg_set_key,
    decode_cfg_testgen, encode_edid_stage_write_report, reply_payload,
};

use crate::device::Device;
use crate::error::ChipError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedCfgKey {
    pub key: String,
    pub key_id: u8,
    pub raw_value: u8,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyProfileReport {
    pub applied: Vec<AppliedCfgKey>,
    pub skipped_header_fields: Vec<String>,
    pub volatile: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdidRuntimeReport {
    pub action: EdidRuntimeAction,
    pub hold_ms: u16,
    pub hold_ticks: u8,
    pub bytes_staged: usize,
    pub volatile: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<EdidSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestgenReport {
    pub mode: TestgenMode,
    pub force: bool,
    pub active: bool,
    pub cur_format: u8,
    pub volatile: bool,
}

impl From<TestgenState> for TestgenReport {
    fn from(s: TestgenState) -> Self {
        Self {
            mode: s.mode,
            force: s.force,
            active: s.active,
            cur_format: s.cur_format,
            volatile: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsdUploadMethod {
    Report3,
    Report3Stream,
    Report2,
}

impl OsdUploadMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Report3 => "report3",
            Self::Report3Stream => "report3_stream",
            Self::Report2 => "report2",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OsdLiveReport {
    pub valid: bool,
    pub armed: bool,
    pub force: bool,
    pub stream_busy: bool,
    pub sdram_ready: bool,
    pub remaining_bytes: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_uploaded: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<OsdUploadMethod>,
    pub volatile: bool,
}

impl OsdLiveReport {
    fn from_state(
        s: OsdLiveState,
        bytes_uploaded: Option<usize>,
        method: Option<OsdUploadMethod>,
    ) -> Self {
        Self {
            valid: s.valid,
            armed: s.rx_armed,
            force: s.force,
            stream_busy: s.stream_busy,
            sdram_ready: s.sdram_ready,
            remaining_bytes: s.rx_remaining,
            bytes_uploaded,
            method,
            volatile: true,
        }
    }
}

impl<T: Transport> Device<T> {
    /// Strictly read-only `0xA0 0x00` (`GET_INFO`) probe for open-firmware MSCF support.
    ///
    /// Returns `Ok(None)` cleanly on stock firmware (whether it echoes `[0xA0, 0x00, ...]`
    /// unchanged or STALLs on the unknown opcode), and `Ok(Some(OpenCfgInfo))` on open firmware.
    pub fn probe_open_cfg(&mut self) -> Result<Option<OpenCfgInfo>, ChipError> {
        if self.info.family == ChipFamily::V1 {
            self.info.open_cfg = None;
            return Ok(None);
        }

        let req = cfg_get_info_req(self.info.framing);
        match self.transport.xfer8(&req) {
            Ok(rep) => {
                let payload = reply_payload(&rep);
                let parsed = decode_cfg_get_info(&payload);
                self.info.open_cfg = parsed;
                Ok(parsed)
            }
            Err(TransportError::Hid(_)) | Err(TransportError::ShortTransfer { .. }) => {
                // Stock firmware may STALL EP0 on an unrecognized vendor opcode; treat as non-open.
                self.info.open_cfg = None;
                Ok(None)
            }
            Err(other) => Err(ChipError::Transport(other)),
        }
    }

    /// Strictly read-only `0xA0 0x06` (`GET_INFO2`) probe for extended open-firmware capabilities.
    ///
    /// Works in both normal capture mode and `345f:0001` recovery mode.
    /// Returns `Ok(None)` cleanly on stock firmware, older open firmware (`<= 0.4.x`, returning
    /// `CFG_ERR_BAD_KEY`), or transports without subcommand `0x06` support.
    pub fn probe_open_cfg2(&mut self) -> Result<Option<OpenCfgInfo2>, ChipError> {
        if self.info.family == ChipFamily::V1 {
            self.info.open_cfg2 = None;
            return Ok(None);
        }

        let req = cfg_get_info2_req(self.info.framing);
        match self.transport.xfer8(&req) {
            Ok(rep) => {
                let payload = reply_payload(&rep);
                let parsed = decode_cfg_get_info2(&payload);
                self.info.open_cfg2 = parsed;
                Ok(parsed)
            }
            Err(
                TransportError::Hid(_)
                | TransportError::Usb(_)
                | TransportError::ShortTransfer { .. }
                | TransportError::Proto(ProtoError::ForbiddenOpenCfgSub(_)),
            ) => {
                self.info.open_cfg2 = None;
                Ok(None)
            }
            Err(other) => Err(ChipError::Transport(other)),
        }
    }

    fn require_open_cfg_readable(&mut self) -> Result<OpenCfgInfo, ChipError> {
        let info = self
            .probe_open_cfg()?
            .ok_or(ChipError::OpenCfgNotSupported)?;
        if info.schema_ver != MSCF_SCHEMA_VER {
            return Err(ChipError::UnsupportedOpenCfgSchema {
                schema_ver: info.schema_ver,
            });
        }
        Ok(info)
    }

    fn require_open_cfg_writable(&mut self) -> Result<OpenCfgInfo, ChipError> {
        let info = self
            .probe_open_cfg()?
            .ok_or(ChipError::StockFirmwareConfigRefused)?;
        if info.schema_ver != MSCF_SCHEMA_VER {
            return Err(ChipError::UnsupportedOpenCfgSchema {
                schema_ver: info.schema_ver,
            });
        }
        if info.cfg_source == MscfSource::Recovery {
            return Err(ChipError::OpenCfgRecoveryMode);
        }
        Ok(info)
    }

    fn read_cfg_body_raw(&mut self, live: bool) -> Result<MscfBody, ChipError> {
        let _ = self.require_open_cfg_readable()?;
        let framing = self.info.framing;
        let mut raw = [0u8; MSCF_BODY_LEN];

        for chunk_idx in 0..(MSCF_BODY_LEN / 4) {
            let ofs = (chunk_idx * 4) as u8;
            let req = if live {
                cfg_get_live_req(framing, ofs)?
            } else {
                cfg_get_default_req(framing, ofs)?
            };
            let rep = self.transport.xfer8(&req)?;
            let payload = reply_payload(&rep);
            let bytes = if live {
                decode_cfg_get_live(ofs, &payload)?
            } else {
                decode_cfg_get_default(ofs, &payload)?
            };
            let dst = usize::from(ofs);
            raw[dst..dst + 4].copy_from_slice(&bytes);
        }

        Ok(MscfBody::from_bytes(&raw)?)
    }

    /// Read the active 24-byte volatile RAM config via six `0xA0 0x01` (`GET_LIVE`) requests.
    pub fn read_live_cfg(&mut self) -> Result<MscfBody, ChipError> {
        self.read_cfg_body_raw(true)
    }

    /// Read the compiled 24-byte `__code` `MSCF` default via six `0xA0 0x02` (`GET_DEFAULT`) requests.
    pub fn read_default_cfg(&mut self) -> Result<MscfBody, ChipError> {
        self.read_cfg_body_raw(false)
    }

    fn send_set_key_unchecked(&mut self, key_id: u8, val: u8) -> Result<u8, ChipError> {
        let req = cfg_set_key_req(self.info.framing, key_id, val)?;
        let rep = self.transport.xfer8(&req)?;
        let payload = reply_payload(&rep);
        Ok(decode_cfg_set_key(key_id, &payload)?)
    }

    /// Set one volatile RAM policy key (`0..=10`, `19`, or `20`) via `0xA0 0x03` (`SET_KEY`).
    pub fn set_cfg_key(&mut self, key_id: u8, val: u8) -> Result<u8, ChipError> {
        let key = validate_cfg_key_value(key_id, val)?;
        let info = self.require_open_cfg_writable()?;
        if key == CfgKey::SpdifOutMode && val != 0 && !info.caps.spdif_out {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "spdif_out_mode=true requires CAP_SPDIF_OUT in firmware build",
            ));
        }
        if key == CfgKey::AspectMode && val != 0 && !info.caps.aspect_mode {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "aspect_mode=aspect requires CAP_ASPECT_MODE in firmware build",
            ));
        }
        self.send_set_key_unchecked(key_id, val)
    }

    pub fn set_cfg_field(&mut self, key: CfgKey, val: u8) -> Result<u8, ChipError> {
        self.set_cfg_key(key.id(), val)
    }

    /// Reset volatile RAM config back to compiled `MSCF` defaults via `0xA0 0x04` (`RESET_RAM`).
    pub fn reset_ram_cfg(&mut self) -> Result<(), ChipError> {
        let _ = self.require_open_cfg_writable()?;
        let req = cfg_reset_ram_req(self.info.framing);
        let rep = self.transport.xfer8(&req)?;
        let payload = reply_payload(&rep);
        Ok(decode_cfg_reset_ram(&payload)?)
    }

    /// Validate `profile` locally, run the mandatory open-firmware pre-flight check, and apply
    /// all runtime policy keys (`0..=10`, `19`, `20`) to volatile RAM via `0xA0 0x03`.
    ///
    /// Header-only fields (`vid`, `pid`, `video_name`, `audio_name`, `serial`) are never sent
    /// over `0xA0` and are reported in `skipped_header_fields`.
    pub fn apply_cfg_profile(
        &mut self,
        profile: &MscfProfile,
    ) -> Result<ApplyProfileReport, ChipError> {
        let key_values = profile.policy_key_values()?;
        let info = self.require_open_cfg_writable()?;

        if profile.spdif_out_mode == Some(true) && !info.caps.spdif_out {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "spdif_out_mode=true requires CAP_SPDIF_OUT in firmware build",
            ));
        }
        if profile.aspect_mode == Some(AspectMode::Aspect) && !info.caps.aspect_mode {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "aspect_mode=aspect requires CAP_ASPECT_MODE in firmware build",
            ));
        }

        let skipped_header_fields = profile
            .header_only_field_names()
            .into_iter()
            .map(str::to_string)
            .collect();

        let mut applied = Vec::new();
        for (key, raw_val) in key_values {
            let applied_raw = self.send_set_key_unchecked(key.id(), raw_val)?;
            applied.push(AppliedCfgKey {
                key: key.name().to_string(),
                key_id: key.id(),
                raw_value: applied_raw,
                value: key.format_raw_value(applied_raw),
            });
        }

        Ok(ApplyProfileReport {
            applied,
            skipped_header_fields,
            volatile: true,
        })
    }

    fn write_edid_stage_bytes(
        &mut self,
        staged: &[u8; XRAM_EDID_STAGE_LEN],
    ) -> Result<(), ChipError> {
        let framing = self.info.framing;
        for (ofs, &byte) in staged.iter().enumerate() {
            let rep = encode_edid_stage_write_report(framing, ofs as u8, byte);
            self.transport.send_flash_cmd(&rep)?;
        }
        Ok(())
    }

    fn send_edid_cmd_unchecked(
        &mut self,
        action: EdidRuntimeAction,
        hold_ticks: u8,
    ) -> Result<u8, ChipError> {
        let req = cfg_edid_cmd_req(self.info.framing, action, hold_ticks);
        let rep = self.transport.xfer8(&req)?;
        let payload = reply_payload(&rep);
        Ok(decode_cfg_edid_cmd(action, &payload)?)
    }

    /// Stage a 128- or 256-byte EDID into `XRAM_EDID_STAGE` (`0x2100..=0x21FF`), commit, and pulse HPD (`0xA0 0x05`, `action=1`).
    pub fn upload_runtime_edid(
        &mut self,
        edid: &[u8],
        hold_ms: u16,
    ) -> Result<EdidRuntimeReport, ChipError> {
        let hold_ticks = edid_hold_ms_to_ticks(hold_ms)?;
        let (staged, summary) = prepare_runtime_edid(edid)?;
        let _ = self.require_open_cfg_writable()?;

        self.write_edid_stage_bytes(&staged)?;
        let ack_ticks = self.send_edid_cmd_unchecked(EdidRuntimeAction::Commit, hold_ticks)?;
        Ok(EdidRuntimeReport {
            action: EdidRuntimeAction::Commit,
            hold_ms,
            hold_ticks: ack_ticks,
            bytes_staged: staged.len(),
            volatile: true,
            summary: Some(summary),
        })
    }

    /// Restore compiled fallback / auto-DDC EDID and pulse HPD via `0xA0 0x05` (`action=0`).
    pub fn restore_runtime_edid(&mut self, hold_ms: u16) -> Result<EdidRuntimeReport, ChipError> {
        let hold_ticks = edid_hold_ms_to_ticks(hold_ms)?;
        let _ = self.require_open_cfg_writable()?;
        let ack_ticks = self.send_edid_cmd_unchecked(EdidRuntimeAction::Restore, hold_ticks)?;
        Ok(EdidRuntimeReport {
            action: EdidRuntimeAction::Restore,
            hold_ms,
            hold_ticks: ack_ticks,
            bytes_staged: 0,
            volatile: true,
            summary: None,
        })
    }

    /// Re-pulse HDMI RX HPD while preserving the active EDID via `0xA0 0x05` (`action=2`).
    pub fn pulse_hpd(&mut self, hold_ms: u16) -> Result<EdidRuntimeReport, ChipError> {
        let hold_ticks = edid_hold_ms_to_ticks(hold_ms)?;
        let _ = self.require_open_cfg_writable()?;
        let ack_ticks = self.send_edid_cmd_unchecked(EdidRuntimeAction::HpdPulse, hold_ticks)?;
        Ok(EdidRuntimeReport {
            action: EdidRuntimeAction::HpdPulse,
            hold_ms,
            hold_ticks: ack_ticks,
            bytes_staged: 0,
            volatile: true,
            summary: None,
        })
    }

    fn require_audio_mixer_caps(
        &mut self,
        writable: bool,
    ) -> Result<(OpenCfgInfo, OpenCfgInfo2), ChipError> {
        let info = if writable {
            self.require_open_cfg_writable()?
        } else {
            self.require_open_cfg_readable()?
        };
        let info2 = self
            .probe_open_cfg2()?
            .ok_or(ChipError::OpenCfgUnsupportedFeature(
                "audio mixer requires open firmware advertising CAP2_AUDIO_MIXER via 0xA0 0x06",
            ))?;
        if !info.caps.ext_codec || !info2.caps2.audio_mixer {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "audio mixer requires MS2131S open firmware with CJC8988 codec (CAP2_AUDIO_MIXER)",
            ));
        }
        Ok((info, info2))
    }

    /// Read live MS2131S hardware audio mixer and CJC8988 codec state via `0xA0 0x07` (`MIXER_GET`).
    pub fn read_mixer(&mut self) -> Result<MixerState, ChipError> {
        let _ = self.require_audio_mixer_caps(false)?;
        let framing = self.info.framing;
        let req0 = cfg_mixer_get_req(framing, 0)?;
        let rep0 = self.transport.xfer8(&req0)?;
        let page0 = decode_cfg_mixer_get(0, &reply_payload(&rep0))?;

        let req1 = cfg_mixer_get_req(framing, 1)?;
        let rep1 = self.transport.xfer8(&req1)?;
        let page1 = decode_cfg_mixer_get(1, &reply_payload(&rep1))?;

        Ok(MixerState::from_pages(page0, page1)?)
    }

    /// Update one live MS2131S audio mixer or CJC8988 codec parameter via `0xA0 0x08` (`MIXER_SET`).
    pub fn set_mixer_param(&mut self, param: MixerParam, val: u8) -> Result<u8, ChipError> {
        param.validate_value(val)?;
        let (_, info2) = self.require_audio_mixer_caps(true)?;
        if param == MixerParam::Monitor
            && MixerMonitorSource::from_raw(val).is_some_and(MixerMonitorSource::requires_uac_out)
            && !info2.caps2.uac_out
        {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "monitor=usb_out/mix_usb requires firmware built with -Duac_out=true (CAP2_UAC_OUT)",
            ));
        }
        let req = cfg_mixer_set_req(self.info.framing, param, val)?;
        let rep = self.transport.xfer8(&req)?;
        Ok(decode_cfg_mixer_set(param, &reply_payload(&rep))?)
    }

    /// Reset live MS2131S audio mixer and CJC8988 codec settings to boot defaults via `0xA0 0x08 0xFF`.
    pub fn reset_mixer(&mut self) -> Result<(), ChipError> {
        let _ = self.set_mixer_param(MixerParam::Reset, 0)?;
        Ok(())
    }

    fn require_testgen_cap(&mut self, writable: bool) -> Result<(), ChipError> {
        if writable {
            let _ = self.require_open_cfg_writable()?;
        } else {
            let _ = self.require_open_cfg_readable()?;
        }
        let info2 = self
            .probe_open_cfg2()?
            .ok_or(ChipError::OpenCfgUnsupportedFeature(
                "hardware test pattern generator requires CAP2_TESTGEN (S-series V3 open firmware)",
            ))?;
        if !info2.caps2.testgen {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "hardware test pattern generator requires CAP2_TESTGEN (S-series V3 open firmware)",
            ));
        }
        Ok(())
    }

    fn require_live_osd_cap(&mut self, writable: bool) -> Result<(), ChipError> {
        if writable {
            let _ = self.require_open_cfg_writable()?;
        } else {
            let _ = self.require_open_cfg_readable()?;
        }
        let info2 = self
            .probe_open_cfg2()?
            .ok_or(ChipError::OpenCfgUnsupportedFeature(
                "live SDRAM OSD banner requires CAP2_LIVE_OSD (S-series V3 open firmware)",
            ))?;
        if !info2.caps2.live_osd {
            return Err(ChipError::OpenCfgUnsupportedFeature(
                "live SDRAM OSD banner requires CAP2_LIVE_OSD (S-series V3 open firmware)",
            ));
        }
        Ok(())
    }

    /// Read current hardware AV test pattern generator state via `0xA0 0x07` (`action=0`).
    pub fn get_testgen(&mut self) -> Result<TestgenReport, ChipError> {
        self.require_testgen_cap(false)?;
        let req = cfg_testgen_get_req(self.info.framing);
        let rep = self.transport.xfer8(&req)?;
        let state = decode_cfg_testgen(&reply_payload(&rep))?;
        Ok(TestgenReport::from(state))
    }

    /// Select or disable hardware AV test pattern generator via `0xA0 0x07` (`action=1`).
    pub fn set_testgen(
        &mut self,
        mode: TestgenMode,
        force: bool,
    ) -> Result<TestgenReport, ChipError> {
        self.require_testgen_cap(true)?;
        let req = cfg_testgen_set_req(self.info.framing, mode, force);
        let rep = self.transport.xfer8(&req)?;
        let state = decode_cfg_testgen(&reply_payload(&rep))?;
        Ok(TestgenReport::from(state))
    }

    fn send_osd_cmd_unchecked(
        &mut self,
        action: OsdLiveAction,
        arg_be16: u16,
    ) -> Result<OsdLiveState, ChipError> {
        let req = cfg_osd_cmd_req(self.info.framing, action, arg_be16)?;
        let rep = self.transport.xfer8(&req)?;
        Ok(decode_cfg_osd_cmd(&reply_payload(&rep))?)
    }

    /// Query live SDRAM OSD banner state via `0xA0 0x08` (`STATUS`).
    pub fn get_live_osd_status(&mut self) -> Result<OsdLiveReport, ChipError> {
        self.require_live_osd_cap(false)?;
        let state = self.send_osd_cmd_unchecked(OsdLiveAction::Status, 0)?;
        Ok(OsdLiveReport::from_state(state, None, None))
    }

    fn wait_live_osd_sdram_ready(
        &mut self,
        mut state: OsdLiveState,
    ) -> Result<OsdLiveState, ChipError> {
        for _ in 0..30 {
            if state.sdram_ready {
                return Ok(state);
            }
            thread::sleep(Duration::from_millis(10));
            state = self.send_osd_cmd_unchecked(OsdLiveAction::Status, 0)?;
        }
        if state.sdram_ready {
            Ok(state)
        } else {
            Err(ChipError::FlashOp(
                "SDRAM did not become ready for live OSD upload within 300 ms".into(),
            ))
        }
    }

    fn stream_osd_chunks(
        &mut self,
        raw_4bpp: &[u8],
        report_id: u8,
        chunk_max: usize,
    ) -> Result<(), TransportError> {
        let mut buf = Vec::with_capacity(chunk_max + 1);
        for chunk in raw_4bpp.chunks(chunk_max) {
            buf.clear();
            buf.push(report_id);
            buf.extend_from_slice(chunk);
            self.transport.send_osd_bulk_report(&buf)?;
        }
        Ok(())
    }

    /// Upload a 260x77 4bpp banner (`1..=10010` bytes) directly into live SDRAM staging
    /// (`0x1FE000`) via HID `0xA0 0x08` + Report 3 / Report 2 bulk writes without touching SPI flash.
    pub fn upload_live_osd(
        &mut self,
        raw_4bpp: &[u8],
        force: bool,
    ) -> Result<OsdLiveReport, ChipError> {
        if raw_4bpp.is_empty() || raw_4bpp.len() > OSD_LOGO_RAW_LEN {
            return Err(ChipError::Proto(ProtoError::InvalidOsdLiveLen(
                u16::try_from(raw_4bpp.len()).unwrap_or(u16::MAX),
            )));
        }
        let total_len = raw_4bpp.len() as u16;
        self.require_live_osd_cap(true)?;

        let begin = self.send_osd_cmd_unchecked(OsdLiveAction::Begin, total_len)?;
        let begin = self.wait_live_osd_sdram_ready(begin)?;

        let (primary_method, primary_id, primary_chunk) = if !begin.stream_busy
            && self.info.has_bulk_report3
        {
            (OsdUploadMethod::Report3, BULK_REPORT_ID, BULK_CHUNK_MAX)
        } else if self.info.usb.transport_kind == TransportKind::Usbfs && self.info.has_bulk_report3
        {
            (
                OsdUploadMethod::Report3Stream,
                BULK_REPORT_ID,
                OSD_LIVE_STREAM_CHUNK_MAX,
            )
        } else {
            (
                OsdUploadMethod::Report2,
                OSD_LIVE_REPORT2_ID,
                OSD_LIVE_REPORT2_CHUNK_MAX,
            )
        };

        let method = match self.stream_osd_chunks(raw_4bpp, primary_id, primary_chunk) {
            Ok(()) => primary_method,
            Err(_) if primary_method != OsdUploadMethod::Report2 => {
                // Re-arm from byte 0 and fall back to streaming-safe 64-byte Report ID 2.
                let rearm = self.send_osd_cmd_unchecked(OsdLiveAction::Begin, total_len)?;
                let _ = self.wait_live_osd_sdram_ready(rearm)?;
                self.stream_osd_chunks(raw_4bpp, OSD_LIVE_REPORT2_ID, OSD_LIVE_REPORT2_CHUNK_MAX)?;
                OsdUploadMethod::Report2
            }
            Err(e) => return Err(ChipError::Transport(e)),
        };

        let committed = self.send_osd_cmd_unchecked(OsdLiveAction::Commit, u16::from(force))?;
        Ok(OsdLiveReport::from_state(
            committed,
            Some(raw_4bpp.len()),
            Some(method),
        ))
    }

    /// Clear any live SDRAM OSD banner and fall back to the compiled flash OSD/colorbar (`0xA0 0x0A` `CLEAR`).
    pub fn clear_live_osd(&mut self) -> Result<OsdLiveReport, ChipError> {
        self.require_live_osd_cap(true)?;
        let state = self.send_osd_cmd_unchecked(OsdLiveAction::Clear, 0)?;
        Ok(OsdLiveReport::from_state(state, None, None))
    }
}
