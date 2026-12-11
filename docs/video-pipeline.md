# Video Pipeline, Scaler, Color, MJPEG, and OSD

Hardware and firmware reference for the video capture path from HDMI RX input
staging through scaling, SDRAM frame rate conversion (FRC), Output Timing
Generator (OTG), VEHC color/picture processing, hardware MJPEG encoding, and
S-series V3b no-signal OSD splash rendering.

Relevant firmware and host sources:
- `firmware/src/video.c` (PLLs, input staging, OTG timing, VEHC, stream sync)
- `firmware/src/scaler.c` (V2 and V3 scalers, aspect ratio, SDRAM windows, frame rate)
- `firmware/src/mjpeg.c` (V2 single-slice and V3 8-slice MJPEG encoder, Q-tables)
- `firmware/src/osd.c` (S-series SDRAM solid-fill DMA, SMPTE RP 219 bars, splash)
- `firmware/src/irq.c` (INT1 VSYNC counter, Timer 1 1 Hz FPS counter)
- `host/crates/ms213x-proto/src/video.rs` (host-side V2/V3 pipeline decoders)

## Pipeline Architecture (V2 vs V3)

Non-S (MS2130, MS2131; V2) and S-series (MS2130S, MS2131S; V3) share the same
overall HDMI-to-SDRAM-to-USB architecture, but V3 replaces the 1-stage scaler
with a 2-stage scaler, expands SDRAM routing to three window blocks, adds native
NV12 and RGB24 output paths, and relocates the VEHC, MJPEG, and USB streamer
MMIO blocks.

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

| Block | Non-S (V2) | S-Series (V3) | Notes |
|---|---|---|---|
| Input staging | `0xF030..0xF03A` | `0xF130..0xF136` | Redesigned register layout on V3 |
| Pre-SDRAM scaler | `0xF601..0xF60F` | `0xF604..0xF618` | Stage A (V2) / Stage 1 (V3) |
| Post-SDRAM scaler | `0xF65B..0xF663` | `0xF622..0xF637` | Q12 ratio (V2) vs direct-size (V3) |
| OTG timing | `0xF621..0xF651` | `0xF638..0xF65D` | V2 has 3 windows + borders; V3 has 2 |
| VEHC picture ctrl | `0xF6B0..0xF6EA` | `0xFC80..0xFCBA` | Identical offsets from `REG_VEHC_BASE` |
| MJPEG encoder | `0xF800..0xF82B` | `0xFE00..0xFE67` | 1 slice (V2) vs 8 slices (V3) |
| USB video streamer | `0xF120..0xF12E` | `0xF720..0xF72E` | Frees `0xF120..0xF12A` for fill DMA on V3 |

## Input Staging and Color Space Contract

`input_colour_format_apply()` in `firmware/src/video.c` translates detected
HDMI RX color space, quantization range, deep color depth, and pixel repetition
into the input staging registers before the scaler runs.

### Deep Color Scaling

Deep color (10/12 bpc) reports the raw TMDS clock rate in `meas->pixclk`.
`scale_in_pixclk_dc()` divides `in_timing.pixclk` by `bpc / 8` (4/5 for 10 bpc,
2/3 for 12 bpc, 1/2 for 16 bpc) so downstream SDRAM write-rate checks and
scaler decisions see the true pixel rate, while `locked_tmds` stays at the raw
TMDS clock for HDMI audio ACR math.

### Non-S (V2) Input Staging (`0xF030..0xF03A`, `0xF007`)

| Register | Name | Purpose |
|---|---|---|
| `0xF007[6:4]` | `REG_CAPTURE_CTL` | Pixel mux: `0x00` normal, `0x20` line x2 (4:2:0 or 1920x2160), `0x70` UHD |
| `0xF030` | `REG_IN_FORMAT_A` | Bit 0 UHD/4:2:0 pre-decimator, bit 1 4:2:2, bit 4 normal enable (`0x10`), bit 5 4:2:0 |
| `0xF031` | `REG_IN_WIN_CTRL` | Bit 0 enable, bit 7 custom H-crop window (`0xF032..0xF037`) |
| `0xF038` | `REG_IN_COLOUR_CTRL` | Bit 1 non-RGB input (`0x02`), bit 5 doubled 1920-pixel line (`0x20`) |
| `0xF039` | `REG_IN_FORMAT_B` | Input CSC and RGB quantization control (see below) |
| `0xF03A[7:4]` | `REG_IN_PIXEL_REP` | AVI InfoFrame pixel repetition factor `clk_rpt` |

- **Fixed 2:1 UHD pre-decimator**: Whenever `meas->vactive == 2160` or input is
  YCbCr 4:2:0, V2 sets `in_predec_4k = 1` and enables a fixed 2:1 horizontal
  and vertical pre-decimator (`in_timing.pixclk >>= 2`, horizontal/vertical
  timing fields `>>= 1`, sync polarity forced to +H/+V). If active width or
  horizontal offset deviates from standard 3840 with offset 384 by more than
  10 px or 3 px respectively, `REG_IN_WIN_CTRL[7]` programs a custom crop box
  in `0xF032..0xF037`. Outside 4K pre-decimation, `scaler_apply_state()`
  explicitly clears `REG_IN_WIN_CTRL[7]` so stale crop coordinates never clip
  subsequent non-4K modes.
- **V2 pixel repetition quirk (`0xF03A`)**: Writing `clk_rpt` to
  `REG_IN_PIXEL_REP[7:4]` does not decimate pixels before Stage A
  (`REG_SCALER_IN_W`, `0xF604`). The firmware keeps `0xF604` at the full TMDS
  link width (for example 1440 for 2x-repeated 720x480i/576i) and divides only
  the logical display width by `clk_rpt + 1` inside `scaler_compute_aspect()`.

### V2 RGB-to-YCbCr CSC (`0xF039`) and Quantization Contract

On V2, `REG_IN_FORMAT_B` (`0xF039`) controls both input color space selection
and Full-vs-Limited RGB quantization scaling:

| Bit(s) | Mask | Meaning |
|---|---|---|
| `[7,5,2]` | `0xA4` | Base CSC enable + BT.709 matrix (bit 5 = `0x20` selects BT.709) |
| `[4]` | `0x10` | Full-to-Limited RGB range scaling (0..255 -> 16..234) |
| `[1:0]` | `0x03` | Input color space: `0` RGB, `1` YCbCr 4:4:4, `2` YCbCr 4:2:2, `3` bypass |

Why `0xB4` vs `0xA4` matters:
- Stock non-S firmware writes `0xA4` unconditionally for RGB, leaving Full-range
  RGB unscaled into a Limited-range YCbCr container or crushing/clipping levels.
- Open firmware inspects AVI InfoFrame quantization `avi_q_yq[1:0]` (`q`),
  HDMI/DVI mode `hdmi_flag`, and `vic`:
  - Full-range RGB (`q == 2`), DVI sources (`hdmi_flag == 0`), or default
    quantization on IT/VGA timings (`q == 0` with `vic == 0` or `vic == 1`) set
    bit 4 (`0xF039 = 0xB4`), scaling Full RGB (0..255) cleanly into Limited
    BT.709 YCbCr (16..234).
  - Limited-range RGB (`q == 1`, or `q == 0` on CEA video VICs >= 2) keeps
    bit 4 clear (`0xF039 = 0xA4`), avoiding double compression.
- On V3 (MS2130S/MS2131S), the hardware RGB-to-YUV CSC is fixed unity-gain
  BT.709 Full. Host capture software (OBS, FFmpeg, HyperHDR) should treat
  S-series RGB-sourced YUY2/NV12 as BT.709 Full, and V2 YUY2 as BT.709 Limited.

### S-Series (V3) Input Staging (`0xF130..0xF136`)

| Register | Name | Purpose |
|---|---|---|
| `0xF130` | `REG_S_IN_FMT` | `0x10 | code`: `0` RGB, `1` YCbCr 4:4:4, `2` YCbCr 4:2:2 (`0x12` in YUY2 transparent bypass), `3` YCbCr 4:2:0 |
| `0xF131` | `REG_S_IN_WIN` | Bit 3 (`0x08`) enable; bit 5 (`0x20`) YCbCr 4:2:0 flag (must be cleared on non-4:2:0) |
| `0xF135` | `REG_S_IN_CSC` | Bit 3 (`0x08`) normal CSC/staging enable; `0x0A` (bit 1 set) in YUY2 transparent bypass |
| `0xF136` | `REG_S_IN_OUT` | Output path format: `0x00` YUY2/NV12/MJPEG, `0x08` RGB24, `0x0C` bit-exact RGB24 bypass |

On YCbCr 4:2:0 input, V3 does not run a 2:1 UHD pre-decimator. Instead it sets
`0xF131[5] = 1`, loads the fixed 31-byte PLL5 preset (`spll5_preset` into
`0xD240..0xD25E` with `REG_PIXCLK_DIV |= 0x04`), sets `REG_CAPTURE_CTL[4] = 1`,
and doubles horizontal timing fields (`hactive`, `htotal`, `hoffset`,
`hsyncwidth`) when `hactive <= 2048`. Open firmware explicitly clears
`0xF131[5]` on non-4:2:0 inputs so switching from 4K60 4:2:0 back to RGB does
not leave a stale half-width latch.

## VEHC Picture Controls and Bypass Policy

VEHC lives at `0xF6B0` on V2 and `0xFC80` on V3 (`REG_VEHC_BASE`), exposing the
same relative offsets:

| Offset | Register | Purpose |
|---|---|---|
| `+0x00` | `REG_SHARPNESS` | Bit 0 enables peaking filter (default off to avoid ringing halos) |
| `+0x04` | `REG_PIC_F6B4` (`PK_GAIN_HP`) | Peaking gain when `REG_SHARPNESS[0]` is enabled (`0x7A` stock, `0x5A` natural, `0x00` minimum) |
| `+0x0E` | `REG_LUMA_PROC` | `0x11` bypasses luma processing; `0x00` enables brightness/contrast |
| `+0x0F` | `REG_CHROMA_PROC` | `0x11` bypasses chroma processing; `0x00` enables hue/saturation |
| `+0x10` | `REG_BRIGHTNESS` | Signed 8-bit offset (0 = neutral) |
| `+0x11` | `REG_CONTRAST` | Unsigned 8-bit gain (128 = 1.0x neutral) |
| `+0x12` | `REG_SATURATION` | Unsigned 8-bit gain (128 = 1.0x neutral) |
| `+0x13` | `REG_HUE` | Signed 8-bit phase offset (0 = neutral) |
| `+0x39` | `REG_VIDEO_MUTE` | Bit 0 mutes live video (shows colorbar/black/mute state) |
| `+0x3A` | `REG_TST_PAT_SEL` | `[4:0]` built-in colorbar test pattern selector |

UVC Processing Unit sliders use 0..100 with midpoint 50. `vehc_apply_pu()` maps
brightness/hue to signed -128..+127 around 0, and contrast/saturation to
0..255 around 128.

Why neutral VEHC stays bypassed (`0x11`):
- Even at neutral settings (`brightness=0, contrast=128, hue=0, saturation=128`),
  passing video through the active VEHC block (`0x00`) introduces a -1 LSB
  attenuation on peak chroma values.
- `vehc_range_apply()` therefore keeps `REG_LUMA_PROC = 0x11` and
  `REG_CHROMA_PROC = 0x11` whenever all four PU sliders are at 50 and
  `mjpeg_vehc_mode == 0`. Moving any PU slider off 50 immediately engages VEHC
  (`0x00`).
- Enabling `mjpeg_vehc_mode = 1` (`MSCF` key 4) restores the legacy boosted
  MJPEG midpoint (`brightness = -11`, `contrast = 148`, `hue = 0`,
  `saturation = 180`).
- `REG_SHARPNESS[0]` is forced off in MJPEG, raw bypass, and S-series
  transparent RGB24 bypass, and otherwise follows `cfg_live.sharpness` (default
  off).

### Raw Bypass Modes (`raw_bypass_mode`, `0..3`)

Configured via `-Draw_bypass=0..3` or `MSCF` key 1:

| Value | Bits | Effect |
|---|---|---|
| `0` | None | Normal pipeline (VEHC bypassed only when PU sliders are neutral) |
| `1` | `RAW_BYPASS_VEHC_BIT` (`0x01`) | Forces VEHC bypass (`0x11`), sharpness off; on V2 sets `REG_SCALER_STROBE[7] = 1` and disables the bandwidth width-halving throttle; on V3 forces transparent RGB24 bypass |
| `2` | `RAW_BYPASS_422_BIT` (`0x02`) | Bit 1 alone has no V2 4:2:2 effect unless bit 0 is also set; on V3 forces transparent RGB24 bypass |
| `3` | `0x03` | On V2: transparent raw 4:2:2 pass-through (`0xF030 = 0x02`, `0xF039 = 0x00`, bypasses CSC, pre-decimator, VEHC, and scaler width throttle; useful for raw digital transport such as `hsdaoh`). On V3 YUY2: transparent YUY2 pass-through (`0xF130 = 0x12`, `0xF135 = 0x0A`, `0xF618 = 0x11` disabling chroma interpolation, `0xFC80 = 0x00`, `0xFC8E/0xFC8F = 0x11`). On V3 RGB24: bit-exact zero-SDRAM RGB24 pass-through (`0xF130 = 0x11`, `0xF131 = 0x08`, `0xF136 = 0x0C`, `PATH_MODE = 0x20`, zero CSC/sharpening/VEHC) |

On V3, even with `raw_bypass_mode == 0`, 1:1 progressive HDMI RGB -> UVC RGB24
capture with neutral PU sliders and matching refresh rate (`s_vf_matched()`)
automatically enters `PATH_MODE = 0x20` transparent RGB24 bypass and exits it
cleanly if a host moves any PU slider off 50 (`stream_state_sync()` sets
`vs_dirty = 1` on the neutrality edge). When `raw_bypass_mode == 3`, V3 RGB24
relaxes `s_vf_matched()` on 1:1 progressive inputs so non-60 Hz `hsdaoh`/MISRC
sources stay in zero-SDRAM `PATH_MODE = 0x20` (1080p) instead of falling back
to SDRAM RGB24 (capped at 1280x720).

## Non-S (V2) Scaler, Aspect Ratio, and 170 Mpx/s SDRAM Cliff

V2 splits scaling around the single SDRAM frame buffer (`0xF580..0xF5AF`):
- **Stage A (pre-SDRAM downscaler, `0xF601..0xF60F`)**: Scales `sc_src_w x sc_src_h`
  down to the SDRAM storage window `sc_win_w x sc_win_h` (capped at 1920x1080).
  Horizontal decimation (`REG_SCALER_HDECIM`, `0xF601[5:2]`) selects 1x/2x/4x/8x/12x
  taps (`0x04, 0x08, 0x10, 0x20, 0x30`), while `0xF601[1:0]` controls the
  horizontal half-pixel column blur filter (cleared to `0x00` on `ratio < 1U`
  and committed via `0xF600[0]` strobe for 1:1 pixel-exact output). Vertical
  decimation (`0xF609`) selects `0x03, 0x00, 0x24, 0x44` based on
  `(src - 1) / win`.
- **Stage B (post-SDRAM upscaler, `0xF65B..0xF663`)**: Scales `sc_win_w x sc_win_h`
  up to the active display box `sc_disp_w x sc_disp_h` using unsigned Q12 ratios
  in `REG_HSCALE` (`0xF65B`) and `REG_VSCALE` (`0xF65D`):
  `round((win << 12) / disp)` clamped to `[1, 0x1000]`.

### V2 Hardware Pillarbox / Letterbox (`aspect_mode`, `MS_CAP_ASPECT_MODE`)

When `cfg_live.aspect_mode == 1` (`MSCF` key 19, V2 only), `scaler_compute_aspect()`
fits the logical input aspect ratio `(ar_w : sc_src_h)` inside the requested UVC
frame `sc_dst_w x sc_dst_h`, producing an even-aligned centered active picture
box `sc_disp_w x sc_disp_h` with even offsets `sc_pad_x` / `sc_pad_y` (margins
of <= 4 px snap to full frame):

- `REG_OTG_WIN2` (`0xF63A..0xF645`): Outer UVC active area `[hs, hs + hactive, vs, vs + vactive]`.
- `REG_OTG_WIN1` (`0xF62E..0xF639`) and `REG_OTG_WIN3` (`0xF646..0xF651`):
  Centered inner picture box `[hs + sc_pad_x, ..., vs + sc_pad_y, ...]`.
- `REG_OTG_BORDER_Y/CB/CR/CTRL` (`0xF668..0xF66B`): Initialized to
  `0x10, 0x80, 0x80, 0x02` for limited-range black border fill.
- **2-pixel trailing edge fix**: `REG_SCALE_WIN_W` (`0xF660`) and
  `REG_SCALE_WIN_H` (`0xF662`) MUST be programmed with `sc_disp_w` and
  `sc_disp_h` (the inner box), not `sc_dst_w`/`sc_dst_h`, or the right/bottom
  edge of the scaled picture smears a 2-pixel artifact into the border.

Why hardware aspect mode is V2-only:
- On V3 silicon, moving `WIN1.vs >= WIN2.vs + 2` for top letterboxing stalls
  UVC frame delivery at 0 bytes, NV12 pillarbox drops `pad_x` bytes per frame
  and breaks host stride alignment, and `0xF668..0xF66B` are read-as-zero and
  write-ignored. `MS_CAP_ASPECT_MODE` (`0x80`) is therefore cleared on V3.

### V2 SDRAM Bandwidth Budget and 170 Mpx/s Write-Rate Cliff

`scaler_compute_win()` in `firmware/src/scaler.c` enforces three constraints on
`sc_win_w` (unless `RAW_BYPASS_VEHC_BIT` is set):

1. **2560-wide clean 3:2 rule**: For `2560 x >=1080` at >= 49 Hz captured to
   1920x1080 at > 50 fps, `sc_win_w` is set to 1280 so Stage B performs a clean
   3:2 horizontal upscale (`HSCALE = 0x0AAB`).
2. **170 Mpx/s SDRAM write-rate cliff**: When `in_predec_4k == 0`, V2 SDRAM
   input writes visibly tear if the effective post-Stage-A pixel rate
   `(in_pclk * sc_win_w) / sc_src_w` exceeds 170 Mpx/s (`17000` in 10 kHz
   units). Examples verified on silicon:
   - 2560x1080@60 -> 1920x1080: effective rate is 139.2 Mpx/s -> keeps
     `sc_win_w = 1920` (1:1 horizontal sharpness).
   - 3440x1440@50 -> 1920x1080: effective rate is 148.1 Mpx/s -> keeps
     `sc_win_w = 1920`.
   - 3440x1440@60 -> 1920x1080: effective rate at 1920 exceeds 170 Mpx/s ->
     drops to `sc_win_w = 1280` (119.0 Mpx/s) cleanly without tearing.
3. **Combined read+write pixel budget**: `sc_win_w * sc_win_h * (in_fps + out_fps)`
   must stay within `PIXEL_BUDGET = 248,832,000` (equivalent to 1920x1080 at
   120 total fps); otherwise `sc_win_w` is halved. Finally, `sc_win_w` is
   rounded down to an even number to preserve 4:2:2 chroma pairing.

## S-Series (V3) 2-Stage Scaler, SDRAM Windows, and Dual-Pixel NV12

V3 separates downscaling and upscaling across two dedicated blocks:
- **Stage 1 (pre-SDRAM downscaler, `0xF604..0xF618`)**: Always performs
  downscaling (`sc_win_w = min(sc1_in_w, sc2_out_w)`, `sc_win_h = min(sc_src_h, sc_dst_h)`).
  Stage 1 output width is mirrored to `REG_S_CAP_OUT_W` (`0xF11C`).
  `REG_S_SC1_FMT` (`0xF618`) selects capture packing (`[2:0]`: `0` RGB24 / direct
  MJPEG, `1` YUY2 / scaled MJPEG, `3` NV12) and bit 4 (`0x10`) disables chroma
  interpolation (`0x11` for V3 `raw_bypass_mode == 3` YUY2 transparent bypass).
- **Stage 2 (post-SDRAM direct-size upscaler, `0xF622..0xF637`)**: Operates in
  direct-size mode (`REG_S_SC2_HMODE` `0xF632` and `REG_S_SC2_VMODE` `0xF633`
  bit 7 = 1; bit 1 = 1 bypasses when `in == out`, so `0x82` is 1:1 bypass and
  `0x80` is active upscale). The legacy Q12 registers (`0xF62E`/`0xF630`) are
  unused in direct-size mode. Output packing is set by `0xF636`/`0xF637`:
  `0x12`/`0x01` for YUY2/MJPEG, `0x42`/`0x00` for NV12, and `0x0A`/`0x04` for
  RGB24.
- **RGB24 SDRAM cap**: Because RGB24 stores 3 bytes per pixel, scaled/buffered
  RGB24 (`PATH_MODE != 0x20`) caps `sc_win_w <= 1280` and `sc_win_h <= 720` so
  a frame fits inside one 1M-word (4 MiB) SDRAM buffer.

### V3 `XRAM_PATH_MODE` (`0x1F00`) and Three SDRAM Window Blocks

V3 instantiates three identical SDRAM window controllers at `0xF580` (main
scaler / NV12 Y), `0xF860` (MJPEG ring), and `0xFE80` (NV12 UV). Inactive
blocks always have their `+0x01` and `+0x0B` enable bits cleared.

| `PATH_MODE` (`0x1F00`) | Active Block(s) | Buffer Layout (32-bit SDRAM words) | Use Case |
|---|---|---|---|
| `0x01` | `0xF580` | 2 x 1M (`0x000000..0x0FFFFF`, `0x100000..0x1FFFFF`) | No-signal, OSD (non-NV12), or `in_vf + 90 < out_vf` double buffer |
| `0x02` | `0xF580` | 1 x dynamic end (`0x000000..end`) | Scaler single buffer (YUY2, scaled RGB24, scaler-path MJPEG <= 1080p60) |
| `0x10` | `0xF580` + `0xFE80` | Y: `0x000000..0x09FFFF` / `0x100000..0x19FFFF`; UV: `0x0A0000..0x0FFFFF` / `0x1A0000..0x1FFFFF` | NV12 dual-plane capture and NV12 OSD |
| `0x24` / `0x44` | `0xF860` | 2 x 1M + frame tick (`0xF14F = 0x00`) | High-fps MJPEG (1080p120/240, 1440p144) when `in_vf + 90 < out_vf` |
| `0x28` / `0x48` | `0xF860` | 1 x 2M ring (`0x000000..0x1FFFFF`) + frame tick (`0xF14F = 0x03`) | Direct 4K MJPEG (`0x28`) or scaled/DCI 4K MJPEG (`0x48`) |
| `0x20` | None | All 3 SDRAM windows disabled (`0xF06C[0] = 1`) | 1:1 progressive RGB24 pass-through bypass |

For `PATH_MODE & 0x0C` (MJPEG ring on `0xF860`), `s_mjpeg_tick_setup()` programs
the 150 MHz frame-tick pacer at `0xF141..0xF151`:
`frame_ticks = (1000000 / fps) * 150`, margin = `0x0000F424` (62,500),
`active_ticks = frame_ticks - 62500`. When `PATH_MODE & 0x40` is set (scaled
high-fps/DCI-4K MJPEG), OTG genlocks to the HDMI input refresh rate while the
tick block paces USB output, and `s_direct_mjpeg_vtotal_adjust()` matches
`out_timing.vtotal` and line delay (`0xF664`) to the input raster.

### Dual-Pixel Mode and NV12 Raster Geometry

- **Dual-pixel switches (`0xF007[6:5]` paired with `0xF06C[2:1]`)**:
  - `sc_half_out = 1` (`0xF007[6] = 1`, `0xF06C[2] = 0`) activates on NV12 when
    `sc_dst_w > 1920` or `1920` at > 60 fps, and on DCI 4K MJPEG (`sc_dst_w >= 4096`).
    It halves `sc2_out_w`, `OTG_HTOTAL`, and `OTG_WIN.he - hs` (leaving
    `hoffset` and `hsyncwidth` unhalved). Because the hardware divides PLL3
    internally by 2 in dual-pixel output mode, PLL3 is still programmed using
    the full unhalved `out_timing.htotal`.
  - `sc_half_in = 1` (`0xF007[5] = 1`, `0xF06C[1] = 0`) halves `sc1_in_w` on
    >= 298 MHz inputs (or >= 290 MHz YCbCr 4:2:0) unless running 1:1 non-NV12
    at matching refresh rate.
- **NV12 line stride and vertical raster**: NV12 packs 4 Y pixels (or 2 UV
  pairs) per 32-bit SDRAM word, so `sc_win_w` is rounded to a multiple of 4 and
  SDRAM line stride (`+0x17`/`+0x19`) is `sc_win_w / 4` (compared to
  `sc_win_w / 2` for YUY2 and `((sc_win_w / 2) * 3 + 1) / 2` for RGB24). NV12
  transports chroma as extra OTG lines below the luma raster:
  ```text
  otg_vt = out_timing.vtotal + (out_timing.vactive >> 1)
  ve     = out_timing.voffset + ((out_timing.vactive * 3) >> 1) + 7
  ```
- **No-signal NV12 single-buffer rule**: On live HDMI input, NV12 uses
  dual-buffer ping-pong handshaking (`0xF5BF = 0x07`, window enables `0x2B` /
  `0xA0`). When there is no live HDMI signal (or during OSD splash), the
  dual-buffer handshake deadlocks OTG readout because no new input frames flip
  the buffer. `scaler_apply_state()` therefore switches NV12 to free-running
  single-buffer mode (`0xF5BF = 0x00`, enables `0x23` / `0x80`) whenever
  `signal_present == 0` or `osd_logo_active != 0`.

## SDRAM FRC, Deinterlacer Toggle, OTG, and VSYNC Telemetry

### Frame Rate Conversion (FRC)

`frame_rate_mode()` controls frame-drop vs frame-repeat behavior across the
SDRAM buffer using window register bits `+0x0E[5,1]` (`0x22`) and `+0x02[7]`
(`0x80`):
- On V2: set when `in_vf > out_vf` (decimate excess input frames); cleared
  otherwise (repeat frames cleanly).
- On V3: always set on `PATH_MODE = 0x02` single-buffer, always cleared on
  `PATH_MODE & 0x0C` (MJPEG ring) and `PATH_MODE & 0x10` (NV12 dual-plane), and
  selected by `in_vf > out_vf` on `PATH_MODE = 0x01`.

### Hardware Deinterlacer Toggle (`MSCF` Key 20, UVC XU CS 8)

Interlaced inputs report `(in_timing.polarity & 1) == 0` and deliver field
height (`sc_src_h >>= 1`) to the pre-SDRAM scaler (`in_vfreq_x100` is halved to
frame rate). `scaler_window_apply()` calls `rx_interlace_set()` whenever the
input is interlaced and `cfg_live.deinterlace == 0` (auto):
- On V2: sets `0xF582[6]` and `0xF5A4[2]` (activating field overlap with SDRAM
  Window 3 at `0x180000..0x1FFFFF`).
- On V3: sets `0xF582[6]` (or `0xF862[6]` on MJPEG ring) plus `0xFE82[6]` on
  NV12 UV.
- Setting `deinterlace = 1` (bypass) keeps these bits cleared, passing raw
  fields through for external/host deinterlacing.

### Output Clocking, OTG Watchdog, and VSYNC / FPS Telemetry

- **V2 output clock**: `frame_rate_apply()` chooses integer divider `div`
  (3..240) and `out_timing.htotal = (480000000 / div) / (stream_fps * vtotal)`
  above `min_ht`, then programs the fractional pixel PLL (`0xD140`) to
  `96000 / div` (10 kHz units, 48..340 MHz) and writes `div - 1` to
  `REG_PIXCLK_DIV` (`0xF006`).
- **V3 output clock**: `frame_rate_apply()` computes
  `clk_10k = (htotal * otg_vt * pll_fps) / 10000` (clamped to 4..600 MHz, floor
  40 MHz for MJPEG) and programs fractional PLL3 (`0xD1C0`). If MJPEG runs at
  >= 300 MHz (or direct 4:2:0 >= 200 MHz), `REG_SYS_F008[2]` is set. Note that
  3840x2160 YUY2 at 30 fps is capped to 25 fps to stay within USB 3.0 UVC bulk
  headroom.
- **V2 OTG stall watchdog**: `video_housekeeping_poll()` monitors `frame_count`
  (incremented every 5 ms by Timer 0). If `REG_OTG_STROBE[0]` stays stuck high
  and `REG_CAP_ACT_F041` remains 0 across 1,428 polls, `capture_restart()`
  resets and re-arms the capture/OTG/MJPEG path.
- **INT1 VSYNC and Timer 1 FPS measurement (`firmware/src/irq.c`)**:
  External interrupt `INT1` fires once per OTG VSYNC, incrementing the 32-bit
  little-endian VSYNC counter at `XRAM_TELEMETRY_BASE + 0x1C..0x1F`
  (`0x1F3C..0x1F3F`) and a 1-second pulse counter `int1_tick_count`. 32-bit
  Timer 1 (`T1_BC..T1_BF`, loaded for exact 1 s at 24 or 48 MHz) latches
  `int1_tick_count` into `XRAM_TELEMETRY_BASE + 0x1B` (`0x1F3B`) and resets it,
  providing live measured output FPS without disturbing the OTG clock.
- **Stream stop cleanup**: `video_path_stop()` clears `REG_CAP_PATH_F04C[1:0]`
  on V2 and `REG_CAP_PATH_F04C[2:0]` on V3, disables the MJPEG encoder,
  asserts capture hold (`0xF050[0]`), and parks SDRAM/video gates while
  preserving USB reset bits (`0xF00B[1:0]` on V2, `[2:0]` on V3).

## Hardware MJPEG Encoder (V2 1-Slice vs V3 8-Slice)

The MJPEG encoder sits at `0xF800` on V2 and `0xFE00` on V3 (`firmware/src/mjpeg.c`).
Note the mixed endianness inside the register block:
- `REG_MJPEG_FRAME_HEIGHT` (`+0x04`), `REG_MJPEG_128PX_LAST` (`+0x0A`), and
  `REG_MJPEG_FRAME_WIDTH` (`+0x0C`) are **big-endian 16-bit**.
- `REG_MJPEG_ENC_WIDTH` (`+0x21`) and `REG_MJPEG_ENC_HEIGHT` (`+0x23`) are
  **little-endian 16-bit**.

| Feature | Non-S (V2, `0xF800`) | S-Series (V3, `0xFE00`) |
|---|---|---|
| Slices | 1 slice (`CFG_A = 0x01 0xE2`, `CFG_B = 0x00 0x01 0x00 0x00`) | 8 slices (`CTRL[7:6] = 00`, `CFG_A = 0x01 0xE6`, `CFG_B = 0x00..0x00`) |
| Slice register banks | Bank 0 only (`0xF804..0xF80B`) | Bank 0 (`0xFE04..0xFE0B`) + Banks 1..7 (`0xFE30..0xFE67`, 8 B each) |
| MCU geometry | 4:2:2 16x8 MCU; `(w * h / 128) - 1` | `cols = w / 16`, `rows = h / 8`; `cols` split across 8 slices (`base_cols + 1` for first `cols % 8` slices) |
| Live frame byte count | `0xF828..0xF82A` (24-bit LE; `0xF82B` status) | `0xFE28..0xFE2A` (24-bit LE; clock-gated block echoes latched byte when stopped) |
| Q-table upload layout | Zigzag 128 B: `luma[64], 0x01, chroma[0..62]` | MS2131S: Zigzag 128 B (`MS_MJPEG_QTAB_ZIGZAG=1`); MS2130S: Raster 64+64 (`MS_MJPEG_QTAB_ZIGZAG=0`, no `0x01` separator) |

### Programming Sequence and Quality Rows

`mjpeg_encoder_setup()` always runs under `EA = 0`:
1. Pulse reset: write `0x02` to `REG_MJPEG_CTRL` (`+0x20`), hold 8 NOPs, write
   `0x00`, then write `0x01` (enable; on V3, bits `[7:6] = 00` select 8 slices).
2. Disarm encoder head (`+0x00..+0x03 = 0x00`).
3. Write slice height/MCU counts, width, `CFG_B`, fixed 4:2:2 SOF/component
   descriptors (`BLK0 = 21 10 00 00`, `BLK1/2 = 11 07 00 00`, `CFG_C = 00 01`).
4. Load the 128-byte quantization table unconditionally after reset (`+0x26 = 0`
   then 128 writes to `+0x27`). Reset clears the internal Q-table RAM, so
   skipping the reload after a reset produces corrupt frames.
5. Write LE16 `ENC_WIDTH`/`ENC_HEIGHT` (`+0x21..+0x24`), then arm head
   (`+0x00..+0x03 = 00 00 00 01`).

Four quality presets (rows 0..3) are compiled into `mjpeg_qtab` using ITU-T
T.81 Annex K scaling (zigzag builds: Q75, Q55, Q35, Q25; MS2130S raster build:
tuned high-detail row 0 + Q80, Q65, Q50). `cfg_live.mjpeg_q_default` (`MSCF`
key 3) selects automatic (`0`) or pins rows 1..4.

## S-Series V3b No-Signal OSD Splash and SDRAM Fill DMA

When compiled with `-Dosd=true` (`MS_ENABLE_OSD=1`, S-series only),
`firmware/src/osd.c` renders a SMPTE RP 219-1:2002 color bar background plus
the centered 260x77 4 bpp grayscale splash bitmap stored in SPI NOR slot 0
(`0x01A000..0x01C719`, 10,010 bytes, unchecksummed) whenever `nosig_mode == 0`
and no HDMI signal is present for 4 debounce ticks.

### SDRAM Solid-Fill DMA Engine (`0xF120..0xF12A`)

Because V3 relocated the USB video streamer from `0xF120` to `0xF720`,
`0xF120..0xF12A` is a dedicated 32-bit SDRAM solid-fill DMA engine:

| Register | Width | Purpose |
|---|---|---|
| `0xF120` | 8-bit | `REG_SDRAM_FILL_CTRL`: write `0x03` to start, poll bit 1 (`0x02`) until 0 (up to 250 polls with `spin2(1)`), then write `0x00` |
| `0xF121..0xF123` | 24-bit LE | Word count (number of 32-bit SDRAM words to fill; 0 is rejected) |
| `0xF124..0xF126` | 24-bit LE | Destination base address in 32-bit SDRAM words |
| `0xF127..0xF12A` | 32-bit LE | 4-byte fill pattern written per word (`[Y0, U, Y1, V]` for YUY2, `[Y0..Y3]` or `[U, V, U, V]` for NV12) |

For YUY2/MJPEG/RGB24 OSD, the canvas is packed YUY2 at word base `0x000000`
(`0x100000` words cleared with `0x80008000` -> bytes `00 80 00 80`; RGB24 UVC
streams convert SDRAM YUY2 to RGB24 at Stage 2). For NV12 OSD, the Y plane at
`0x000000` (`0x0A0000` words) is cleared with `0x00000000` and the UV plane at
`0x0A0000` (`0x040000` words) is cleared with `0x80808080`.

### Paged SDRAM Window (`0xF057`/`0xF058`) and Bitmap Blitting

After the 39-step SMPTE bar + dark plate fill completes via `0xF120`, the CPU
streams the 77 logo rows (130 bytes/row, high nibble = left pixel, low nibble =
right pixel) from SPI flash in 16-byte chunks (masking only `EX0` around SPI
reads so Timer 0/1 stay live while preventing USB HID SPI races) and maps 4 KiB
SDRAM pages (1,024 32-bit words) into XDATA `0x8000..0x8FFF`:

- `REG_WIN_PAGE_LO` (`0xF057`): `page[7:0] = (word_addr >> 10) & 0xFF`
- `REG_WIN_PAGE_HI` (`0xF058`): `0x80 | ((page >> 8) & 0x7F)` to open, `0x00` to close
- Offset in window: `0x8000 + ((word_addr & 0x03FF) << 2)`
- Nibble-to-luma LUT (`osd_luma_lut[16]`): `(((n << 4) | n) * 0xF3) / 0xFF`
  (0..243); zero byte pairs are skipped to preserve the dark plate background.
  When dual-pixel output (`sc_half_out = 1`) is active below 2160p, rows are
  horizontally decimated 2:1 in place before blitting so aspect ratio stays
  correct.

### OSD PLL3 Clock Cap and Blit Workarounds

Why `osd.c`, `scaler.c`, and `video.c` enforce strict clock rules during OSD:
- **200 MHz non-NV12 PLL3 cap**: On non-NV12 OSD (`PATH_MODE = 0x01`),
  `frame_rate_apply()` caps PLL3 at 200 MHz (`OSD_PIXCLK_CAP_10K = 20000`) so
  the Stage-2-to-MJPEG path stays centered and `REG_SYS_F008[2]` remains 0.
- **Temporary drop below 300 MHz while blitting**: CPU paged writes through
  `0x8000..0x8FFF` corrupt SDRAM if PLL3 runs at >= 300 MHz or if
  `REG_SYS_F008[2]` is set or live SDRAM capture writes are active. During
  `video_restart_begin()` and `frame_rate_apply()`, open firmware parks
  capture/Stage-2/MJPEG, clears `REG_SYS_F008[2]` and `REG_RX_F510[3]`,
  temporarily drops PLL3 to 160 MHz whenever target PLL3 >= 300 MHz, draws the
  complete splash while `REG_RX_F582[3]` / `REG_S_NV12_UV_FE82[3]` freeze live
  writes, then restores PLL3 and unmutes video.
