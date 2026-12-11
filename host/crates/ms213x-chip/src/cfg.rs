// SPDX-License-Identifier: GPL-2.0-only

//! Open-firmware volatile RAM configuration over HID opcode `0xA0` (subcommands `0x00..=0x06`).
//!
//! Safety invariant: EVERY mutating call (`set_cfg_key`, `reset_ram_cfg`, `apply_cfg_profile`,
//! `upload_runtime_edid`, `restore_runtime_edid`, `pulse_hpd`) performs a mandatory read-only
//! `probe_open_cfg()` (`0xA0 0x00`) pre-flight check and refuses with
//! `ChipError::StockFirmwareConfigRefused` on stock firmware or `ChipError::OpenCfgRecoveryMode`
//! in recovery mode BEFORE ever transmitting any mutating command.

use serde::{Deserialize, Serialize};

use ms213x_hid::{Transport, TransportError};
use ms213x_proto::ProtoError;
use ms213x_proto::cfg::{
    AspectMode, CfgKey, EdidRuntimeAction, MSCF_BODY_LEN, MSCF_SCHEMA_VER, MscfBody, MscfProfile,
    MscfSource, XRAM_EDID_STAGE_LEN, edid_hold_ms_to_ticks, prepare_runtime_edid,
    validate_cfg_key_value,
};
use ms213x_proto::chip::ChipFamily;
use ms213x_proto::edid::EdidSummary;
use ms213x_proto::wire::{
    OpenCfgInfo, OpenCfgInfo2, cfg_edid_cmd_req, cfg_get_default_req, cfg_get_info_req,
    cfg_get_info2_req, cfg_get_live_req, cfg_reset_ram_req, cfg_set_key_req, decode_cfg_edid_cmd,
    decode_cfg_get_default, decode_cfg_get_info, decode_cfg_get_info2, decode_cfg_get_live,
    decode_cfg_reset_ram, decode_cfg_set_key, encode_edid_stage_write_report, reply_payload,
};

use crate::device::Device;
use crate::error::ChipError;

/// One policy key successfully applied to volatile RAM via `0xA0 0x03`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedCfgKey {
    pub key: String,
    pub key_id: u8,
    pub raw_value: u8,
    pub value: String,
}

/// Summary returned by `Device::apply_cfg_profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyProfileReport {
    pub applied: Vec<AppliedCfgKey>,
    pub skipped_header_fields: Vec<String>,
    pub volatile: bool,
}

/// Summary returned by `upload_runtime_edid`, `restore_runtime_edid`, and `pulse_hpd`.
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

    /// Set one volatile RAM policy key (`0..=10`, `19`, or `20`) via `0xA0 0x03` (`SET_KEY`). Reverts on replug.
    ///
    /// Mandatory pre-flight: validates `(key_id, val)` locally and runs `probe_open_cfg()` first,
    /// refusing stock firmware and recovery mode before ever transmitting `0xA0 0x03`.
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

    /// Typed convenience wrapper over `set_cfg_key`.
    pub fn set_cfg_field(&mut self, key: CfgKey, val: u8) -> Result<u8, ChipError> {
        self.set_cfg_key(key.id(), val)
    }

    /// Reset volatile RAM config back to compiled `MSCF` defaults via `0xA0 0x04` (`RESET_RAM`).
    ///
    /// Mandatory pre-flight: runs `probe_open_cfg()` first and refuses stock firmware and
    /// recovery mode before ever transmitting `0xA0 0x04`.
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

    /// Guarded helper that stages 256 EDID bytes strictly into `XRAM_EDID_STAGE` (`0x2100..=0x21FF`)
    /// using `0xB6` via `Transport::send_flash_cmd`. Caller must have already passed
    /// `require_open_cfg_writable()`.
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

    /// Validate a 128-byte or 256-byte EDID, stage 256 bytes into `XRAM_EDID_STAGE`
    /// (`0x2100..=0x21FF`), commit to EDID RAM, and pulse HPD via `0xA0 0x05` (`action=1`).
    ///
    /// Mandatory pre-flight: validates EDID and `hold_ms` locally and runs `probe_open_cfg()`,
    /// refusing stock firmware and recovery mode before transmitting any `0xB6` or `0xA0 0x05`.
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

    /// Restore the compiled fallback / auto-DDC EDID and pulse HPD via `0xA0 0x05` (`action=0`).
    ///
    /// Mandatory pre-flight: validates `hold_ms` locally and runs `probe_open_cfg()`.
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
    ///
    /// Mandatory pre-flight: validates `hold_ms` locally and runs `probe_open_cfg()`.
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
}
