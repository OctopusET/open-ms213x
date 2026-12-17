# libre213x Firmware

8051 C firmware for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S HDMI capture chips.

## Build

Dependencies:
- `sdcc` >= 4.6.0 (with `lib/huge`)
- `meson` >= 1.1
- `ninja`
- `python3`

Run from the repository root:

```sh
meson setup build -Dhost=disabled && meson compile -C build && meson test -C build
```

Single custom image (see [../meson_options.txt](../meson_options.txt)):

```sh
meson setup build-custom -Dhost=disabled -Dchip=ms2131s -Dxu=true -Dsplash=splash.png
meson compile -C build-custom && meson test -C build-custom
```

## Targets

Built into `build/artifacts/`:

| Image | Chip | USB ID | Layout | Notes |
|---|---|---|---|---|
| `ms2130.bin` | MS2130 | 345f:2130 | V2 flat | YUY2/MJPEG up to 1440p30 |
| `ms2131.bin` | MS2131 | 345f:2131 | V2 flat | MS2130 + HDMI loop-out, SPDIF, CJC8988 |
| `ms2130s.bin` | MS2130S | 345f:2132 | V3b banked | YUY2/MJPEG/NV12/RGB24, OSD splash |
| `ms2131s.bin` | MS2131S | 345f:2133 | V3b banked | MS2130S + HDMI loop-out, CJC8988, UAC OUT |
| `ms2131s-6ch.bin` | MS2131S | 345f:2133 | V3b banked | 5.1 surround capture, 6ch EDID, loop-out, CJC8988 |
| `ms2131s-hud.bin` | MS2131S | 345f:2133 | V3a banked | No-signal diagnostic HUD, loop-out, CJC8988, UAC OUT |
