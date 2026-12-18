# ms213xtool

Rust CLI and library for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S HDMI capture devices.

## Install & Build

Prebuilt binaries for Linux, macOS, and Windows (`x86_64` and `aarch64`) are available on [GitHub Releases](https://github.com/libre213x/libre213x/releases).

From [crates.io](https://crates.io/crates/ms213xtool) or source (Rust >= 1.85, plus `libudev` development headers and `pkg-config` on Linux):

```sh
cargo install ms213xtool
# or from a git checkout:
cargo install --path host
cargo test
```

Linux non-root udev rule:

```sh
sudo install -Dm644 host/udev/71-libre213x.rules /etc/udev/rules.d/71-libre213x.rules && sudo udevadm control --reload && sudo udevadm trigger
```

## Usage

```sh
ms213xtool status -w
ms213xtool watch --json
ms213xtool watch --exec ./on_hdmi_event.sh
ms213xtool flash dump backup.bin --recovery
ms213xtool image patch firmware.bin custom.bin -s nosig_mode=hold_stream
ms213xtool flash write --backup backup.bin --reboot custom.bin
ms213xtool config set nosig_mode hold_stream && ms213xtool config save
ms213xtool tx blank
```

## Watch Mode (`ms213xtool watch`)

`ms213xtool watch` polls the open-firmware zero-MMIO telemetry mirror (`0x1F20`/`0x1F40`) and emits an initial `snapshot` followed by edge-triggered events (`signal_lock`, `signal_loss`, `mode_change`, `color_change`, `hdr_change`, `audio_rate`).

Options:
- `--interval <MS>`: polling interval in milliseconds (default `100`, range `20..=60000`, warns below `50`)
- `--exec <CMD>`: run `<CMD>` via `sh -c` (Unix) or `cmd /C` (Windows) on each emitted event
- `--count <N>`: stop cleanly after emitting `N` events (`>= 1`)
- `--json`: emit one NDJSON object (`WatchEvent`) per line on stdout

Environment variables exported to `--exec` (empty string when unavailable):
- `MS213X_EVENT`, `MS213X_SIGNAL` (`1`/`0`), `MS213X_HDMI` (`1`/`0`)
- `MS213X_WIDTH`, `MS213X_HEIGHT`, `MS213X_VFREQ_X100`, `MS213X_INTERLACED` (`1`/`0`)
- `MS213X_OUT_WIDTH`, `MS213X_OUT_HEIGHT`, `MS213X_OUT_FPS`, `MS213X_FORMAT`
- `MS213X_COLOR_SPACE`, `MS213X_COLOR_DEPTH`, `MS213X_COLORIMETRY`, `MS213X_QUANTIZATION`
- `MS213X_HDR_VALID` (`1`/`0`), `MS213X_HDR_EOTF` (`none`, `sdr`, `hdr_gamma`, `pq_hdr10`, `hlg`, `unknown`)
- `MS213X_AUDIO_RATE_HZ`, `MS213X_AUDIO_CHANNELS`

Run `ms213xtool --help` or `ms213xtool <cmd> --help` for all commands and options.
