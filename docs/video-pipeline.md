# Video Pipeline, Scaler, Color, MJPEG, and OSD

Sources: `src/{video_common,video_v2,video_v3,scaler_v2,scaler_v3,mjpeg,osd,hud,irq}.c`, `host/crates/ms213x-proto/src/video.rs`.

## Pipeline Architecture (V2 vs V3)

```text
Non-S (MS2130 / MS2131, V2):
  HDMI RX -> Input Staging (0xF030..0xF03A) -> [Fixed 2:1 UHD Pre-Decimator]
          -> Stage A Pre-SDRAM Downscaler (0xF601..0xF60F)
          -> SDRAM Window Block (0xF580..0xF5AF)
          -> Stage B Post-SDRAM Q12 Upscaler (0xF65B..0xF663)
          -> OTG + Aspect Borders (0xF621..0xF651, 0xF668..0xF66B)
          -> VEHC CSC/BCSH + Colorbar (0xF6B0..0xF6EA)
          -> [YUY2] or [1-Slice MJPEG (0xF800..0xF82B)]
          -> USB Video Streamer (0xF120..0xF12E)

S-Series (MS2130S / MS2131S, V3):
  HDMI RX -> Input Staging (0xF130..0xF136)
          -> Stage 1 Pre-SDRAM Downscaler (0xF604..0xF618)
          -> 3 SDRAM Window Blocks (routed by XRAM_PATH_MODE 0x1F00):
               0xF580: Scaler single/double buffer, or NV12 Y plane
               0xF860: Direct/scaled MJPEG ring + Frame Tick (0xF141..0xF151)
               0xFE80: NV12 UV plane
               (+ Solid-Fill DMA 0xF120..0xF12A and Paged Window 0xF057/0xF058)
          -> Stage 2 Post-SDRAM Direct-Size Upscaler (0xF622..0xF637)
          -> OTG (0xF638..0xF65D)
          -> VEHC CSC/BCSH + Colorbar (0xFC80..0xFCBA)
          -> [YUY2 / NV12 / RGB24] or [8-Slice MJPEG (0xFE00..0xFE67)]
          -> USB Video Streamer (0xF720..0xF72E)
```

## Input Staging and Color Space Contract

### Deep Color Scaling

`scale_in_pixclk_dc()` scales `in_timing.pixclk` by `8 / bpc` (4/5 at 10 bpc, 2/3 at 12 bpc, 1/2 at 16 bpc) for scaler and SDRAM bandwidth math, while keeping `locked_tmds` at the raw TMDS rate for HDMI ACR audio recovery.

### Non-S (V2) Input Staging (`0xF030..0xF03A`, `0xF007`)

| Register | Name | Purpose |
|---|---|---|
| `0xF007[6:4]` | `REG_CAPTURE_CTL` | Pixel mux: `0x00` normal, `0x20` line x2 (4:2:0 or 1920x2160), `0x70` UHD |
| `0xF030` | `REG_IN_FORMAT_A` | b0 UHD/4:2:0 pre-decimator, b1 4:2:2, b4 normal enable (`0x10`), b5 4:2:0 |
| `0xF031` | `REG_IN_WIN_CTRL` | b0 enable, b7 custom H-crop window (`0xF032..0xF037`) |
| `0xF038` | `REG_IN_COLOUR_CTRL` | b1 non-RGB (`0x02`), b5 doubled 1920-pixel line (`0x20`) |
| `0xF039` | `REG_IN_FORMAT_B` | CSC + RGB quantization (`[7,5,2]=0xA4` BT.709 enable, `[4]=0x10` Full->Limited, `[1:0]` 0=RGB/1=444/2=422/3=bypass) |
| `0xF03A[7:4]` | `REG_IN_PIXEL_REP` | AVI InfoFrame pixel repetition `clk_rpt` |

- **Fixed 2:1 UHD pre-decimator**: On `vactive == 2160` or YCbCr 4:2:0, V2 sets `in_predec_4k = 1` (`pixclk >>= 2`, H/V timings `>>= 1`, polarity forced +H/+V). If active width deviates > 10 px from 3840 or `hoffset` > 3 px from 384, `0xF031[7]` loads a custom crop box in `0xF032..0xF037`. Outside 4K pre-decimation, `scaler_apply_state()` clears `0xF031[7]` to prevent stale clipping.
- **Pixel repetition (`0xF03A`)**: `0xF03A[7:4]` does not decimate pixels before Stage A (`REG_SCALER_IN_W` `0xF604`). Keep `0xF604` at full TMDS link width (e.g. 1440 for 2x-repeated 720x480i/576i) and divide only logical display width by `clk_rpt + 1` in `scaler_compute_aspect()`.
- **V2 RGB quantization (`0xF039`)**: Stock V2 writes `0xA4` unconditionally. In `rgb_limit=auto` (default), open firmware sets bit 4 (`0xF039 = 0xB4`, scaling 0..255 -> 16..234 BT.709 Limited) for Full RGB (`avi_q == 2`), DVI (`hdmi_flag == 0`), or IT/VGA default (`avi_q == 0` with `vic <= 1`), and keeps `0xA4` for Limited RGB (`avi_q == 1`, or `avi_q == 0` with CEA `vic >= 2`). Setting `rgb_limit=off` (`MSCF` key 21 = `1`) keeps bit 4 clear (`0xA4`) for full-range YUV capture, and `rgb_limit=on` (`2`) forces bit 4 set (`0xB4`) on RGB input.
- **Color space output contract**: V2 YUY2 is BT.709 Limited. V3 RGB-to-YUV CSC is fixed unity-gain BT.709 Full.

### S-Series (V3) Input Staging (`0xF130..0xF136`)

| Register | Name | Purpose |
|---|---|---|
| `0xF130` | `REG_S_IN_FMT` | `0x10 \| code`: `0` RGB, `1` 4:4:4, `2` 4:2:2 (`0x12` YUY2 transparent bypass), `3` 4:2:0 |
| `0xF131` | `REG_S_IN_WIN` | b3 (`0x08`) enable, b5 (`0x20`) 4:2:0 flag (must clear on non-4:2:0) |
| `0xF135` | `REG_S_IN_CSC` | `0x08` normal CSC, `0x0A` (b1 set) YUY2 transparent bypass |
| `0xF136` | `REG_S_IN_OUT` | `0x00` YUY2/NV12/MJPEG, `0x08` RGB24, `0x0C` bit-exact RGB24 bypass |

On YCbCr 4:2:0, V3 sets `0xF131[5] = 1`, loads the 31-byte `spll5_preset` into `0xD240..0xD25E` with `REG_PIXCLK_DIV |= 0x04` and `REG_CAPTURE_CTL[4] = 1`, and doubles horizontal timing fields when `hactive <= 2048`. Always clear `0xF131[5]` on non-4:2:0 to avoid a stale half-width latch.

## VEHC Picture Controls and Bypass Policy

`REG_VEHC_BASE` = `0xF6B0` (V2) / `0xFC80` (V3):

| Offset | Register | Purpose |
|---|---|---|
| `+0x00` | `REG_SHARPNESS` | b0 peaking filter enable (default off) |
| `+0x04` | `REG_PIC_F6B4` (`PK_GAIN_HP`) | Peaking gain when enabled (`0x7A` stock, `0x5A` natural, `0x00` min) |
| `+0x0E` | `REG_LUMA_PROC` | `0x11` bypass, `0x00` brightness/contrast active |
| `+0x0F` | `REG_CHROMA_PROC` | `0x11` bypass, `0x00` hue/saturation active |
| `+0x10..+0x13` | `BRIGHTNESS`/`CONTRAST`/`SATURATION`/`HUE` | `i8` B (`0`), `u8` C (`128`), `u8` S (`128`), `i8` H (`0`) |
| `+0x39` | `REG_VIDEO_MUTE` | b0 mutes live video (colorbar/black) |
| `+0x3A` | `REG_TST_PAT_SEL` | `[4:0]` colorbar pattern selector |

- **Neutral VEHC bypass (`0x11`)**: Active VEHC (`0x00`) attenuates peak chroma by -1 LSB even at neutral (`B=0, C=128, H=0, S=128`). `vehc_range_apply()` holds `0x11` when all four UVC PU sliders equal 50 and `mjpeg_vehc_mode == 0`, engaging `0x00` as soon as any slider moves off 50.
- `mjpeg_vehc_mode = 1` (`MSCF` key 4) restores the legacy MJPEG boost (`B=-11, C=148, H=0, S=180`).
- `REG_SHARPNESS[0]` is forced off in MJPEG, raw bypass, and V3 transparent RGB24 bypass.

### Raw Bypass Modes (`raw_bypass_mode`, `0..3`)

| Value | Bits | Effect |
|---|---|---|
| `0` | None | Normal pipeline (VEHC bypassed when PU sliders are neutral) |
| `1` | `RAW_BYPASS_VEHC_BIT` (`0x01`) | Forces VEHC bypass (`0x11`) and sharpness off. V2 sets `0xF600[7] = 1` and disables bandwidth width-halving. V3 forces transparent RGB24 bypass |
| `2` | `RAW_BYPASS_422_BIT` (`0x02`) | No V2 4:2:2 effect without bit 0. V3 forces transparent RGB24 bypass |
| `3` | `0x03` | V2: raw 4:2:2 pass-through (`0xF030 = 0x02`, `0xF039 = 0x00`, bypasses CSC/pre-decimator/VEHC/width throttle, e.g. `hsdaoh`). V3 YUY2: `0xF130 = 0x12`, `0xF135 = 0x0A`, `0xF618 = 0x11` (no chroma interp), `0xFC80 = 0x00`, `0xFC8E/8F = 0x11`. V3 RGB24: zero-SDRAM pass-through (`0xF130 = 0x11`, `0xF131 = 0x08`, `0xF136 = 0x0C`, `PATH_MODE = 0x20`) |

On V3 with `raw_bypass_mode == 0`, 1:1 progressive HDMI RGB -> UVC RGB24 with neutral PU and matching refresh (`s_vf_matched()`) auto-enters `PATH_MODE = 0x20` and exits on any PU change (`vs_dirty = 1`). `raw_bypass_mode == 3` relaxes `s_vf_matched()` so non-60 Hz 1:1 progressive RGB24 sources stay in 1080p `PATH_MODE = 0x20` instead of falling back to SDRAM RGB24 (capped at 1280x720).

## Non-S (V2) Scaler, Aspect Ratio, and 170 Mpx/s SDRAM Cliff

- **Stage A (`0xF601..0xF60F`)**: Downscales `sc_src` to SDRAM window `sc_win` (`<= 1920x1080`). `REG_SCALER_HDECIM` (`0xF601[5:2]`) selects 1x/2x/4x/8x/12x (`0x04, 0x08, 0x10, 0x20, 0x30`). `0xF601[1:0]` enables a horizontal half-pixel blur filter and must be cleared to `0x00` on `ratio < 1U` (committed via `0xF600[0]`) for 1:1 columns. `0xF609` selects `0x03, 0x00, 0x24, 0x44` by `(src - 1) / win`.
- **Stage B (`0xF65B..0xF663`)**: Upscales `sc_win` to `sc_disp` using Q12 ratios `round((win << 12) / disp)` clamped to `[1, 0x1000]` in `0xF65B` / `0xF65D`.

### V2 Hardware Pillarbox / Letterbox (`aspect_mode`, V2 Only)

When `cfg_live.aspect_mode == 1` (`MSCF` key 19, `MS_CAP_ASPECT_MODE = 0x80`, also exposed via UVC PU `PU_BACKLIGHT_COMPENSATION_CONTROL` `CS = 0x01`, `0..1`, V2 only):
- `REG_OTG_WIN2` (`0xF63A..0xF645`): outer UVC canvas `[hs, hs + hactive, vs, vs + vactive]`.
- `REG_OTG_WIN1` (`0xF62E..0xF639`) and `REG_OTG_WIN3` (`0xF646..0xF651`): centered even-aligned box `[hs + sc_pad_x, ..., vs + sc_pad_y, ...]` (margins `<= 4` px snap to full frame).
- `REG_OTG_BORDER_Y/CB/CR/CTRL` (`0xF668..0xF66B`): `0x10, 0x80, 0x80, 0x02` (limited black).
- **2-px edge fix**: Write `sc_disp_w`/`sc_disp_h` (inner box), not `sc_dst_w`/`sc_dst_h`, to `REG_SCALE_WIN_W/H` (`0xF660`/`0xF662`) to avoid a 2-pixel trailing smear.
- **Why V2-only**: On V3, `WIN1.vs >= WIN2.vs + 2` stalls UVC at 0 bytes, NV12 pillarbox drops `pad_x` bytes/frame, and `0xF668..0xF66B` are RAZ/WI.

### V2 SDRAM Bandwidth Budget (`scaler_compute_win()`)

Unless `RAW_BYPASS_VEHC_BIT` is set:
1. **2560-wide 3:2 rule**: `2560 x >=1080` at `>= 49` Hz to 1920x1080 at `> 50` fps sets `sc_win_w = 1280` (`HSCALE = 0x0AAB`).
2. **170 Mpx/s write-rate cliff**: When `in_predec_4k == 0`, SDRAM writes tear if `(in_pclk * sc_win_w) / sc_src_w > 17000` (170 Mpx/s). For example, 2560x1080@60 (139.2 Mpx/s) and 3440x1440@50 (148.1 Mpx/s) keep `sc_win_w = 1920`, while 3440x1440@60 drops `sc_win_w` to `1280` (119.0 Mpx/s).
3. **Read+write budget**: If `sc_win_w * sc_win_h * (in_fps + out_fps) > 248,832,000` (1080p x 120 total fps), `sc_win_w` is halved and then rounded down to even for 4:2:2 chroma pairing.

## S-Series (V3) 2-Stage Scaler, SDRAM Windows, and Dual-Pixel NV12

- **Stage 1 (`0xF604..0xF618`)**: Downscales to `sc_win_w = min(sc1_in_w, sc2_out_w)` and `sc_win_h = min(sc_src_h, sc_dst_h)`, mirroring output width to `REG_S_CAP_OUT_W` (`0xF11C`). `REG_S_SC1_FMT` (`0xF618`) sets `[2:0]` = `0` RGB24/direct MJPEG, `1` YUY2/scaled MJPEG, `3` NV12, and bit 4 (`0x10`) disables chroma interpolation (`0x11` in YUY2 bypass).
- **Stage 2 (`0xF622..0xF637`)**: Direct-size mode (`0xF632`/`0xF633` bit 7 = 1, bit 1 = 1 bypass -> `0x82` 1:1, `0x80` upscale, with Q12 `0xF62E`/`0xF630` unused). Packing `0xF636`/`0xF637`: `12/01` YUY2/MJPEG, `42/00` NV12, `0A/04` RGB24.
- **RGB24 SDRAM cap**: Buffered RGB24 (`PATH_MODE != 0x20`) caps `sc_win <= 1280x720` to fit one 1M-word (4 MiB) buffer.

### V3 `XRAM_PATH_MODE` (`0x1F00`) and Three SDRAM Window Blocks

Inactive blocks (`0xF580`, `0xF860`, `0xFE80`) must have `+0x01` and `+0x0B` cleared.

| `PATH_MODE` (`0x1F00`) | Active Block(s) | Buffer Layout (32-bit SDRAM words) | Use Case |
|---|---|---|---|
| `0x01` | `0xF580` | 2 x 1M (`0x000000..0x0FFFFF`, `0x100000..0x1FFFFF`) | No-signal, OSD/HUD (non-NV12), or `in_vf + 90 < out_vf` double buffer |
| `0x02` | `0xF580` | 1 x dynamic (`0x000000..end`) | Single buffer (YUY2, scaled RGB24, scaler MJPEG `<= 1080p60`) |
| `0x10` | `0xF580` + `0xFE80` | Y: `0x000000..0x09FFFF` / `0x100000..0x19FFFF`, UV: `0x0A0000..0x0FFFFF` / `0x1A0000..0x1FFFFF` | NV12 capture and NV12 OSD/HUD |
| `0x24` / `0x44` | `0xF860` | 2 x 1M + tick (`0xF14F = 0x00`) | High-fps MJPEG (1080p120/240, 1440p144) when `in_vf + 90 < out_vf` |
| `0x28` / `0x48` | `0xF860` | 1 x 2M ring (`0x000000..0x1FFFFF`) + tick (`0xF14F = 0x03`) | Direct 4K MJPEG (`0x28`) or scaled/DCI 4K MJPEG (`0x48`) |
| `0x20` | None | All 3 windows disabled (`0xF06C[0] = 1`) | 1:1 progressive RGB24 pass-through |

For `PATH_MODE & 0x0C`, `s_mjpeg_tick_setup()` sets the 150 MHz pacer (`0xF141..0xF151`): `frame_ticks = (1000000 / fps) * 150`, `active_ticks = frame_ticks - 62500` (`0xF424`). With `PATH_MODE & 0x40`, OTG genlocks to HDMI input while the tick block paces USB, and `s_direct_mjpeg_vtotal_adjust()` aligns `out_timing.vtotal` and line delay (`0xF664`).

### Dual-Pixel Mode and NV12 Geometry

- **Dual-pixel switches (`0xF007[6:5]` paired with `0xF06C[2:1]`)**:
  - `sc_half_out = 1` (`0xF007[6] = 1`, `0xF06C[2] = 0`): active on NV12 (`sc_dst_w > 1920` or `1920` at `> 60` fps) and DCI 4K MJPEG (`sc_dst_w >= 4096`). Halves `sc2_out_w`, `OTG_HTOTAL`, and `OTG_WIN.he - hs` (keeping `hoffset`, `hsyncwidth`, and PLL3 `htotal` unhalved since HW divides PLL3 by 2).
  - `sc_half_in = 1` (`0xF007[5] = 1`, `0xF06C[1] = 0`): halves `sc1_in_w` at `>= 298` MHz (or `>= 290` MHz 4:2:0) unless 1:1 non-NV12 at matching refresh.
- **NV12 stride and raster**: 4 Y px (or 2 UV pairs) per 32-bit word -> `sc_win_w` multiple of 4, stride `sc_win_w / 4` (YUY2: `sc_win_w / 2`, RGB24: `((sc_win_w / 2) * 3 + 1) / 2`). Chroma appends below luma in OTG:
  ```text
  otg_vt = out_timing.vtotal + (out_timing.vactive >> 1)
  ve     = out_timing.voffset + ((out_timing.vactive * 3) >> 1) + 7
  ```
- **No-signal NV12 deadlock**: Dual-buffer NV12 (`0xF5BF = 0x07`, enables `0x2B`/`0xA0`) deadlocks OTG without live HDMI flips. Switch to single-buffer (`0xF5BF = 0x00`, `0x23`/`0x80`) whenever `signal_present == 0` or `osd_logo_active != 0`.

## SDRAM FRC, Deinterlacer, Output Clocking, and VSYNC Telemetry

- **FRC (`+0x0E[5,1] = 0x22`, `+0x02[7] = 0x80`)**: Set = drop excess frames, clear = repeat. V2: `in_vf > out_vf`. V3: set on `0x02`, clear on `& 0x0C` (MJPEG ring) and `& 0x10` (NV12), `in_vf > out_vf` on `0x01`.
- **Deinterlacer toggle (`MSCF` key 20, XU CS 8)**: Interlaced inputs have `(polarity & 1) == 0` (`sc_src_h >>= 1`, `in_vfreq_x100` halved). With `deinterlace == 0` (auto), `rx_interlace_set()` sets `0xF582[6]` + `0xF5A4[2]` (V2, Win 3 at `0x180000..0x1FFFFF`) or `0xF582[6]`/`0xF862[6]` + `0xFE82[6]` (V3). `deinterlace == 1` (bypass) leaves them cleared.
- **V2 output clock**: Pick `div` in `3..240` with `out_timing.htotal = (480000000 / div) / (stream_fps * vtotal) >= min_ht`. Program frac PLL (`0xD140`) to `96000 / div` (10 kHz, 48..340 MHz) and `REG_PIXCLK_DIV` (`0xF006`) `= div - 1`.
- **V3 output clock**: Program PLL3 (`0xD1C0`) to `clk_10k = (htotal * otg_vt * pll_fps) / 10000` (4..600 MHz, floor 40 MHz MJPEG). Set `REG_SYS_F008[2]` when MJPEG `>= 300` MHz (or direct 4:2:0 `>= 200` MHz). 3840x2160 YUY2 caps at 25 fps for USB 3.0 bulk headroom.
- **V2 OTG watchdog and 1440p single-buffer genlock**: In single-buffer >1080p mode (`frc_single_buf == 1`), `video_genlock_poll()` tracks input VSYNC via `RX_IRQ_PKT_STS[18]` (AVI InfoFrame arrival, acked via `RX_IRQ_PKT_CLR[18]`, with `RX_TIM_VCNT` `0xE160` fallback) and `DWC3_DSTS.SOFFN`, modulating `REG_OTG_VTOTAL` (`0xF624`) within `[vactive + 24, 4095]` on each `REG_OTG_STROBE` output VSYNC while zeroing `frame_count` so the stall watchdog does not trip. Otherwise, if `REG_OTG_STROBE[0]` stays 1 and `REG_CAP_ACT_F041 == 0` for 1,428 polls (5 ms `frame_count`), `capture_restart()` resets the path.
- **VSYNC / FPS telemetry (`irq.c`)**: `INT1` increments LE32 `0x1F3C..0x1F3F` and `int1_tick_count`. 1 s Timer 1 (`T1_BC..BF`) latches `int1_tick_count` to `0x1F3B` and zeroes it.
- **Stream stop**: `video_path_stop()` clears `0xF04C[1:0]` (V2) or `0xF04C[2:0]` (V3), disables MJPEG, sets `0xF050[0]`, and preserves USB reset bits (`0xF00B[1:0]` V2 / `[2:0]` V3).

### V2 Single-Buffer 1080p60 Low-Latency Feasibility and Tradeoffs

`open-ms213x` enables `frc_single_buf` (`W1 = W0` merged window) and `video_genlock_poll()` only for `>1080p` modes (`video_is_hi_res()`), where SDRAM cannot hold two full buffers. Extending single-buffer genlock down to `<=1080p60` is intentionally deferred for four reasons:

- **`vtotal` (`0xF624`) vs `htotal` (`0xF622`) modulation**: Current `video_genlock_poll()` modulates `REG_OTG_VTOTAL` (`0xF624`) and hardcodes 120 MHz / `htotal = 2636` timing constants (`GL_OUT_RD_1440P`, `gl_to_lines()`). At 1080p60, fine sub-frame phase slewing requires modulating `REG_OTG_HTOTAL` (`0xF622`) around the active pixel-clock/divider geometry and parameterizing `gl_*` timing math across arbitrary output rates.
- **`ms2131` 64 KiB CODE budget**: Non-S `ms2131` runs near the flat `0xFC00` (64,512 B) CODE SRAM ceiling once external audio codec support (`codec_v2.c`) is compiled in, leaving too little CODE headroom for generalized 1080p60 genlock logic without risking overflow.
- **`MSCF` schema and host surface cost**: Making single-buffer 1080p60 opt-in requires adding a new `MSCF` policy field across firmware (`cfg.h`, `cfg_nvs.c`), Rust (`ms213x-proto`, `ms213x`), and WebUI (`web/`), plus UVC/NVS validation and tests.
- **Tearing risk on USB stalls**: Merging `W0` and `W1` saves roughly one frame (~16.7 ms at 60 Hz) of latency, but removes double-buffered frame isolation. Whenever USB 3.0/2.0 back-pressure or HID bursts stall EP7 bulk transfers or delay `REG_OTG_STROBE` servicing, the live HDMI writer can cross the OTG reader inside the shared SDRAM buffer and produce visible horizontal tearing.

## Hardware MJPEG Encoder (V2 1-Slice vs V3 8-Slice)

Base `0xF800` (V2) / `0xFE00` (V3). **Mixed endianness**: `FRAME_HEIGHT` (`+0x04`), `128PX_LAST` (`+0x0A`), and `FRAME_WIDTH` (`+0x0C`) are **BE16**, while `ENC_WIDTH` (`+0x21`) and `ENC_HEIGHT` (`+0x23`) are **LE16**.

| Feature | Non-S (V2, `0xF800`) | S-Series (V3, `0xFE00`) |
|---|---|---|
| Slices | 1 (`CFG_A = 01 E2`, `CFG_B = 00 01 00 00`) | 8 (`CTRL[7:6] = 00`, `CFG_A = 01 E6`, `CFG_B = 00 00 00 00`) |
| Slice banks | Bank 0 (`0xF804..0xF80B`) | Bank 0 (`0xFE04..0xFE0B`) + Banks 1..7 (`0xFE30..0xFE67`, 8 B each) |
| MCU geometry | 4:2:2 16x8, `(w * h / 128) - 1` | `cols = w / 16`, `rows = h / 8`, `cols` split across 8 slices (`+1` for first `cols % 8`) |
| Live byte count | `0xF828..0xF82A` (LE24, `0xF82B` status) | `0xFE28..0xFE2A` (LE24, clock-gated when stopped) |
| Q-table upload | Zigzag 128 B: `luma[64], 0x01, chroma[0..62]` | MS2131S: Zigzag 128 B (`MS_MJPEG_QTAB_ZIGZAG=1`), MS2130S: Raster 64+64 (`=0`, no `0x01`) |

`mjpeg_encoder_setup()` (under `EA = 0`):
1. Pulse `+0x20`: `0x02` -> 8 NOPs -> `0x00` -> `0x01` (clears internal Q-table RAM).
2. Disarm head (`+0x00..+0x03 = 0x00`).
3. Write slice geometry, `CFG_B`, `BLK0 = 21 10 00 00`, `BLK1/2 = 11 07 00 00`, `CFG_C = 00 01`.
4. Reload all 128 Q-table bytes unconditionally (`+0x26 = 0`, 128 writes to `+0x27`).
5. Write LE16 `ENC_WIDTH`/`ENC_HEIGHT` (`+0x21..+0x24`), arm head (`00 00 00 01`).

Four quality rows (`mjpeg_qtab`, ITU-T T.81 Annex K): zigzag Q75/Q55/Q35/Q25, and MS2130S raster Q90/Q80/Q65/Q50 (chroma Q80/Q80/Q65/Q50). `mjpeg_q_default` (`MSCF` key 3): `0` auto, `1..4` pin row.

## S-Series No-Signal OSD Splash, HUD, and SDRAM Fill DMA

`-Dosd=true` (`osd.c`, V3b) renders SMPTE RP 219-1:2002 bars plus the centered 260x77 4 bpp grayscale splash from SPI NOR slot 0 (`0x01A000..0x01C719`, 10,010 B, unchecksummed) after 4 no-signal ticks when `nosig_mode == 0`. `-Dnosig=hud` (`hud.c`, mutually exclusive with `-Dosd`, S-series only) renders a diagnostic status HUD over the same SDRAM fill/window engine.

### SDRAM Solid-Fill DMA (`0xF120..0xF12A`)

| Register | Width | Purpose |
|---|---|---|
| `0xF120` | 8-bit | Write `0x03` to start, poll bit 1 (`<= 250` x `spin2(1)`), write `0x00` |
| `0xF121..0xF123` | LE24 | 32-bit word count (`0` rejected) |
| `0xF124..0xF126` | LE24 | Destination base (32-bit SDRAM word address) |
| `0xF127..0xF12A` | LE32 | Fill pattern (`[Y0,U,Y1,V]` YUY2, `[Y0..Y3]` or `[U,V,U,V]` NV12) |

YUY2/MJPEG/RGB24 OSD fills YUY2 at `0x000000` (`0x100000` words = `0x80008000`, RGB24 converts in Stage 2). NV12 OSD clears Y at `0x000000` (`0x0A0000` words = `0`) and UV at `0x0A0000` (`0x040000` words = `0x80808080`).

### Paged SDRAM Window (`0xF057`/`0xF058`) and Blit Constraints

- **SDRAM window silicon law**: While `REG_WIN_PAGE_HI[7] == 1` (`0xF058[7] == 1`), **ZERO XRAM accesses** are permitted. Stage `page_lo`, `page_hi`, pointer, and the 4 data bytes in `__data` registers, disable `EA = 0`, open `0xF057`/`0xF058`, write `dst[0..3]`, close `0xF058 = 0x00`, then restore `EA`.
- **SPI state preservation**: When streaming 16 B chunks of the 77 logo rows (130 B/row, high nibble = left px, LUT `(((n << 4) | n) * 0xF3) / 0xFF`) from flash, mask `EX0` and save/restore `spi_ahi`/`spi_alo` around `spi_read()` so Timer 0/1 stay live and HID SPI cursors are never clobbered. Under `sc_half_out = 1` below 2160p, rows are 2:1 decimated in place.
- **PLL3 clock cap**: Non-NV12 OSD (`PATH_MODE = 0x01`) caps PLL3 at 200 MHz (`OSD_PIXCLK_CAP_10K = 20000`, keeping `0xF008[2] = 0`). CPU paged writes corrupt SDRAM if PLL3 `>= 300` MHz, `0xF008[2] == 1`, or live SDRAM writes run: park capture/Stage-2/MJPEG, clear `0xF008[2]` and `0xF510[3]`, drop PLL3 to 160 MHz when target `>= 300` MHz, freeze live writes (`0xF582[3]` / `0xFE82[3]`), blit, then restore PLL3 and unmute.
