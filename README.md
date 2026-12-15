# open-ms213x

Open-source 8051 firmware and host CLI (`ms213x`) for MacroSilicon MS2130,
MS2131, MS2130S, and MS2131S HDMI capture devices.

> [!WARNING]
> Back up SPI flash before flashing. Flashing is at your own risk and may brick
> hardware. Independent project, unaffiliated with MacroSilicon (USB VID
> `0x345F` kept for compatibility only), provided as-is without warranty.

## vs Stock Firmware

- Bit-exact 1080p60 RGB24 capture via zero-framebuffer bypass on S-series chips.
- Neutral color with sharpening off by default across YUY2, NV12, and MJPEG, eliminating stock +22% edge ringing.
- Live settings, custom EDID upload, audio mixer, and splash updates over USB without reflashing, plus optional persistent flash saving.
- Guarded reflashing without unplugging, mandatory backup verification, and sector-only erase that preserves serial numbers.
- Native SMPTE 5.1 surround audio on S-series chips, full/limited RGB range matching on non-S chips, and raw 4:2:2 pass-through.
- Open-source cross-platform host CLI (`ms213x`) for Linux, macOS, and Windows.

| MS2131S Mode (1080p) | Mean dE76 | Max RGB Err | 1px R/G Mod | Overshoot | Notes |
|---|---:|---:|---:|---:|---|
| Stock RGB24 60 fps | 3.32 | 29.0 | 68.0% | +22.9% / -22.3% | Edge ringing |
| Stock RGB24 30 fps | 3.32 | - | 0.0% | - | 720p internal cap |
| Stock YUY2/NV12 60 fps | 0.68 | 3.5 | - | +22.3% / -22.3% | Edge ringing |
| open-ms213x RGB24 60 fps | 0.00 | 0.0 | 100.0% | 0.0% | Zero-framebuffer bypass |
| open-ms213x YUY2/NV12 60 fps | 0.34 | 1.9 | - | 0.0% | Neutral color |

![MS2131S color comparison](docs/color_comparison_ms2131s.png)

## Build

### Host CLI

Builds on Linux, macOS, and Windows with Rust (`cargo`) only, without Meson or SDCC.
Linux requires `libudev` development headers.

```sh
cargo build --release --manifest-path host/Cargo.toml --bin ms213x
cargo install --path host/crates/ms213x
```

### Firmware and Tests

Dependencies: `sdcc` (4.6.0), `meson` (>= 1.1), `ninja`, `python3`, plus `cargo` and `libudev` for host and emulator tests.

```sh
meson setup build && meson compile -C build && meson test -C build
```

Firmware-only build (no Cargo):

```sh
meson setup build-fw -Dhost=disabled && meson compile -C build-fw && meson test -C build-fw
```

Single custom image (see [meson_options.txt](meson_options.txt)):

```sh
meson setup build-custom -Dchip=ms2131s -Dxu=true -Dsplash=splash.png
meson compile -C build-custom && meson test -C build-custom
```

Default builds produce 6 images in `build/artifacts/`:

| Image | Chip | USB ID | Features |
|---|---|---|---|
| `ms2130.bin` | MS2130 | 345f:2130 | YUY2/MJPEG up to 2560x1440@30, UVC controls, live config/EDID, persistent settings, reflash without unplugging |
| `ms2131.bin` | MS2131 | 345f:2131 | Same as `ms2130.bin` plus HDMI loop-out and SPDIF audio output |
| `ms2130s.bin` | MS2130S | 345f:2132 | YUY2, MJPEG, NV12, RGB24, no-signal splash, test patterns, live OSD, persistent settings, reflash without unplugging |
| `ms2131s.bin` | MS2131S | 345f:2133 | Same as `ms2130s.bin` plus HDMI loop-out, SPDIF, 3.5 mm headphone/mic codec, audio mixer, USB audio playback |
| `ms2131s-6ch.bin` | MS2131S | 345f:2133 | 5.1 surround 16-bit audio capture and 6ch EDID, HDMI loop-out, splash, 3.5 mm codec |
| `ms2131s-hud.bin` | MS2131S | 345f:2133 | No-signal diagnostic HUD overlay, HDMI loop-out, 3.5 mm codec, audio mixer, test patterns |

## Usage

Firmware releases are meant to be flashed with the `ms213x` host CLI from this repository.

Install udev rules for non-root Linux access:

```sh
sudo install -Dm644 udev/71-macrosilicon-ms213x.rules /etc/udev/rules.d/71-macrosilicon-ms213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

Back up SPI flash, optionally patch defaults offline, and flash:

```sh
ms213x list
ms213x status -w
ms213x dump -o backup.bin --recovery
ms213x patch build/artifacts/ms2131s.bin -o custom.bin --nosig hold_stream --edid-preset 1080p60-2ch
ms213x flash --backup backup.bin --reboot custom.bin
```

Live settings on open firmware take effect in RAM and reset on unplug.
Pass `--save` to persist them in flash, or `--reset-saved` to clear saved settings and restore factory defaults:

```sh
ms213x config get
ms213x config set nosig_mode hold_stream
ms213x config --save
ms213x config --reset-saved
ms213x edid write --preset 1080p60-2ch
ms213x mixer set capture mix
ms213x testgen smpte
ms213x osd upload brb.png --dither
ms213x config reset
```

Other commands: `ms213x info`, `doctor`, `inspect <fw.bin>`, `read`, and `write`.
Run `ms213x <cmd> --help` for options including `--port`, `--serial`, `--index`, and `--json`.

Recovery from `345f:0001` or Mask ROM (hold SPI NOR pin 2 to GND while plugging
in if unbootable, or pass `--wait-replug`):

```sh
ms213x flash --in-recovery --no-backup-check --reboot backup.bin
ms213x flash --wait-replug --no-backup-check --reboot backup.bin
```

External SPI programmer with USB disconnected (3.3 V logic only, never 5 V):

```sh
flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -w backup.bin
```

## Tested Devices

| Chip | USB ID | Device | Notes |
|---|---|---|---|
| MS2130 | 345f:2130 | Hagibis USB 3.0 HDMI capture dongle | Capture only, no loop-out |
| MS2131 | 345f:2131 | Hagibis USB 3.0 HDMI capture card | HDMI loop-out |
| MS2130S | 345f:2132 | Generic MS2130S capture dongle (`USB3 PLUS Video`) | Capture only, no loop-out |
| MS2131S | 345f:2133 | Generic MS2131S capture card (`USB3 Video`) | HDMI loop-out, CJC8988 3.5 mm headphone/mic |

Other boards using the same MacroSilicon chip generally work, though board-specific peripherals such as LEDs, buttons, or extra audio codecs may differ.
Check your chip with `ms213x info`, back up SPI flash before flashing, and open an issue to report untested models or board differences.

Documentation lives in [docs/](docs/) and [host/README.md](host/README.md). Licensed under GPL-2.0-only ([LICENSE](LICENSE)).
