# open-ms213x

Open-source 8051 firmware and host CLI (`ms213x`) for MacroSilicon MS2130,
MS2131, MS2130S, and MS2131S HDMI capture devices.

> [!WARNING]
> Back up SPI flash before flashing; flashing is at your own risk and may brick
> hardware. Independent project, unaffiliated with MacroSilicon (USB VID
> `0x345F` kept for compatibility only), provided as-is without warranty.

## Build

Dependencies:
- Firmware: `sdcc` (4.6.0), `meson` (>= 1.1), `ninja`, `python3`
- Host CLI and emulator tests: `cargo`, `libudev`

```sh
meson setup build && meson compile -C build && meson test -C build
cargo install --path host/crates/ms213x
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

| Image | Chip | USB ID | Flash | Features |
|---|---|---|---|---|
| `ms2130.bin` | MS2130 | 345f:2130 | V2 | YUY2/MJPEG (up to 2560x1440@30), UVC XU, runtime config/EDID/nosig, SPI UID, NVS, cold reset |
| `ms2131.bin` | MS2131 | 345f:2131 | V2 | YUY2/MJPEG (up to 2560x1440@30), HDMI TX, SPDIF, UVC XU, runtime config/EDID/nosig, SPI UID, NVS, cold reset |
| `ms2130s.bin` | MS2130S | 345f:2132 | V3b | YUY2, MJPEG, NV12, RGB24, UVC XU, V3b OSD splash, testgen, live OSD, NVS |
| `ms2131s.bin` | MS2131S | 345f:2133 | V3b | YUY2, MJPEG, NV12, RGB24, HDMI TX, SPDIF, UVC XU, V3b OSD splash, UAC OUT (CJC8988), mixer, testgen, live OSD, NVS |
| `ms2131s-6ch.bin` | MS2131S | 345f:2133 | V3b | 5.1 surround UAC IN + 6ch EDID, UVC XU, V3b OSD splash, HDMI TX, CJC8988, NVS |
| `ms2131s-hud.bin` | MS2131S | 345f:2133 | V3a | No-signal diagnostic HUD overlay, UVC XU, UAC OUT (CJC8988), HDMI TX, mixer, testgen, NVS |

## Usage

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

Live configuration on open firmware (volatile in RAM by default; `--save` persists
via 2-sector ping-pong SPI NVS; `--reset-saved` clears NVS and restores factory defaults):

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

Other commands: `ms213x info`, `doctor`, `inspect <fw.bin>`, `read`, `write`
(`ms213x <cmd> --help` for options; `--port`, `--serial`, `--index`, `--json`).

Recovery from `345f:0001` / Mask ROM (hold SPI NOR pin 2 to GND while plugging
in if unbootable, or pass `--wait-replug`):

```sh
ms213x flash --in-recovery --no-backup-check --reboot backup.bin
ms213x flash --wait-replug --no-backup-check --reboot backup.bin
```

External SPI programmer (USB disconnected; 3.3 V only; never use 5 V logic):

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

Other boards using the same MacroSilicon chip generally work, though board-specific peripherals (LEDs, buttons, extra audio jacks or codecs) may differ. Check your chip with `ms213x info`, back up SPI flash before flashing, and open an issue to report untested models or board differences.

Documentation lives in [docs/](docs/). Licensed under GPL-2.0-only ([LICENSE](LICENSE)).
