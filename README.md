# open-ms213x

Open-source firmware and USB flasher for MacroSilicon MS2130, MS2131, MS2130S,
and MS2131S HDMI capture chips. Back up SPI flash before flashing.

## Status

- [x] USB 3.0/2.0 capture on MS2130, MS2131, MS2130S, MS2131S (up to 4K60, 1440p144, 1080p240)
- [x] Video: YUY2, MJPEG, S-series NV12/RGB24, V2 Full-RGB CSC, V2 HW aspect ratio, deinterlace bypass, HDMI TX loop-out (MS2131/MS2131S), raw bypass, V3b OSD splash
- [x] Audio: HDMI-to-UAC 48/96 kHz 2ch, S-series 48 kHz 16/24-bit 6ch (5.1), SPDIF output (MS2131 pin 73 verified)
- [x] Controls: UVC PU, UVC Extension Unit, live EDID + presets + HPD pulse, HDR10 DRM detection, live telemetry (`ms213x status`, `doctor`, `edid`)
- [x] Tooling: USB flasher (safe `0xFE` erase), 345f:0001 recovery, S-series automatic Mask ROM cold reboot (`--reboot`), volatile `0xA0` config, offline `patch` (`--splash`)
- [x] External CJC8988 analog mic/line-out real-hardware verification
- [ ] HDMI CEC, IR, USB 3.0 LPM (HDCP not planned)

## Build

Requires SDCC 4.6.0, Meson >= 1.1, Ninja, and Python 3 (stdlib only) for
firmware builds; Cargo and Linux `libudev-dev` for the Rust host CLI and
emulator tests; optional `edid-decode` for EDID conformity checks.

```sh
meson setup build && meson compile -C build && meson test -C build
cargo install --path host/crates/ms213x
```

For firmware-only builds with zero Rust/Cargo dependencies:

```sh
meson setup build-fw -Dhost=disabled && meson compile -C build-fw && meson test -C build-fw
```

### Custom image

Set `-Dchip` to build a single custom image instead of all presets (see
[meson_options.txt](meson_options.txt)):

| Option | Values | Effect |
|---|---|---|
| `-Dchip` | `ms2130`, `ms2131`, `ms2130s`, `ms2131s` | Target chip (single-image mode) |
| `-Dxu` | `true`, `false` | UVC Extension Unit (`0xA0` over UVC) |
| `-Dosd` | `true`, `false` | V3b no-signal OSD splash (S-series only) |
| `-Dsplash` | `<file>` | PNG/JPEG splash (implies `-Dosd=true`, S-series only) |
| `-Dspdif` | `true`, `false` | SPDIF/I2S on at boot (MS2131/MS2131S only) |
| `-Duac_6ch` | `true`, `false` | 6ch-only UAC Alt 1 (composite UVC+UAC+HID) + 6ch EDID (S-series only) |
| `-Duac_6ch_24bit` | `true`, `false` | 48 kHz 24-bit 6ch UAC Alt 1 (implies `-Duac_6ch=true`, S-series only) |
| `-Dnosig` | `colorbar`, `hold_stream`, `hud` | No-signal behavior (`hud` is S-series only) |
| `-Draw_bypass` | `0..3` | Raw 4:2:2/RGB24 bypass (`3` for `hsdaoh`) |
| `-Dname` | `<basename>` | Output filename override |

```sh
meson setup build-custom -Dchip=ms2131s -Dxu=true -Dspdif=true \
  -Dnosig=hold_stream -Dsplash=splash.png
meson compile -C build-custom && meson test -C build-custom
```

## Usage

Install udev rules for non-root Linux access (including 345f:0001 and Mask ROM):

```sh
sudo install -Dm644 udev/71-macrosilicon-ms213x.rules /etc/udev/rules.d/71-macrosilicon-ms213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

Run `ms213x <cmd> --help` for full flags:

```sh
ms213x list && ms213x info && ms213x doctor
ms213x status -w 100 --json
ms213x edid presets
ms213x dump -o backup.bin --recovery
ms213x flash --dry-run --backup backup.bin --reboot
ms213x flash --backup backup.bin --reboot build/firmware/artifacts/ms2131s.bin
```

On S-series open firmware advertising `MS_CAP2_COLD_RESET` (`0xA0 0x06`),
`--reboot` automatically triggers an atomic Mask ROM cold reset after SHA-256
verification (~1.2 s SPI reload, no USB replug needed). On V2, stock, or older
open firmware, `--reboot` exits recovery softly and prompts for a USB replug.

### Firmware images

| Chip | USB ID | Flash | Base features | Images (`.bin`) |
|---|---|---|---|---|
| MS2130 | 345f:2130 | V2 | YUY2, MJPEG | `ms2130`, `-xu`, `-raw3` |
| MS2131 | 345f:2131 | V2 | YUY2, MJPEG, HDMI TX, SPDIF | `ms2131`, `-xu`, `-xu-hold`, `-raw3` |
| MS2130S | 345f:2132 | V3 | YUY2, MJPEG, NV12, RGB24 | `ms2130s`, `-xu`, `-xu-osd`, `-xu-hold`, `-6ch` |
| MS2131S | 345f:2133 | V3 | YUY2, MJPEG, NV12, RGB24, HDMI TX, CJC8988, SPDIF | `ms2131s`, `-xu`, `-xu-osd`, `-xu-osd-spdif-hold`, `-6ch`, `-6ch24`, `-hud` |

Suffixes:

- `-xu`: UVC Extension Unit (`0xA0` config over UVC)
- `-osd`: V3b no-signal splash (customizable via `ms213x patch --splash`)
- `-hud`: S-series no-signal status HUD overlay
- `-spdif`: SPDIF/I2S on at boot (MS2131/MS2131S images always support runtime toggle)
- `-hold`: hold stream on signal loss instead of colorbars
- `-6ch`: 6ch-only UAC Alt 1 (composite UVC+UAC+HID) + 6ch EDID
- `-6ch24`: 48 kHz 24-bit 6ch UAC Alt 1 + 6ch EDID
- `-raw3`: `raw_bypass=3` (raw 4:2:2/RGB24 for `hsdaoh`)

### Recovery

- **Parked 345f:0001 / Mask ROM**: `ms213x flash --in-recovery --no-backup-check --reboot backup.bin`
- **Pin-2 SO rescue**: Hold SPI NOR pin 2 (SO) to GND while plugging in so the
  chip enumerates as 534d:2130/2131 (non-S) or 345f:0001 (S), release pin 2,
  then run the recovery command above.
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
