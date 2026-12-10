# open-ms213x

Open-source firmware and USB flasher for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S HDMI capture chips.

Back up SPI flash before flashing.

## Status

- [x] MS2130, MS2131, MS2130S, MS2131S USB 3.0/2.0 capture (up to 4K60 / 1440p144 / 1080p240)
- [x] YUY2, MJPEG, S-series NV12/RGB24, V2 Full-RGB CSC, V2 hardware pillarbox/letterbox, deinterlace bypass, HDMI TX loop-out (`MS2131`, `MS2131S`)
- [x] HDMI-to-UAC 48/96 kHz audio, SPDIF/I2S out, UVC XU, `hsdaoh-raw`, V3b OSD splash
- [x] UVC PU controls (`brightness`, `contrast`, `saturation`, `hue`, `sharpness`)
- [x] Live runtime EDID + HPD pulse, HDR10 DRM detection, XRAM telemetry/VSYNC (`ms213x status`, `edid`)
- [x] USB flasher (safe `0xFE` erase), `345f:0001` recovery, volatile `0xA0` config, offline `patch-fw` (`ms213x`, `--osd-png`)
- [ ] 6-channel UAC audio (currently 2ch + master mute)
- [ ] External `CJC8988` analog mic/line-out real-hardware verification
- [ ] HDMI CEC, IR, USB 3.0 LPM (HDCP not planned)

## Build

Deps: `sdcc 4.6.0`, `meson >= 1.1`, `ninja`, `python3`, `cargo`, `edid-decode`, Linux `libudev-dev`.
See [meson_options.txt](meson_options.txt) for firmware variants and options.

```sh
meson setup build && meson compile -C build && meson test -C build
cargo install --path host/crates/ms213x
```

Or compose a single custom firmware image with `-Dchip=ms2130|ms2131|ms2130s|ms2131s`
plus `-Dxu`, `-Dosd` (S-series only), `-Dosd_png=<file>`, `-Dspdif`,
`-Dnosig=colorbar|hold_stream`, `-Draw_bypass=0..3`, and `-Doutput_name=<name>`:

```sh
meson setup build-custom -Dchip=ms2131s -Dxu=true -Dosd=true -Dspdif=true -Dnosig=hold_stream -Dosd_png=splash.png
meson compile -C build-custom && meson test -C build-custom
```

## Usage

Install Linux udev rules for non-root `345f:0001` and Mask ROM access:

```sh
sudo install -Dm644 udev/71-macrosilicon-ms213x.rules /etc/udev/rules.d/71-macrosilicon-ms213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

CLI (`ms213x <cmd> --help` for flags):

```sh
ms213x list && ms213x info
ms213x status --watch 100 --json
ms213x dump -o backup.bin --enter-hid-only --exit-hid-only
ms213x flash --dry-run --verify-backup backup.bin --exit-hid-only
ms213x flash --verify-backup backup.bin --reboot build/firmware/artifacts/ms2131s.bin
```

### Firmware images

| File | Chip | Description |
|---|---|---|
| `ms2130.bin` | MS2130 | Base capture (`345f:2130`, flat V2) |
| `ms2131.bin` | MS2131 | Base capture + HDMI TX loop-out (`345f:2131`, flat V2) |
| `ms2130s.bin` | MS2130S | Base capture + NV12/RGB24 (`345f:2132`, V3a) |
| `ms2131s.bin` | MS2131S | Base capture + HDMI TX + NV12/RGB24 + CJC8988 (`345f:2133`, V3a) |
| `ms2131s-osd.bin` | MS2131S | `ms2131s` + no-signal OSD splash (V3b, patchable via `--osd-png`) |
| `ms2131-xu.bin` | MS2131 | `ms2131` + UVC Extension Unit (`0xA0` config over UVC XU) |
| `ms2131s-xu.bin` | MS2131S | `ms2131s` + UVC Extension Unit (`0xA0` config over UVC XU) |
| `fosdem-ms2130s.bin` | MS2130S | `ms2130s` with `nosig=hold_stream` |
| `fosdem-ms2131s-spdif.bin` | MS2131S | `ms2131s` with `nosig=hold_stream` + SPDIF/I2S output |
| `hsdaoh-raw.bin` | MS2131 | `ms2131` with `raw_bypass=3` (VEHC/1:1 + raw 4:2:2/RGB24) |

### Recovery

- **Parked `345f:0001` / Mask ROM**: `ms213x flash --already-hid-only --force-skip-backup-check --reboot backup.bin`
- **Pin-2 `SO` rescue**: hold SPI NOR pin 2 (`SO`) to `GND` on plug-in -> `534d:2130`/`2131` (non-S) or `345f:0001` (S), release, then flash above.
- **External 3.3V `flashrom`**: disconnect USB first:

```sh
flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -w backup.bin
```

## Hardware notes

See [docs/hardware.md](docs/hardware.md) for chip matrix, USB/SPI hazards, 8051/SDCC limits, and silicon errata.

## License

GPL-2.0-only ([LICENSE](LICENSE)).
