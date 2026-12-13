# open-ms213x

Open-source firmware and host CLI (`ms213x`) for MacroSilicon MS2130, MS2131,
MS2130S, and MS2131S HDMI capture devices. Always back up SPI flash before flashing.

## Build

Firmware builds require SDCC 4.6.0, Meson >= 1.1, Ninja, and Python 3.
The host CLI and emulator tests also require Cargo and `libudev`.

```sh
meson setup build && meson compile -C build && meson test -C build
cargo install --path host/crates/ms213x
```

Firmware-only build (no Rust/Cargo):

```sh
meson setup build-fw -Dhost=disabled && meson compile -C build-fw && meson test -C build-fw
```

Single custom image (compose any chip/feature combination with `-Dchip=...`; see [meson_options.txt](meson_options.txt)):

```sh
meson setup build-custom -Dchip=ms2131s -Dxu=true -Dsplash=splash.png
meson compile -C build-custom && meson test -C build-custom
```

### Firmware Presets

Default builds and releases produce 6 images in `build/firmware/artifacts/`:

| Image | Chip | USB ID | Flash | Highlights |
|---|---|---|---|---|
| `ms2130.bin` | MS2130 | 345f:2130 | V2 | YUY2, MJPEG, UVC XU, runtime config/EDID/nosig, boot-loop guard |
| `ms2131.bin` | MS2131 | 345f:2131 | V2 | YUY2, MJPEG, HDMI TX loop-out, SPDIF, UVC XU, runtime config/EDID/nosig |
| `ms2130s.bin` | MS2130S | 345f:2132 | V3b | YUY2, MJPEG, NV12, RGB24, UVC XU, V3b OSD splash, testgen, live OSD |
| `ms2131s.bin` | MS2131S | 345f:2133 | V3b | Flagship all-in-one: HDMI TX, SPDIF, UVC XU, V3b OSD splash, UAC OUT (CJC8988 DAC), mixer, testgen, live OSD |
| `ms2131s-6ch.bin` | MS2131S | 345f:2133 | V3b | 5.1 surround UAC IN descriptor + 6ch EDID, UVC XU, V3b OSD splash, HDMI TX, CJC8988 |
| `ms2131s-hud.bin` | MS2131S | 345f:2133 | V3a | Live no-signal diagnostic HUD overlay, UVC XU, UAC OUT (CJC8988 DAC), HDMI TX, mixer, testgen |

Need a different combination (for example `-Duac_6ch_24bit=true`, `-Dnosig=hold_stream`, `-Dspdif=true`, or `-Draw_bypass=3`)? Use `ms213x patch` for runtime-configurable defaults or build a single custom image with `-Dchip=<chip>`.

## Usage

Install udev rules for non-root Linux access:

```sh
sudo install -Dm644 udev/71-macrosilicon-ms213x.rules /etc/udev/rules.d/71-macrosilicon-ms213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

### Commands

| Category | Command | Purpose |
|---|---|---|
| Inspect / Monitor | `ms213x list` / `info` | List attached devices or show chip, firmware, and capabilities |
| | `ms213x status [-w]` | Live HDMI input, output format, audio rate, and fps (`-w` watches) |
| | `ms213x doctor` | Full read-only check (USB speed, permissions, firmware, HDMI, V4L2/ALSA) |
| | `ms213x inspect <fw.bin>` | Inspect an offline `.bin` image (target, checksums, defaults, EDID, splash) |
| Temporary (RAM) | `ms213x config <get\|set\|preset\|diff\|export\|import\|reset>` | Change open-firmware settings live in RAM (resets on unplug) |
| | `ms213x edid [read\|presets\|write\|restore\|pulse]` | Read, test, or restore HDMI EDID and pulse HPD in RAM |
| | `ms213x mixer [get\|set\|reset]` | Control MS2131S audio mixer and CJC8988 mic/headphone codec in RAM |
| | `ms213x testgen [status\|off\|smpte\|checker\|ramp\|avsync]` | Run S-series hardware AV test patterns or flash+beep A/V sync |
| | `ms213x osd [status\|upload\|clear]` | Swap live SDRAM no-signal OSD banner without SPI flash wear |
| Permanent / Flash | `ms213x patch <in.bin> -o <out.bin> ...` | Bake permanent defaults, EDID, splash logo, or USB names offline |
| | `ms213x dump -o <backup.bin> --recovery` | Back up SPI flash to a `.bin` file (read-only) |
| | `ms213x flash --backup <bak.bin> --reboot <fw.bin>` | Flash `.bin` to SPI flash with backup check and SHA-256 verify |
| Debug | `ms213x read` / `write` | Low-level raw chip register access (`write` is dry-run without `--apply`) |

Run `ms213x <command> --help` for full options and valid setting keys. Pass `--port`,
`--serial`, or `--index` when multiple devices are attached, or `--json` for JSON output.

### Examples

Inspect and monitor:

```sh
ms213x list
ms213x doctor
ms213x status -w
```

Test settings or EDID temporarily in RAM (open firmware; resets on unplug):

```sh
ms213x config get
ms213x config set nosig_mode hold_stream
ms213x config preset hsdaoh
ms213x edid presets
ms213x edid write --preset 1080p60-2ch
ms213x mixer set capture mix
ms213x testgen smpte
ms213x osd upload brb.png --dither
ms213x config reset
```

Back up, customize defaults permanently offline, and flash (images in `build/firmware/artifacts/`):

```sh
ms213x dump -o backup.bin --recovery
ms213x patch build/firmware/artifacts/ms2131s.bin -o custom.bin \
  --nosig hold_stream --edid-preset 1080p60-2ch
ms213x flash --backup backup.bin --reboot custom.bin
```

### Recovery

From recovery mode (`345f:0001` or Mask ROM; hold SPI NOR pin 2 to GND while
plugging in if unbootable, then release, or pass `--wait-replug` to catch a
replugged device automatically):

```sh
ms213x flash --in-recovery --no-backup-check --reboot backup.bin
ms213x flash --wait-replug --no-backup-check --reboot backup.bin
```

With an external 3.3 V SPI programmer (USB disconnected):

```sh
flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -w backup.bin
```

## Documentation

See [docs/](docs/) for hardware, register, video, audio, HDMI/EDID, USB/HID,
and development notes.

## License

GPL-2.0-only ([LICENSE](LICENSE)).
