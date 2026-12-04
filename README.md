# open-ms213x

Open-source firmware and USB flasher for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S HDMI capture chips.

Always dump SPI NOR flash before writing; keep a 3.3V SPI programmer as fallback.

## Status

- [x] MS2130, MS2131, MS2130S, MS2131S USB 3.0/2.0 capture (up to 4K60 / 1440p144 / 1080p240)
- [x] YUY2, MJPEG, S-series NV12/RGB24, HDMI TX loop-out (`MS2131`, `MS2131S`)
- [x] HDMI-to-UAC 48/96 kHz audio, SPDIF/I2S out, UVC XU, `hsdaoh-raw`, V3b OSD splash
- [x] USB flasher, `345f:0001` recovery, volatile `0xA0` config, offline `patch-fw` (`ms213x`)
- [ ] UAC volume (`FU_VOLUME`) and 6-channel audio (currently 2ch + master mute)
- [ ] Extra UVC PU controls (`sharpness`, `gamma`, `gain`, `white_balance`), still capture
- [ ] External `CJC8988` analog mic/line-out real-hardware verification
- [ ] Custom PNG-to-OSD logo patching in `ms213x patch-fw`
- [ ] HDMI CEC, IR, USB 3.0 LPM (HDCP not planned)

## Build

Deps: `sdcc 4.6.0`, `meson >= 1.1`, `ninja`, `python3`, `cargo`, `edid-decode`, Linux `libudev-dev`.
See [meson_options.txt](meson_options.txt) for firmware variants and options.

```sh
meson setup build && meson compile -C build && meson test -C build
cargo install --path host/crates/ms213x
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
ms213x dump -o backup.bin --enter-hid-only --exit-hid-only
ms213x flash --dry-run --verify-backup backup.bin --exit-hid-only
ms213x flash --verify-backup backup.bin --reboot build/firmware/artifacts/ms2131s.bin
```

### Recovery

- **Parked `345f:0001` / Mask ROM**: `ms213x flash --already-hid-only --force-skip-backup-check --reboot backup.bin`
- **Pin-2 `SO` rescue**: hold SPI NOR pin 2 (`SO`) to `GND` on plug-in -> `534d:2130`/`2131` (non-S) or `345f:0001` (S), release, then flash above.
- **External 3.3V `flashrom`**: cut USB VBUS first, 3.3V only (never 5V CH341A):

```sh
flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -w backup.bin
```

### Live Linux check

```sh
v4l2-compliance -d /dev/videoX
ffmpeg -f v4l2 -input_format mjpeg -video_size 1920x1080 -i /dev/videoX -frames:v 30 -f null -
arecord -D plughw:CARD=MS213x,DEV=0 -f S16_LE -c 2 -r 48000 -d 3 -t raw /dev/null
```

## Hardware notes

See [docs/hardware.md](docs/hardware.md) for chip matrix, USB/SPI hazards, 8051/SDCC limits, and silicon errata.

## License

GPL-2.0-only ([LICENSE](LICENSE)).
