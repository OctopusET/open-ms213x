// SPDX-License-Identifier: GPL-2.0-only

//! Typed error definitions for high-level device operations.

use thiserror::Error;

use crate::hid::TransportError;
use crate::proto::ProtoError;
use crate::proto::cfg::NvsErr;
use crate::proto::chip::ChipFamily;
use crate::proto::regs::{PIN_MUX_SPI_BIT, SPIM_CFG_ENABLE_MASK};

fn format_spi_gated(pin_mux: u8, spim_cfg: u8) -> String {
    let spim_ok = (spim_cfg & SPIM_CFG_ENABLE_MASK) == SPIM_CFG_ENABLE_MASK;
    let mux_ok = (pin_mux & PIN_MUX_SPI_BIT) != 0;
    let mut reasons = Vec::new();
    if !spim_ok {
        reasons.push(format!(
            "SPIM_CFG SFR 0xC7=0x{spim_cfg:02X} lacks enable mask 0x{SPIM_CFG_ENABLE_MASK:02X} (SPI opcodes would wedge the 8051 MCU)"
        ));
    }
    if !mux_ok {
        reasons.push(format!(
            "PIN_MUX 0xF01F=0x{pin_mux:02X} has bit 4 (SPI mux) clear"
        ));
    }
    format!(
        "refusing SPI flash access in strict read-only mode: {}",
        reasons.join("; ")
    )
}

#[derive(Debug, Error)]
pub enum ChipError {
    #[error(transparent)]
    Transport(#[from] TransportError),

    #[error(transparent)]
    Proto(#[from] ProtoError),

    #[error("unrecognized silicon chip ID (0xFF00={id_ff00:02X?}, 0xF800={id_f800:02X?})")]
    UnknownChipId { id_ff00: [u8; 3], id_f800: [u8; 3] },

    #[error("SFR 0x{sfr:02X} is not whitelisted for reading on {family} firmware")]
    UnreadableSfr { family: ChipFamily, sfr: u8 },

    #[error("XDATA range 0x{addr:04X}..+{len} exceeds 64 KiB address space")]
    XdataOverflow { addr: u16, len: usize },

    #[error("IDATA range 0x{addr:02X}..+{len} exceeds 256-byte address space")]
    IdataOverflow { addr: u8, len: usize },

    #[error("flash range 0x{offset:06X}..+{len} exceeds 24-bit SPI flash address space")]
    FlashRangeOverflow { offset: u32, len: u32 },

    #[error("{}", format_spi_gated(*pin_mux, *spim_cfg))]
    SpiGated { pin_mux: u8, spim_cfg: u8 },

    #[error(
        "SPI flash unavailable (0xF4 reported {reported_size} bytes; PIN_MUX 0xF01F=0x{pin_mux:02X}, SPIM_CFG SFR 0xC7=0x{spim_cfg:02X})"
    )]
    FlashUnavailable {
        pin_mux: u8,
        spim_cfg: u8,
        reported_size: u32,
    },

    #[error("operation unsupported: {0}")]
    Unsupported(&'static str),

    #[error("connected device does not support open-firmware MSCF config (HID opcode 0xA0)")]
    OpenCfgNotSupported,

    #[error(
        "refusing volatile RAM config write: connected device is not running open firmware with MSCF 0xA0 support (stock firmware read-only guard)"
    )]
    StockFirmwareConfigRefused,

    #[error("refusing volatile RAM config write: device is in recovery mode (cfg_source=recovery)")]
    OpenCfgRecoveryMode,

    #[error("unsupported open-firmware config schema version {schema_ver} (expected 1)")]
    UnsupportedOpenCfgSchema { schema_ver: u8 },

    #[error("feature unsupported by connected open firmware: {0}")]
    OpenCfgUnsupportedFeature(&'static str),

    #[error(
        "SPI master not ready after setup (PIN_MUX=0x{pin_mux:02X}, SPIM_CFG=0x{spim_cfg:02X}, P3=0x{p3:02X}); refusing SPI opcodes to prevent 8051 hang"
    )]
    SpiSetupFailed { pin_mux: u8, spim_cfg: u8, p3: u8 },

    #[error(
        "chip family mismatch: image is {image_family} but connected silicon is {chip_family} (0xFF00=0x{chip_id0:02X}); refusing to erase"
    )]
    FamilyMismatch {
        image_family: ChipFamily,
        chip_family: ChipFamily,
        chip_id0: u8,
    },

    #[error(
        "target ID mismatch: image MSCF target is 0x{image_target_id:02X} ({image_target_name}) but connected device reports {device_detail}; refusing to erase (pass --allow-target-mismatch to override)"
    )]
    TargetIdMismatch {
        image_target_id: u8,
        image_target_name: String,
        device_detail: String,
    },

    #[error("{}", format_reenum_timeout(*timeout_secs, port_hint, last_error.as_deref()))]
    ReenumTimeout {
        timeout_secs: f64,
        port_hint: String,
        last_error: Option<String>,
    },

    #[error("{}", format_replug_timeout(*timeout_secs, port_hint, last_error.as_deref()))]
    ReplugTimeout {
        timeout_secs: f64,
        port_hint: String,
        last_error: Option<String>,
    },

    #[error("re-enumerated HID-only device family {actual} != original {expected}")]
    ReenumFamilyMismatch {
        expected: ChipFamily,
        actual: ChipFamily,
    },

    #[error(
        "refusing to flash without --backup <backup.bin> (pass --no-backup-check only if intentionally recovering a wiped/foreign flash)"
    )]
    BackupRequired,

    #[error(
        "live flash SHA-256 mismatch before erase (expected {expected}, actual {actual}); refusing to erase"
    )]
    BackupMismatch { expected: String, actual: String },

    #[error("{label} size {size} bytes exceeds flash capacity {capacity} bytes")]
    FlashCapacityExceeded {
        label: &'static str,
        size: usize,
        capacity: u32,
    },

    #[error(
        "sector 0 is not 0xFF after 0xFB erase; running firmware likely refused flash erase (enter Mask ROM by shorting SPI flash pin 1 CS# or pin 2 MISO during USB plug-in)"
    )]
    Sector0EraseFailed,

    #[error("flash write probe failed: {0}")]
    WriteProbeFailed(&'static str),

    #[error(
        "{}",
        format_readback_mismatch(
            expected_sha256,
            actual_sha256,
            *first_diff_offset,
            *expected_byte,
            *actual_byte,
            device_path,
            backup_hint.as_deref(),
        )
    )]
    ReadbackMismatch {
        expected_sha256: String,
        actual_sha256: String,
        first_diff_offset: usize,
        expected_byte: u8,
        actual_byte: u8,
        device_path: String,
        backup_hint: Option<String>,
    },

    #[error("operation aborted: {0}")]
    Aborted(&'static str),

    #[error("flash operation failed: {0}")]
    FlashOp(String),

    #[error("NVS {op} failed: {reason}")]
    NvsFailed {
        op: &'static str,
        err: Option<NvsErr>,
        reason: String,
    },
}

fn format_reenum_timeout(timeout_secs: f64, port_hint: &str, last_error: Option<&str>) -> String {
    let port_part = if port_hint.is_empty() {
        String::new()
    } else {
        format!(" on port {port_hint}")
    };
    let err_part = match last_error {
        Some(e) if !e.is_empty() => format!(" (last error: {e})"),
        _ => String::new(),
    };
    format!(
        "timed out after {timeout_secs:.1}s waiting for HID-only device re-enumeration{port_part}{err_part}; if the running firmware does not support 0xFC, boot into Mask ROM by shorting SPI flash pin 1 (CS#) or pin 2 (MISO) during USB plug-in"
    )
}

fn format_replug_timeout(timeout_secs: f64, port_hint: &str, last_error: Option<&str>) -> String {
    let port_part = if port_hint.is_empty() {
        String::new()
    } else {
        format!(" matching {port_hint}")
    };
    let err_part = match last_error {
        Some(e) if !e.is_empty() => format!(" (last error: {e})"),
        _ => String::new(),
    };
    format!("timed out after {timeout_secs:.1}s waiting for USB replug{port_part}{err_part}")
}

fn format_readback_mismatch(
    expected_sha256: &str,
    actual_sha256: &str,
    first_diff_offset: usize,
    expected_byte: u8,
    actual_byte: u8,
    device_path: &str,
    backup_hint: Option<&str>,
) -> String {
    let restore = match backup_hint {
        Some(b) => format!(
            "Restore backup immediately before unplugging:\n  ms213xtool flash write --no-backup-check --in-recovery --path {device_path} --yes {b}"
        ),
        None => format!(
            "Restore your known-good backup before unplugging:\n  ms213xtool flash write --no-backup-check --in-recovery --path {device_path} --yes <backup.bin>"
        ),
    };
    format!(
        "READBACK SHA-256 MISMATCH after flash!\n  Expected: {expected_sha256}\n  Actual:   {actual_sha256}\n  First diff at 0x{first_diff_offset:06X}: expected 0x{expected_byte:02X}, got 0x{actual_byte:02X}\nDevice intentionally kept in HID-only mode (NOT rebooted).\n{restore}"
    )
}
