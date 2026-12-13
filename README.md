# open-ms213x

Open-source firmware and USB flasher for MacroSilicon MS2130, MS2131, MS2130S,
and MS2131S HDMI capture chips. Back up SPI flash before flashing.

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

Single custom image (see [meson_options.txt](meson_options.txt)):

```sh
meson setup build-custom -Dchip=ms2131s -Dxu=true -Dsplash=splash.png
meson compile -C build-custom && meson test -C build-custom
```

## Usage

Install udev rules for non-root Linux access:

```sh
sudo install -Dm644 udev/71-macrosilicon-ms213x.rules /etc/udev/rules.d/71-macrosilicon-ms213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

Inspect, back up, and flash (images are in `build/firmware/artifacts/`):

```sh
ms213x list
ms213x info
ms213x doctor
ms213x status -w 100
ms213x dump -o backup.bin --recovery
ms213x flash --backup backup.bin --reboot build/firmware/artifacts/ms2131s.bin
```

### Recovery

From recovery mode (`345f:0001` or Mask ROM; hold SPI NOR pin 2 to GND while
plugging in if unbootable, then release):

```sh
ms213x flash --in-recovery --no-backup-check --reboot backup.bin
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
