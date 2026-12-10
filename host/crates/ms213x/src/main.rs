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

    #[command(flatten)]
    pub selector: SelectorArgs,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Args, Clone, Default)]
pub struct SelectorArgs {
    /// USB vendor ID in hex (e.g. 345f or 0x345f; device filter, or header override in patch-fw).
    #[arg(long, global = true, value_parser = parse_u16_hex)]
    pub vid: Option<u16>,

    /// USB product ID in hex (e.g. 2133 or 0x2133; device filter, or header override in patch-fw).
    #[arg(long, global = true, value_parser = parse_u16_hex)]
    pub pid: Option<u16>,

    /// USB serial string (device filter, or 8-digit/"auto" serial override in patch-fw).
    #[arg(long, global = true)]
    pub serial: Option<String>,

    /// Filter by exact OS HID or USB device path (e.g. /dev/hidraw0 or /dev/bus/usb/001/005).
    #[arg(long, global = true)]
    pub path: Option<String>,

    /// Filter by USB physical port (e.g. 1-2.3 or usb-0000:00:14.0-2.3).
    #[arg(long, global = true, value_name = "PORT")]
    pub port: Option<String>,

    /// Select device by zero-based index from `ms213x list`.
    #[arg(long, global = true)]
    pub index: Option<usize>,
}

impl SelectorArgs {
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
    /// Enumerate attached MacroSilicon HID devices (zero USB writes).
    List,

    /// Probe connected device identity, silicon ID, info block, and framing.
    Info,

    /// Read live status (auto-uses safe 32-byte XRAM telemetry on open firmware; --full for raw MMIO registers).
    Status {
        /// Poll continuously every N milliseconds (minimum 100 ms on open firmware, 200 ms for --full or stock firmware).
        #[arg(long, value_name = "MS")]
        watch: Option<u64>,

        /// Read all low-level HDMI, audio, scaler, PLL, MJPEG, TX, and OSD registers (heavy; refused during active capture unless --force).
        #[arg(long)]
        full: bool,

        /// Allow --full register reads while video capture is active (may saturate 8051 and drop frames on V2).
        #[arg(long, requires = "full")]
        force: bool,
    },

    /// Read live EDID from device RAM, or upload/restore runtime EDID and pulse HPD on open firmware.
    Edid {
        /// Write raw EDID binary to this file when reading live EDID.
        #[arg(
            long,
            value_name = "FILE",
            conflicts_with_all = ["write", "restore", "hpd_pulse"]
        )]
        raw: Option<PathBuf>,

        /// Upload a 128-byte or 256-byte EDID binary to volatile RAM and pulse HPD (open firmware only).
        #[arg(
            long,
            value_name = "PATH",
            conflicts_with_all = ["raw", "restore", "hpd_pulse"]
        )]
        write: Option<PathBuf>,

        /// Restore compiled fallback / auto-DDC EDID and pulse HPD (open firmware only).
        #[arg(long, conflicts_with_all = ["raw", "write", "hpd_pulse"])]
        restore: bool,

        /// Re-pulse HDMI RX HPD while keeping the active EDID (open firmware only).
        #[arg(long, conflicts_with_all = ["raw", "write", "restore"])]
        hpd_pulse: bool,

        /// HPD low hold duration in milliseconds for --write/--restore/--hpd-pulse (100..=1000, default 300).
        #[arg(
            long,
            value_name = "MS",
            default_value_t = EDID_HPD_HOLD_DEFAULT_MS,
            value_parser = parse_hold_ms_arg
        )]
        hold_ms: u16,
    },

    /// Dump SPI flash contents to a file (strictly zero-write by default).
    Dump {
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

        /// Send 0xFC 0x01 to enter HID-only mode and configure SPI pads/controller before dumping (not zero-write).
        #[arg(long)]
        enter_hid_only: bool,

        /// Send 0xFC 0x00 + 0xB6 DD FF 5A to exit HID-only mode after dumping (requires --enter-hid-only).
        #[arg(long)]
        exit_hid_only: bool,

        /// Seconds to wait for HID-only USB re-enumeration after 0xFC 0x01 (default: 10.0).
        #[arg(long, default_value_t = 10.0, value_name = "SECS")]
        reenum_timeout: f64,
    },

    /// Guarded SPI NOR flasher and HID-only dry-run verifier (sector-by-sector erase, 100% SHA-256 readback).
    Flash(Box<FlashArgs>),

    /// Read raw bytes from XDATA (0x0100..=0xFFFF), IDATA (0x00..=0xFF), or whitelisted SFR.
    Peek {
        /// Memory space to read.
        space: PeekSpace,

        /// Start address (decimal or 0x hex).
        #[arg(value_parser = parse_u16_auto)]
        addr: u16,

        /// Number of bytes to read (default: 1 for sfr, 16 for xdata/idata).
        #[arg(value_parser = parse_usize_auto)]
        len: Option<usize>,
    },

    /// Offline firmware container analyzer (V1/V2/V3/V3b, checksums, dates, MSCF, EDID, z6 OSD).
    Inspect {
        /// Path to firmware binary or raw SPI flash dump.
        file: PathBuf,

        /// Extract the first embedded EDID block to this file.
        #[arg(long, value_name = "FILE")]
        extract_edid: Option<PathBuf>,
    },

    /// Strictly offline open-firmware MSCF, header, EDID, and V3b OSD patcher (zero USB access).
    PatchFw(Box<PatchFwArgs>),

    /// Volatile RAM open-firmware configuration over HID opcode 0xA0 (reverts on replug).
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },
}

#[derive(Debug, Args)]
pub struct FlashArgs {
    /// Firmware image (.bin) to flash (omit when using --dry-run).
    #[arg(value_name = "IMAGE")]
    pub image: Option<PathBuf>,

    /// Enter HID-only mode, read flash, and verify SHA-256 without erasing or writing.
    #[arg(long)]
    pub dry_run: bool,

    /// Backup file required before live erase (in --dry-run: expected backup / prefix to verify).
    #[arg(long, value_name = "FILE")]
    pub verify_backup: Option<PathBuf>,

    /// In --dry-run: require live flash readback SHA-256 to match this 64-char hex digest.
    #[arg(long, value_name = "HEX")]
    pub expect_sha256: Option<String>,

    /// In --dry-run: save the readback bytes to this file path.
    #[arg(long, value_name = "FILE")]
    pub save_dump: Option<PathBuf>,

    /// In --dry-run: override readback length in bytes (decimal or 0x hex, e.g. 0x10000).
    #[arg(long, value_name = "BYTES", value_parser = parse_u32_auto)]
    pub read_len: Option<u32>,

    /// Allow erasing without verifying live flash against --verify-backup (e.g. Mask ROM rescue).
    #[arg(long)]
    pub force_skip_backup_check: bool,

    /// Override MSCF target_id mismatch (V2 vs V3 family mismatch remains unoverridable).
    #[arg(long)]
    pub allow_target_mismatch: bool,

    /// Skip sending 0xFC 0x01 when the device is already in HID-only/ROM mode.
    #[arg(long)]
    pub already_hid_only: bool,

    /// Send 0xFC 0x00 + 0xB6 DD FF 5A to exit HID-only mode after verified completion.
    #[arg(long)]
    pub exit_hid_only: bool,

    /// Send soft re-enumeration (0xFC 0x00 + 0xB6 DD FF 5A) after verified flash match.
    #[arg(long)]
    pub reboot: bool,

    /// SPI flash programming transport mode (default: auto = Report 3 -> 0x34 -> 0xF6).
    #[arg(long, value_enum, default_value_t = WriteModeArg::Auto)]
    pub write_mode: WriteModeArg,

    /// Seconds to wait for HID-only USB re-enumeration after 0xFC 0x01 (default: 10.0).
    #[arg(long, default_value_t = 10.0, value_name = "SECS")]
    pub reenum_timeout: f64,

    /// Skip interactive confirmation prompt (required for live flashing in non-TTY mode).
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct PatchFwArgs {
    /// Input V2/V3/V3b 3C C3 firmware binary.
    pub input: PathBuf,

    /// Output path for patched firmware binary.
    #[arg(short = 'o', long = "out", value_name = "OUT")]
    pub out: PathBuf,

    /// Allow overwriting the input file in place when -o points to <INPUT>.
    #[arg(long)]
    pub force: bool,

    /// Load base overrides from a JSON or TOML profile (CLI flags override profile values).
    #[arg(long, value_name = "FILE")]
    pub profile: Option<PathBuf>,

    /// Replace embedded 256-byte fallback EDID from a validated EDID binary.
    #[arg(long, value_name = "EDID.BIN")]
    pub edid: Option<PathBuf>,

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

    /// Replace V3b OSD slot 0 (0x1A000..0x1C71A) by encoding a PNG image to 260x77 4bpp.
    #[arg(long, value_name = "PNG", conflicts_with = "osd_raw")]
    pub osd_png: Option<PathBuf>,

    /// Scaling mode for --osd-png when fitting into 260x77 (contain or stretch).
    #[arg(long, value_enum, default_value_t = OsdFitArg::Contain)]
    pub osd_fit: OsdFitArg,

    /// Apply Floyd-Steinberg dithering when quantizing --osd-png to 4bpp grayscale.
    #[arg(long)]
    pub osd_dither: bool,

    /// Replace V3b OSD slot 0 (0x1A000..0x1C71A) from a raw 10,010-byte 4bpp bitmap.
    #[arg(long, value_name = "RAW", conflicts_with = "osd_png")]
    pub osd_raw: Option<PathBuf>,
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
pub enum PeekSpace {
    Xdata,
    Sfr,
    Idata,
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
    let selector = cli.selector.to_selector();
    match cli.command {
        Command::List => cmd::list::run(&selector, cli.json).map(|()| 0),
        Command::Info => cmd::info::run(&selector, cli.json).map(|()| 0),
        Command::Status { watch, full, force } => {
            cmd::status::run(&selector, watch, full, force, cli.json).map(|()| 0)
        }
        Command::Edid {
            raw,
            write,
            restore,
            hpd_pulse,
            hold_ms,
        } => cmd::edid::run(
            &selector,
            cmd::edid::EdidCliArgs {
                raw_out: raw,
                write_path: write,
                restore,
                hpd_pulse,
                hold_ms,
            },
            cli.json,
        )
        .map(|()| 0),
        Command::Dump {
            out,
            offset,
            len,
            image_only,
            enter_hid_only,
            exit_hid_only,
            reenum_timeout,
        } => cmd::dump::run(
            &selector,
            &out,
            offset,
            len,
            image_only,
            enter_hid_only,
            exit_hid_only,
            reenum_timeout,
            cli.json,
        ),
        Command::Flash(args) => {
            let FlashArgs {
                image,
                dry_run,
                verify_backup,
                expect_sha256,
                save_dump,
                read_len,
                force_skip_backup_check,
                allow_target_mismatch,
                already_hid_only,
                exit_hid_only,
                reboot,
                write_mode,
                reenum_timeout,
                yes,
            } = *args;
            cmd::flash::run(
                &selector,
                cmd::flash::FlashCliArgs {
                    image,
                    dry_run,
                    verify_backup,
                    expect_sha256,
                    save_dump,
                    read_len,
                    force_skip_backup_check,
                    allow_target_mismatch,
                    already_hid_only,
                    exit_hid_only,
                    reboot,
                    write_mode: write_mode.into(),
                    reenum_timeout,
                    yes,
                },
                cli.json,
            )
        }
        Command::Peek { space, addr, len } => {
            cmd::peek::run(&selector, space, addr, len, cli.json).map(|()| 0)
        }
        Command::Inspect { file, extract_edid } => {
            cmd::inspect::run(&file, extract_edid.as_deref(), cli.json)
        }
        Command::PatchFw(args) => {
            let PatchFwArgs {
                input,
                out,
                force,
                profile,
                edid,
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
                osd_png,
                osd_fit,
                osd_dither,
                osd_raw,
            } = *args;
            let opts = cmd::patch_fw::PatchFwOptions {
                input,
                out,
                force,
                profile,
                edid,
                vid: selector.vid,
                pid: selector.pid,
                video,
                audio,
                serial: selector.serial.clone(),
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
                osd_png,
                osd_fit: osd_fit.into(),
                osd_dither,
                osd_raw,
            };
            cmd::patch_fw::run(&selector, opts, cli.json).map(|()| 0)
        }
        Command::Config { action } => cmd::config::run(&selector, action, cli.json).map(|()| 0),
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
    fn clap_parses_patch_fw_with_global_vid_pid_serial_and_policy_flags() {
        let cli = Cli::try_parse_from([
            "ms213x",
            "patch-fw",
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

        assert_eq!(cli.selector.vid, Some(0x345F));
        assert_eq!(cli.selector.pid, Some(0x2131));
        assert_eq!(cli.selector.serial.as_deref(), Some("20260105"));
        match cli.command {
            Command::PatchFw(args) => {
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
                assert_eq!(args.osd_png, None);
                assert_eq!(args.osd_raw, None);
                assert_eq!(args.osd_fit, OsdFitArg::Contain);
                assert!(!args.osd_dither);
            }
            other => panic!("expected PatchFw, got {other:?}"),
        }
    }

    #[test]
    fn clap_parses_patch_fw_osd_flags_and_rejects_png_plus_raw_conflict() {
        let cli_png = Cli::try_parse_from([
            "ms213x",
            "patch-fw",
            "in.bin",
            "-o",
            "out.bin",
            "--osd-png",
            "logo.png",
            "--osd-fit",
            "stretch",
            "--osd-dither",
        ])
        .unwrap();
        match cli_png.command {
            Command::PatchFw(args) => {
                assert_eq!(args.osd_png, Some(PathBuf::from("logo.png")));
                assert_eq!(args.osd_raw, None);
                assert_eq!(args.osd_fit, OsdFitArg::Stretch);
                assert!(args.osd_dither);
            }
            other => panic!("expected PatchFw, got {other:?}"),
        }

        let cli_raw = Cli::try_parse_from([
            "ms213x",
            "patch-fw",
            "in.bin",
            "-o",
            "out.bin",
            "--osd-raw",
            "logo.raw",
        ])
        .unwrap();
        match cli_raw.command {
            Command::PatchFw(args) => {
                assert_eq!(args.osd_png, None);
                assert_eq!(args.osd_raw, Some(PathBuf::from("logo.raw")));
                assert_eq!(args.osd_fit, OsdFitArg::Contain);
                assert!(!args.osd_dither);
            }
            other => panic!("expected PatchFw, got {other:?}"),
        }

        let conflict = Cli::try_parse_from([
            "ms213x",
            "patch-fw",
            "in.bin",
            "-o",
            "out.bin",
            "--osd-png",
            "logo.png",
            "--osd-raw",
            "logo.raw",
        ]);
        assert!(conflict.is_err());
    }

    #[test]
    fn clap_parses_flash_dump_hid_only_and_global_port_selector() {
        let cli = Cli::try_parse_from([
            "ms213x",
            "--port",
            "1-2.3",
            "flash",
            "--verify-backup",
            "backup.bin",
            "--write-mode",
            "4b",
            "--reenum-timeout",
            "12.5",
            "--already-hid-only",
            "--reboot",
            "--yes",
            "fw.bin",
        ])
        .unwrap();
        assert_eq!(cli.selector.port.as_deref(), Some("1-2.3"));
        match cli.command {
            Command::Flash(args) => {
                assert_eq!(args.image, Some(PathBuf::from("fw.bin")));
                assert!(!args.dry_run);
                assert_eq!(args.verify_backup, Some(PathBuf::from("backup.bin")));
                assert_eq!(args.write_mode, WriteModeArg::Write4b);
                assert!((args.reenum_timeout - 12.5).abs() < 1e-6);
                assert!(args.already_hid_only);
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
            "--enter-hid-only",
            "--exit-hid-only",
            "--reenum-timeout",
            "8",
        ])
        .unwrap();
        match dump_cli.command {
            Command::Dump {
                enter_hid_only,
                exit_hid_only,
                reenum_timeout,
                ..
            } => {
                assert!(enter_hid_only);
                assert!(exit_hid_only);
                assert!((reenum_timeout - 8.0).abs() < 1e-6);
            }
            other => panic!("expected Dump, got {other:?}"),
        }
    }

    #[test]
    fn clap_parses_edid_runtime_flags_and_enforces_mutual_exclusion() {
        let def = Cli::try_parse_from(["ms213x", "edid"]).unwrap();
        match def.command {
            Command::Edid {
                raw,
                write,
                restore,
                hpd_pulse,
                hold_ms,
            } => {
                assert_eq!(raw, None);
                assert_eq!(write, None);
                assert!(!restore);
                assert!(!hpd_pulse);
                assert_eq!(hold_ms, 300);
            }
            other => panic!("expected Edid, got {other:?}"),
        }

        let wr = Cli::try_parse_from([
            "ms213x",
            "edid",
            "--write",
            "custom.edid",
            "--hold-ms",
            "250",
        ])
        .unwrap();
        match wr.command {
            Command::Edid { write, hold_ms, .. } => {
                assert_eq!(write, Some(PathBuf::from("custom.edid")));
                assert_eq!(hold_ms, 250);
            }
            other => panic!("expected Edid, got {other:?}"),
        }

        let rst = Cli::try_parse_from(["ms213x", "edid", "--restore", "--hold-ms", "100"]).unwrap();
        assert!(matches!(
            rst.command,
            Command::Edid {
                restore: true,
                hold_ms: 100,
                ..
            }
        ));

        let pulse =
            Cli::try_parse_from(["ms213x", "edid", "--hpd-pulse", "--hold-ms", "1000"]).unwrap();
        assert!(matches!(
            pulse.command,
            Command::Edid {
                hpd_pulse: true,
                hold_ms: 1000,
                ..
            }
        ));

        // Out-of-range --hold-ms rejected.
        assert!(Cli::try_parse_from(["ms213x", "edid", "--hpd-pulse", "--hold-ms", "99"]).is_err());
        assert!(
            Cli::try_parse_from(["ms213x", "edid", "--hpd-pulse", "--hold-ms", "1001"]).is_err()
        );

        // Mutually exclusive combinations rejected.
        assert!(Cli::try_parse_from(["ms213x", "edid", "--write", "a.bin", "--restore"]).is_err());
        assert!(
            Cli::try_parse_from(["ms213x", "edid", "--write", "a.bin", "--hpd-pulse"]).is_err()
        );
        assert!(Cli::try_parse_from(["ms213x", "edid", "--restore", "--hpd-pulse"]).is_err());
        assert!(
            Cli::try_parse_from(["ms213x", "edid", "--raw", "out.bin", "--write", "a.bin"])
                .is_err()
        );
        assert!(Cli::try_parse_from(["ms213x", "edid", "--raw", "out.bin", "--restore"]).is_err());
        assert!(
            Cli::try_parse_from(["ms213x", "edid", "--raw", "out.bin", "--hpd-pulse"]).is_err()
        );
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
            }
        ));

        let full_once = Cli::try_parse_from(["ms213x", "status", "--full"]).unwrap();
        assert!(matches!(
            full_once.command,
            Command::Status {
                watch: None,
                full: true,
                force: false,
            }
        ));

        let full_force_watch = Cli::try_parse_from([
            "ms213x", "--json", "status", "--full", "--force", "--watch", "200",
        ])
        .unwrap();
        assert!(full_force_watch.json);
        assert!(matches!(
            full_force_watch.command,
            Command::Status {
                watch: Some(200),
                full: true,
                force: true,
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
            }
        ));

        // --force requires --full
        assert!(Cli::try_parse_from(["ms213x", "status", "--force"]).is_err());
    }
}
