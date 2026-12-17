# libre213x

Open-source firmware and CLI (`ms213xtool`) for MacroSilicon MS213x HDMI capture cards (MS2130, MS2131, MS2130S, MS2131S).

Browser flasher, config, and patcher: https://libre213x.org

Back up SPI flash before flashing. Flashing is at your own risk and may brick hardware.
Independent project unaffiliated with MacroSilicon (USB VID `0x345F` kept for compatibility), provided as-is without warranty.

## vs Stock Firmware

- **Bit-exact 1080p60 RGB24** on S-series via zero-framebuffer bypass (stock distorts color, adds ringing, and caps 30 fps RGB24 internally at 720p).
- **Neutral YUY2, NV12, and MJPEG** with sharpness off by default and working UVC brightness, contrast, hue, and saturation controls.
- **Configurable no-signal handling**: color bars, black frame, hold last stream, custom flash OSD splash, or diagnostic HUD.
- **Audio routing and 5.1**: live CJC8988 mixer (HDMI, mic, mix), UAC audio output on MS2131S, plus optional 5.1 surround (`ms2131s-6ch`) and SPDIF output.
- **EDID passthrough and presets**: automatic 340 MHz sink EDID filtering on loop-out boards, built-in KVM/BIOS (`720x400@70`) and 1440p30 modes, and live or offline EDID overrides.
- **Live USB control and safe flashing**: change settings without reflashing, save to flash on demand, and reflash without unplugging using verified backups and sector-only writes.

1920x1080p60 Full-Range RGB input on MS2131S (4x nearest-neighbor crops, YUY2 decoded as Full-Range BT.709):

<table>
<thead>
<tr>
<th align="left">Test</th>
<th align="center">HDMI Ref</th>
<th align="center">Stock RGB24</th>
<th align="center">libre213x RGB24</th>
<th align="center">Stock YUY2</th>
<th align="center">libre213x YUY2</th>
</tr>
</thead>
<tbody>
<tr>
<td align="left" valign="top"><b>Color bars</b><br><sub>top: ref<br>bot: cap</sub></td>
<td align="center" valign="top"><img src="docs/img/bars_ref.png" width="124" alt="HDMI Ref color bars"><br><sub>dE76 0.00</sub></td>
<td align="center" valign="top"><img src="docs/img/bars_stock_rgb.png" width="124" alt="Stock RGB24 color bars"><br><sub>dE76 3.32</sub></td>
<td align="center" valign="top"><img src="docs/img/bars_libre_rgb.png" width="124" alt="libre213x RGB24 color bars"><br><sub>dE76 0.00</sub></td>
<td align="center" valign="top"><img src="docs/img/bars_stock_yuy2.png" width="124" alt="Stock YUY2 color bars"><br><sub>dE76 0.68</sub></td>
<td align="center" valign="top"><img src="docs/img/bars_libre_yuy2.png" width="124" alt="libre213x YUY2 color bars"><br><sub>dE76 0.34</sub></td>
</tr>
<tr>
<td align="left" valign="top"><b>Edge step</b><br><sub>40 -&gt; 215</sub></td>
<td align="center" valign="top"><img src="docs/img/edge_ref.png" width="124" alt="HDMI Ref edge step"><br><sub>0.0%</sub></td>
<td align="center" valign="top"><img src="docs/img/edge_stock_rgb.png" width="124" alt="Stock RGB24 edge step"><br><sub>+22.9% / -22.3%</sub></td>
<td align="center" valign="top"><img src="docs/img/edge_libre_rgb.png" width="124" alt="libre213x RGB24 edge step"><br><sub>0.0%</sub></td>
<td align="center" valign="top"><img src="docs/img/edge_stock_yuy2.png" width="124" alt="Stock YUY2 edge step"><br><sub>+22.3% / -22.3%</sub></td>
<td align="center" valign="top"><img src="docs/img/edge_libre_yuy2.png" width="124" alt="libre213x YUY2 edge step"><br><sub>0.0%</sub></td>
</tr>
<tr>
<td align="left" valign="top"><b>1px text</b><br><sub>4x zoom</sub></td>
<td align="center" valign="top"><img src="docs/img/text_ref.png" width="124" alt="HDMI Ref 1px text"><br><sub>4:4:4</sub></td>
<td align="center" valign="top"><img src="docs/img/text_stock_rgb.png" width="124" alt="Stock RGB24 1px text"><br><sub>halo + color err</sub></td>
<td align="center" valign="top"><img src="docs/img/text_libre_rgb.png" width="124" alt="libre213x RGB24 1px text"><br><sub>bit-exact 4:4:4</sub></td>
<td align="center" valign="top"><img src="docs/img/text_stock_yuy2.png" width="124" alt="Stock YUY2 1px text"><br><sub>halo + 4:2:2</sub></td>
<td align="center" valign="top"><img src="docs/img/text_libre_yuy2.png" width="124" alt="libre213x YUY2 1px text"><br><sub>clean 4:2:2</sub></td>
</tr>
<tr>
<td align="left" valign="top"><b>1px R/G</b><br><sub>4:4:4 vs 4:2:2</sub></td>
<td align="center" valign="top"><img src="docs/img/rg_ref.png" width="124" alt="HDMI Ref 1px R/G"><br><sub>mod 100.0%</sub></td>
<td align="center" valign="top"><img src="docs/img/rg_stock_rgb.png" width="124" alt="Stock RGB24 1px R/G"><br><sub>mod 68.0%</sub></td>
<td align="center" valign="top"><img src="docs/img/rg_libre_rgb.png" width="124" alt="libre213x RGB24 1px R/G"><br><sub>mod 100.0%</sub></td>
<td align="center" valign="top"><img src="docs/img/rg_stock_yuy2.png" width="124" alt="Stock YUY2 1px R/G"><br><sub>mod 0.0%</sub></td>
<td align="center" valign="top"><img src="docs/img/rg_libre_yuy2.png" width="124" alt="libre213x YUY2 1px R/G"><br><sub>mod 0.0%</sub></td>
</tr>
</tbody>
</table>

| MS2131S Mode (1080p) | Mean dE76 | Max RGB Err | 1px R/G Mod | Overshoot | Notes |
|---|---:|---:|---:|---:|---|
| HDMI Reference (source) | 0.00 | 0.0 | 100.0% | 0.0% | Original 1080p60 RGB |
| Stock RGB24 60 fps | 3.32 | 29.0 | 68.0% | +22.9% / -22.3% | Color error + edge ringing |
| Stock RGB24 30 fps | 3.32 | 29.0 | 0.0% | +4.0% / -6.3% | 720p internal cap |
| Stock YUY2/NV12 60 fps | 0.68 | 3.5 | 0.0% | +22.3% / -22.3% | Edge ringing |
| libre213x RGB24 60 fps | 0.00 | 0.0 | 100.0% | 0.0% | Bit-exact bypass |
| libre213x YUY2/NV12 60 fps | 0.34 | 1.9 | 0.0% | 0.0% | Neutral color, 0% ringing |

## Build

### Host CLI

Requires Rust (`cargo`), plus `libudev` development headers on Linux.

```sh
cargo install --path host
```

### Firmware

Requires `sdcc` >= 4.6.0 (built with `lib/huge`), `meson` >= 1.1, `ninja`, and `python3`.

```sh
meson setup build && meson compile -C build && meson test -C build
```

To build firmware and tests without the Rust CLI:

```sh
meson setup build-fw -Dhost=disabled && meson compile -C build-fw && meson test -C build-fw
```

Built images are written to `build/artifacts/`. See [firmware/README.md](firmware/README.md) for targets and [meson_options.txt](meson_options.txt) for options.

## Usage

For flashing, live configuration, and offline image patching without installing the CLI, use the web tools at https://libre213x.org (Chromium-based browsers).

For the `ms213xtool` CLI on Linux, install the udev rules for non-root access:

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

Run `ms213xtool --help` or `ms213xtool <cmd> --help` for all commands and options.

## Docs

- [firmware/README.md](firmware/README.md): firmware targets and custom builds
- [host/README.md](host/README.md): `ms213xtool` CLI
- [tests/hw/README.md](tests/hw/README.md): Linux hardware test suite
- [docs/](docs/): hardware, register, video, audio, EDID, and USB/HID docs

## License

GPL-2.0-only ([LICENSE](LICENSE)).
