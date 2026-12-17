# Stock Firmware Issues and Root Causes

This document explains the hardware and firmware causes behind common MacroSilicon MS2130, MS2131, MS2130S, and MS2131S stock firmware problems, and how `libre213x` addresses them.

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
| Stock RGB24 30 fps | 3.32 | 29.0 | 0.0% | +4.0% / -6.3% | 720p internal cap |
| Stock YUY2/NV12 60 fps | 0.68 | 3.5 | 0.0% | +22.3% / -22.3% | Edge ringing |
| libre213x RGB24 60 fps | 0.00 | 0.0 | 100.0% | 0.0% | Bit-exact bypass |
| libre213x YUY2/NV12 60 fps | 0.34 | 1.9 | 0.0% | 0.0% | Neutral color, 0% ringing |

### Why this happens in stock firmware

1. **Color distortion (dE76 3.32, max channel error 29)**: Stock firmware leaves the input color-space converter (`REG_S_IN_OUT = 0x08`) and video enhancement block (`VEHC`, `0xFC80..0xFC8F`) active on the RGB24 path. Pixels go through RGB-to-YCbCr-to-RGB conversion and VEHC processing instead of bypassing straight to UVC, introducing channel shifts, quantization error, and 1px chroma loss (68.0% modulation on 1px red/green stripes).
2. **Edge ringing (+22.9% / -22.3% overshoot)**: Stock enables high-pass peaking (`REG_SHARPNESS[0] = 1`, `PK_GAIN_HP = 0x7A`) by default on YUY2, NV12, and RGB24. High-contrast edges and small text show bright and dark halos, and near-black pixels pick up offset/noise floor.
3. **30 fps RGB24 internally capped at 720p**: One uncompressed 1080p RGB24 frame is `1920 * 1080 * 3 = 5.93 MiB`, which does not fit inside one 4 MiB (1M-word) dual-buffered SDRAM window on the 8 MiB chip. Whenever frame-rate conversion requires SDRAM buffering (such as 60 Hz HDMI captured at 30 fps), stock downscales the frame to `1280x720` (`2.64 MiB`) in Stage 1 and upscales it back to `1920x1080` in Stage 2, wiping out 1px detail (0.0% modulation).

### How libre213x fixes it

- **Zero-framebuffer RGB24 bypass**: On 1:1 progressive RGB inputs with neutral UVC Processing Unit controls (brightness/contrast/hue/saturation = 50), `libre213x` routes HDMI RX directly to UVC without SDRAM (`PATH_MODE = 0x20`, `0xF136 = 0x0C`, CSC/VEHC/sharpness disabled). This delivers bit-exact 1080p60 (and 2560x1440p30) RGB24 (`dE76 = 0.00`, `0.0%` overshoot, `100.0%` 1px modulation).
- **Neutral YUY2 / NV12 / MJPEG**: Sharpness is off by default (`0.0%` overshoot) and VEHC defaults are neutral (`dE76 = 0.34` on YUY2, limited only by 4:2:2 subsampling).

See [video-pipeline.md](video-pipeline.md) for full register and path details.

## 2. Silent Color-Matrix Changes Across Stock Batches

Different production batches of stock MS2130 and MS2131 firmware silently changed YUV matrix coefficients (for example, FCC/BT.601 vs BT.709), quantization range, and contrast curves while keeping the same USB VID/PID (`345f:2130` / `345f:2131`). This breaks external calibration LUTs (such as HyperHDR) and causes inconsistent brightness or black levels across cards.

`libre213x` uses a single documented color pipeline across all four chips (MS2130, MS2131, MS2130S, MS2131S) with working UVC brightness, contrast, hue, and saturation controls and configurable RGB quantization handling (`rgb_limit`).

## 3. Loop-Out Dynamic EDID Stripping (MS2131 / MS2131S)

When a TV or monitor is attached to HDMI loop-out on stock MS2131/MS2131S boards, stock dynamic EDID generation strips sink capabilities such as CTA-861 HDR metadata, and provides no way to inspect or override the active EDID without patching a vendor binary.

`libre213x` reads the downstream sink EDID via DDC and filters only what exceeds the 340 MHz HDMI 1.4b TMDS limit (clamping `Max_TMDS_Clock`, dropping HF-VSDB and >340 MHz modes, and remapping 4K50/60 to 4:2:0). CTA-861 extended data blocks including Colorimetry (`0x05`, BT.2020), HDR Static Metadata (`0x06`, HDR10/HLG), HDR Dynamic Metadata (`0x07`), and HDMI 1.4b Deep Color bits are preserved verbatim. Both live RAM and offline flash EDID overrides are supported via `ms213xtool` and https://libre213x.org.

See [edid-hdmi.md](edid-hdmi.md) for the exact filter rules.

## 4. No-Signal Handling and UVC/UAC Limits

- **No-signal output**: Stock forces fixed color bars when HDMI input drops, which can confuse automated signal-loss detectors (such as HyperHDR) or burn static bars into streams. `libre213x` lets you choose color bars, black frame, hold last stream, custom flash OSD splash, or a diagnostic HUD (live or persisted to flash NVS).
- **Audio**: Stock MS2131S exposes fixed 2ch capture and limited mixer control. `libre213x` adds live CJC8988 routing (HDMI, mic, mix), UAC OUT playback on MS2131S, 4-alt capture (`96k/24b/2ch`, `48k/16b/2ch`, `48k/16b/6ch`, `48k/24b/2ch`), and a dedicated `ms2131s-6ch` image for 5.1 surround capture.

## 5. Stock HID and Flashing Hazards

Stock firmware contains several protocol traps that can brick hardware or hang USB:

- **Report 0 flash corruption on stock S-series**: Sending unnumbered Report 0 (`wValue != 0x0301`) to stock MS2130S/MS2131S or recovery PID `345f:0001` jumps into `flash_write(0)` and overwrites sector 0. `libre213x` firmware STALLs malformed HID reports, and both `ms213xtool` and WebHID permanently forbid Report 0 on S-series and recovery PIDs.
- **SPI hang on fresh-boot stock MS2130S**: Stock MS2130S boots with `SPIM_CFG = 0x10` (SPI master disabled). Issuing SPI read opcodes directly wedges EP0 until replug. `ms213xtool` and WebHID run a strictly read-only preflight check (`PIN_MUX` and `SPIM_CFG`) before any SPI opcode.
- **Unshifted Report 1 on stock V2 recovery**: Stock V2 `345f:0001` clobbers byte 0 on `0xF5`/`0xF7` replies. `ms213xtool` and WebHID auto-detect this and use atomic `0xE7` + Report 1 reads instead.
- **Safe flashing without unplugging**: Vendor flashers commonly issue chip erase and require manual replug. `libre213x` permanently bans chip-erase opcodes (`0xFE`/`0xFF`), verifies backups with two consecutive reads, erases only required 4 KiB sectors (`0xFB`), writes sector 0 (`3C C3` header) last, performs full SHA-256 readback verification, and cold-reboots via Mask ROM without unplugging.

See [usb-hid-flash.md](usb-hid-flash.md) for protocol and recovery details.
