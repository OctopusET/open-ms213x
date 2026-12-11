// SPDX-License-Identifier: GPL-2.0-only

//! Synchronous HID/USB Transport trait, device identity metadata, selection criteria,
//! and backend abstraction for deterministic multi-device re-enumeration testing.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use ms213x_proto::ProtoError;
use ms213x_proto::chip::{ChipFamily, ChipModel, lookup_known_device};
use ms213x_proto::wire::{
    BULK_CHUNK_MAX, BULK_REPORT_LEN, FEATURE_REPORT_LEN, Framing, PAYLOAD_LEN,
};

/// Errors produced by HID/USB enumeration, opening, locking, or transfer layers.
#[derive(Debug, Error)]
pub enum TransportError {
    #[error(transparent)]
    Proto(#[from] ProtoError),

    #[error(
        "no matching MacroSilicon HID device found (check USB connection and udev rules udev/71-macrosilicon-ms213x.rules)"
    )]
    NoDevice,

    #[error(
        "multiple matching devices ({count}); disambiguate with --vid/--pid, --serial, --path, --port, or --index:\n{candidates}"
    )]
    AmbiguousDevice { count: usize, candidates: String },

    #[error("HID I/O error: {0}")]
    Hid(String),

    #[error("USB I/O error: {0}")]
    Usb(String),

    #[error("failed to acquire exclusive advisory lock on {path}: {reason}")]
    Lock { path: String, reason: String },

    #[error("short HID feature transfer: expected at least {expected} bytes, got {actual}")]
    ShortTransfer { expected: usize, actual: usize },

    #[error("Report ID 3 bulk flash read is not supported on this transport/framing")]
    UnsupportedBulkRead,

    #[error("flash write/setup command is not supported on this transport")]
    UnsupportedFlashOp,

    #[error("Report ID 3 bulk flash write is not supported on this transport/framing")]
    UnsupportedBulkWrite,

    #[error("unshifted Report 1 0xE7+Report1 read requires numbered Report 1 framing")]
    UnsupportedUnshiftedRead,

    #[error("raw device-recipient EP0 control transfer is not supported on this transport")]
    UnsupportedRawControl,
}

/// Underlying host USB/HID transport mechanism for an enumerated node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    Hidraw,
    Usbfs,
    Mock,
}

impl TransportKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hidraw => "hidraw",
            Self::Usbfs => "usbfs",
            Self::Mock => "mock",
        }
    }
}

impl fmt::Display for TransportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Strip trailing `/inputN` suffix from a Linux `HID_PHYS` string to yield the USB port prefix.
pub fn phys_port_prefix(hid_phys: &str) -> &str {
    hid_phys.split_once("/input").map_or(hid_phys, |(p, _)| p)
}

/// Enumerated USB/HID device metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub vid: u16,
    pub pid: u16,
    pub model_guess: Option<ChipModel>,
    pub family_guess: Option<ChipFamily>,
    pub is_s_series_pid: bool,
    pub is_hid_only: bool,
    pub transport_kind: TransportKind,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub interface_number: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub path: String,
    pub busnum: Option<u8>,
    pub devnum: Option<u8>,
    pub usb_port: Option<String>,
    pub hid_phys: Option<String>,
    pub descriptor_len: Option<usize>,
    pub framing: Option<Framing>,
    pub has_bulk_report3: Option<bool>,
    pub descriptor_error: Option<String>,
}

impl DeviceInfo {
    /// Human-readable static model label before probing silicon ID (`0xFF00`).
    pub fn display_model(&self) -> &'static str {
        self.model_guess
            .map(ChipModel::as_str)
            .or_else(|| lookup_known_device(self.vid, self.pid).map(|k| k.name))
            .unwrap_or("unknown")
    }

    /// Stable physical port identifier used for deduplication and post-re-enumeration matching.
    pub fn port_key(&self) -> Option<&str> {
        if let Some(ref phys) = self.hid_phys {
            let prefix = phys_port_prefix(phys);
            if !prefix.is_empty() {
                return Some(prefix);
            }
        }
        if let Some(ref port) = self.usb_port
            && !port.is_empty()
        {
            return Some(port.as_str());
        }
        None
    }
}

/// Filter criteria for choosing one attached MacroSilicon HID/USB device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSelector {
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub serial: Option<String>,
    pub path: Option<String>,
    pub port: Option<String>,
    pub index: Option<usize>,
}

impl DeviceSelector {
    pub const fn has_custom_vid_pid(&self) -> bool {
        self.vid.is_some() || self.pid.is_some()
    }

    pub fn matches(&self, info: &DeviceInfo, idx: usize) -> bool {
        if let Some(vid) = self.vid
            && info.vid != vid
        {
            return false;
        }
        if let Some(pid) = self.pid
            && info.pid != pid
        {
            return false;
        }
        if let Some(ref serial) = self.serial
            && info.serial.as_deref() != Some(serial.as_str())
        {
            return false;
        }
        if let Some(ref path) = self.path
            && info.path != *path
        {
            return false;
        }
        if let Some(ref port) = self.port {
            let want = phys_port_prefix(port.trim());
            let usb_match = info.usb_port.as_deref() == Some(want);
            let phys_match = info
                .hid_phys
                .as_deref()
                .map(phys_port_prefix)
                .is_some_and(|p| !p.is_empty() && p == want);
            if !usb_match && !phys_match {
                return false;
            }
        }
        if let Some(want_idx) = self.index
            && idx != want_idx
        {
            return false;
        }
        true
    }
}

/// Synchronous HID/USB transport abstraction.
///
/// Taking `&mut self` guarantees at compile time that no two `SET_REPORT` + `GET_REPORT`
/// transactions can interleave on a single handle, preventing S-series `cmd_buf` shift
/// corruption.
pub trait Transport {
    /// Active HID Feature Report framing determined from the HID report descriptor.
    fn framing(&self) -> Framing;

    /// True if the device's report descriptor exposes Report ID 3 (4095- or 4096-byte bulk
    /// feature read/write).
    fn has_bulk_report3(&self) -> bool {
        false
    }

    /// Report ID 3 payload length declared by the HID report descriptor (`4095` or `4096`),
    /// or `None` when Report ID 3 bulk transfers are unavailable.
    fn bulk_report3_payload_len(&self) -> Option<usize> {
        self.has_bulk_report3().then_some(BULK_CHUNK_MAX)
    }

    /// USB/HID metadata of the connected device.
    fn device_info(&self) -> &DeviceInfo;

    /// True when normalizing stock non-S `345f:0001` unshifted Report 1 replies
    /// (`cmd_buf[0]` overwritten with `0x01` without shifting).
    fn unshifted_report1(&self) -> bool {
        false
    }

    /// Enable or disable stock non-S `345f:0001` unshifted Report 1 reply normalization.
    fn set_unshifted_report1(&mut self, _enabled: bool) {}

    /// Atomic paired `SET_REPORT` + `GET_REPORT` for an 8-byte read-only vendor command.
    ///
    /// Implementations MUST reject Report ID 0 on S-series PIDs and any opcode outside the
    /// permitted read-only/open-cfg whitelist before touching hardware.
    fn xfer8(
        &mut self,
        report: &[u8; FEATURE_REPORT_LEN],
    ) -> Result<[u8; FEATURE_REPORT_LEN], TransportError>;

    /// Atomic `SET_REPORT(1, 0xE7 arm)` followed directly by `GET_REPORT(3)` (4096 or 4097 B
    /// on the wire depending on the device's Report 3 descriptor size).
    ///
    /// Pairing `SET_REPORT(1, 0xE7)` directly with `GET_REPORT(3)` inside one atomic call
    /// guarantees `GET_REPORT(1)` is never invoked while `hid_spi_todo > 0`.
    ///
    /// Returns the number of valid flash bytes written into `buf[1..]`.
    fn bulk_read_flash_chunk(
        &mut self,
        arm_report: &[u8; FEATURE_REPORT_LEN],
        buf: &mut [u8; BULK_REPORT_LEN],
    ) -> Result<usize, TransportError> {
        let _ = (arm_report, buf);
        Err(TransportError::UnsupportedBulkRead)
    }

    /// Send a validated 9-byte flash/setup feature report (`SET_REPORT` only, no `GET_REPORT`).
    ///
    /// Implementations MUST validate via `validate_flash_report()` (refusing Report 0 on
    /// S-series/`345f:0001`, permanently banning `0xFE`/`0xFF` chip erase, rejecting IDATA
    /// `0xB6`, unwritable `0xC6` SFRs, and standalone `0xE7`) before touching hardware.
    fn send_flash_cmd(&mut self, report: &[u8; FEATURE_REPORT_LEN]) -> Result<(), TransportError> {
        let _ = report;
        Err(TransportError::UnsupportedFlashOp)
    }

    /// Atomic `SET_REPORT(1, 0xE7 arm)` followed directly by `SET_REPORT(3, payload)` (4096 or
    /// 4097 B on the wire depending on the device's Report 3 descriptor size).
    ///
    /// Disarms `hid_spi_todo` via `0xFD` on failure while holding any device lock.
    fn bulk_write_flash_chunk(
        &mut self,
        arm_report: &[u8; FEATURE_REPORT_LEN],
        payload_report: &[u8; BULK_REPORT_LEN],
    ) -> Result<(), TransportError> {
        let _ = (arm_report, payload_report);
        Err(TransportError::UnsupportedBulkWrite)
    }

    /// Atomic 8-byte SPI flash read for stock non-S `345f:0001` unshifted Report 1 firmware.
    ///
    /// Arms `0xE7` with hardcoded `len == 8` (`mem_sel == 0`) followed directly by
    /// `GET_REPORT(1, 9)`, returning `[d0..d7]` without `0xF5` byte-0 clobber or XDATA overflow.
    fn read_flash_8_unshifted(&mut self, offset: u32) -> Result<[u8; PAYLOAD_LEN], TransportError> {
        let _ = offset;
        Err(TransportError::UnsupportedUnshiftedRead)
    }

    /// Send a raw EP0 class `SET_REPORT` with explicit `bmRequestType` (`0x20` Device or `0x21`
    /// Interface) and `wIndex`.
    ///
    /// Restricted strictly to `0xB6` XDATA writes (`addr >= 0x0100`, e.g. `REG_PIN_MUX` restore
    /// and `0xB6 DD FF 5A` soft re-enumeration) during stock post-`0xFC 0x00` cleanup.
    fn send_raw_device_feature(
        &mut self,
        req_type: u8,
        w_index: u16,
        report: &[u8; FEATURE_REPORT_LEN],
    ) -> Result<(), TransportError> {
        let _ = (req_type, w_index, report);
        Err(TransportError::UnsupportedRawControl)
    }
}

/// Discovery, open, and monotonic clock abstraction for deterministic multi-device
/// re-enumeration testing (real hardware vs in-memory mock).
pub trait DeviceBackend {
    type Transport: Transport;

    /// Discover matching devices without issuing any USB control writes.
    ///
    /// When `hid_only_only` is true, limits candidates to HID-only / ROM VID:PIDs
    /// (`345f:0001`, `534d:2130`, `534d:2131`) or explicit custom VID/PID filters.
    fn discover(
        &self,
        selector: &DeviceSelector,
        hid_only_only: bool,
    ) -> Result<Vec<DeviceInfo>, TransportError>;

    /// Open a previously discovered `DeviceInfo` node.
    fn open_node(&self, node: &DeviceInfo) -> Result<Self::Transport, TransportError>;

    /// Resolve `selector` to a single device and open it.
    fn open_selector(&self, selector: &DeviceSelector) -> Result<Self::Transport, TransportError>;

    /// Sleep for `dur` (advances simulated clock on `MockBackend`).
    fn sleep(&self, dur: Duration);

    /// Monotonic elapsed seconds for re-enumeration timeout tracking.
    fn monotonic_secs(&self) -> f64;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_info() -> DeviceInfo {
        DeviceInfo {
            vid: 0x345F,
            pid: 0x2133,
            model_guess: Some(ChipModel::Ms2131s),
            family_guess: Some(ChipFamily::V3),
            is_s_series_pid: true,
            is_hid_only: false,
            transport_kind: TransportKind::Hidraw,
            manufacturer: Some("MACROSILICON".into()),
            product: Some("MS2131S".into()),
            serial: Some("SER001".into()),
            interface_number: 4,
            usage_page: 0xFF00,
            usage: 1,
            path: "/dev/hidraw0".into(),
            busnum: Some(1),
            devnum: Some(5),
            usb_port: Some("1-2.3".into()),
            hid_phys: Some("usb-0000:00:14.0-2.3/input4".into()),
            descriptor_len: Some(54),
            framing: Some(Framing::NumberedReport1),
            has_bulk_report3: Some(true),
            descriptor_error: None,
        }
    }

    #[test]
    fn phys_port_prefix_and_selector_port_matching() {
        assert_eq!(
            phys_port_prefix("usb-0000:00:14.0-2.3/input4"),
            "usb-0000:00:14.0-2.3"
        );
        assert_eq!(phys_port_prefix("1-2.3"), "1-2.3");

        let info = sample_info();
        assert_eq!(info.port_key(), Some("usb-0000:00:14.0-2.3"));

        let by_usb_port = DeviceSelector {
            port: Some("1-2.3".into()),
            ..Default::default()
        };
        assert!(by_usb_port.matches(&info, 0));

        let by_phys_prefix = DeviceSelector {
            port: Some("usb-0000:00:14.0-2.3".into()),
            ..Default::default()
        };
        assert!(by_phys_prefix.matches(&info, 0));

        let by_phys_full = DeviceSelector {
            port: Some("usb-0000:00:14.0-2.3/input0".into()),
            ..Default::default()
        };
        assert!(by_phys_full.matches(&info, 0));

        let wrong_port = DeviceSelector {
            port: Some("1-2.4".into()),
            ..Default::default()
        };
        assert!(!wrong_port.matches(&info, 0));
    }
}
