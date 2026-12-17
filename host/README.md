# ms213xtool

Rust CLI and library for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S HDMI capture devices.

## Build

Requires Rust (`cargo`), plus `libudev` development headers on Linux:

```sh
cargo build --release --manifest-path host/Cargo.toml
cargo test --manifest-path host/Cargo.toml
cargo install --path host
```

Linux non-root udev rule:

```sh
sudo install -Dm644 host/udev/71-libre213x.rules /etc/udev/rules.d/71-libre213x.rules && sudo udevadm control --reload && sudo udevadm trigger
```

## Usage

```sh
ms213xtool status -w
ms213xtool flash dump backup.bin --recovery
ms213xtool image patch firmware.bin custom.bin -s nosig_mode=hold_stream
ms213xtool flash write --backup backup.bin --reboot custom.bin
ms213xtool config set nosig_mode hold_stream && ms213xtool config save
```

Run `ms213xtool --help` or `ms213xtool <cmd> --help` for all commands (`list`, `doctor`, `image inspect`, `edid`, `mixer`, `osd`, `pattern`, `reg read/write`) and selector flags (`--port`, `--serial`, `--index`, `--json`).
