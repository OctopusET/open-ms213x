# ms213x Host CLI

Cross-platform Rust host CLI and libraries for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S HDMI capture devices.
Builds on Linux, macOS, and Windows with Rust only, without Meson or SDCC (Linux requires `libudev` headers).

## Build and Test
```sh
cargo build --release --manifest-path host/Cargo.toml --bin ms213x
cargo test --manifest-path host/Cargo.toml --workspace
```

## Usage
```sh
ms213x list
ms213x status -w
ms213x dump -o backup.bin --recovery
ms213x flash --backup backup.bin --reboot firmware.bin
```

Run `ms213x --help` or see [../README.md](../README.md) for config, EDID, mixer, OSD, and recovery commands.
