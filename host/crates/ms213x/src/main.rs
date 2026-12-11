// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

//! Diagnostic, firmware inspection, offline MSCF patching, volatile config,
//! and guarded SPI NOR flashing CLI (`ms213x`) for MacroSilicon MS213x devices.

mod cmd;
mod output;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};

use ms213x_chip::{ChipError, WriteMode};
use ms213x_hid::{DeviceSelector, TransportError};
use ms213x_proto::cfg::{
    AspectMode, CfgKey, DeinterlaceMode, EDID_HPD_HOLD_DEFAULT_MS, EDID_HPD_HOLD_MAX_MS,
    EDID_HPD_HOLD_MIN_MS, EdidMode, MjpegQDefault, MjpegVehcMode, NosigMode, parse_bool_str,
};
use ms213x_proto::image::OsdFit;

/// Diagnostic, offline firmware patcher, and open-firmware config CLI for MacroSilicon MS213x devices.
#[derive(Debug, Parser)]
#[command(name = "ms213x", version, about)]
pub struct Cli {
    /// Emit machine-readable JSON on stdout (progress and diagnostics go to stderr).
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Args, Clone, Default)]
pub struct DeviceArgs {
    /// Filter by USB physical port (e.g. 1-2.3 or usb-0000:00:14.0-2.3).
    #[arg(long, value_name = "PORT")]
    pub port: Option<String>,

    /// Filter by exact OS HID or USB device path (e.g. /dev/hidraw0 or /dev/bus/usb/001/005).
    #[arg(long)]
    pub path: Option<String>,

    /// Select device by zero-based index from `ms213x list`.
    #[arg(long)]
    pub index: Option<usize>,

    /// Filter by USB vendor ID in hex (e.g. 345f or 0x345f).
    #[arg(long, value_parser = parse_u16_hex)]
    pub vid: Option<u16>,

    /// Filter by USB product ID in hex (e.g. 2133 or 0x2133).
    #[arg(long, value_parser = parse_u16_hex)]
    pub pid: Option<u16>,

    /// Filter by USB serial string.
    #[arg(long)]
    pub serial: Option<String>,
}

impl DeviceArgs {
    pub fn to_selector(&self) -> DeviceSelector {
        DeviceSelector {
            vid: self.vid,
            pid: self.pid,
            serial: self.serial.clone(),
            path: self.path.clone(),
            port: self.port.clone(),
            index: self.index,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Enumerate attached MacroSilicon devices (zero USB writes).
    List {
        #[command(flatten)]
        device: DeviceArgs,
    },

    /// Probe connected device identity, silicon ID, info block, and framing.
    Info {
        #[command(flatten)]
        device: DeviceArgs,
    },

    /// Run a one-shot read-only hardware and environment diagnostic (USB speed, permissions, firmware, EDID, HDMI RX, V4L2/ALSA).
    Doctor {
        #[command(flatten)]
        device: DeviceArgs,
    },

    /// Read live status (uses safe 32-byte XRAM telemetry on open firmware; --full for raw MMIO).
    Status {
        #[command(flatten)]
        device: DeviceArgs,

        /// Poll continuously every N milliseconds (default 100 ms; range 20..=60000 ms).
        #[arg(
            short = 'w',
            long,
            value_name = "MS",
            num_args = 0..=1,
            default_missing_value = "100",
            value_parser = parse_watch_ms_arg
        )]
        watch: Option<u64>,

        /// Read all low-level HDMI, audio, scaler, PLL, MJPEG, TX, and OSD registers (refused while capturing unless --force).
        #[arg(long)]
        full: bool,

        /// Allow --full register reads while video capture is active (may drop frames on V2).
        #[arg(short = 'f', long, requires = "full")]
        force: bool,
    },

    /// Read, upload, or restore live EDID and pulse HPD (defaults to `read`).
    Edid {
        #[command(flatten)]
        device: DeviceArgs,

        #[command(subcommand)]
        action: Option<EdidCommand>,
    },

    /// Dump SPI flash contents to a file (strictly zero-write by default).
    Dump {
        #[command(flatten)]
        device: DeviceArgs,

        /// Output file path.
        #[arg(short = 'o', long = "out", value_name = "FILE")]
        out: PathBuf,

        /// Starting flash byte offset (decimal or 0x hex; default 0).
        #[arg(long, value_parser = parse_u32_auto)]
        offset: Option<u32>,

        /// Number of bytes to dump (decimal or 0x hex).
        #[arg(long, value_parser = parse_u32_auto)]
        len: Option<u32>,

        /// Dump only the firmware container (and V3b OSD slots if present) instead of full flash.
        #[arg(long)]
        image_only: bool,

        /// Enter HID-only recovery (0xFC 0x01) before dumping and exit afterward (unless --stay-in-recovery).
        #[arg(long)]
        recovery: bool,

        /// Keep the device in HID-only recovery after dumping (requires --recovery).
        #[arg(long, requires = "recovery")]
        stay_in_recovery: bool,

        /// Seconds to wait for USB re-enumeration in recovery mode.
        #[arg(long, default_value_t = 10.0, value_name = "SECS")]
        timeout: f64,
    },

    /// Guarded SPI NOR flasher and dry-run verifier (sector erase, 100% SHA-256 readback).
    Flash(Box<FlashArgs>),

    /// Read raw bytes from XDATA (0x0100..=0xFFFF), IDATA (0x00..=0xFF), or whitelisted SFR.
    Read {
        #[command(flatten)]
        device: DeviceArgs,

        /// Memory space to read.
        space: ReadSpace,

        /// Start address (decimal or 0x hex).
        #[arg(value_parser = parse_u16_auto)]
        addr: u16,

        /// Number of bytes to read (default: 1 for sfr, 16 for xdata/idata).
        #[arg(value_parser = parse_usize_auto)]
        len: Option<usize>,
    },

    /// Write a single volatile byte to XDATA (0x0100..=0xFFFF) or whitelisted SFR (dry-run by default; pass --apply to write).
    Write {
        #[command(flatten)]
        device: DeviceArgs,

        /// Memory space to write (xdata or sfr).
        space: WriteSpace,

        /// Target register address (decimal or 0x hex).
        #[arg(value_parser = parse_u16_auto)]
        addr: u16,

        /// Byte value to write (decimal or 0x hex).
        #[arg(value_parser = parse_u8_auto)]
        value: u8,

        /// Optional read-modify-write bitmask: new = (old & !mask) | (value & mask).
        #[arg(short = 'm', long, value_parser = parse_u8_auto)]
        mask: Option<u8>,

        /// Actually write the register (without --apply, write performs a read-only dry-run).
        #[arg(long)]
        apply: bool,

        /// Allow hazardous register writes (e.g. PIN_MUX SPI disable, 0xE000..=0xEFFF, recovery mode).
        #[arg(short = 'f', long)]
        force: bool,
    },

    /// Offline firmware container analyzer (V1/V2/V3/V3b, checksums, MSCF, EDID, OSD).
    Inspect {
        /// Path to firmware binary or raw SPI flash dump.
        file: PathBuf,

        /// Extract the first embedded EDID block to this file.
        #[arg(short = 'o', long, value_name = "FILE")]
        extract_edid: Option<PathBuf>,
    },

    /// Offline open-firmware MSCF, header, EDID, and V3b OSD splash patcher (zero USB access).
    Patch(Box<PatchArgs>),

    /// Volatile RAM open-firmware configuration over HID opcode 0xA0 (reverts on replug).
    Config {
        #[command(flatten)]
        device: DeviceArgs,

        #[command(subcommand)]
        action: ConfigCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum EdidCommand {
    /// Read live EDID from device RAM (default when no subcommand is given).
    Read {
        /// Write raw EDID binary to this file.
        #[arg(short = 'o', long = "out", value_name = "FILE")]
        out: Option<PathBuf>,
    },

    /// List built-in edid-decode-verified 256-byte EDID presets (offline; supports --json).
    #[command(alias = "preset")]
    Presets,

    /// Upload a 128-byte or 256-byte EDID binary or built-in preset to volatile RAM and pulse HPD (open firmware only).
    #[command(visible_alias = "upload")]
    Write {
        /// Path to 128-byte or 256-byte EDID binary (mutually exclusive with --preset).
        #[arg(
            value_name = "FILE",
            required_unless_present = "preset",
            conflicts_with = "preset"
        )]
        file: Option<PathBuf>,

        /// Built-in EDID preset name (see `ms213x edid presets`; mutually exclusive with <FILE>).
        #[arg(
            long,
            value_name = "NAME",
            required_unless_present = "file",
            conflicts_with = "file"
        )]
        preset: Option<String>,

        /// HPD low hold duration in milliseconds (100..=1000).
        #[arg(
            long,
            value_name = "MS",
            default_value_t = EDID_HPD_HOLD_DEFAULT_MS,
            value_parser = parse_hold_ms_arg
        )]
        hold_ms: u16,
    },

    /// Restore compiled fallback / auto-DDC EDID and pulse HPD (open firmware only).
    Restore {
        /// HPD low hold duration in milliseconds (100..=1000).
        #[arg(
            long,
            value_name = "MS",
            default_value_t = EDID_HPD_HOLD_DEFAULT_MS,
            value_parser = parse_hold_ms_arg
        )]
        hold_ms: u16,
    },

    /// Re-pulse HDMI RX HPD while keeping the active EDID (open firmware only).
    Pulse {
        /// HPD low hold duration in milliseconds (100..=1000).
        #[arg(
            long,
            value_name = "MS",
            default_value_t = EDID_HPD_HOLD_DEFAULT_MS,
            value_parser = parse_hold_ms_arg
        )]
        hold_ms: u16,
    },
}

#[derive(Debug, Args)]
pub struct FlashArgs {
    #[command(flatten)]
    pub device: DeviceArgs,

    /// Firmware image (.bin) to flash (omit when using --dry-run).
    #[arg(value_name = "IMAGE")]
    pub image: Option<PathBuf>,

    /// Enter recovery, read flash, and verify SHA-256 without erasing or writing.
    #[arg(short = 'n', long)]
    pub dry_run: bool,

    /// Backup file required before live erase (in --dry-run: expected backup to verify).
    #[arg(long, value_name = "FILE")]
    pub backup: Option<PathBuf>,

    /// In --dry-run: require live flash readback SHA-256 to match this 64-char hex digest.
    #[arg(long, value_name = "HEX")]
    pub expect_sha256: Option<String>,

    /// In --dry-run: save the readback bytes to this file path.
    #[arg(long, value_name = "FILE")]
    pub save_dump: Option<PathBuf>,

    /// In --dry-run: override readback length in bytes (decimal or 0x hex, e.g. 0x10000).
    #[arg(long, value_name = "BYTES", value_parser = parse_u32_auto)]
    pub read_len: Option<u32>,

    /// Allow erasing without verifying live flash against --backup (e.g. Mask ROM rescue).
    #[arg(long)]
    pub no_backup_check: bool,

    /// Override MSCF target_id mismatch (V2 vs V3 family mismatch remains unoverridable).
    #[arg(long)]
    pub force_target: bool,

    /// Device is already in HID-only / Mask ROM recovery mode (skip sending 0xFC 0x01).
    #[arg(long)]
    pub in_recovery: bool,

    /// After verified flash, atomic Mask ROM cold-boot on capable S-series open firmware (else soft re-enumerate).
    #[arg(long)]
    pub reboot: bool,

    /// SPI flash programming transport mode (default: auto = Report 3 -> 0x34 -> 0xF6).
    #[arg(long, value_enum, default_value_t = WriteModeArg::Auto)]
    pub write_mode: WriteModeArg,

    /// Seconds to wait for USB re-enumeration in recovery mode.
    #[arg(long, default_value_t = 10.0, value_name = "SECS")]
    pub timeout: f64,

    /// Skip interactive confirmation prompt (required for live flashing in non-TTY mode).
    #[arg(short = 'y', long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct PatchArgs {
    /// Input V2/V3/V3b 3C C3 firmware binary.
    pub input: PathBuf,

    /// Output path for patched firmware binary.
    #[arg(short = 'o', long = "out", value_name = "OUT")]
    pub out: PathBuf,

    /// Allow overwriting the input file in place when -o points to <INPUT>.
    #[arg(short = 'f', long)]
    pub force: bool,

    /// Load base overrides from a JSON or TOML profile (CLI flags override profile values).
    #[arg(long, value_name = "FILE")]
    pub profile: Option<PathBuf>,

    /// Replace embedded 256-byte fallback EDID from a validated EDID binary.
    #[arg(long, value_name = "EDID.BIN", conflicts_with = "edid_preset")]
    pub edid: Option<PathBuf>,

    /// Replace embedded 256-byte fallback EDID from a built-in preset (see `ms213x edid presets`).
    #[arg(long, value_name = "NAME", conflicts_with = "edid")]
    pub edid_preset: Option<String>,

    /// Override 3C C3 header USB vendor ID in hex (e.g. 345f or 0x345f).
    #[arg(long, value_parser = parse_u16_hex)]
    pub vid: Option<u16>,

    /// Override 3C C3 header USB product ID in hex (e.g. 2133 or 0x2133).
    #[arg(long, value_parser = parse_u16_hex)]
    pub pid: Option<u16>,

    /// Override USB serial string (8-digit ASCII or "auto").
    #[arg(long)]
    pub serial: Option<String>,

    /// Override 3C C3 header USB video interface name (1..15 ASCII, or "" to unset).
    #[arg(long, value_name = "STR")]
    pub video: Option<String>,

    /// Override 3C C3 header USB audio interface name (1..15 ASCII, or "" to unset).
    #[arg(long, value_name = "STR")]
    pub audio: Option<String>,

    /// Override no-signal mode (colorbar or hold_stream).
    #[arg(long, value_parser = parse_nosig_arg)]
    pub nosig: Option<NosigMode>,

    /// Override raw bypass bitmask (0..=3).
    #[arg(long, value_parser = parse_raw_bypass_arg)]
    pub raw_bypass: Option<u8>,

    /// Override sharpness filter (true/false, on/off, 1/0).
    #[arg(long, value_parser = parse_bool_arg)]
    pub sharpness: Option<bool>,

    /// Override default MJPEG quantization (auto, q75, q55, q35, q25).
    #[arg(long, value_parser = parse_mjpeg_q_arg)]
    pub mjpeg_q: Option<MjpegQDefault>,

    /// Override MJPEG VEHC color matrix mode (neutral or stock).
    #[arg(long, value_parser = parse_mjpeg_vehc_arg)]
    pub mjpeg_vehc: Option<MjpegVehcMode>,

    /// Override SPDIF/I2S output mode (true/false, on/off, 1/0; requires CAP_SPDIF_OUT).
    #[arg(long, value_parser = parse_bool_arg)]
    pub spdif_out: Option<bool>,

    /// Override EDID mode (auto or fallback).
    #[arg(long, value_parser = parse_edid_mode_arg)]
    pub edid_mode: Option<EdidMode>,

    /// Override PU defaults as B,C,H,S (4 values each 0..=100).
    #[arg(long, value_name = "B,C,H,S", value_parser = parse_pu_def_arg)]
    pub pu_def: Option<[u8; 4]>,

    /// Override hardware aspect-ratio mode (stretch or aspect; requires CAP_ASPECT_MODE).
    #[arg(long, value_name = "MODE", value_parser = parse_aspect_mode_arg)]
    pub aspect_mode: Option<AspectMode>,

    /// Override hardware deinterlacer mode (auto or bypass).
    #[arg(long, value_name = "MODE", value_parser = parse_deinterlace_arg)]
    pub deinterlace: Option<DeinterlaceMode>,

    /// Replace V3b OSD splash slot 0 (0x1A000..0x1C71A) from a PNG image (encoded to 260x77 4bpp).
    #[arg(long, value_name = "PNG", conflicts_with = "splash_raw")]
    pub splash: Option<PathBuf>,

    /// Scaling mode for --splash when fitting into 260x77 (contain or stretch).
    #[arg(long, value_enum, default_value_t = OsdFitArg::Contain)]
    pub splash_fit: OsdFitArg,

    /// Apply Floyd-Steinberg dithering when quantizing --splash to 4bpp grayscale.
    #[arg(long)]
    pub splash_dither: bool,

    /// Replace V3b OSD splash slot 0 (0x1A000..0x1C71A) from a raw 10,010-byte 4bpp bitmap.
    #[arg(long, value_name = "RAW", conflicts_with = "splash")]
    pub splash_raw: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Read live volatile RAM config (all keys or one named key).
    Get {
        /// Optional single key name (e.g. nosig_mode, raw_bypass_mode, aspect_mode, deinterlace, pu_brightness, pu_def, serial).
        key: Option<String>,
    },

    /// Set one volatile RAM key via 0xA0 0x03 (reverts on replug; refused on stock firmware).
    Set {
        /// Key name (e.g. nosig_mode, raw_bypass_mode, sharpness, mjpeg_q_default, aspect_mode, deinterlace, pu_brightness, pu_def).
        key: String,

        /// New value.
        value: String,
    },

    /// Show only keys whose live volatile RAM value differs from compiled MSCF defaults.
    Diff,

    /// Export volatile RAM config diff (or --all) as JSON or TOML.
    Export {
        /// Optional output file (extension .json or .toml auto-selects format; defaults to stdout).
        #[arg(short = 'o', long = "out", value_name = "FILE")]
        out: Option<PathBuf>,

        /// Explicit output format (json or toml).
        #[arg(long, value_enum)]
        format: Option<ExportFormat>,

        /// Export all policy keys instead of only keys differing from compiled MSCF defaults.
        #[arg(long)]
        all: bool,
    },

    /// Validate and apply policy keys from a JSON or TOML profile to volatile RAM via 0xA0 0x03.
    Import {
        /// Path to JSON or TOML profile file.
        file: PathBuf,
    },

    /// Reset volatile RAM config back to compiled MSCF defaults via 0xA0 0x04.
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportFormat {
    Json,
    Toml,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReadSpace {
    Xdata,
    Sfr,
    Idata,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WriteSpace {
    Xdata,
    Sfr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OsdFitArg {
    Contain,
    Stretch,
}

impl From<OsdFitArg> for OsdFit {
    fn from(arg: OsdFitArg) -> Self {
        match arg {
            OsdFitArg::Contain => Self::Contain,
            OsdFitArg::Stretch => Self::Stretch,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WriteModeArg {
    Auto,
    Bulk,
    #[value(name = "4b")]
    Write4b,
    #[value(name = "1b")]
    Write1b,
}

impl From<WriteModeArg> for WriteMode {
    fn from(arg: WriteModeArg) -> Self {
        match arg {
            WriteModeArg::Auto => Self::Auto,
            WriteModeArg::Bulk => Self::Bulk,
            WriteModeArg::Write4b => Self::Write4b,
            WriteModeArg::Write1b => Self::Write1b,
        }
    }
}

fn parse_nosig_arg(s: &str) -> Result<NosigMode, String> {
    NosigMode::parse_str(s).map_err(|e| e.to_string())
}

fn parse_raw_bypass_arg(s: &str) -> Result<u8, String> {
    let v = s
        .trim()
        .parse::<u8>()
        .map_err(|_| format!("invalid raw-bypass '{s}' (expected 0..=3)"))?;
    CfgKey::RawBypassMode
        .validate_raw_value(v)
        .map_err(|e| e.to_string())?;
    Ok(v)
}

fn parse_bool_arg(s: &str) -> Result<bool, String> {
    parse_bool_str("boolean flag", s).map_err(|e| e.to_string())
}

fn parse_mjpeg_q_arg(s: &str) -> Result<MjpegQDefault, String> {
    MjpegQDefault::parse_str(s).map_err(|e| e.to_string())
}

fn parse_mjpeg_vehc_arg(s: &str) -> Result<MjpegVehcMode, String> {
    MjpegVehcMode::parse_str(s).map_err(|e| e.to_string())
}

fn parse_edid_mode_arg(s: &str) -> Result<EdidMode, String> {
    EdidMode::parse_str(s).map_err(|e| e.to_string())
}

fn parse_aspect_mode_arg(s: &str) -> Result<AspectMode, String> {
    AspectMode::parse_str(s).map_err(|e| e.to_string())
}

fn parse_deinterlace_arg(s: &str) -> Result<DeinterlaceMode, String> {
    DeinterlaceMode::parse_str(s).map_err(|e| e.to_string())
}

fn parse_watch_ms_arg(s: &str) -> Result<u64, String> {
    let ms = s
        .trim()
        .parse::<u64>()
        .map_err(|_| cmd::status::watch_interval_error_message())?;
    if !(cmd::status::WATCH_MIN_MS..=cmd::status::WATCH_MAX_MS).contains(&ms) {
        return Err(cmd::status::watch_interval_error_message());
    }
    Ok(ms)
}

fn parse_hold_ms_arg(s: &str) -> Result<u16, String> {
    let ms = s.trim().parse::<u16>().map_err(|_| {
        format!(
            "invalid --hold-ms '{s}' (expected {EDID_HPD_HOLD_MIN_MS}..={EDID_HPD_HOLD_MAX_MS})"
        )
    })?;
    if !(EDID_HPD_HOLD_MIN_MS..=EDID_HPD_HOLD_MAX_MS).contains(&ms) {
        return Err(format!(
            "--hold-ms {ms} out of range (expected {EDID_HPD_HOLD_MIN_MS}..={EDID_HPD_HOLD_MAX_MS})"
        ));
    }
    Ok(ms)
}

fn parse_pu_def_arg(s: &str) -> Result<[u8; 4], String> {
    let parts: Vec<&str> = s.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(format!(
            "invalid --pu-def '{s}' (expected 4 comma-separated values B,C,H,S in 0..=100)"
        ));
    }
    let mut out = [0u8; 4];
    for (idx, part) in parts.iter().enumerate() {
        let v = part
            .parse::<u8>()
            .map_err(|_| format!("invalid --pu-def component '{part}' (expected 0..=100)"))?;
        let key = CfgKey::from_id(7 + idx as u8).expect("PU key id");
        key.validate_raw_value(v).map_err(|e| e.to_string())?;
        out[idx] = v;
    }
    Ok(out)
}

fn parse_u16_hex(s: &str) -> Result<u16, String> {
    let trimmed = s
        .trim()
        .strip_prefix("0x")
        .or_else(|| s.trim().strip_prefix("0X"))
        .unwrap_or(s.trim());
    u16::from_str_radix(trimmed, 16).map_err(|e| format!("invalid hex u16 '{s}': {e}"))
}

fn parse_u8_auto(s: &str) -> Result<u8, String> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u8::from_str_radix(hex, 16).map_err(|e| format!("invalid hex u8 '{s}': {e}"))
    } else {
        t.parse::<u8>()
            .map_err(|e| format!("invalid u8 '{s}': {e}"))
    }
}

fn parse_u16_auto(s: &str) -> Result<u16, String> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u16::from_str_radix(hex, 16).map_err(|e| format!("invalid hex u16 '{s}': {e}"))
    } else {
        t.parse::<u16>()
            .map_err(|e| format!("invalid u16 '{s}': {e}"))
    }
}

fn parse_u32_auto(s: &str) -> Result<u32, String> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).map_err(|e| format!("invalid hex u32 '{s}': {e}"))
    } else {
        t.parse::<u32>()
            .map_err(|e| format!("invalid u32 '{s}': {e}"))
    }
}

fn parse_usize_auto(s: &str) -> Result<usize, String> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        usize::from_str_radix(hex, 16).map_err(|e| format!("invalid hex length '{s}': {e}"))
    } else {
        t.parse::<usize>()
            .map_err(|e| format!("invalid length '{s}': {e}"))
    }
}

/// CLI error mapped to documented exit codes:
/// 0 = success, 1 = operational/device/checksum error, 2 = CLI usage error, 3 = no/ambiguous device.
#[derive(Debug)]
pub struct CliError {
    pub code: u8,
    pub message: String,
}

impl CliError {
    pub fn operational(msg: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: msg.into(),
        }
    }

    pub fn usage(msg: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: msg.into(),
        }
    }

    pub fn selection(msg: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: msg.into(),
        }
    }
}

impl From<TransportError> for CliError {
    fn from(err: TransportError) -> Self {
        match err {
            TransportError::NoDevice | TransportError::AmbiguousDevice { .. } => {
                Self::selection(err.to_string())
            }
            other => Self::operational(other.to_string()),
        }
    }
}

impl From<ChipError> for CliError {
    fn from(err: ChipError) -> Self {
        match err {
            ChipError::Transport(te) => Self::from(te),
            other => Self::operational(other.to_string()),
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(err: std::io::Error) -> Self {
        Self::operational(err.to_string())
    }
}

fn run(cli: Cli) -> Result<u8, CliError> {
    match cli.command {
        Command::List { device } => cmd::list::run(&device.to_selector(), cli.json).map(|()| 0),
        Command::Info { device } => cmd::info::run(&device.to_selector(), cli.json).map(|()| 0),
        Command::Doctor { device } => cmd::doctor::run(&device.to_selector(), cli.json),
        Command::Status {
            device,
            watch,
            full,
            force,
        } => cmd::status::run(&device.to_selector(), watch, full, force, cli.json).map(|()| 0),
        Command::Edid { device, action } => {
            if matches!(action, Some(EdidCommand::Presets)) {
                return cmd::edid::run_presets(cli.json).map(|()| 0);
            }
            let args = match action {
                None => cmd::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: None,
                    write_preset: None,
                    restore: false,
                    hpd_pulse: false,
                    hold_ms: EDID_HPD_HOLD_DEFAULT_MS,
                },
                Some(EdidCommand::Presets) => unreachable!(),
                Some(EdidCommand::Read { out }) => cmd::edid::EdidCliArgs {
                    raw_out: out,
                    write_path: None,
                    write_preset: None,
                    restore: false,
                    hpd_pulse: false,
                    hold_ms: EDID_HPD_HOLD_DEFAULT_MS,
                },
                Some(EdidCommand::Write {
                    file,
                    preset,
                    hold_ms,
                }) => cmd::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: file,
                    write_preset: preset,
                    restore: false,
                    hpd_pulse: false,
                    hold_ms,
                },
                Some(EdidCommand::Restore { hold_ms }) => cmd::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: None,
                    write_preset: None,
                    restore: true,
                    hpd_pulse: false,
                    hold_ms,
                },
                Some(EdidCommand::Pulse { hold_ms }) => cmd::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: None,
                    write_preset: None,
                    restore: false,
                    hpd_pulse: true,
                    hold_ms,
                },
            };
            cmd::edid::run(&device.to_selector(), args, cli.json).map(|()| 0)
        }
        Command::Dump {
            device,
            out,
            offset,
            len,
            image_only,
            recovery,
            stay_in_recovery,
            timeout,
        } => cmd::dump::run(
            &device.to_selector(),
            &out,
            offset,
            len,
            image_only,
            recovery,
            recovery && !stay_in_recovery,
            timeout,
            cli.json,
        ),
        Command::Flash(args) => {
            let FlashArgs {
                device,
                image,
                dry_run,
                backup,
                expect_sha256,
                save_dump,
                read_len,
                no_backup_check,
                force_target,
                in_recovery,
                reboot,
                write_mode,
                timeout,
                yes,
            } = *args;
            cmd::flash::run(
                &device.to_selector(),
                cmd::flash::FlashCliArgs {
                    image,
                    dry_run,
                    verify_backup: backup,
                    expect_sha256,
                    save_dump,
                    read_len,
                    force_skip_backup_check: no_backup_check,
                    allow_target_mismatch: force_target,
                    already_hid_only: in_recovery,
                    exit_hid_only: dry_run && reboot,
                    reboot: !dry_run && reboot,
                    write_mode: write_mode.into(),
                    reenum_timeout: timeout,
                    yes,
                },
                cli.json,
            )
        }
        Command::Read {
            device,
            space,
            addr,
            len,
        } => cmd::read::run(&device.to_selector(), space, addr, len, cli.json).map(|()| 0),
        Command::Write {
            device,
            space,
            addr,
            value,
            mask,
            apply,
            force,
        } => cmd::write::run(
            &device.to_selector(),
            cmd::write::WriteOptions {
                space,
                addr,
                value,
                mask,
                apply,
                force,
            },
            cli.json,
        )
        .map(|()| 0),
        Command::Inspect { file, extract_edid } => {
            cmd::inspect::run(&file, extract_edid.as_deref(), cli.json)
        }
        Command::Patch(args) => {
            let PatchArgs {
                input,
                out,
                force,
                profile,
                edid,
                edid_preset,
                vid,
                pid,
                serial,
                video,
                audio,
                nosig,
                raw_bypass,
                sharpness,
                mjpeg_q,
                mjpeg_vehc,
                spdif_out,
                edid_mode,
                pu_def,
                aspect_mode,
                deinterlace,
                splash,
                splash_fit,
                splash_dither,
                splash_raw,
            } = *args;
            let opts = cmd::patch_fw::PatchFwOptions {
                input,
                out,
                force,
                profile,
                edid,
                edid_preset,
                vid,
                pid,
                video,
                audio,
                serial,
                nosig,
                raw_bypass,
                sharpness,
                mjpeg_q,
                mjpeg_vehc,
                spdif_out,
                edid_mode,
                pu_def,
                aspect_mode,
                deinterlace,
                osd_png: splash,
                osd_fit: splash_fit.into(),
                osd_dither: splash_dither,
                osd_raw: splash_raw,
            };
            cmd::patch_fw::run(opts, cli.json).map(|()| 0)
        }
        Command::Config { device, action } => {
            cmd::config::run(&device.to_selector(), action, cli.json).map(|()| 0)
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            if !err.message.is_empty() {
                eprintln!("error: {}", err.message);
            }
            ExitCode::from(err.code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn clap_command_tree_has_no_conflicts() {
        Cli::command().debug_assert();
    }

    #[test]
    fn clap_parses_patch_header_and_policy_flags_and_rejects_usb_selectors() {
        let cli = Cli::try_parse_from([
            "ms213x",
            "patch",
            "in.bin",
            "-o",
            "out.bin",
            "--vid",
            "0x345f",
            "--pid",
            "2131",
            "--video",
            "FOSDEM Cam 1",
            "--audio",
            "FOSDEM Aud 1",
            "--serial",
            "20260105",
            "--nosig",
            "hold_stream",
            "--raw-bypass",
            "3",
            "--sharpness",
            "false",
            "--mjpeg-q",
            "q75",
            "--mjpeg-vehc",
            "neutral",
            "--spdif-out",
            "true",
            "--edid-mode",
            "fallback",
            "--pu-def",
            "45,55,50,60",
            "--aspect-mode",
            "aspect",
            "--deinterlace",
            "bypass",
            "--edid",
            "edid.bin",
            "--profile",
            "prof.toml",
        ])
        .unwrap();

        match cli.command {
            Command::Patch(args) => {
                assert_eq!(args.vid, Some(0x345F));
                assert_eq!(args.pid, Some(0x2131));
                assert_eq!(args.serial.as_deref(), Some("20260105"));
                assert_eq!(args.nosig, Some(NosigMode::HoldStream));
                assert_eq!(args.raw_bypass, Some(3));
                assert_eq!(args.sharpness, Some(false));
                assert_eq!(args.mjpeg_q, Some(MjpegQDefault::Q75));
                assert_eq!(args.mjpeg_vehc, Some(MjpegVehcMode::Neutral));
                assert_eq!(args.spdif_out, Some(true));
                assert_eq!(args.edid_mode, Some(EdidMode::Fallback));
                assert_eq!(args.pu_def, Some([45, 55, 50, 60]));
                assert_eq!(args.aspect_mode, Some(AspectMode::Aspect));
                assert_eq!(args.deinterlace, Some(DeinterlaceMode::Bypass));
                assert_eq!(args.splash, None);
                assert_eq!(args.splash_raw, None);
                assert_eq!(args.splash_fit, OsdFitArg::Contain);
                assert!(!args.splash_dither);
            }
            other => panic!("expected Patch, got {other:?}"),
        }

        // Offline commands reject USB device selectors at parse time.
        assert!(
            Cli::try_parse_from([
                "ms213x", "patch", "--port", "1-2", "in.bin", "-o", "out.bin"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["ms213x", "inspect", "--port", "1-2", "in.bin"]).is_err());
    }

    #[test]
    fn clap_parses_patch_splash_flags_and_rejects_png_plus_raw_conflict() {
        let cli_png = Cli::try_parse_from([
            "ms213x",
            "patch",
            "in.bin",
            "-o",
            "out.bin",
            "--splash",
            "logo.png",
            "--splash-fit",
            "stretch",
            "--splash-dither",
        ])
        .unwrap();
        match cli_png.command {
            Command::Patch(args) => {
                assert_eq!(args.splash, Some(PathBuf::from("logo.png")));
                assert_eq!(args.splash_raw, None);
                assert_eq!(args.splash_fit, OsdFitArg::Stretch);
                assert!(args.splash_dither);
            }
            other => panic!("expected Patch, got {other:?}"),
        }

        let cli_raw = Cli::try_parse_from([
            "ms213x",
            "patch",
            "in.bin",
            "-o",
            "out.bin",
            "--splash-raw",
            "logo.raw",
        ])
        .unwrap();
        match cli_raw.command {
            Command::Patch(args) => {
                assert_eq!(args.splash, None);
                assert_eq!(args.splash_raw, Some(PathBuf::from("logo.raw")));
                assert_eq!(args.splash_fit, OsdFitArg::Contain);
                assert!(!args.splash_dither);
            }
            other => panic!("expected Patch, got {other:?}"),
        }

        let conflict = Cli::try_parse_from([
            "ms213x",
            "patch",
            "in.bin",
            "-o",
            "out.bin",
            "--splash",
            "logo.png",
            "--splash-raw",
            "logo.raw",
        ]);
        assert!(conflict.is_err());
    }

    #[test]
    fn clap_parses_flash_and_dump_flags() {
        let cli = Cli::try_parse_from([
            "ms213x",
            "flash",
            "--port",
            "1-2.3",
            "--backup",
            "backup.bin",
            "--write-mode",
            "4b",
            "--timeout",
            "12.5",
            "--in-recovery",
            "--reboot",
            "-y",
            "fw.bin",
        ])
        .unwrap();
        match cli.command {
            Command::Flash(args) => {
                assert_eq!(args.device.port.as_deref(), Some("1-2.3"));
                assert_eq!(args.image, Some(PathBuf::from("fw.bin")));
                assert!(!args.dry_run);
                assert_eq!(args.backup, Some(PathBuf::from("backup.bin")));
                assert_eq!(args.write_mode, WriteModeArg::Write4b);
                assert!((args.timeout - 12.5).abs() < 1e-6);
                assert!(args.in_recovery);
                assert!(args.reboot);
                assert!(args.yes);
            }
            other => panic!("expected Flash, got {other:?}"),
        }

        let dump_cli = Cli::try_parse_from([
            "ms213x",
            "dump",
            "-o",
            "dump.bin",
            "--recovery",
            "--stay-in-recovery",
            "--timeout",
            "8",
        ])
        .unwrap();
        match dump_cli.command {
            Command::Dump {
                recovery,
                stay_in_recovery,
                timeout,
                ..
            } => {
                assert!(recovery);
                assert!(stay_in_recovery);
                assert!((timeout - 8.0).abs() < 1e-6);
            }
            other => panic!("expected Dump, got {other:?}"),
        }

        assert!(
            Cli::try_parse_from(["ms213x", "dump", "-o", "dump.bin", "--stay-in-recovery"])
                .is_err()
        );
    }

    #[test]
    fn clap_parses_edid_subcommands() {
        let def = Cli::try_parse_from(["ms213x", "edid"]).unwrap();
        assert!(matches!(def.command, Command::Edid { action: None, .. }));

        let rd = Cli::try_parse_from(["ms213x", "edid", "read", "-o", "edid.bin"]).unwrap();
        assert!(matches!(
            rd.command,
            Command::Edid {
                action: Some(EdidCommand::Read { out: Some(_) }),
                ..
            }
        ));

        let wr = Cli::try_parse_from([
            "ms213x",
            "edid",
            "--port",
            "8-1.3",
            "write",
            "custom.edid",
            "--hold-ms",
            "250",
        ])
        .unwrap();
        match wr.command {
            Command::Edid {
                device,
                action:
                    Some(EdidCommand::Write {
                        file,
                        preset,
                        hold_ms,
                    }),
            } => {
                assert_eq!(device.port.as_deref(), Some("8-1.3"));
                assert_eq!(file, Some(PathBuf::from("custom.edid")));
                assert_eq!(preset, None);
                assert_eq!(hold_ms, 250);
            }
            other => panic!("expected Edid write, got {other:?}"),
        }

        let presets = Cli::try_parse_from(["ms213x", "edid", "presets", "--json"]).unwrap();
        assert!(presets.json);
        assert!(matches!(
            presets.command,
            Command::Edid {
                action: Some(EdidCommand::Presets),
                ..
            }
        ));

        let upload_preset = Cli::try_parse_from([
            "ms213x",
            "edid",
            "upload",
            "--preset",
            "fosdem-1080p60",
            "--hold-ms",
            "200",
        ])
        .unwrap();
        match upload_preset.command {
            Command::Edid {
                action:
                    Some(EdidCommand::Write {
                        file,
                        preset,
                        hold_ms,
                    }),
                ..
            } => {
                assert_eq!(file, None);
                assert_eq!(preset.as_deref(), Some("fosdem-1080p60"));
                assert_eq!(hold_ms, 200);
            }
            other => panic!("expected Edid upload preset, got {other:?}"),
        }

        let upload_file = Cli::try_parse_from(["ms213x", "edid", "upload", "my.edid"]).unwrap();
        assert!(matches!(
            upload_file.command,
            Command::Edid {
                action: Some(EdidCommand::Write {
                    file: Some(_),
                    preset: None,
                    ..
                }),
                ..
            }
        ));

        // Mutually exclusive <FILE> and --preset, and at least one is required.
        assert!(
            Cli::try_parse_from([
                "ms213x",
                "edid",
                "upload",
                "my.edid",
                "--preset",
                "1080p60-2ch"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["ms213x", "edid", "upload"]).is_err());

        let rst = Cli::try_parse_from(["ms213x", "edid", "restore", "--hold-ms", "100"]).unwrap();
        assert!(matches!(
            rst.command,
            Command::Edid {
                action: Some(EdidCommand::Restore { hold_ms: 100 }),
                ..
            }
        ));

        let pulse = Cli::try_parse_from(["ms213x", "edid", "pulse", "--hold-ms", "1000"]).unwrap();
        assert!(matches!(
            pulse.command,
            Command::Edid {
                action: Some(EdidCommand::Pulse { hold_ms: 1000 }),
                ..
            }
        ));

        assert!(Cli::try_parse_from(["ms213x", "edid", "pulse", "--hold-ms", "99"]).is_err());
        assert!(Cli::try_parse_from(["ms213x", "edid", "pulse", "--hold-ms", "1001"]).is_err());
    }

    #[test]
    fn clap_parses_status_full_force_and_watch_flags() {
        let def = Cli::try_parse_from(["ms213x", "status"]).unwrap();
        assert!(!def.json);
        assert!(matches!(
            def.command,
            Command::Status {
                watch: None,
                full: false,
                force: false,
                ..
            }
        ));

        let full_once = Cli::try_parse_from(["ms213x", "status", "--full"]).unwrap();
        assert!(matches!(
            full_once.command,
            Command::Status {
                watch: None,
                full: true,
                force: false,
                ..
            }
        ));

        let full_force_watch =
            Cli::try_parse_from(["ms213x", "--json", "status", "--full", "-f", "-w", "200"])
                .unwrap();
        assert!(full_force_watch.json);
        assert!(matches!(
            full_force_watch.command,
            Command::Status {
                watch: Some(200),
                full: true,
                force: true,
                ..
            }
        ));

        let default_watch =
            Cli::try_parse_from(["ms213x", "--json", "status", "--watch", "100"]).unwrap();
        assert!(default_watch.json);
        assert!(matches!(
            default_watch.command,
            Command::Status {
                watch: Some(100),
                full: false,
                force: false,
                ..
            }
        ));

        // Bare --watch and -w default to 100 ms.
        let bare_watch = Cli::try_parse_from(["ms213x", "status", "--watch"]).unwrap();
        assert!(matches!(
            bare_watch.command,
            Command::Status {
                watch: Some(100),
                full: false,
                force: false,
                ..
            }
        ));

        let bare_short_watch = Cli::try_parse_from(["ms213x", "status", "-w", "--full"]).unwrap();
        assert!(matches!(
            bare_short_watch.command,
            Command::Status {
                watch: Some(100),
                full: true,
                force: false,
                ..
            }
        ));

        let custom_watch = Cli::try_parse_from(["ms213x", "status", "--watch", "250"]).unwrap();
        assert!(matches!(
            custom_watch.command,
            Command::Status {
                watch: Some(250),
                ..
            }
        ));

        let min_watch = Cli::try_parse_from(["ms213x", "status", "--watch", "20"]).unwrap();
        assert!(matches!(
            min_watch.command,
            Command::Status {
                watch: Some(20),
                ..
            }
        ));

        let max_watch = Cli::try_parse_from(["ms213x", "status", "--watch", "60000"]).unwrap();
        assert!(matches!(
            max_watch.command,
            Command::Status {
                watch: Some(60_000),
                ..
            }
        ));

        // Reject out-of-range --watch values with actionable message.
        for bad in ["0", "19", "60001"] {
            let err = Cli::try_parse_from(["ms213x", "status", "--watch", bad]).unwrap_err();
            let rendered = err.to_string();
            assert!(
                rendered
                    .contains("--watch interval must be between 20 and 60000 ms (default: 100 ms)"),
                "unexpected error for {bad}: {rendered}"
            );
        }

        // --force requires --full
        assert!(Cli::try_parse_from(["ms213x", "status", "--force"]).is_err());
    }

    #[test]
    fn clap_parses_patch_edid_preset_and_rejects_conflict_with_edid_file() {
        let ok = Cli::try_parse_from([
            "ms213x",
            "patch",
            "in.bin",
            "-o",
            "out.bin",
            "--edid-preset",
            "1440p60-2ch",
        ])
        .unwrap();
        match ok.command {
            Command::Patch(args) => {
                assert_eq!(args.edid, None);
                assert_eq!(args.edid_preset.as_deref(), Some("1440p60-2ch"));
            }
            other => panic!("expected Patch, got {other:?}"),
        }

        assert!(
            Cli::try_parse_from([
                "ms213x",
                "patch",
                "in.bin",
                "-o",
                "out.bin",
                "--edid",
                "a.edid",
                "--edid-preset",
                "1080p60-2ch",
            ])
            .is_err()
        );
    }

    #[test]
    fn clap_parses_doctor_flags() {
        let plain = Cli::try_parse_from(["ms213x", "doctor"]).unwrap();
        assert!(!plain.json);
        assert!(matches!(plain.command, Command::Doctor { .. }));

        let scoped =
            Cli::try_parse_from(["ms213x", "doctor", "--port", "8-1.3", "--json"]).unwrap();
        assert!(scoped.json);
        match scoped.command {
            Command::Doctor { device } => {
                assert_eq!(device.port.as_deref(), Some("8-1.3"));
            }
            other => panic!("expected Doctor, got {other:?}"),
        }
    }

    #[test]
    fn clap_parses_read_and_write_dry_run_default() {
        let rd = Cli::try_parse_from(["ms213x", "read", "xdata", "0xF00C", "16"]).unwrap();
        assert!(matches!(
            rd.command,
            Command::Read {
                space: ReadSpace::Xdata,
                addr: 0xF00C,
                len: Some(16),
                ..
            }
        ));

        let def = Cli::try_parse_from(["ms213x", "write", "xdata", "0xF01D", "0x80"]).unwrap();
        match def.command {
            Command::Write {
                space,
                addr,
                value,
                mask,
                apply,
                force,
                ..
            } => {
                assert_eq!(space, WriteSpace::Xdata);
                assert_eq!(addr, 0xF01D);
                assert_eq!(value, 0x80);
                assert_eq!(mask, None);
                assert!(!apply);
                assert!(!force);
            }
            other => panic!("expected Write, got {other:?}"),
        }

        let rmw = Cli::try_parse_from([
            "ms213x", "write", "--port", "8-1.1", "xdata", "0xF015", "0x00", "-m", "0x04",
            "--apply", "-f",
        ])
        .unwrap();
        match rmw.command {
            Command::Write {
                device,
                space,
                addr,
                value,
                mask,
                apply,
                force,
            } => {
                assert_eq!(device.port.as_deref(), Some("8-1.1"));
                assert_eq!(space, WriteSpace::Xdata);
                assert_eq!(addr, 0xF015);
                assert_eq!(value, 0x00);
                assert_eq!(mask, Some(0x04));
                assert!(apply);
                assert!(force);
            }
            other => panic!("expected Write, got {other:?}"),
        }

        // idata is not a valid WriteSpace
        assert!(Cli::try_parse_from(["ms213x", "write", "idata", "0x10", "0x01"]).is_err());
    }
}
