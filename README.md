# libre213x

Open-source 8051 firmware and host CLI (`ms213xtool`) for MacroSilicon MS2130,
MS2131, MS2130S, and MS2131S HDMI capture devices.

- WebHID flasher, live config, audio mixer, and offline patcher: [https://libre213x.org](https://libre213x.org)
- Source: [https://github.com/libre213x/libre213x](https://github.com/libre213x/libre213x)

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
- Cross-platform host CLI (`ms213xtool`) for Linux, macOS, and Windows, plus WebHID tools at [libre213x.org](https://libre213x.org).

| MS2131S Mode (1080p) | Mean dE76 | Max RGB Err | 1px R/G Mod | Overshoot | Notes |
|---|---:|---:|---:|---:|---|
| Stock RGB24 60 fps | 3.32 | 29.0 | 68.0% | +22.9% / -22.3% | Edge ringing |
| Stock RGB24 30 fps | 3.32 | - | 0.0% | - | 720p internal cap |
| Stock YUY2/NV12 60 fps | 0.68 | 3.5 | - | +22.3% / -22.3% | Edge ringing |
| libre213x RGB24 60 fps | 0.00 | 0.0 | 100.0% | 0.0% | Zero-framebuffer bypass |
| libre213x YUY2/NV12 60 fps | 0.34 | 1.9 | - | 0.0% | Neutral color |

![MS2131S color comparison](docs/color_comparison_ms2131s.png)

## Build

### Host CLI

Builds on Linux, macOS, and Windows with Rust (`cargo`) only, without Meson or SDCC.
Linux requires `libudev` development headers.

```sh
cargo build --release --manifest-path host/Cargo.toml
cargo install --path host
```

### Firmware and Tests

Dependencies: `sdcc` (>= 4.6.0 with `lib/huge`), `meson` (>= 1.1), `ninja`, `python3`, plus `cargo` and `libudev` for host and emulator tests.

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
| `ms2130.bin` | MS2130 | 345f:2130 | YUY2/MJPEG up to 2560x1440@30, UVC controls, live config/EDID, persistent NVS, reflash without unplugging |
| `ms2131.bin` | MS2131 | 345f:2131 | Same as `ms2130.bin` plus HDMI loop-out, SPDIF, and external CJC8988 3.5 mm codec |
| `ms2130s.bin` | MS2130S | 345f:2132 | YUY2, MJPEG, NV12, RGB24, no-signal splash, test patterns, live OSD, persistent NVS, reflash without unplugging |
| `ms2131s.bin` | MS2131S | 345f:2133 | Same as `ms2130s.bin` plus HDMI loop-out, SPDIF, CJC8988 3.5 mm codec, audio mixer, UAC OUT |
| `ms2131s-6ch.bin` | MS2131S | 345f:2133 | 5.1 surround 16-bit audio capture and 6ch EDID, HDMI loop-out, splash, CJC8988 codec |
| `ms2131s-hud.bin` | MS2131S | 345f:2133 | No-signal diagnostic HUD overlay, HDMI loop-out, CJC8988 codec, audio mixer, UAC OUT, test patterns |

## Usage

Flash release images at [https://libre213x.org](https://libre213x.org) (WebHID) or with `ms213xtool`.

Install udev rules for non-root Linux access:

```sh
sudo install -Dm644 host/udev/71-libre213x.rules /etc/udev/rules.d/71-libre213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

Back up SPI flash, optionally patch defaults offline, and flash:

```sh
ms213xtool list
ms213xtool status -w
ms213xtool flash dump backup.bin --recovery
ms213xtool image patch build/artifacts/ms2131s.bin custom.bin -s nosig_mode=hold_stream --edid-preset 1080p60-2ch
ms213xtool flash write --backup backup.bin --reboot custom.bin
```

Live settings on open firmware take effect in RAM and reset on unplug.
Run `config save` (or `mixer save`) to persist them in flash, or `config reset-saved` to clear saved settings and restore factory defaults:

```sh
ms213xtool config get
ms213xtool config set nosig_mode hold_stream
ms213xtool config save
ms213xtool config reset-saved
ms213xtool edid write --preset 1080p60-2ch
ms213xtool mixer set capture mix
ms213xtool pattern smpte
ms213xtool osd upload brb.png --dither
```

Other commands: `doctor`, `image inspect <FILE>`, `config reset`, `edid read/restore/pulse/presets`, `mixer get/reset/save`, `osd status/clear`, and `reg read/write`.
Run `ms213xtool <cmd> --help` for options including `--port`, `--serial`, `--index`, and `--json`.

Recovery from `345f:0001` or Mask ROM (hold SPI NOR pin 2 to GND while plugging
in if unbootable, or pass `--wait-replug`):

```sh
ms213xtool flash write --in-recovery --no-backup-check --reboot backup.bin
ms213xtool flash write --wait-replug --no-backup-check --reboot backup.bin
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

Other boards using the same chip generally work, though peripherals such as LEDs, buttons, or codecs may differ.
Check your chip with `ms213xtool status` and open an issue to report untested models or board differences.

## Layout

- `firmware/`: 8051 C firmware and descriptor tables ([firmware/README.md](firmware/README.md))
- `host/`: `ms213xtool` Rust CLI, library, and Linux udev rules ([host/README.md](host/README.md))
- `tests/`: 8051 emulator harness, static checker tests, and hardware test suite ([tests/hw/README.md](tests/hw/README.md))
- `tools/`: image builder, descriptor generator, and static analysis scripts
- `web/`: static WebHID flasher, live config, and offline patcher for [libre213x.org](https://libre213x.org)
- `docs/`: hardware, register, video, audio, EDID, USB/HID, and development docs ([docs/](docs/))

Licensed under GPL-2.0-only ([LICENSE](LICENSE)).
