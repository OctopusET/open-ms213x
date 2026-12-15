# ms213xtool

Rust host CLI and library for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S HDMI capture devices.
Builds on Linux, macOS, and Windows with Rust only, without Meson or SDCC (Linux requires `libudev` development headers).

## Build and Test

```sh
cargo build --release --manifest-path host/Cargo.toml
cargo test --manifest-path host/Cargo.toml
cargo install --path host
```

Linux non-root access: install `host/udev/71-libre213x.rules` to `/etc/udev/rules.d/71-libre213x.rules` and reload udev.

## Usage

```sh
ms213xtool list
ms213xtool status -w
ms213xtool flash dump backup.bin --recovery
ms213xtool image patch firmware.bin custom.bin -s nosig_mode=hold_stream
ms213xtool flash write --backup backup.bin --reboot custom.bin
```

Commands:

- `list`: list connected MS213x devices and USB ports
- `status`: show device info and live telemetry (`-w` to watch, `--full` for registers)
- `doctor`: run read-only USB, permission, firmware, HDMI, and V4L2/ALSA checks
- `flash dump <OUT>` / `flash write --backup <FILE> --reboot <IMAGE>`: back up or write SPI flash
- `image inspect <FILE>` / `image patch <IN> <OUT> -s KEY=VAL`: inspect or patch `.bin` images offline
- `config get|set|diff|export|import|preset|reset|save|reset-saved`: manage live RAM settings and flash NVS
- `edid read|write|restore|pulse|presets`: read or load temporary RAM EDID and pulse HPD
- `mixer get|set|reset|save`: control MS2131S audio mixer and CJC8988 codec
- `osd status|upload|clear`: manage live SDRAM no-signal banner (S-series V3)
- `pattern [status|off|smpte|checker|ramp|avsync]`: hardware AV test pattern generator (S-series V3)
- `reg read|write`: read or write raw chip XDATA, IDATA, or SFR registers (`write` is dry-run unless `--apply`)

Run `ms213xtool <cmd> --help` for options (`--port`, `--serial`, `--index`, `--json`), or see [../README.md](../README.md).
