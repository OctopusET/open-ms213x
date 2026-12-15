# libre213x Firmware

Open-source 8051 firmware for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S USB 3.0 HDMI capture chips.

## Build

Requires `sdcc` (4.6.0 with `lib/huge`), `meson` (>= 1.1), `ninja`, and `python3`.

```sh
meson setup build -Dhost=disabled && meson compile -C build && meson test -C build
```

Single custom image (see [../meson_options.txt](../meson_options.txt)):

```sh
meson setup build-custom -Dhost=disabled -Dchip=ms2131s -Dxu=true -Dsplash=splash.png
meson compile -C build-custom && meson test -C build-custom
```

## Outputs

Default builds produce 6 images in `build/artifacts/`:

- `ms2130.bin`: MS2130 (`345f:2130`, V2 flat)
- `ms2131.bin`: MS2131 (`345f:2131`, V2 flat, HDMI loop-out, SPDIF)
- `ms2130s.bin`: MS2130S (`345f:2132`, V3b banked with OSD splash)
- `ms2131s.bin`: MS2131S (`345f:2133`, V3b banked with OSD splash, HDMI loop-out, CJC8988 codec, UAC OUT)
- `ms2131s-6ch.bin`: MS2131S (`345f:2133`, V3b banked, 5.1 surround capture and 6ch EDID)
- `ms2131s-hud.bin`: MS2131S (`345f:2133`, V3a banked, no-signal diagnostic HUD)

See [../README.md](../README.md) for flashing instructions and [../docs/](../docs/) for hardware and register documentation.
