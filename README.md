# open-ms213x

Open-source firmware and USB flasher for MacroSilicon MS2130, MS2131, MS2130S,
and MS2131S HDMI capture chips.

Back up SPI flash before flashing.

## Status

- [x] MS2130, MS2131, MS2130S, MS2131S USB 3.0/2.0 capture (up to 4K60 / 1440p144 / 1080p240)
- [x] YUY2, MJPEG, S-series NV12/RGB24, V2 Full-RGB CSC, V2 hardware pillarbox/letterbox, deinterlace bypass, HDMI TX loop-out (MS2131, MS2131S)
- [x] HDMI-to-UAC 48/96 kHz 2ch and S-series 48 kHz 6ch (5.1) audio, SPDIF output (MS2131 pin 73 verified), UVC Extension Unit, raw 4:2:2/RGB24 bypass, V3b OSD splash
- [x] UVC PU controls (brightness, contrast, saturation, hue, sharpness)
- [x] Live runtime EDID + HPD pulse, HDR10 DRM detection, XRAM telemetry and VSYNC (`ms213x status`, `edid`)
- [x] USB flasher (safe `0xFE` erase), 345f:0001 recovery, volatile `0xA0` config, offline `patch` (`--splash`)
- [ ] External CJC8988 analog mic/line-out real-hardware verification
- [ ] HDMI CEC, IR, USB 3.0 LPM (HDCP not planned)

## Build

Dependencies: SDCC 4.6.0, Meson >= 1.1, Ninja, Python 3, Cargo, `edid-decode`,
and Linux `libudev-dev`. See [meson_options.txt](meson_options.txt) for all
firmware variants and options.

```sh
meson setup build && meson compile -C build && meson test -C build
cargo install --path host/crates/ms213x
```

To build a single custom image, set `-Dchip=ms2130|ms2131|ms2130s|ms2131s`
along with `-Dxu`, `-Dosd` / `-Dsplash=<file>` (S-series only), `-Dspdif`,
`-Duac_6ch` (S-series 5.1 UAC-only + 6ch EDID), `-Dnosig=colorbar|hold_stream`,
`-Draw_bypass=0..3`, and `-Dname=<name>`:

```sh
meson setup build-custom -Dchip=ms2131s -Dxu=true -Dspdif=true -Dnosig=hold_stream -Dsplash=splash.png
meson compile -C build-custom && meson test -C build-custom
```

## Usage

Install the Linux udev rules for non-root access to 345f:0001 and Mask ROM
devices:

```sh
sudo install -Dm644 udev/71-macrosilicon-ms213x.rules /etc/udev/rules.d/71-macrosilicon-ms213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

Run `ms213x <cmd> --help` for full flag details:

```sh
ms213x list && ms213x info
ms213x status -w 100 --json
ms213x dump -o backup.bin --recovery
ms213x flash --dry-run --backup backup.bin --reboot
ms213x flash --backup backup.bin --reboot build/firmware/artifacts/ms2131s.bin
```

### Firmware images

| File | Chip | Description |
|---|---|---|
| `ms2130.bin` | MS2130 | Base capture (345f:2130, flat V2) |
| `ms2131.bin` | MS2131 | Base capture + HDMI TX loop-out (345f:2131, flat V2) |
| `ms2130s.bin` | MS2130S | Base capture + NV12/RGB24 (345f:2132, V3a) |
| `ms2131s.bin` | MS2131S | Base capture + HDMI TX + NV12/RGB24 + CJC8988 (345f:2133, V3a) |
| `ms2130-xu.bin` | MS2130 | `ms2130` + UVC Extension Unit (`0xA0` config over UVC XU) |
| `ms2131-xu.bin` | MS2131 | `ms2131` + UVC Extension Unit (`0xA0` config over UVC XU) |
| `ms2130s-xu.bin` | MS2130S | `ms2130s` + UVC Extension Unit (V3a) |
| `ms2131s-xu.bin` | MS2131S | `ms2131s` + UVC Extension Unit (V3a) |
| `ms2130s-xu-osd.bin` | MS2130S | `ms2130s` + UVC XU + V3b no-signal OSD splash (`--splash`) |
| `ms2131s-xu-osd.bin` | MS2131S | `ms2131s` + UVC XU + V3b no-signal OSD splash (`--splash`) |
| `ms2130s-6ch.bin` | MS2130S | `ms2130s` + 6ch (5.1) UAC-only Alt 1 + 6ch EDID |
| `ms2131s-6ch.bin` | MS2131S | `ms2131s` + 6ch (5.1) UAC-only Alt 1 + 6ch EDID |
| `ms2130s-xu-hold.bin` | MS2130S | `ms2130s` + UVC XU + `nosig=hold_stream` |
| `ms2131-xu-hold.bin` | MS2131 | `ms2131` + UVC XU + `nosig=hold_stream` |
| `ms2131s-xu-osd-spdif-hold.bin` | MS2131S | `ms2131s` + UVC XU + V3b OSD + SPDIF/I2S + `nosig=hold_stream` |
| `ms2130-raw3.bin` | MS2130 | `ms2130` + `raw_bypass=3` (VEHC 1:1 + raw 4:2:2/RGB24) |
| `ms2131-raw3.bin` | MS2131 | `ms2131` + `raw_bypass=3` (VEHC 1:1 + raw 4:2:2/RGB24) |

### Recovery

- **Parked 345f:0001 / Mask ROM**: `ms213x flash --in-recovery --no-backup-check --reboot backup.bin`
- **Pin-2 SO rescue**: Hold SPI NOR pin 2 (SO) to GND while plugging in so the
  chip enumerates as 534d:2130/2131 (non-S) or 345f:0001 (S), release pin 2,
  then run the recovery flash command above.
- **External 3.3V programmer**: Disconnect USB first, then flash with `flashrom`:

```sh
flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -w backup.bin
```

## Documentation

| Document | Scope |
|---|---|
| [docs/hardware.md](docs/hardware.md) | Chip matrix, packages/GPIO, RAM-copy boot, 8051/SDCC memory map, clocks, silicon errata |
| [docs/registers.md](docs/registers.md) | Dual-family SFR, XDATA MMIO, and DWC3 register map |
| [docs/video-pipeline.md](docs/video-pipeline.md) | Video pipeline, CSC/VEHC color contract, V2/V3 scalers, aspect ratio, SDRAM FRC, MJPEG, V3b OSD |
| [docs/audio.md](docs/audio.md) | HDMI ACR, AUPLL, V2/V3 ASRC/mixer, 2ch/6ch UAC, MS2131 pin 73 SPDIF, CJC8988 codec |
| [docs/edid-hdmi.md](docs/edid-hdmi.md) | DWC HDMI RX, Gen3 PHY, deep color, HDR10 DRM, HDMI TX loop-out, live EDID, HW DDC filter |
| [docs/usb-hid-flash.md](docs/usb-hid-flash.md) | DWC3 Windows A/B, UVC/UAC, HID transport/opcodes, `MSCF` config, telemetry, SPI flash layouts |
| [docs/development.md](docs/development.md) | Build presets, banking/ISR hygiene, live `ms213x` debugging, Linux test recipes, triage |

## License

GPL-2.0-only ([LICENSE](LICENSE)).
