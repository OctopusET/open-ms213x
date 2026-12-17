# libre213x

Open-source firmware and CLI (`ms213xtool`) for MacroSilicon MS213x HDMI capture cards (MS2130, MS2131, MS2130S, MS2131S).

Browser flasher, config, and patcher: https://libre213x.org

Back up SPI flash before flashing. Flashing is at your own risk and may brick hardware.
Independent project unaffiliated with MacroSilicon (USB VID `0x345F` kept for compatibility), provided as-is without warranty.

## vs Stock Firmware

- Bit-exact 1080p60 RGB24 capture on S-series chips via zero-framebuffer bypass.
- Neutral color with sharpness off by default across YUY2, NV12, and MJPEG.
- Live config, EDID, audio mixer, and splash updates over USB with optional flash save.
- Reflash without unplugging, verified backup check before erase, and sector-only writes.

![MS2131S Capture Comparison](docs/comparison.png)

| MS2131S Mode (1080p) | Mean dE76 | Max RGB Err | 1px R/G Mod | Overshoot | Notes |
|---|---:|---:|---:|---:|---|
| HDMI Reference (source) | 0.00 | 0.0 | 100.0% | 0.0% | Original 1080p60 RGB |
| Stock RGB24 60 fps | 3.32 | 29.0 | 68.0% | +22.9% / -22.3% | Color error + edge ringing |
| Stock RGB24 30 fps | 3.32 | 29.0 | 0.0% | +4.0% / -6.3% | 720p internal cap |
| Stock YUY2/NV12 60 fps | 0.68 | 3.5 | 0.0% | +22.3% / -22.3% | Edge ringing |
| libre213x RGB24 60 fps | 0.00 | 0.0 | 100.0% | 0.0% | Bit-exact bypass |
| libre213x YUY2/NV12 60 fps | 0.34 | 1.9 | 0.0% | 0.0% | Neutral color, 0% ringing |

## Build

Host CLI (`cargo` on Linux, macOS, and Windows, plus `libudev` headers on Linux):

```sh
cargo build --release --manifest-path host/Cargo.toml
cargo install --path host
```

Firmware and tests (`sdcc` >= 4.6.0 with `lib/huge`, `meson` >= 1.1, `ninja`, `python3`):

```sh
meson setup build && meson compile -C build && meson test -C build
meson setup build-fw -Dhost=disabled && meson compile -C build-fw && meson test -C build-fw
```

Outputs are written to `build/artifacts/`. See [firmware/README.md](firmware/README.md) for targets and [meson_options.txt](meson_options.txt) for custom build options.

## Usage

Install Linux udev rules for non-root access:

```sh
sudo install -Dm644 host/udev/71-libre213x.rules /etc/udev/rules.d/71-libre213x.rules && sudo udevadm control --reload && sudo udevadm trigger
```

Back up SPI flash, optionally patch defaults offline, and flash:

```sh
ms213xtool status -w
ms213xtool flash dump backup.bin --recovery
ms213xtool image inspect build/artifacts/ms2131s.bin
ms213xtool image patch build/artifacts/ms2131s.bin custom.bin -s nosig_mode=hold_stream --edid-preset 1080p60-2ch
ms213xtool flash write --backup backup.bin --reboot custom.bin
```

Live RAM controls on open firmware (persist to flash with `config save` or `mixer save`):

```sh
ms213xtool config set nosig_mode hold_stream
ms213xtool config save
ms213xtool mixer set capture mix
ms213xtool mixer save
ms213xtool pattern smpte
ms213xtool reg read xdata 0xFF00 4
```

Recovery from `345f:0001` or Mask ROM (hold SPI NOR pin 2 to GND while plugging in if unbootable):

```sh
ms213xtool flash write --in-recovery --no-backup-check --reboot backup.bin
```

Run `ms213xtool --help` or `ms213xtool <cmd> --help` for full options (`edid`, `osd`, `reg read/write`, `--port`, `--serial`, `--json`).

## Docs

- [firmware/README.md](firmware/README.md): firmware targets and custom builds
- [host/README.md](host/README.md): `ms213xtool` CLI
- [tests/hw/README.md](tests/hw/README.md): Linux hardware test suite
- [docs/](docs/): hardware, register, video, audio, EDID, and USB/HID docs

## License

GPL-2.0-only ([LICENSE](LICENSE)).
