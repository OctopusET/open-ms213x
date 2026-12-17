# Stock Firmware Issues and Root Causes

This document lists known hardware and firmware issues in MacroSilicon MS2130, MS2131, MS2130S, and MS2131S stock firmware, why they happen, and how `libre213x` handles them.

## 1. S-Series RGB24 (XRGB): Color Distortion, Edge Ringing, and 720p Cap

Stock MS2130S and MS2131S firmware advertises 1080p RGB24 (often marketed as XRGB), but its stock video pipeline does not pass RGB pixels through unmodified.

MS2131S 1080p60 Full-Range RGB input, 2x nearest-neighbor crops (color bars show HDMI reference on top and capture on bottom):

| Test | HDMI<br>Ref | Stock<br>RGB24 | libre213x<br>RGB24 | Stock<br>YUY2 | libre213x<br>YUY2 |
|:---|:---:|:---:|:---:|:---:|:---:|
| **Color bars**<br><sub>ref / cap</sub> | ![ref](img/bars_ref.png)<br><sub>dE76 0.00</sub> | ![stock rgb](img/bars_stock_rgb.png)<br><sub>dE76 3.32</sub> | ![libre rgb](img/bars_libre_rgb.png)<br><sub>dE76 0.00</sub> | ![stock yuy2](img/bars_stock_yuy2.png)<br><sub>dE76 0.68</sub> | ![libre yuy2](img/bars_libre_yuy2.png)<br><sub>dE76 0.34</sub> |
| **Edge step**<br><sub>40 -> 215</sub> | ![ref](img/edge_ref.png)<br><sub>0.0%</sub> | ![stock rgb](img/edge_stock_rgb.png)<br><sub>+22.9 / -22.3%</sub> | ![libre rgb](img/edge_libre_rgb.png)<br><sub>0.0%</sub> | ![stock yuy2](img/edge_stock_yuy2.png)<br><sub>+22.3 / -22.3%</sub> | ![libre yuy2](img/edge_libre_yuy2.png)<br><sub>0.0%</sub> |
| **1px text**<br><sub>2x zoom</sub> | ![ref](img/text_ref.png)<br><sub>4:4:4</sub> | ![stock rgb](img/text_stock_rgb.png)<br><sub>halo + color</sub> | ![libre rgb](img/text_libre_rgb.png)<br><sub>bit-exact</sub> | ![stock yuy2](img/text_stock_yuy2.png)<br><sub>halo + 4:2:2</sub> | ![libre yuy2](img/text_libre_yuy2.png)<br><sub>clean 4:2:2</sub> |
| **1px R/G**<br><sub>4:4:4 / 4:2:2</sub> | ![ref](img/rg_ref.png)<br><sub>100.0%</sub> | ![stock rgb](img/rg_stock_rgb.png)<br><sub>68.0%</sub> | ![libre rgb](img/rg_libre_rgb.png)<br><sub>100.0%</sub> | ![stock yuy2](img/rg_stock_yuy2.png)<br><sub>0.0%</sub> | ![libre yuy2](img/rg_libre_yuy2.png)<br><sub>0.0%</sub> |

| MS2131S Mode (1080p) | Mean dE76 | Max RGB Err | 1px R/G Mod | Overshoot | Notes |
|---|---:|---:|---:|---:|---|
| HDMI Reference (source) | 0.00 | 0.0 | 100.0% | 0.0% | Original 1080p60 RGB |
| Stock RGB24 60 fps | 3.32 | 29.0 | 68.0% | +22.9% / -22.3% | Color error + edge ringing |
| Stock RGB24 30 fps | 3.32 | 29.0 | 0.0% | +4.0% / -6.3% | Internally downscaled to 720p |
| Stock YUY2/NV12 60 fps | 0.68 | 3.5 | 0.0% | +22.3% / -22.3% | Edge ringing |
| libre213x RGB24 60 fps | 0.00 | 0.0 | 100.0% | 0.0% | Bit-exact bypass |
| libre213x YUY2/NV12 60 fps | 0.34 | 1.9 | 0.0% | 0.0% | Neutral color, 0% ringing |

### Why this happens in stock firmware

1. **Color distortion (dE76 3.32, max channel error 29)**: Stock firmware leaves the input color-space converter (`REG_S_IN_OUT = 0x08`) and video enhancement block (`VEHC`, `0xFC80..0xFC8F`) active on the RGB24 path. Pixels go through RGB-to-YCbCr-to-RGB conversion and VEHC processing instead of bypassing straight to UVC, introducing channel shifts, quantization error, and 1px chroma loss (68.0% modulation on 1px red/green stripes).
2. **Edge ringing (+22.9% / -22.3% overshoot)**: Stock enables high-pass peaking (`REG_SHARPNESS[0] = 1`, `PK_GAIN_HP = 0x7A`) by default on YUY2, NV12, and RGB24. High-contrast edges and small text show bright and dark halos, and near-black pixels pick up offset/noise floor.
3. **1080p30 RGB24 internally downscaled to 720p**: One uncompressed 1080p RGB24 frame is `1920 * 1080 * 3 = 5.93 MiB`, which does not fit inside one 4 MiB (1M-word) dual-buffered SDRAM window on the 8 MiB chip. Whenever frame-rate conversion requires SDRAM buffering (such as 60 Hz HDMI captured at 1080p30), stock downscales 1080p to `1280x720` (`2.64 MiB`) in Stage 1 and upscales it back to `1920x1080` in Stage 2, wiping out 1px detail (0.0% modulation).

### How libre213x fixes it

- **Zero-framebuffer RGB24 bypass**: On 1:1 progressive RGB inputs with neutral UVC Processing Unit controls (brightness/contrast/hue/saturation = 50), `libre213x` routes HDMI RX directly to UVC without SDRAM (`PATH_MODE = 0x20`, `0xF136 = 0x0C`, CSC/VEHC/sharpness disabled). This delivers bit-exact 1080p60 and 2560x1440p30 RGB24 (`dE76 = 0.00`, `0.0%` overshoot, `100.0%` 1px modulation).
- **Neutral YUY2 / NV12 / MJPEG**: Sharpness is off by default (`0.0%` overshoot) and VEHC defaults are neutral (`dE76 = 0.34` on YUY2, limited only by 4:2:2 subsampling).

See [video-pipeline.md](video-pipeline.md) for full register and path details.

## 2. Silent Color-Matrix Changes, DVI Color Tint, and Missing Quantization Handling

- **Batch-to-batch YUV matrix drift**: Different production batches of stock MS2130 and MS2131 firmware silently changed YUV matrix coefficients (for example, FCC/BT.601 vs BT.709), quantization range, and contrast curves while keeping the same USB VID/PID (`345f:2130` / `345f:2131`). This breaks external calibration LUTs (such as HyperHDR) and causes inconsistent brightness, clipped highlights, or elevated black levels across cards.
- **DVI / BIOS stale color space (greenish capture, reddish loop-out)**: When a BIOS or DVI source sends a DVI signal without an AVI InfoFrame, older stock V2 firmware still reads stale YCbCr/RGB `Y` bits from the HDMI receiver (`0xE3A4[6:5]`) instead of forcing RGB. If the prior source used YCbCr, DVI RGB is decoded as YCbCr and shows a green or pink/red tint.
- **Ignored AVI quantization range (`Q` / `YQ`)**: Stock V2 capture ignores the HDMI AVI InfoFrame quantization bits, so limited-range RGB sources (consoles, set-top boxes) produce washed-out or crushed levels with no firmware override.

`libre213x` uses a single documented color pipeline across all four chips (MS2130, MS2131, MS2130S, MS2131S), forces RGB whenever the receiver is in DVI mode, applies AVI RGB quantization range with a configurable `rgb_limit` override (`auto`, `full`, `limited`), and provides working UVC brightness, contrast, hue, and saturation controls.

## 3. Fake 1440p30 Upscaling on V2 (MS2130 / MS2131)

Stock MS2130 and MS2131 firmware cannot fit two 2560x1440 YUY2 frames (`7.03 MiB` each) into the 8 MiB SDRAM, so builds that advertise 2560x1440@30 downscale internally to 1080p and upscale back up, blurring 1-pixel detail to grey.

`libre213x` captures native 1:1 `2560x1440@30` YUY2 and MJPEG on V2 by switching to a single merged SDRAM frame buffer and running a USB-SOFFN (`7.8125 us`) software genlock loop (`video_genlock_poll()`) to keep output readout synchronized to HDMI input VSYNC.

## 4. SD / BIOS Input Black Screens, Aspect Stretching, and Forced Deinterlacing

- **SD and BIOS modes (`240p`, `480p`, `576p`, `720x400@70`)**: Several stock MS2130/MS2131 builds show a black screen on SD inputs (leaving video mute bit `0xF6E9[0]` set after a mode change or failing to reconfigure the scaler) and omit `720x400@70` VGA text timing from the fallback EDID for KVM/BIOS use.
- **No aspect-ratio or deinterlacer controls**: Stock stretches non-16:9 sources unconditionally and offers no way to disable hardware deinterlacing for retro or broadcast interlaced inputs.

`libre213x` includes `720x400@70` and `1440p30` in its fallback EDID, unmutes and rescales cleanly on every mode change, adds hardware aspect-ratio preservation (`aspect_mode`) on V2, and exposes a live/persistent `deinterlace` auto/bypass toggle on all targets.

## 5. USB / UVC Descriptor Bugs (Windows 11 Code 10 and Impossible Modes)

- **Windows 11 24H2/25H2 Code 10**: Older stock MS2130/MS2131 firmware fails to start under newer Windows UVC drivers (`Code 10` / `0xC01F0000`).
- **Impossible USB 2.0 modes**: Some stock V2 builds advertise `3840x2160@18` YUY2 even on USB 2.0 High-Speed ports (where actual throughput drops to ~2.7 fps).
- **S-series UVC commit HPD wedge**: On stock MS2131S firmware, committing a UVC stream (`VS_COMMIT`) without immediately draining bulk video URBs blocks the main loop waiting for the first frame transfer, starving the EDID/HPD task and holding HDMI RX HPD low until a host consumes video frames. `libre213x` keeps the main loop non-blocking so HDMI RX, EDID/HPD, and HID remain responsive regardless of host streaming state.

`libre213x` builds spec-compliant UVC 1.0 and UAC 1.0 descriptors per USB speed (SuperSpeed vs High-Speed) advertising only achievable modes, with high-rate S-series modes (`1080p240`/`1440p144`/`4K60` MJPEG, `2560x1440@50`/`4K30` YUY2, `1080p120`/`1440p60` NV12, `2560x1440@30`/`1080p60` RGB24).

## 6. Loop-Out Dynamic EDID Stripping (MS2131 / MS2131S)

When a TV or monitor is attached to HDMI loop-out on stock MS2131/MS2131S boards, stock dynamic EDID generation strips sink capabilities such as CTA-861 HDR metadata, and provides no way to inspect or override the active EDID without patching a vendor binary.

`libre213x` reads the downstream sink EDID via DDC and filters only what exceeds the 340 MHz HDMI 1.4b TMDS limit (clamping `Max_TMDS_Clock`, dropping HF-VSDB and unsupported VRR/FreeSync VSDBs, remapping 4K50/60 to 4:2:0, and widening narrow `< 110 px` CTA DTD horizontal blanking for reliable RX lock). CTA-861 extended data blocks including Colorimetry (`0x05`, BT.2020), HDR Static Metadata (`0x06`, HDR10/HLG), HDR Dynamic Metadata (`0x07`), and HDMI 1.4b Deep Color bits are preserved verbatim, and validated HDR10/HLG DRM InfoFrames (`0x87`) are forwarded to the loop-out TX via its dedicated `0xFB0E[2]` packet slot. Both live RAM and offline flash EDID overrides are supported via `ms213xtool` and https://libre213x.org.

See [edid-hdmi.md](edid-hdmi.md) for the exact filter rules.

## 7. No-Signal Handling, Audio Limits, and Missing Settings Persistence

- **Fixed no-signal color bars**: Stock forces color bars when HDMI input drops, which breaks automated signal-loss detection wizards (such as HyperHDR on MS2130S) and cannot output a clean black frame or hold the last frame. `libre213x` supports configurable no-signal modes (`colorbar`, `black`, `hold_stream`, custom flash OSD splash, or diagnostic HUD).
- **Audio routing and formats**: Stock MS2131S exposes fixed 2ch capture without live CJC8988 mixer control, UAC OUT playback, 48 kHz 24-bit stereo, or 5.1 surround capture. `libre213x` adds live HDMI/mic/mix routing, UAC OUT playback on MS2131S, 4-alt capture (`96k/24b/2ch`, `48k/16b/2ch`, `48k/16b/6ch`, `48k/24b/2ch`), a dedicated `ms2131s-6ch` 5.1 image, and SPDIF output control.
- **No persistent config**: Stock discards runtime changes on replug. `libre213x` stores live settings in 2-sector ping-pong SPI flash NVS (`config save`).

## 8. Stock HID and Flashing Hazards

Stock firmware contains several protocol traps that can brick hardware, wipe factory serials, or hang USB:

- **Report 0 flash corruption on stock S-series**: Sending unnumbered Report 0 (`wValue != 0x0301`) to stock MS2130S/MS2131S or recovery PID `345f:0001` jumps into `flash_write(0)` and overwrites sector 0. `libre213x` firmware STALLs malformed HID reports, and both `ms213xtool` and WebHID permanently forbid Report 0 on S-series and recovery PIDs.
- **SPI hang on fresh-boot stock MS2130S**: Stock MS2130S boots with `SPIM_CFG = 0x10` (SPI master disabled). Issuing SPI read opcodes directly wedges EP0 until replug. `ms213xtool` and WebHID run a strictly read-only preflight check (`PIN_MUX` and `SPIM_CFG`) before any SPI opcode.
- **Unshifted Report 1 on stock V2 recovery**: Stock V2 `345f:0001` clobbers byte 0 on `0xF5`/`0xF7` replies. `ms213xtool` and WebHID auto-detect this and use atomic `0xE7` + Report 1 reads instead.
- **Chip erase wipes V2 serials and requires replug**: Vendor flashers commonly issue chip erase (wiping the per-unit V2 serial at `0x00FC40`) and require physical replug. `libre213x` permanently bans chip-erase opcodes (`0xFE`/`0xFF`), enforces silicon family and `MSCF` target ID matching before erasing (preventing cross-flashing between MS2131 and MS2131S boards with incompatible `P0.5`/`P0.6` GND straps), verifies backups with two consecutive reads, erases only required 4 KiB sectors (`0xFB`), writes sector 0 (`3C C3` header) last, performs full SHA-256 readback verification, and cold-reboots via Mask ROM without unplugging.

See [usb-hid-flash.md](usb-hid-flash.md) for protocol and recovery details.
