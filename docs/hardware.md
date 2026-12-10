# MS213x Hardware Notes

Reference notes for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S silicon
and open firmware internals. For full register and wire definitions, see
[ms213x.h](../firmware/include/ms213x.h), [dwc3.h](../firmware/include/dwc3.h),
and [ms213x-proto](../host/crates/ms213x-proto/).

## Chips

| Chip | VID:PID | `0xFF00` | CPU Clock | Code / Flash Format | Features | Package |
|---|---|---|---|---|---|---|
| MS2130 | `345f:2130` | `A7`/`B7 13 0A` | 24 MHz | Flat V2 (`<= 0xFC00`, 64 KiB RAM) | YUY2, MJPEG, V2 HW aspect | QFN-64 |
| MS2131 | `345f:2131` | `A7`/`B7 13 0A` | 24 MHz | Flat V2 (`<= 0xFC00`, 64 KiB RAM) | +HDMI TX, SPDIF/I2S, 8 GPIO | LQFP-100 |
| MS2130S | `345f:2132` | `C7 13 0A` | 24 MHz | Banked V3a (`98,356 B`, 96 KiB RAM) | +NV12, RGB24, raster Q-table | QFN-64 |
| MS2131S | `345f:2133` | `C7 13 0A` | 48 MHz | Banked V3a/V3b (`116,736 B`, 96 KiB RAM) | +NV12, RGB24, HDMI TX, CJC8988, 10 GPIO | LQFP-100 |

- `0xFF00` only distinguishes non-S (V2) vs S-series (V3), never `30` vs `31`.
- **RAM-copy boot (no XIP)**: both V2 and V3 mask boot ROMs copy the entire
  firmware image from SPI NOR into internal code SRAM at reset (64 KiB flat on
  V2; 96 KiB banked on V3). Larger SPI flash chips do not expand code space.
- **No hardware CEC pin**: none of the packages bond out HDMI CEC (pin 13 is NC
  on reference boards). Custom boards wanting CEC can bit-bang it on a spare
  5V-tolerant GPIO (`GPIO6`/`GPIO7` via `P2`/`P3` SFRs) or use an external MCU.
- **LQFP-100 pin delta**: `MS2131` -> `MS2131S` repurposes GND pins 56 (`GPIO14`
  / `P0.6`, mic detect on vendor boards) and 99 (`GPIO13` / `P0.5`).

## Non-S vs S MMIO Shifts

| Block | Non-S (V2) | S-series (V3) |
|---|---|---|
| USB streamer | `0xF100` | `0xF700` |
| VEHC | `0xF6B0` | `0xFC80` |
| MJPEG | `0xF800` | `0xFE00` |
| Audio mixer | `0xF0A0` | `0xD284` |
| CPU clock select | `0xFF13` | `SFR 0xFC` |

## USB HID and SPI Flash Hazards

- **Report 0 bricks stock S / `345f:0001`**: stock S routes `wValue != 0x0301`
  to `flash_write(0)`. Always inspect the HID report descriptor length first
  (`54 B` -> Report 1; `23 B` -> Report 0 on non-S only).
- **`345f:0001` has `bNumEndpoints = 0`**: Linux `usbhid` creates no `hidraw`
  node, so `ms213x` uses raw USB EP0 (`nusb`). Read exact `wDescriptorLength`
  from the config descriptor before `GET_DESCRIPTOR(HID_REPORT)` (stock non-S
  leaks DMA data otherwise).
- **Stock V2 unshifted Report 1**: stock non-S `345f:0001` overwrites byte 0
  with `0x01` without shifting. Avoid `0xF5`/`0xF7`; read via `0xE7` + Report 1
  (8 B) or Report 3 bulk.
- **Stock `MS2130S` SPI hang**: boots with `PIN_MUX=0x00`, `SPIM_CFG=0x10`,
  `P3.2=1`, wedging on any SPI opcode (`0xF4`, etc.) until replug. Run
  `ensure_spi_ready()` first.
- **Erase guards (`0xFE`/`0xFF`)**:
  - Never chip-erase stock firmware; erase `ceil(len / 4096)` 4 KiB sectors via
    `0xFB` to preserve the V2 factory serial at `0x00FC40` (sector `0xF000`) and
    stock S log at `0x019000`.
  - Open firmware traps `0xFE`/`0xFF` in `spi_erase_fw_region()`, erasing only
    the firmware region (`0x0000..0xFFFF` on V2, `0x00000..0x18FFF` on V3) while
    saving/restoring the serial (`0x00FC40` / `0x018040..0x01804F`) and leaving
    `>= 0x019000` / V3b OSD slots untouched.
- **S serial and V3b OSD**: open S reads a 16-digit ASCII serial at
  `0x018040..0x01804F` (fallback `"20210623"`). V3b OSD slot 0 (`260x77` 4bpp,
  `10,010 B`) lives at `0x01A000..0x01C719`.

## 8051 and SDCC Limits

- **Code banking (V3)**: `HOME <= 0x8000`, `BANK0 <= 0x0FFD0`,
  `BANK1 <= 0x20000`. `B0:FFD0..FFFF` must mirror `C:7FD0..7FFF` (boot header).
- **`SFR 0xFF` (`BANK`) is write-only**: never touch it from C;
  `crt_ms213xs.asm` updates `__bank_shadow` first. Banked TUs use
  `--constseg CONST`.
- **`MOVX @Ri` is forbidden (`l_PSEG == 0`)**: `P2` drives SPI `CS#` (`P2.2`)
  and codec I2C (`P2.3`/`P2.4`).
- **`HOME`-only ISRs**: all 4 vectors and every ISR-reachable function live in
  `HOME` (`--nooverlay`, 0 `OSEG`, 0 banked calls, `free_stack >= 48 B`).
- **DWC3 SFR bridges (`EA=0`)**: Window A (`SFR 0xD1..D6`) accesses DWC3
  registers; Window B (`SFR 0xD9..DE`) accesses 64 KiB DMA RAM.

### Reserved XDATA Map

| Address | Symbol | Purpose |
|---|---|---|
| `0x1F20..0x1F3F` | `XRAM_TELEMETRY_BASE` | 32 B LE live telemetry mirror (`+0x00..0x1A` updated every 10 ms by `hdmi_rx_poll`, `+0x1B` VSYNC fps from `fps_lock_irq`, `+0x1C..0x1F` LE32 VSYNC counter from `int1_isr`) |
| `0x1FD0..0x1FFF` | Boot mirror | Mask ROM header mirror (never clear) |
| `0x2000..0x20FF` | `XRAM_EDID_SHADOW` | Shadow copy of active EDID (`EDID_RAM` is unreadable when `EDID_GATE[7]=0`) |
| `0x2100..0x21FF` | `XRAM_EDID_STAGE` | 256 B host staging buffer for `0xA0 0x05` live EDID upload |
| `0x7F02` (V2) / `0x3F02` (V3) | `XRAM_REENUM_FLAG` | Soft re-enumeration flag (`0x5A` canary) |

## Silicon Errata

### Audio and HDMI

- **AUPLL lock**: keep `0xFC01[4] = 0` (`0x06`); setting bit 4 unlocks AUPLL
  and breaks both RX FIFO and TX audio CTS.
- **Stale ACR and 2% CTS hysteresis**: `PDEC_ACR_N`/`CTS` stay latched after
  audio stops. Gate on `PDEC_AUD_STS[7]` or `AUD_FIFO_STS[4:0]`, keep
  `locked_audio_fs_100hz = 0` in P4 fallback, and suppress
  `ACR_CTS_CHG_ISTS`-only changes within `<= 2%` while still servicing
  `AFIFO_ISTS`.
- **88.2-192 kHz RX audio FIFO wedge**: `REG_AUD_FIFO_STS` (`0xE27C`) can latch
  `0x1D` (`fill = 0`) until non-disruptive PHY CDR registers
  (`0x08`, `0x31`/`0x51`/`0x71`) are rewritten and `AUD_FIFO_CTRL[0]` is pulsed.
- **32-bit HDMI RX access**: `0xE000..0xEFFF` commits on byte `+3`; bracket
  with `EA = 0` so USB HID peeks cannot split a quartet. Clear
  `HDMI_ICLR = 0x70000000` before reading `IREG_RDATA`.
- **Deep color (`0xE0BC[31:28]`, `0xE380[7:4]`, PHY `0x03[6:5]`)**:
  - Scale `in_timing.pixclk` by `8/bpc` (keep `locked_tmds` raw TMDS for ACR
    audio) and program `PHY_SYSTEM_CONFIG[6:5]` (`0x0100 | (cd << 5)`) before
    MDT width checks.
  - `REG_MD_HTIMING1`/`2` (`0xE184`/`0xE188`), `REG_MD_HT1` (`0xE14C`), and
    `REG_MD_HACT_PX` (`0xE150`) count in raw TMDS clocks (`h * bpc / 8`, e.g.,
    `2400..2401` active for `1920 @ 10bpc`), whereas `REG_MD_HTIMING1_LL`/`2_LL`
    (`0xE198`/`0xE19C`) count in post-divider pixel clocks (`1920 + 280`). Use
    `0xE198`/`0xE19C` for H-timing and allow `+-2` px scaled tolerance when
    comparing `0xE184` vs `0xE198` for `bpc > 8`.
- **HDR DRM InfoFrame (`0x87`) RX and TX**:
  - DWC RX registers `REG_PDEC_DRM_HB` (`0xE4C0`) and `PAYLOAD0..6`
    (`0xE4C4..0xE4DC`, EOTF at `PAYLOAD0[15:8]`) work with default `PDEC_CTRL`
    (`0xE300 = 0x00009000`) and signal `REG_PDEC_ISTS` (`0xEF80`) bits 30/31.
    Hardware latches the last packet until unplug; gate host display on
    `TelemetryMirror.hdr_valid`.
  - MS7210 TX shell (`0xFB09..0xFB0F`) only has `0x81` VSIF, `0x82` AVI, and
    `0x84` Audio slots (no `0x87` DRM TX slot); CTA-861 `0x05`/`0x06` EDID
    passthrough and AVI BT.2020 colorimetry forwarding remain active.
- **Pixel repetition (`0xF03A`, V2)**: `REG_IN_PIXEL_REP` (`0xF03A[7:4]`) does
  not decimate pixels before `REG_SCALER_IN_W` (`0xF604`). Keep `0xF604` at
  full TMDS link width (`1440` for `PR=1`) and divide only logical display
  width by `(clk_rpt + 1)` in `scaler_compute_aspect()`.
- **Non-S `MS2131` TX idle-stall**: run `fracpll_pulse_on()` after TX unmute so
  loop-out locks without an active UVC stream.
- **CJC8988 I2C**: clear `0xD2A1[2]` and `PIN_MUX[7,4]` before the 9-clock
  bus-clear and init, then restore `PIN_MUX`.

### Video, SDRAM, and OSD

- **S SDRAM PHY init**: must run in `source_scan()` before the RX EQ sweep
  (`0xF5C0..0xF5E0`).
- **No-signal NV12 deadlock (S)**: dual-buffer (`0xF5BF=0x07`, `0x2B/0xA0`)
  stalls OTG readout without live HDMI; use single-buffer (`0xF5BF=0x00`,
  `0x23/0x80`) on no-signal and OSD.
- **OSD PLL3 limits**: cap non-NV12 OSD PLL3 at 200 MHz; temporarily drop to
  160 MHz (`0xF510[3]=0`) during SDRAM blit if `>= 300 MHz`.
- **Dual-pixel NV12**: halves S1/S2 width and `OTG_HTOTAL` (PLL3 still uses
  full `htotal`); stride is `sc_win_w / 4`.
- **SDRAM fill DMA (`0xF120`, S)**: write `0x03`, poll bit 1 up to 250x with
  `spin2(1U)`, then write `0x00`.
- **Stream stop**: clear V2 `0xF04C[1:0]` (MJPEG mux) and V3 `0xF04C[2:0]`; on
  S, park capture inside `uvc_s_video_park_isr()` on live EP7 halt.
- **CSC and neutral VEHC**: MS2131S RGB->YUV CSC is unity-gain `BT.709 Full`.
  On V2 (`0xF039`), bit 5 (`0x20`) selects BT.709 and bit 4 (`0x10`) enables
  Full-to-Limited (`0..255 -> 16..234`, `0xB4` full RGB/DVI vs `0xA4` limited
  RGB). Neutral VEHC stays bypassed (`0x11`) to avoid -1 LSB peak-chroma
  attenuation.
- **Hardware aspect ratio (V2-only)**:
  - V2 (`0xF62E`/`0xF63A`/`0xF646` + `0xF668..0xF66B`): `REG_OTG_WIN2`
    (`0xF63A`) is outer UVC DE; `WIN1` (`0xF62E`) and `WIN3` (`0xF646`) define
    the centered active box; `0xF668..0xF66B` (`0x10, 0x80, 0x80, 0x02`) sets
    limited-black fill. Write `sc_disp_w/h` to `REG_SCALE_WIN_W/H`
    (`0xF660/0xF662`) to avoid a 2-px trailing upscale edge artifact.
  - V3 (`0xF640`/`0xF648`): top letterboxing (`WIN1.vs >= WIN2.vs + 2`) stalls
    at 0 B, NV12 pillarbox drops `pad_x` bytes/frame, and `0xF668..0xF66B` is
    RAZWI; `aspect_mode` remains V2-only (`MS_CAP_ASPECT_MODE = 0x80`).
- **V2 MJPEG live frame size**: `0xF828..0xF82A` holds the live 24-bit LE
  encoded JPEG byte count (`0xF82B` is status).
- **V2 post-Stage-A 170 Mpx/s write-rate cliff**: V2 SDRAM input write tears
  above `170 Mpx/s` effective post-Stage-A rate `(in_pclk * win_w) / src_w`
  (`2560x1080@60` at `139.2 Mpx/s` and `3440x1440@50` at `148.1 Mpx/s` run
  clean at `sc_win_w=1920`; `3440x1440@60` drops to `sc_win_w=1280` =
  `119.0 Mpx/s`). `edid_filter.c` keeps DTDs up to `340 MHz` (`34000`).
- **Hardware deinterlacer toggle (`MSCF` key `20`, UVC XU CS `8`)**:
  `deinterlace = 0` (auto) enables field overlap (`0xF582[6]` + `0xF5A4[2]` on
  V2; `0xF582[6]`/`0xF862[6]` + `0xFE82[6]` on V3) on interlaced inputs; `1`
  (bypass) keeps those bits cleared.

### USB DWC3, UVC, and UAC

- **`UVC_HDR_ACTIVE = 0x00008C0C`**: keeps `ERR = 0` (stock `0xCC` triggers
  frame-0 `V4L2_BUF_FLAG_ERROR`).
- **EP5 ISOC (`0x82`)**: reject `SETSTALL`/`CLEARSTALL`; park
  `AUD_SBLK_CTL=0x00` before `ENDTRANSFER | HIPRI_FORCERM | CMDIOC` and wait
  for `EPCmdCmplt` before restarting.
- **EP7 Bulk (`0x83`)**:
  - Stop in strict silicon order: `ENDTRANSFER | HIPRI_FORCERM` ->
    `ISO_PKT_SIZE16=0x80` (flush SBLK FIFO while `ISO_CTL` is still enabled) ->
    `ISO_CTL=0x80` (park) -> ~200 us ISR-local NOP settle (`CMDIOC=0`). Flushing
    after `ISO_CTL=0x80` is a no-op and leaves `f0/f1` stuck full.
  - Rewrite `DMA_EP7_LINK_TRB` on re-arm.
  - Never run `CLEARSTALL` while `TRANSFER_STARTED == 1` or `ISO_CTL != 0x80`,
    and never issue `CLEARSTALL` on `hold_stream` resume (preserves `tSeq` so
    DWC3 emits `ERDY TP` on `STARTTRANSFER`).
- **DWC3 registers**: mask `DCTL.ULSTCHNGREQ [8:5]` on unrelated writes; clear
  `GUSB2PHYCFG0` `SUSPHY|ENBLSLPM` around `DEPCMD` at `<= HS`.
- **Open class layout**: UVC formats `1=YUY2, 2=MJPEG, 3=NV12, 4=RGB24` (PU
  brightness/contrast/hue/saturation `0..100`, sharpness `0..1`); UAC
  `IT=1 -> FU=2 (mute only) -> OT=3`.
