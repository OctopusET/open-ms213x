// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

//! Control, inspect, configure, and flash MacroSilicon MS213x HDMI capture devices.

mod cli;

use cli::output;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};

use ms213xtool::chip::{ChipError, WriteMode};
use ms213xtool::hid::{DeviceSelector, TransportError};
use ms213xtool::proto::cfg::{
    AspectMode, CfgKey, DeinterlaceMode, EDID_HPD_HOLD_DEFAULT_MS, EDID_HPD_HOLD_MAX_MS,
    EDID_HPD_HOLD_MIN_MS, EdidMode, MjpegQDefault, MjpegVehcMode, NosigMode, RgbLimitMode,
    TestgenMode, parse_bool_str,
};
use ms213xtool::proto::image::OsdFit;

const TOP_AFTER_HELP: &str = "\
Examples:
  ms213xtool doctor                              Check USB speed, permissions, firmware, and HDMI
  ms213xtool config set nosig_mode hold_stream   Change a setting live in RAM (resets on unplug)
  ms213xtool patch fw.bin -o custom.bin ...      Bake permanent defaults into a .bin before flashing";

const LIST_AFTER_HELP: &str = "\
Use --port, --serial, or --index on other commands when multiple devices are attached.";

const STATUS_AFTER_HELP: &str = "\
Uses lightweight telemetry on open firmware; pass --full for raw hardware registers.

Examples:
  ms213xtool status              One-shot live status
  ms213xtool status -w           Refresh every 100 ms
  ms213xtool status -w 250       Refresh every 250 ms
  ms213xtool status --full       Full low-level register dump (when not capturing)";

const CONFIG_AFTER_HELP: &str = "\
Open firmware only. Changes take effect immediately in RAM and reset on unplug
unless --save is passed to persist them in 2-sector SPI flash NVS.

Examples:
  ms213xtool config get                           Show all live settings
  ms213xtool config set nosig_mode hold_stream    Hold last frame on signal loss (RAM only)
  ms213xtool config set nosig_mode hold_stream --save  Apply and persist to SPI flash NVS
  ms213xtool config --save                        Save current live config (+ mixer) to NVS
  ms213xtool config --reset-saved                 Erase saved NVS and restore factory defaults
  ms213xtool config preset                        List built-in configuration presets (offline)
  ms213xtool config preset hsdaoh                 Apply bit-exact raw hsdaoh profile in 1 command
  ms213xtool config diff                          Show settings changed from firmware defaults
  ms213xtool config export -o profile.toml        Save current changes to a profile file
  ms213xtool config reset                         Revert live RAM settings to firmware defaults

Permanent image workflow:
  ms213xtool patch fw.bin -o hsdaoh.bin --preset hsdaoh
  ms213xtool patch fw.bin -o custom.bin --profile profile.toml
  ms213xtool flash --backup backup.bin --reboot custom.bin";

const CONFIG_PRESET_AFTER_HELP: &str = "\
Omit <NAME> to list built-in presets offline, or pass --show <NAME> to print a preset profile.
Applying a preset writes volatile RAM settings immediately (resets on unplug); use
'ms213xtool patch --preset <NAME>' to bake it permanently into a .bin image.

Examples:
  ms213xtool config preset                 List built-in presets (offline)
  ms213xtool config preset --show hsdaoh   Show hsdaoh preset profile (offline)
  ms213xtool config preset hsdaoh          Apply hsdaoh raw bit-exact profile to live RAM";

const CONFIG_SET_AFTER_HELP: &str = "\
Changes take effect immediately in RAM and reset on unplug (open firmware only).
For permanent defaults across replugs, use 'ms213xtool patch' and 'ms213xtool flash'.

Valid keys and values:
  nosig_mode       colorbar | hold_stream
                     Output when HDMI signal is lost: test bars or hold last frame
  raw_bypass_mode  0 | 1 | 2 | 3
                     0: normal pipeline (default)
                     1: bypass color/sharpness (V2 no width throttle; V3 RGB24 bypass)
                     2: V3 transparent RGB24 bypass (no 4:2:2 effect on V2)
                     3: full raw bit-exact pass-through (e.g. for hsdaoh)
  sharpness        true | false  (also: on/off, 1/0)
                     Hardware sharpness filter (forced off in MJPEG and raw bypass)
  mjpeg_q_default  auto | q75 | q55 | q35 | q25
                     Default MJPEG quantization quality
  mjpeg_vehc_mode  neutral | stock
                     MJPEG color matrix: neutral (true colors) or stock (boosted)
  spdif_out_mode   true | false  (also: on/off, 1/0)
                     Enable SPDIF/I2S audio output (requires SPDIF-capable firmware)
  edid_mode        auto | fallback
                     EDID source: copy HDMI loop-out (auto) or use built-in (fallback)
  pu_brightness    0..=100   Picture brightness default (neutral: 50)
  pu_contrast      0..=100   Picture contrast default (neutral: 50)
  pu_hue           0..=100   Picture hue default (neutral: 50)
  pu_saturation    0..=100   Picture saturation default (neutral: 50)
  pu_def           B,C,H,S   Set all four picture defaults at once (each 0..=100)
  aspect_mode      stretch | aspect
                     Scaling mode: stretch to fill or preserve ratio (non-S chips only)
  deinterlace      auto | bypass
                     Interlaced HDMI handling: hardware deinterlacer or raw pass-through
  rgb_limit        auto | off | on
                     V2 full-to-limited RGB range conversion (0xF039[4]; non-S chips only)

Note: 'serial' is read-only at runtime; change it offline with 'ms213xtool patch --serial'.

Examples:
  ms213xtool config set nosig_mode hold_stream
  ms213xtool config set raw_bypass_mode 3
  ms213xtool config set pu_def 50,50,50,50";

const EDID_AFTER_HELP: &str = "\
Defaults to 'read' when no subcommand is given. Uploaded EDIDs live in RAM and
reset on unplug; use 'ms213xtool patch --edid' or '--edid-preset' for a permanent EDID.

Examples:
  ms213xtool edid                               Show active EDID summary
  ms213xtool edid read -o live.edid             Save active EDID to a binary file
  ms213xtool edid presets                       List built-in EDID presets (offline)
  ms213xtool edid write --preset 1080p60-2ch    Load a built-in preset in RAM and pulse HPD
  ms213xtool edid write custom.edid             Load a 128- or 256-byte EDID file in RAM
  ms213xtool edid restore                       Restore firmware default / loop-out EDID";

const MIXER_AFTER_HELP: &str = "\
MS2131S open firmware only (CJC8988 codec + S-series hardware 3-way mixer).
Defaults to 'get' when no subcommand is given. Changes live in RAM unless --save is passed.

Examples:
  ms213xtool mixer                         Show live routing, gains, mute, and jack status
  ms213xtool mixer --save                  Save current live mixer + config settings to NVS
  ms213xtool mixer set capture mix         Mix HDMI audio + 3.5 mm mic into USB capture
  ms213xtool mixer set capture mix --save  Apply and persist to SPI flash NVS
  ms213xtool mixer set balance 160         Weight MIX2 toward HDMI (0=mic, 128=sum, 255=HDMI)
  ms213xtool mixer set monitor mix         Route capture mix to 3.5 mm headphone jack
  ms213xtool mixer set mic_gain 40         Set CJC8988 mic PGA gain (0..63, +0.75 dB/step)
  ms213xtool mixer set hp_vol 240          Set CJC8988 headphone DAC volume (0..255)
  ms213xtool mixer reset                   Reset live mixer and codec gains to boot defaults";

const MIXER_SET_AFTER_HELP: &str = "\
Valid keys and values (volatile RAM; resets on unplug):
  capture    auto | hdmi | mic | mix
               USB capture source (auto uses P0.6 mic jack detect)
  monitor    hdmi | mix | usb_out | mix_usb
               3.5 mm headphone DAC source (usb_out/mix_usb require -Duac_out=true)
  balance    0..=255
               HDMI vs Mic MIX2 balance (0=100% mic/line, 128=50/50 sum, 255=100% HDMI)
  mic_gain   0..=63
               CJC8988 R0/R1 mic PGA gain (-17.25 dB to +30.00 dB, default 35 = +9.00 dB)
  mic_mute   true | false  (also: on/off, 1/0)
               Mute CJC8988 mic PGA (R0/R1) and ADC (R21/R22)
  adc_vol    0..=255
               CJC8988 R21/R22 ADC digital volume (0=mute, 195=0.0 dB, 255=+30.0 dB)
  hp_vol     0..=255
               CJC8988 R10/R11 headphone DAC volume (0=mute, 232=-11.5 dB, 255=0.0 dB)
  hp_mute    true | false  (also: on/off, 1/0)
               Soft-mute CJC8988 headphone DAC (R5 + R10/R11)

Examples:
  ms213xtool mixer set capture mix
  ms213xtool mixer set monitor usb_out
  ms213xtool mixer set mic_mute on
  ms213xtool mixer set hp_vol 240";

const TESTGEN_AFTER_HELP: &str = "\
Hardware AV test pattern generator and A/V sync calibrator (S-series V3 open firmware).
Works with zero HDMI input on the no-signal canvas, or pass --force to override live HDMI.

Modes:
  status   Show active test pattern state (default when omitted, read-only)
  off      Disable test pattern and restore normal no-signal/HDMI behavior
  smpte    SMPTE 75% color bars, reverse bars, and PLUGE black/white reference
  checker  1-px H/V resolution stripes, checkerboard, multiburst, and 4:4:4 chroma blocks
  ramp     16-step discrete gray strip and smooth 0..255 Gray/R/G/B vertical gradients
  avsync   A/V sync flash+beep: 1-frame 100% white flash + 1 kHz UAC beep every 60 frames

Examples:
  ms213xtool testgen                  Show active test pattern state
  ms213xtool testgen smpte            Show SMPTE 75% color bars + PLUGE
  ms213xtool testgen checker          Check 1:1 pixel sharpness and 4:4:4 chroma
  ms213xtool testgen ramp             Check 0..255 grayscale and RGB banding
  ms213xtool testgen avsync --force   Measure OBS/PipeWire A/V sync offset with flash+beep
  ms213xtool testgen off              Disable test pattern";

const OSD_AFTER_HELP: &str = "\
Live SDRAM no-signal OSD banner control (S-series V3 open firmware, volatile RAM).
Swaps custom BRB/splash PNG banners directly in live SDRAM without erasing or wearing
SPI flash; resets on unplug. For permanent flash splash slots, use 'ms213xtool patch --splash'.

Examples:
  ms213xtool osd                            Show live SDRAM OSD banner state
  ms213xtool osd upload brb.png             Upload a PNG banner live to SDRAM
  ms213xtool osd upload brb.png --dither    Upload with Floyd-Steinberg dithering
  ms213xtool osd upload brb.png --force     Display banner even with HDMI input active
  ms213xtool osd clear                      Clear live SDRAM banner and restore default";

const DUMP_AFTER_HELP: &str = "\
Strictly read-only by default. Pass --recovery for a clean backup before flashing.

Examples:
  ms213xtool dump -o backup.bin --recovery    Recommended full flash backup before flashing
  ms213xtool dump -o fw.bin --image-only      Save firmware image region only";

const FLASH_AFTER_HELP: &str = "\
Verifies live flash against --backup before erasing, erases only needed 4 KiB sectors,
and verifies 100% of written bytes via SHA-256 readback.

Examples:
  ms213xtool dump -o backup.bin --recovery
  ms213xtool flash --dry-run --backup backup.bin --reboot
  ms213xtool flash --backup backup.bin --reboot build/artifacts/ms2131s.bin
  ms213xtool flash --in-recovery --no-backup-check --reboot backup.bin
  ms213xtool flash --wait-replug --port 4-2 --no-backup-check --reboot -y fw.bin";

const PATCH_AFTER_HELP: &str = "\
Strictly offline (no USB access). Updates all firmware checksums automatically.

Examples:
  ms213xtool patch ms2131s.bin -o hsdaoh.bin --preset hsdaoh
  ms213xtool patch ms2131s.bin -o custom.bin --nosig hold_stream --edid-preset 1080p60-2ch
  ms213xtool patch ms2131s-osd.bin -o branded.bin --splash logo.png --splash-dither
  ms213xtool flash --backup backup.bin --reboot custom.bin";

const INSPECT_AFTER_HELP: &str = "\
Strictly offline (no USB access). Works on firmware .bin images and raw flash dumps.

Examples:
  ms213xtool inspect build/artifacts/ms2131s.bin
  ms213xtool inspect backup.bin --extract-edid stock.edid";

const READ_AFTER_HELP: &str = "\
Examples:
  ms213xtool read xdata 0xFF00 4    Read chip ID bytes
  ms213xtool read sfr 0xC7          Read SPI config SFR";

const WRITE_AFTER_HELP: &str = "\
Dry-run by default: previews the change without writing until --apply is passed.

Examples:
  ms213xtool write xdata 0xF01D 0x00 --mask 0x0F          Dry-run preview
  ms213xtool write xdata 0xF01D 0x00 --mask 0x0F --apply  Commit and read back";

/// Control, inspect, configure, and flash MacroSilicon MS213x HDMI capture devices.
#[derive(Debug, Parser)]
#[command(
    name = "ms213xtool",
    version,
    about = "Control, inspect, configure, and flash MacroSilicon MS213x HDMI capture devices",
    after_help = TOP_AFTER_HELP
)]
pub struct Cli {
    /// Emit machine-readable JSON on stdout (progress and diagnostics go to stderr).
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Args, Clone, Default)]
pub struct DeviceArgs {
    /// Select device by USB physical port (e.g. 1-2.3 or usb-0000:00:14.0-2.3).
    #[arg(long, value_name = "PORT", help_heading = "Device Selection")]
    pub port: Option<String>,

    /// Select device by exact OS device path (e.g. /dev/hidraw0 or /dev/bus/usb/001/005).
    #[arg(long, help_heading = "Device Selection")]
    pub path: Option<String>,

    /// Select device by 0-based index from 'ms213xtool list'.
    #[arg(long, help_heading = "Device Selection")]
    pub index: Option<usize>,

    /// Filter by USB vendor ID in hex (e.g. 345f or 0x345f).
    #[arg(long, value_parser = parse_u16_hex, help_heading = "Device Selection")]
    pub vid: Option<u16>,

    /// Filter by USB product ID in hex (e.g. 2133 or 0x2133).
    #[arg(long, value_parser = parse_u16_hex, help_heading = "Device Selection")]
    pub pid: Option<u16>,

    /// Filter by USB serial string.
    #[arg(long, help_heading = "Device Selection")]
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
    /// List connected MS213x devices and USB ports (read-only).
    #[command(after_help = LIST_AFTER_HELP)]
    List {
        #[command(flatten)]
        device: DeviceArgs,
    },

    /// Show chip model, firmware version, USB IDs, and capabilities.
    Info {
        #[command(flatten)]
        device: DeviceArgs,
    },

    /// Show live HDMI input, output format, audio rate, and fps (-w to watch).
    #[command(after_help = STATUS_AFTER_HELP)]
    Status {
        #[command(flatten)]
        device: DeviceArgs,

        /// Refresh continuously every N milliseconds (default: 100; range: 20..=60000).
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

        /// Allow --full register reads while video capture is active (may drop frames on non-S chips).
        #[arg(short = 'f', long, requires = "full")]
        force: bool,
    },

    /// Run full read-only diagnostics (USB speed, permissions, firmware, HDMI, V4L2/ALSA).
    Doctor {
        #[command(flatten)]
        device: DeviceArgs,
    },

    /// Change open-firmware settings live in RAM, or save/reset persistent SPI flash NVS.
    #[command(after_help = CONFIG_AFTER_HELP)]
    Config {
        #[command(flatten)]
        device: DeviceArgs,

        /// Persist live config (and MS2131S mixer settings) to SPI flash NVS.
        #[arg(long, global = true, conflicts_with = "reset_saved")]
        save: bool,

        /// Erase saved SPI flash NVS settings and restore factory defaults.
        #[arg(long, global = true, conflicts_with = "save")]
        reset_saved: bool,

        #[command(subcommand)]
        action: Option<ConfigCommand>,
    },

    /// Read, test, or restore HDMI EDID and pulse HPD (temporary in RAM).
    #[command(after_help = EDID_AFTER_HELP)]
    Edid {
        #[command(flatten)]
        device: DeviceArgs,

        #[command(subcommand)]
        action: Option<EdidCommand>,
    },

    /// Control MS2131S hardware audio mixer and CJC8988 mic/headphone codec.
    #[command(after_help = MIXER_AFTER_HELP)]
    Mixer {
        #[command(flatten)]
        device: DeviceArgs,

        /// Persist live config and mixer settings to SPI flash NVS.
        #[arg(long, global = true)]
        save: bool,

        #[command(subcommand)]
        action: Option<MixerCommand>,
    },

    /// Hardware AV test pattern generator and A/V sync flash+beep (S-series V3 open firmware).
    #[command(after_help = TESTGEN_AFTER_HELP)]
    Testgen {
        #[command(flatten)]
        device: DeviceArgs,

        /// Pattern mode: status (default), off, smpte, checker, ramp, or avsync.
        #[arg(value_enum)]
        mode: Option<TestgenModeArg>,

        /// Override live HDMI input (by default pattern displays on no-signal only).
        #[arg(short = 'f', long)]
        force: bool,
    },

    /// Upload or clear a live SDRAM no-signal OSD banner without SPI flash wear (S-series V3).
    #[command(after_help = OSD_AFTER_HELP)]
    Osd {
        #[command(flatten)]
        device: DeviceArgs,

        #[command(subcommand)]
        action: Option<OsdCommand>,
    },

    /// Back up current SPI flash to a .bin file (read-only).
    #[command(after_help = DUMP_AFTER_HELP)]
    Dump {
        #[command(flatten)]
        device: DeviceArgs,

        /// Output .bin file path.
        #[arg(short = 'o', long = "out", value_name = "FILE")]
        out: PathBuf,

        /// Start offset in flash bytes (decimal or 0x hex; default: 0).
        #[arg(long, value_parser = parse_u32_auto)]
        offset: Option<u32>,

        /// Number of bytes to read (decimal or 0x hex; default: full flash).
        #[arg(long, value_parser = parse_u32_auto)]
        len: Option<u32>,

        /// Save only the firmware image (and splash slots if present) instead of the whole flash chip.
        #[arg(long)]
        image_only: bool,

        /// Switch to recovery mode for a clean read, then exit recovery when done.
        #[arg(long)]
        recovery: bool,

        /// Leave the device in recovery mode after dumping (requires --recovery).
        #[arg(long, requires = "recovery")]
        stay_in_recovery: bool,

        /// Seconds to wait for USB re-enumeration when switching modes.
        #[arg(long, default_value_t = 10.0, value_name = "SECS")]
        timeout: f64,
    },

    /// Write a .bin firmware image to SPI flash (with backup check and SHA-256 verify).
    #[command(after_help = FLASH_AFTER_HELP)]
    Flash(Box<FlashArgs>),

    /// Customize a .bin image offline (permanent defaults, EDID, splash logo, USB names/serial).
    #[command(after_help = PATCH_AFTER_HELP)]
    Patch(Box<PatchArgs>),

    /// Inspect an offline .bin firmware file (target, checksums, defaults, EDID, splash).
    #[command(after_help = INSPECT_AFTER_HELP)]
    Inspect {
        /// Path to a firmware .bin image or SPI flash dump.
        file: PathBuf,

        /// Save the first embedded EDID block to this file.
        #[arg(short = 'o', long, value_name = "FILE")]
        extract_edid: Option<PathBuf>,
    },

    /// [debug] Read raw chip memory or registers (XDATA, IDATA, or SFR).
    #[command(after_help = READ_AFTER_HELP)]
    Read {
        #[command(flatten)]
        device: DeviceArgs,

        /// Memory space to read (xdata, sfr, or idata).
        space: ReadSpace,

        /// Start address (decimal or 0x hex).
        #[arg(value_parser = parse_u16_auto)]
        addr: u16,

        /// Number of bytes to read (default: 1 for sfr, 16 for xdata/idata).
        #[arg(value_parser = parse_usize_auto)]
        len: Option<usize>,
    },

    /// [debug] Write one raw byte to chip memory/registers (dry-run by default; --apply to write).
    #[command(after_help = WRITE_AFTER_HELP)]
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

        /// Read-modify-write bitmask: new = (old & !mask) | (value & mask).
        #[arg(short = 'm', long, value_parser = parse_u8_auto)]
        mask: Option<u8>,

        /// Commit the write (without --apply, only previews what would change).
        #[arg(long)]
        apply: bool,

        /// Allow hazardous register writes (e.g. SPI pin mux, HDMI RX bank, recovery mode).
        #[arg(short = 'f', long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum EdidCommand {
    /// Read active EDID from device RAM (default when no subcommand is given).
    Read {
        /// Save raw EDID bytes to this file.
        #[arg(short = 'o', long = "out", value_name = "FILE")]
        out: Option<PathBuf>,
    },

    /// List built-in verified 256-byte EDID presets (offline).
    #[command(alias = "preset")]
    Presets,

    /// Load a custom EDID file or built-in preset into RAM and pulse HPD (open firmware only).
    #[command(visible_alias = "upload")]
    Write {
        /// Path to 128-byte or 256-byte EDID binary (conflicts with --preset).
        #[arg(
            value_name = "FILE",
            required_unless_present = "preset",
            conflicts_with = "preset"
        )]
        file: Option<PathBuf>,

        /// Built-in EDID preset name from 'ms213xtool edid presets' (conflicts with <FILE>).
        #[arg(
            long,
            value_name = "NAME",
            required_unless_present = "file",
            conflicts_with = "file"
        )]
        preset: Option<String>,

        /// How long to hold HDMI HPD low in milliseconds (100..=1000).
        #[arg(
            long,
            value_name = "MS",
            default_value_t = EDID_HPD_HOLD_DEFAULT_MS,
            value_parser = parse_hold_ms_arg
        )]
        hold_ms: u16,
    },

    /// Restore firmware default or loop-out EDID and pulse HPD (open firmware only).
    Restore {
        /// How long to hold HDMI HPD low in milliseconds (100..=1000).
        #[arg(
            long,
            value_name = "MS",
            default_value_t = EDID_HPD_HOLD_DEFAULT_MS,
            value_parser = parse_hold_ms_arg
        )]
        hold_ms: u16,
    },

    /// Pulse HDMI HPD to make the source re-read the active EDID (open firmware only).
    Pulse {
        /// How long to hold HDMI HPD low in milliseconds (100..=1000).
        #[arg(
            long,
            value_name = "MS",
            default_value_t = EDID_HPD_HOLD_DEFAULT_MS,
            value_parser = parse_hold_ms_arg
        )]
        hold_ms: u16,
    },
}

#[derive(Debug, Subcommand, Clone, PartialEq, Eq)]
pub enum MixerCommand {
    /// Show live hardware mixer routing, CJC8988 gains/mute, and mic jack status.
    Get,

    /// Change one live audio mixer or CJC8988 codec setting in RAM.
    #[command(after_help = MIXER_SET_AFTER_HELP)]
    Set {
        /// Mixer key (capture, monitor, balance, mic_gain, mic_mute, adc_vol, hp_vol, hp_mute).
        key: String,

        /// New value for the key.
        value: String,
    },

    /// Reset live mixer routing and CJC8988 gains/mute to boot defaults.
    Reset,
}

#[derive(Debug, Args)]
pub struct FlashArgs {
    #[command(flatten)]
    pub device: DeviceArgs,

    /// Firmware .bin image to write (omit when using --dry-run).
    #[arg(value_name = "IMAGE")]
    pub image: Option<PathBuf>,

    /// Test recovery entry and flash readback without erasing or writing.
    #[arg(short = 'n', long)]
    pub dry_run: bool,

    /// Verified backup .bin required before erasing (in --dry-run: file to verify against).
    #[arg(long, value_name = "FILE")]
    pub backup: Option<PathBuf>,

    /// In --dry-run: verify flash readback matches this 64-char hex SHA-256.
    #[arg(long, value_name = "HEX")]
    pub expect_sha256: Option<String>,

    /// In --dry-run: save the readback bytes to this file.
    #[arg(long, value_name = "FILE")]
    pub save_dump: Option<PathBuf>,

    /// In --dry-run: number of bytes to read back (decimal or 0x hex, e.g. 0x10000).
    #[arg(long, value_name = "BYTES", value_parser = parse_u32_auto)]
    pub read_len: Option<u32>,

    /// Skip matching live flash against --backup before erasing (for rescue/recovery).
    #[arg(long)]
    pub no_backup_check: bool,

    /// Allow flashing an image for another chip in the same family (non-S vs S-series mismatch is always blocked).
    #[arg(long)]
    pub force_target: bool,

    /// Device is already in recovery / Mask ROM mode (skip sending recovery command).
    #[arg(long)]
    pub in_recovery: bool,

    /// Wait for USB replug (5 ms poll), retry udev EACCES/EBUSY, and immediately catch into recovery mode.
    #[arg(long, conflicts_with = "in_recovery")]
    pub wait_replug: bool,

    /// Reboot into the new firmware after verification (automatic cold reboot on capable open firmware; else prompts to replug).
    #[arg(long)]
    pub reboot: bool,

    /// Flash write method (default: auto selects fastest supported mode).
    #[arg(long, value_enum, default_value_t = WriteModeArg::Auto)]
    pub write_mode: WriteModeArg,

    /// Seconds to wait for USB replug / recovery re-enumeration (default: 10, or 60 with --wait-replug).
    #[arg(long, value_name = "SECS")]
    pub timeout: Option<f64>,

    /// Skip confirmation prompt (required when running non-interactively).
    #[arg(short = 'y', long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct PatchArgs {
    /// Input firmware .bin file.
    pub input: PathBuf,

    /// Output path for the customized .bin file.
    #[arg(short = 'o', long = "out", value_name = "OUT")]
    pub out: PathBuf,

    /// Allow overwriting <INPUT> in place when -o points to the same file.
    #[arg(short = 'f', long)]
    pub force: bool,

    /// Apply a built-in configuration preset as base (e.g. hsdaoh; overridden by --profile and CLI flags).
    #[arg(long, value_name = "NAME")]
    pub preset: Option<String>,

    /// Load base settings from a JSON or TOML profile (CLI flags override profile values).
    #[arg(long, value_name = "FILE")]
    pub profile: Option<PathBuf>,

    /// Replace built-in 256-byte fallback EDID with a validated EDID file.
    #[arg(long, value_name = "EDID.BIN", conflicts_with = "edid_preset")]
    pub edid: Option<PathBuf>,

    /// Replace built-in 256-byte fallback EDID with a preset (see 'ms213xtool edid presets').
    #[arg(long, value_name = "NAME", conflicts_with = "edid")]
    pub edid_preset: Option<String>,

    /// Set USB vendor ID in hex (e.g. 345f or 0x345f).
    #[arg(long, value_parser = parse_u16_hex)]
    pub vid: Option<u16>,

    /// Set USB product ID in hex (e.g. 2133 or 0x2133).
    #[arg(long, value_parser = parse_u16_hex)]
    pub pid: Option<u16>,

    /// Set USB serial string (8 ASCII digits, or "auto" to use flash/chip serial).
    #[arg(long)]
    pub serial: Option<String>,

    /// Set USB video device name (1..15 ASCII chars, or "" to clear).
    #[arg(long, value_name = "STR")]
    pub video: Option<String>,

    /// Set USB audio device name (1..15 ASCII chars, or "" to clear).
    #[arg(long, value_name = "STR")]
    pub audio: Option<String>,

    /// Default no-signal output: colorbar (test bars) or hold_stream (hold last frame).
    #[arg(long, value_parser = parse_nosig_arg)]
    pub nosig: Option<NosigMode>,

    /// Default raw bypass mode: 0 (off), 1 (color/sharpness bypass), 2 (V3 RGB24 bypass), 3 (full raw pass-through).
    #[arg(long, value_parser = parse_raw_bypass_arg)]
    pub raw_bypass: Option<u8>,

    /// Default sharpness filter: true/false (or on/off, 1/0).
    #[arg(long, value_parser = parse_bool_arg)]
    pub sharpness: Option<bool>,

    /// Default MJPEG quality: auto, q75, q55, q35, or q25.
    #[arg(long, value_parser = parse_mjpeg_q_arg)]
    pub mjpeg_q: Option<MjpegQDefault>,

    /// Default MJPEG color matrix: neutral (true colors) or stock (boosted).
    #[arg(long, value_parser = parse_mjpeg_vehc_arg)]
    pub mjpeg_vehc: Option<MjpegVehcMode>,

    /// Default SPDIF/I2S output: true/false (or on/off, 1/0; requires SPDIF-capable firmware).
    #[arg(long, value_parser = parse_bool_arg)]
    pub spdif_out: Option<bool>,

    /// Default EDID source: auto (copy HDMI loop-out) or fallback (use built-in EDID).
    #[arg(long, value_parser = parse_edid_mode_arg)]
    pub edid_mode: Option<EdidMode>,

    /// Default Brightness,Contrast,Hue,Saturation (4 values in 0..=100, e.g. 50,50,50,50).
    #[arg(long, value_name = "B,C,H,S", value_parser = parse_pu_def_arg)]
    pub pu_def: Option<[u8; 4]>,

    /// Default scaling mode: stretch or aspect (preserve ratio; non-S chips only).
    #[arg(long, value_name = "MODE", value_parser = parse_aspect_mode_arg)]
    pub aspect_mode: Option<AspectMode>,

    /// Default interlaced handling: auto (hardware deinterlacer) or bypass (raw pass-through).
    #[arg(long, value_name = "MODE", value_parser = parse_deinterlace_arg)]
    pub deinterlace: Option<DeinterlaceMode>,

    /// Default V2 full-to-limited RGB conversion: auto, off (full-range YUV), or on (non-S only).
    #[arg(long, value_name = "MODE", value_parser = parse_rgb_limit_arg)]
    pub rgb_limit: Option<RgbLimitMode>,

    /// Replace S-series no-signal splash logo from a PNG (encoded to 260x77 4bpp grayscale; requires -osd image).
    #[arg(long, value_name = "PNG", conflicts_with = "splash_raw")]
    pub splash: Option<PathBuf>,

    /// How --splash fits into 260x77: contain (letterbox) or stretch.
    #[arg(long, value_enum, default_value_t = OsdFitArg::Contain)]
    pub splash_fit: OsdFitArg,

    /// Apply Floyd-Steinberg dithering when converting --splash PNG to 4bpp grayscale.
    #[arg(long)]
    pub splash_dither: bool,

    /// Replace S-series no-signal splash logo from a raw 10,010-byte 4bpp bitmap.
    #[arg(long, value_name = "RAW", conflicts_with = "splash")]
    pub splash_raw: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Show current live RAM settings (all keys or one key).
    Get {
        /// Optional key name (e.g. nosig_mode, raw_bypass_mode, aspect_mode, deinterlace, pu_brightness, pu_def, serial).
        key: Option<String>,
    },

    /// Change one setting live in RAM (temporary; resets on unplug).
    #[command(after_help = CONFIG_SET_AFTER_HELP)]
    Set {
        /// Setting name (see valid keys below).
        key: String,

        /// New value (see valid values below).
        value: String,
    },

    /// Show only settings that differ from firmware defaults.
    Diff,

    /// Save live settings (diff or --all) to a JSON or TOML profile.
    Export {
        /// Output file path (.json or .toml picks format; defaults to stdout).
        #[arg(short = 'o', long = "out", value_name = "FILE")]
        out: Option<PathBuf>,

        /// Output format (json or toml).
        #[arg(long, value_enum)]
        format: Option<ExportFormat>,

        /// Export all settings instead of only those changed from firmware defaults.
        #[arg(long)]
        all: bool,
    },

    /// Load and apply settings from a JSON/TOML profile or built-in preset into RAM.
    Import {
        /// Path to JSON or TOML profile file (conflicts with --preset).
        #[arg(
            value_name = "FILE",
            required_unless_present = "preset",
            conflicts_with = "preset"
        )]
        file: Option<PathBuf>,

        /// Built-in config preset name (e.g. hsdaoh; conflicts with <FILE>).
        #[arg(
            long,
            value_name = "NAME",
            required_unless_present = "file",
            conflicts_with = "file"
        )]
        preset: Option<String>,
    },

    /// List, inspect, or apply a built-in configuration preset (e.g. hsdaoh).
    #[command(alias = "presets", after_help = CONFIG_PRESET_AFTER_HELP)]
    Preset {
        /// Preset name to apply (omit to list built-in presets offline).
        name: Option<String>,

        /// Print the preset profile offline (TOML or --json) without touching USB.
        #[arg(long, requires = "name")]
        show: bool,
    },

    /// Reset live RAM settings back to firmware defaults.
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
pub enum TestgenModeArg {
    /// Show current test pattern state (read-only).
    Status,
    /// Disable test pattern generator.
    Off,
    /// SMPTE 75% color bars, reverse bars, and PLUGE reference.
    Smpte,
    /// 1-px H/V resolution stripes, checkerboard, and 4:4:4 chroma sharpness blocks.
    Checker,
    /// 16-step discrete gray strip and smooth 0..255 Gray/R/G/B vertical gradients.
    Ramp,
    /// A/V sync calibrator: 1-frame white flash + 1 kHz UAC beep every 60 frames.
    Avsync,
}

#[derive(Debug, Subcommand)]
pub enum OsdCommand {
    /// Show live SDRAM OSD banner status (default when omitted, read-only).
    Status,

    /// Upload a PNG (or raw 4bpp bitmap) live into SDRAM without touching SPI flash.
    Upload {
        /// Path to PNG image (or raw 4bpp 260x77 bitmap when --raw is passed).
        file: PathBuf,

        /// How PNG fits into 260x77: contain (letterbox) or stretch.
        #[arg(long, value_enum, default_value_t = OsdFitArg::Contain)]
        fit: OsdFitArg,

        /// Apply Floyd-Steinberg dithering when converting PNG to 4bpp grayscale.
        #[arg(long)]
        dither: bool,

        /// Treat <FILE> as a raw 4bpp bitmap (1..=10010 bytes) instead of a PNG.
        #[arg(long)]
        raw: bool,

        /// Display the live banner even when HDMI input is active.
        #[arg(short = 'f', long)]
        force: bool,
    },

    /// Clear the live SDRAM OSD banner and restore default no-signal behavior.
    Clear,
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

fn parse_rgb_limit_arg(s: &str) -> Result<RgbLimitMode, String> {
    RgbLimitMode::parse_str(s).map_err(|e| e.to_string())
}

fn parse_watch_ms_arg(s: &str) -> Result<u64, String> {
    let ms = s
        .trim()
        .parse::<u64>()
        .map_err(|_| cli::status::watch_interval_error_message())?;
    if !(cli::status::WATCH_MIN_MS..=cli::status::WATCH_MAX_MS).contains(&ms) {
        return Err(cli::status::watch_interval_error_message());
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
        Command::List { device } => cli::list::run(&device.to_selector(), cli.json).map(|()| 0),
        Command::Info { device } => cli::info::run(&device.to_selector(), cli.json).map(|()| 0),
        Command::Doctor { device } => cli::doctor::run(&device.to_selector(), cli.json),
        Command::Status {
            device,
            watch,
            full,
            force,
        } => cli::status::run(&device.to_selector(), watch, full, force, cli.json).map(|()| 0),
        Command::Edid { device, action } => {
            if matches!(action, Some(EdidCommand::Presets)) {
                return cli::edid::run_presets(cli.json).map(|()| 0);
            }
            let args = match action {
                None => cli::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: None,
                    write_preset: None,
                    restore: false,
                    hpd_pulse: false,
                    hold_ms: EDID_HPD_HOLD_DEFAULT_MS,
                },
                Some(EdidCommand::Presets) => unreachable!(),
                Some(EdidCommand::Read { out }) => cli::edid::EdidCliArgs {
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
                }) => cli::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: file,
                    write_preset: preset,
                    restore: false,
                    hpd_pulse: false,
                    hold_ms,
                },
                Some(EdidCommand::Restore { hold_ms }) => cli::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: None,
                    write_preset: None,
                    restore: true,
                    hpd_pulse: false,
                    hold_ms,
                },
                Some(EdidCommand::Pulse { hold_ms }) => cli::edid::EdidCliArgs {
                    raw_out: None,
                    write_path: None,
                    write_preset: None,
                    restore: false,
                    hpd_pulse: true,
                    hold_ms,
                },
            };
            cli::edid::run(&device.to_selector(), args, cli.json).map(|()| 0)
        }
        Command::Testgen {
            device,
            mode,
            force,
        } => {
            let action = match mode {
                None | Some(TestgenModeArg::Status) => {
                    if force {
                        return Err(CliError::usage(
                            "--force requires a pattern mode (smpte, checker, ramp, or avsync)",
                        ));
                    }
                    cli::testgen::TestgenCliAction::Status
                }
                Some(TestgenModeArg::Off) => cli::testgen::TestgenCliAction::Set {
                    mode: TestgenMode::Off,
                    force: false,
                },
                Some(TestgenModeArg::Smpte) => cli::testgen::TestgenCliAction::Set {
                    mode: TestgenMode::Smpte,
                    force,
                },
                Some(TestgenModeArg::Checker) => cli::testgen::TestgenCliAction::Set {
                    mode: TestgenMode::Checker,
                    force,
                },
                Some(TestgenModeArg::Ramp) => cli::testgen::TestgenCliAction::Set {
                    mode: TestgenMode::Ramp,
                    force,
                },
                Some(TestgenModeArg::Avsync) => cli::testgen::TestgenCliAction::Set {
                    mode: TestgenMode::Avsync,
                    force,
                },
            };
            cli::testgen::run(&device.to_selector(), action, cli.json).map(|()| 0)
        }
        Command::Osd { device, action } => {
            let cli_action = match action {
                None | Some(OsdCommand::Status) => cli::osd::OsdCliAction::Status,
                Some(OsdCommand::Upload {
                    file,
                    fit,
                    dither,
                    raw,
                    force,
                }) => cli::osd::OsdCliAction::Upload {
                    file,
                    fit: fit.into(),
                    dither,
                    raw,
                    force,
                },
                Some(OsdCommand::Clear) => cli::osd::OsdCliAction::Clear,
            };
            cli::osd::run(&device.to_selector(), cli_action, cli.json).map(|()| 0)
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
        } => cli::dump::run(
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
                wait_replug,
                reboot,
                write_mode,
                timeout,
                yes,
            } = *args;
            let reenum_timeout = timeout.unwrap_or(if wait_replug { 60.0 } else { 10.0 });
            cli::flash::run(
                &device.to_selector(),
                cli::flash::FlashCliArgs {
                    image,
                    dry_run,
                    verify_backup: backup,
                    expect_sha256,
                    save_dump,
                    read_len,
                    force_skip_backup_check: no_backup_check,
                    allow_target_mismatch: force_target,
                    already_hid_only: in_recovery,
                    wait_replug,
                    exit_hid_only: dry_run && reboot,
                    reboot: !dry_run && reboot,
                    write_mode: write_mode.into(),
                    reenum_timeout,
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
        } => cli::read::run(&device.to_selector(), space, addr, len, cli.json).map(|()| 0),
        Command::Write {
            device,
            space,
            addr,
            value,
            mask,
            apply,
            force,
        } => cli::write::run(
            &device.to_selector(),
            cli::write::WriteOptions {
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
            cli::inspect::run(&file, extract_edid.as_deref(), cli.json)
        }
        Command::Patch(args) => {
            let PatchArgs {
                input,
                out,
                force,
                preset,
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
                rgb_limit,
                splash,
                splash_fit,
                splash_dither,
                splash_raw,
            } = *args;
            let opts = cli::patch_fw::PatchFwOptions {
                input,
                out,
                force,
                preset,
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
                rgb_limit,
                osd_png: splash,
                osd_fit: splash_fit.into(),
                osd_dither: splash_dither,
                osd_raw: splash_raw,
            };
            cli::patch_fw::run(opts, cli.json).map(|()| 0)
        }
        Command::Config {
            device,
            save,
            reset_saved,
            action,
        } => {
            cli::config::run(&device.to_selector(), action, save, reset_saved, cli.json).map(|()| 0)
        }
        Command::Mixer {
            device,
            save,
            action,
        } => cli::mixer::run(&device.to_selector(), action, save, cli.json).map(|()| 0),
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
            "ms213xtool",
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

        assert!(
            Cli::try_parse_from([
                "ms213xtool",
                "patch",
                "--port",
                "1-2",
                "in.bin",
                "-o",
                "out.bin"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["ms213xtool", "inspect", "--port", "1-2", "in.bin"]).is_err());
    }

    #[test]
    fn clap_parses_patch_splash_flags_and_rejects_png_plus_raw_conflict() {
        let cli_png = Cli::try_parse_from([
            "ms213xtool",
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
            "ms213xtool",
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
            "ms213xtool",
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
            "ms213xtool",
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
                assert!((args.timeout.expect("explicit --timeout") - 12.5).abs() < 1e-6);
                assert!(args.in_recovery);
                assert!(!args.wait_replug);
                assert!(args.reboot);
                assert!(args.yes);
            }
            other => panic!("expected Flash, got {other:?}"),
        }

        let replug_cli = Cli::try_parse_from([
            "ms213xtool",
            "flash",
            "--port",
            "4-2",
            "--wait-replug",
            "--no-backup-check",
            "-y",
            "fw.bin",
        ])
        .unwrap();
        match replug_cli.command {
            Command::Flash(args) => {
                assert_eq!(args.device.port.as_deref(), Some("4-2"));
                assert!(args.wait_replug);
                assert!(!args.in_recovery);
                assert_eq!(args.timeout, None);
            }
            other => panic!("expected Flash, got {other:?}"),
        }

        let dump_cli = Cli::try_parse_from([
            "ms213xtool",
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
            Cli::try_parse_from(["ms213xtool", "dump", "-o", "dump.bin", "--stay-in-recovery"])
                .is_err()
        );
    }

    #[test]
    fn clap_parses_edid_subcommands() {
        let def = Cli::try_parse_from(["ms213xtool", "edid"]).unwrap();
        assert!(matches!(def.command, Command::Edid { action: None, .. }));

        let rd = Cli::try_parse_from(["ms213xtool", "edid", "read", "-o", "edid.bin"]).unwrap();
        assert!(matches!(
            rd.command,
            Command::Edid {
                action: Some(EdidCommand::Read { out: Some(_) }),
                ..
            }
        ));

        let wr = Cli::try_parse_from([
            "ms213xtool",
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

        let presets = Cli::try_parse_from(["ms213xtool", "edid", "presets", "--json"]).unwrap();
        assert!(presets.json);
        assert!(matches!(
            presets.command,
            Command::Edid {
                action: Some(EdidCommand::Presets),
                ..
            }
        ));

        let upload_preset = Cli::try_parse_from([
            "ms213xtool",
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

        let upload_file = Cli::try_parse_from(["ms213xtool", "edid", "upload", "my.edid"]).unwrap();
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

        assert!(
            Cli::try_parse_from([
                "ms213xtool",
                "edid",
                "upload",
                "my.edid",
                "--preset",
                "1080p60-2ch"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["ms213xtool", "edid", "upload"]).is_err());

        let rst =
            Cli::try_parse_from(["ms213xtool", "edid", "restore", "--hold-ms", "100"]).unwrap();
        assert!(matches!(
            rst.command,
            Command::Edid {
                action: Some(EdidCommand::Restore { hold_ms: 100 }),
                ..
            }
        ));

        let pulse =
            Cli::try_parse_from(["ms213xtool", "edid", "pulse", "--hold-ms", "1000"]).unwrap();
        assert!(matches!(
            pulse.command,
            Command::Edid {
                action: Some(EdidCommand::Pulse { hold_ms: 1000 }),
                ..
            }
        ));

        assert!(Cli::try_parse_from(["ms213xtool", "edid", "pulse", "--hold-ms", "99"]).is_err());
        assert!(Cli::try_parse_from(["ms213xtool", "edid", "pulse", "--hold-ms", "1001"]).is_err());
    }

    #[test]
    fn clap_parses_status_full_force_and_watch_flags() {
        let def = Cli::try_parse_from(["ms213xtool", "status"]).unwrap();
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

        let full_once = Cli::try_parse_from(["ms213xtool", "status", "--full"]).unwrap();
        assert!(matches!(
            full_once.command,
            Command::Status {
                watch: None,
                full: true,
                force: false,
                ..
            }
        ));

        let full_force_watch = Cli::try_parse_from([
            "ms213xtool",
            "--json",
            "status",
            "--full",
            "-f",
            "-w",
            "200",
        ])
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
            Cli::try_parse_from(["ms213xtool", "--json", "status", "--watch", "100"]).unwrap();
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

        let bare_watch = Cli::try_parse_from(["ms213xtool", "status", "--watch"]).unwrap();
        assert!(matches!(
            bare_watch.command,
            Command::Status {
                watch: Some(100),
                full: false,
                force: false,
                ..
            }
        ));

        let bare_short_watch =
            Cli::try_parse_from(["ms213xtool", "status", "-w", "--full"]).unwrap();
        assert!(matches!(
            bare_short_watch.command,
            Command::Status {
                watch: Some(100),
                full: true,
                force: false,
                ..
            }
        ));

        let custom_watch = Cli::try_parse_from(["ms213xtool", "status", "--watch", "250"]).unwrap();
        assert!(matches!(
            custom_watch.command,
            Command::Status {
                watch: Some(250),
                ..
            }
        ));

        let min_watch = Cli::try_parse_from(["ms213xtool", "status", "--watch", "20"]).unwrap();
        assert!(matches!(
            min_watch.command,
            Command::Status {
                watch: Some(20),
                ..
            }
        ));

        let max_watch = Cli::try_parse_from(["ms213xtool", "status", "--watch", "60000"]).unwrap();
        assert!(matches!(
            max_watch.command,
            Command::Status {
                watch: Some(60_000),
                ..
            }
        ));

        for bad in ["0", "19", "60001"] {
            let err = Cli::try_parse_from(["ms213xtool", "status", "--watch", bad]).unwrap_err();
            let rendered = err.to_string();
            assert!(
                rendered
                    .contains("--watch interval must be between 20 and 60000 ms (default: 100 ms)"),
                "unexpected error for {bad}: {rendered}"
            );
        }

        assert!(Cli::try_parse_from(["ms213xtool", "status", "--force"]).is_err());
    }

    #[test]
    fn clap_parses_patch_edid_preset_and_rejects_conflict_with_edid_file() {
        let ok = Cli::try_parse_from([
            "ms213xtool",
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
                "ms213xtool",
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
        let plain = Cli::try_parse_from(["ms213xtool", "doctor"]).unwrap();
        assert!(!plain.json);
        assert!(matches!(plain.command, Command::Doctor { .. }));

        let scoped =
            Cli::try_parse_from(["ms213xtool", "doctor", "--port", "8-1.3", "--json"]).unwrap();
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
        let rd = Cli::try_parse_from(["ms213xtool", "read", "xdata", "0xF00C", "16"]).unwrap();
        assert!(matches!(
            rd.command,
            Command::Read {
                space: ReadSpace::Xdata,
                addr: 0xF00C,
                len: Some(16),
                ..
            }
        ));

        let def = Cli::try_parse_from(["ms213xtool", "write", "xdata", "0xF01D", "0x80"]).unwrap();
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
            "ms213xtool",
            "write",
            "--port",
            "8-1.1",
            "xdata",
            "0xF015",
            "0x00",
            "-m",
            "0x04",
            "--apply",
            "-f",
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

        assert!(Cli::try_parse_from(["ms213xtool", "write", "idata", "0x10", "0x01"]).is_err());
    }

    #[test]
    fn clap_parses_mixer_subcommands_and_json_flag() {
        let def = Cli::try_parse_from(["ms213xtool", "mixer"]).unwrap();
        assert!(!def.json);
        assert!(matches!(def.command, Command::Mixer { action: None, .. }));

        let get = Cli::try_parse_from(["ms213xtool", "--json", "mixer", "get"]).unwrap();
        assert!(get.json);
        assert!(matches!(
            get.command,
            Command::Mixer {
                action: Some(MixerCommand::Get),
                ..
            }
        ));

        let set = Cli::try_parse_from(["ms213xtool", "mixer", "set", "capture", "mix"]).unwrap();
        assert!(matches!(
            set.command,
            Command::Mixer {
                action: Some(MixerCommand::Set { ref key, ref value }),
                ..
            } if key == "capture" && value == "mix"
        ));

        let rst = Cli::try_parse_from(["ms213xtool", "mixer", "reset"]).unwrap();
        assert!(matches!(
            rst.command,
            Command::Mixer {
                action: Some(MixerCommand::Reset),
                ..
            }
        ));
    }

    #[test]
    fn clap_parses_testgen_and_osd_commands() {
        let tg_def = Cli::try_parse_from(["ms213xtool", "testgen"]).unwrap();
        assert!(matches!(
            tg_def.command,
            Command::Testgen {
                mode: None,
                force: false,
                ..
            }
        ));

        let tg_av = Cli::try_parse_from(["ms213xtool", "testgen", "avsync", "--force"]).unwrap();
        assert!(matches!(
            tg_av.command,
            Command::Testgen {
                mode: Some(TestgenModeArg::Avsync),
                force: true,
                ..
            }
        ));

        let osd_def = Cli::try_parse_from(["ms213xtool", "osd"]).unwrap();
        assert!(matches!(osd_def.command, Command::Osd { action: None, .. }));

        let osd_up = Cli::try_parse_from([
            "ms213xtool",
            "osd",
            "upload",
            "brb.png",
            "--dither",
            "--force",
            "--fit",
            "stretch",
        ])
        .unwrap();
        match osd_up.command {
            Command::Osd {
                action:
                    Some(OsdCommand::Upload {
                        file,
                        fit,
                        dither,
                        raw,
                        force,
                    }),
                ..
            } => {
                assert_eq!(file, PathBuf::from("brb.png"));
                assert_eq!(fit, OsdFitArg::Stretch);
                assert!(dither);
                assert!(!raw);
                assert!(force);
            }
            other => panic!("expected Osd Upload, got {other:?}"),
        }

        let osd_clr = Cli::try_parse_from(["ms213xtool", "osd", "clear"]).unwrap();
        assert!(matches!(
            osd_clr.command,
            Command::Osd {
                action: Some(OsdCommand::Clear),
                ..
            }
        ));
    }

    #[test]
    fn clap_parses_config_and_mixer_nvs_flags_and_enforces_matrix() {
        let cfg_save = Cli::try_parse_from(["ms213xtool", "config", "--save"]).unwrap();
        assert!(matches!(
            cfg_save.command,
            Command::Config {
                save: true,
                reset_saved: false,
                action: None,
                ..
            }
        ));

        let cfg_reset_saved =
            Cli::try_parse_from(["ms213xtool", "config", "--reset-saved"]).unwrap();
        assert!(matches!(
            cfg_reset_saved.command,
            Command::Config {
                save: false,
                reset_saved: true,
                action: None,
                ..
            }
        ));

        let cfg_set_save = Cli::try_parse_from([
            "ms213xtool",
            "config",
            "set",
            "nosig_mode",
            "hold_stream",
            "--save",
        ])
        .unwrap();
        assert!(matches!(
            cfg_set_save.command,
            Command::Config {
                save: true,
                reset_saved: false,
                action: Some(ConfigCommand::Set { .. }),
                ..
            }
        ));

        let cfg_import_save = Cli::try_parse_from([
            "ms213xtool",
            "config",
            "import",
            "--preset",
            "hsdaoh",
            "--save",
        ])
        .unwrap();
        assert!(matches!(
            cfg_import_save.command,
            Command::Config {
                save: true,
                reset_saved: false,
                action: Some(ConfigCommand::Import { .. }),
                ..
            }
        ));

        let cfg_preset_save =
            Cli::try_parse_from(["ms213xtool", "config", "preset", "hsdaoh", "--save"]).unwrap();
        assert!(matches!(
            cfg_preset_save.command,
            Command::Config {
                save: true,
                reset_saved: false,
                action: Some(ConfigCommand::Preset {
                    name: Some(_),
                    show: false
                }),
                ..
            }
        ));

        let mix_save = Cli::try_parse_from(["ms213xtool", "mixer", "--save"]).unwrap();
        assert!(matches!(
            mix_save.command,
            Command::Mixer {
                save: true,
                action: None,
                ..
            }
        ));

        let mix_set_save =
            Cli::try_parse_from(["ms213xtool", "mixer", "set", "capture", "mix", "--save"])
                .unwrap();
        assert!(matches!(
            mix_set_save.command,
            Command::Mixer {
                save: true,
                action: Some(MixerCommand::Set { .. }),
                ..
            }
        ));

        // Clap rejects --save + --reset-saved conflict directly.
        assert!(Cli::try_parse_from(["ms213xtool", "config", "--save", "--reset-saved"]).is_err());

        // Semantic validation rejects bare config, --reset-saved with subcommands, and --save on read/reset/show.
        let bare = Cli::try_parse_from(["ms213xtool", "config"]).unwrap();
        assert_eq!(run(bare).unwrap_err().code, 2);

        for invalid_argv in [
            vec!["ms213xtool", "config", "--reset-saved", "get"],
            vec![
                "ms213xtool",
                "config",
                "--reset-saved",
                "set",
                "nosig_mode",
                "colorbar",
            ],
            vec![
                "ms213xtool",
                "config",
                "set",
                "nosig_mode",
                "colorbar",
                "--reset-saved",
            ],
            vec!["ms213xtool", "config", "get", "--save"],
            vec!["ms213xtool", "config", "diff", "--save"],
            vec!["ms213xtool", "config", "export", "--save"],
            vec!["ms213xtool", "config", "reset", "--save"],
            vec![
                "ms213xtool",
                "config",
                "preset",
                "hsdaoh",
                "--show",
                "--save",
            ],
            vec!["ms213xtool", "config", "preset", "--save"],
            vec!["ms213xtool", "mixer", "get", "--save"],
            vec!["ms213xtool", "mixer", "reset", "--save"],
        ] {
            let parsed = Cli::try_parse_from(&invalid_argv).unwrap();
            let err = run(parsed).unwrap_err();
            assert_eq!(err.code, 2, "expected exit code 2 for {invalid_argv:?}");
        }
    }
}
