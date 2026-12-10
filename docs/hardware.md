# MS213x Hardware Notes

Technical reference for MacroSilicon MS2130, MS2131, MS2130S, and MS2131S
hardware and open firmware internals. For full register maps and wire protocol
definitions, see [ms213x.h](../firmware/include/ms213x.h),
[dwc3.h](../firmware/include/dwc3.h), and
[ms213x-proto](../host/crates/ms213x-proto/).

## Chip Matrix

| Chip | USB ID | Chip ID (`0xFF00`) | CPU Clock | Firmware Layout | Key Features | Package |
|---|---|---|---|---|---|---|
| MS2130 | 345f:2130 | `A7`/`B7 13 0A` | 24 MHz | Flat V2 (<= 63 KiB, 64 KiB code RAM) | YUY2, MJPEG, V2 HW aspect | QFN-64 |
| MS2131 | 345f:2131 | `A7`/`B7 13 0A` | 24 MHz | Flat V2 (<= 63 KiB, 64 KiB code RAM) | +HDMI TX loop-out, SPDIF/I2S, 8 GPIO | LQFP-100 |
| MS2130S | 345f:2132 | `C7 13 0A` | 24 MHz | Banked V3a (98,356 B, 96 KiB code RAM) | +NV12, RGB24, raster Q-table | QFN-64 |
| MS2131S | 345f:2133 | `C7 13 0A` | 48 MHz | Banked V3a/V3b (116,736 B, 96 KiB code RAM) | +NV12, RGB24, HDMI TX, CJC8988, 10 GPIO | LQFP-100 |

- **Chip ID limitation**: `0xFF00` only separates non-S (V2) from S-series (V3).
  It cannot distinguish 30 (QFN-64) from 31 (LQFP-100).
- **RAM-copy boot (no XIP)**: Both V2 and V3 mask boot ROMs copy the entire
  firmware image from SPI NOR into internal code SRAM at reset (64 KiB flat on
  V2, 96 KiB banked on V3). Fitting a larger SPI flash chip does not increase
  available code space.
- **No hardware CEC**: None of the packages bond out HDMI CEC (pin 13 is NC on
  reference boards). Custom boards that need CEC can bit-bang it on a spare
  5V-tolerant GPIO (GPIO6 or GPIO7 via `P2`/`P3` SFRs) or use an external MCU.
- **LQFP-100 pin delta**: Moving from MS2131 to MS2131S repurposes two GND pins:
  pin 56 becomes GPIO14 (`P0.6`, wired to mic jack detect on vendor boards) and
  pin 99 becomes GPIO13 (`P0.5`).

## Non-S vs S-Series MMIO Base Shifts

Several video and audio peripheral blocks moved between V2 (non-S) and V3
(S-series):

| Block | Non-S (V2) | S-series (V3) |
|---|---|---|
| USB video streamer | `0xF100` | `0xF700` |
| VEHC (color/brightness) | `0xF6B0` | `0xFC80` |
| MJPEG encoder | `0xF800` | `0xFE00` |
| Audio mixer | `0xF0A0` | `0xD284` |
| CPU clock select | `0xFF13` | `SFR 0xFC` |

## USB HID and SPI Flash Hazards

These quirks affect host flashers and recovery tools talking to stock or open
firmware over USB HID.

- **Report 0 bricks stock S-series and recovery mode**: Stock S firmware routes
  any HID `SET_REPORT` with `wValue != 0x0301` straight to `flash_write(0)`,
  corrupting the boot header. Always check the HID report descriptor length
  first: 54 bytes means Report 1; 23 bytes means Report 0 (non-S only).
- **Recovery mode (345f:0001) has zero endpoints**: Because `bNumEndpoints = 0`,
  Linux `usbhid` creates no hidraw node. `ms213x` talks to it over raw USB EP0
  via `nusb`. Always read the exact `wDescriptorLength` from the config
  descriptor before requesting the HID report descriptor, or stock non-S
  firmware leaks unrelated DMA memory.
- **Stock V2 recovery overwrites byte 0 on Report 1**: Stock non-S 345f:0001
  writes `0x01` into byte 0 without shifting the payload. Avoid opcodes `0xF5`
  and `0xF7` there; read memory with `0xE7` + Report 1 (8 bytes) or Report 3
  bulk transfers instead.
- **Stock MS2130S SPI hang**: Stock MS2130S boots with `PIN_MUX = 0x00`,
  `SPIM_CFG = 0x10`, and `P3.2 = 1`. Sending any SPI opcode (`0xF4`, etc.)
  wedges the chip until power-cycled. Call `ensure_spi_ready()` first to mux
  the SPI bus.
- **Safe flash erase (`0xFE` / `0xFF`)**:
  - Never send a full chip-erase to stock firmware. Erase only the needed 4 KiB
    sectors via `0xFB` so the V2 factory serial at `0x00FC40` (sector `0xF000`)
    and stock S log at `0x019000` stay intact.
  - Open firmware traps `0xFE`/`0xFF` inside `spi_erase_fw_region()`: it erases
    only the firmware region (`0x0000..0xFFFF` on V2, `0x00000..0x18FFF` on V3),
    preserves the serial (`0x00FC40` on V2, `0x018040..0x01804F` on V3), and
    leaves `>= 0x019000` (including V3b OSD splash slots) untouched.
- **S-series serial and V3b OSD layout**: Open S firmware reads a 16-digit ASCII
  serial from `0x018040..0x01804F` (falling back to `"20210623"`). The V3b
  no-signal OSD slot 0 (260x77, 4 bpp, 10,010 bytes) lives at
  `0x01A000..0x01C719`.

## 8051 and SDCC Constraints

- **V3 code banking**: `HOME <= 0x8000`, `BANK0 <= 0x0FFD0`, and
  `BANK1 <= 0x20000`. `BANK0` bytes `0xFFD0..0xFFFF` must mirror `HOME`
  `0x7FD0..0x7FFF` (the boot header).
- **`SFR 0xFF` (bank select) is write-only**: Never write it directly from C.
  `crt_ms213xs.asm` updates `__bank_shadow` before switching banks. Banked
  translation units must be compiled with `--constseg CONST`.
- **`MOVX @Ri` is forbidden (`l_PSEG == 0`)**: Port `P2` drives SPI CS#
  (`P2.2`) and external codec I2C (`P2.3`/`P2.4`), so 8-bit paged XDATA access
  would corrupt those lines.
- **Interrupt handlers stay in `HOME`**: All four ISR vectors and every function
  reachable from an ISR must live in `HOME` (`--nooverlay`, zero `OSEG` bytes,
  zero banked calls, and at least 48 bytes of free stack).
- **DWC3 SFR bridges require `EA = 0`**: Window A (`SFR 0xD1..0xD6`) accesses
  DWC3 control registers; Window B (`SFR 0xD9..0xDE`) accesses the 64 KiB DMA
  RAM. Disable interrupts around multi-byte accesses so USB ISRs cannot corrupt
  the window address.

### Reserved XDATA Map

| Address | Symbol | Purpose |
|---|---|---|
| `0x1F20..0x1F3F` | `XRAM_TELEMETRY_BASE` | 32-byte little-endian live telemetry mirror (`+0x00..0x1A` updated every 10 ms by `hdmi_rx_poll()`, `+0x1B` VSYNC fps from `fps_lock_irq()`, `+0x1C..0x1F` 32-bit VSYNC counter from `int1_isr()`) |
| `0x1FD0..0x1FFF` | Boot mirror | Mask ROM header mirror (never overwrite) |
| `0x2000..0x20FF` | `XRAM_EDID_SHADOW` | Shadow copy of active EDID (`EDID_RAM` reads back garbage when `EDID_GATE[7] = 0`) |
| `0x2100..0x21FF` | `XRAM_EDID_STAGE` | 256-byte host staging buffer for live EDID upload (`0xA0 0x05`) |
| `0x7F02` (V2) / `0x3F02` (V3) | `XRAM_REENUM_FLAG` | Soft re-enumeration canary (`0x5A`) |

## Silicon Errata and Workarounds

### Audio and HDMI

- **AUPLL lock**: Keep `0xFC01[4] = 0` (value `0x06`). Setting bit 4 unlocks the
  audio PLL and breaks both RX audio FIFO clocking and HDMI TX audio CTS.
- **Stale ACR and CTS jitter**: `PDEC_ACR_N` and `PDEC_ACR_CTS` remain latched
  after HDMI audio stops. Gate audio presence on `PDEC_AUD_STS[7]` or
  `AUD_FIFO_STS[4:0]`, keep `locked_audio_fs_100hz = 0` when falling back to a
  default rate, and ignore `ACR_CTS_CHG_ISTS`-only changes within +/-2% while
  still servicing `AFIFO_ISTS`.
- **High-rate (88.2 to 192 kHz) RX audio FIFO wedge**: `REG_AUD_FIFO_STS`
  (`0xE27C`) can latch `0x1D` (zero fill) until non-disruptive PHY CDR registers
  (`0x08`, `0x31`/`0x51`/`0x71`) are rewritten and `AUD_FIFO_CTRL[0]` is pulsed.
- **32-bit HDMI RX MMIO latching**: Registers in `0xE000..0xEFFF` commit on byte
  `+3`. Bracket every 32-bit access with `EA = 0` so USB HID peeks cannot split
  a 4-byte transaction. Clear `HDMI_ICLR = 0x70000000` before reading
  `IREG_RDATA`.
- **Deep color (10/12 bpc)**:
  - Color depth is reported in `0xE0BC[31:28]` / `0xE380[7:4]`. Scale
    `in_timing.pixclk` by `8 / bpc` (keep `locked_tmds` at the raw TMDS clock
    for ACR audio math) and write `PHY_SYSTEM_CONFIG[6:5]`
    (`0x0100 | (cd << 5)`) before checking mode-detect widths.
  - `REG_MD_HTIMING1`/`2` (`0xE184`/`0xE188`), `REG_MD_HT1` (`0xE14C`), and
    `REG_MD_HACT_PX` (`0xE150`) count in raw TMDS clocks (`h * bpc / 8`, e.g.
    2400..2401 active pixels for 1920 at 10 bpc), whereas
    `REG_MD_HTIMING1_LL`/`2_LL` (`0xE198`/`0xE19C`) count in post-divider pixel
    clocks (1920 + 280). Use `0xE198`/`0xE19C` for horizontal timing and allow
    +/-2 px scaled tolerance when cross-checking `0xE184` vs `0xE198` for
    `bpc > 8`.
- **HDR10 DRM InfoFrame (`0x87`)**:
  - DWC RX registers `REG_PDEC_DRM_HB` (`0xE4C0`) and `PAYLOAD0..6`
    (`0xE4C4..0xE4DC`, EOTF in `PAYLOAD0[15:8]`) work under default `PDEC_CTRL`
    (`0xE300 = 0x00009000`) and raise `REG_PDEC_ISTS` (`0xEF80`) bits 30/31.
    Hardware holds the last packet until unplug, so host tools should gate HDR
    display on `TelemetryMirror.hdr_valid`.
  - The MS7210 HDMI TX shell (`0xFB09..0xFB0F`) only has packet slots for VSIF
    (`0x81`), AVI (`0x82`), and Audio (`0x84`); it has no DRM (`0x87`) TX slot.
    CTA-861 `0x05`/`0x06` EDID passthrough and AVI BT.2020 colorimetry
    forwarding still work.
- **Pixel repetition on V2 (`0xF03A`)**: `REG_IN_PIXEL_REP` (`0xF03A[7:4]`) does
  not decimate pixels before `REG_SCALER_IN_W` (`0xF604`). Keep `0xF604` at the
  full TMDS link width (e.g. 1440 for 2x repetition) and divide only the logical
  display width by `(clk_rpt + 1)` inside `scaler_compute_aspect()`.
- **Non-S MS2131 HDMI TX idle stall**: Call `fracpll_pulse_on()` after TX unmute
  so loop-out locks even when no host is actively streaming UVC.
- **CJC8988 external codec I2C**: Clear `0xD2A1[2]` and `PIN_MUX[7,4]` before
  running the 9-clock bus-clear and codec init, then restore `PIN_MUX`.
- **MS2131 pin 73 (`SPDIFOUT`) enable sequence**: Verified on MS2131 silicon.
  Keep `AUD_SAO_CTRL` (`0xE260[10:1]`) clear, pulse `0xF00C[5]` (`0 -> 1`)
  around `0xF004[5] = 1`, clear `REG_UNIT_OFF` (`0xF015[4,2]`), set `0xD090`
  from reset `0x01` to active `0x02` (`|= 0x02`, `&= ~0x01`), clear
  `PIN_MUX[6:5]` while preserving bit 4, and clear `0xF01D[3:0]` from `0x2`
  (pull-up/disabled) to `0x0` (output enabled).

### Video Pipeline, SDRAM, and OSD

- **S-series SDRAM PHY init order**: Run SDRAM PHY initialization inside
  `source_scan()` before the HDMI RX equalizer sweep (`0xF5C0..0xF5E0`).
- **No-signal NV12 deadlock (S-series)**: Dual-buffer SDRAM mode
  (`0xF5BF = 0x07`, `0x2B`/`0xA0`) stalls OTG readout when there is no live HDMI
  signal. Switch to single-buffer mode (`0xF5BF = 0x00`, `0x23`/`0x80`) for
  no-signal colorbars and OSD splash.
- **OSD PLL3 clock limits**: Cap non-NV12 OSD PLL3 at 200 MHz. If PLL3 is
  running at >= 300 MHz, temporarily drop it to 160 MHz (`0xF510[3] = 0`) while
  blitting the OSD bitmap to SDRAM.
- **Dual-pixel NV12 mode**: Halves Stage 1/2 scaler widths and `OTG_HTOTAL`,
  while PLL3 still uses the full horizontal total. Line stride is `sc_win_w / 4`.
- **SDRAM fill DMA (`0xF120`, S-series)**: Write `0x03`, poll bit 1 up to 250
  times with `spin2(1U)`, then write `0x00`.
- **Stream stop cleanup**: Clear `0xF04C[1:0]` (MJPEG mux) on V2 and
  `0xF04C[2:0]` on V3. On S-series, park capture inside
  `uvc_s_video_park_isr()` whenever EP7 halts live.
- **Color space conversion and VEHC bypass**: MS2131S RGB-to-YUV CSC is
  unity-gain BT.709 Full. On V2 (`0xF039`), bit 5 (`0x20`) selects BT.709 and
  bit 4 (`0x10`) enables Full-to-Limited scaling (0..255 to 16..234; `0xB4` for
  Full RGB/DVI vs `0xA4` for Limited RGB). Keep neutral VEHC bypassed (`0x11`)
  to avoid -1 LSB peak-chroma attenuation.
- **Hardware aspect ratio (V2 only)**:
  - On V2, `REG_OTG_WIN2` (`0xF63A`) defines the outer UVC active area, while
    `WIN1` (`0xF62E`) and `WIN3` (`0xF646`) define the centered active picture
    box. `0xF668..0xF66B` (`0x10, 0x80, 0x80, 0x02`) sets limited-black border
    fill. Write `sc_disp_w`/`h` to `REG_SCALE_WIN_W`/`H` (`0xF660`/`0xF662`) to
    avoid a 2-pixel trailing edge artifact.
  - On V3 (`0xF640`/`0xF648`), top letterboxing (`WIN1.vs >= WIN2.vs + 2`)
    stalls at 0 bytes, NV12 pillarbox drops `pad_x` bytes per frame, and
    `0xF668..0xF66B` are read-as-zero/write-ignored. `aspect_mode` is therefore
    restricted to V2 (`MS_CAP_ASPECT_MODE = 0x80`).
- **V2 MJPEG live frame size**: `0xF828..0xF82A` holds the live 24-bit
  little-endian JPEG byte count (`0xF82B` is status).
- **V2 SDRAM write-rate cliff (170 Mpx/s)**: V2 SDRAM input writes tear if the
  effective post-Stage-A pixel rate `(in_pclk * win_w) / src_w` exceeds
  170 Mpx/s. For example, 2560x1080@60 (139.2 Mpx/s) and 3440x1440@50
  (148.1 Mpx/s) run cleanly at `sc_win_w = 1920`, whereas 3440x1440@60 drops to
  `sc_win_w = 1280` (119.0 Mpx/s). `edid_filter.c` retains DTDs up to 340 MHz
  (34000).
- **Hardware deinterlacer toggle (`MSCF` key 20, UVC XU CS 8)**: Setting
  `deinterlace = 0` (auto) enables field overlap (`0xF582[6]` + `0xF5A4[2]` on
  V2; `0xF582[6]`/`0xF862[6]` + `0xFE82[6]` on V3) on interlaced inputs; setting
  `1` (bypass) keeps those bits cleared.

### USB DWC3, UVC, and UAC

- **UVC payload header (`UVC_HDR_ACTIVE = 0x00008C0C`)**: Keeps the error bit
  clear; stock `0xCC` causes Linux to flag frame 0 with `V4L2_BUF_FLAG_ERROR`.
- **EP5 isochronous audio (`0x82`)**: Reject `SETSTALL` and `CLEARSTALL`. Park
  `AUD_SBLK_CTL = 0x00` before issuing `ENDTRANSFER | HIPRI_FORCERM | CMDIOC`
  and wait for `EPCmdCmplt` before restarting.
- **EP7 bulk video (`0x83`)**:
  - Stop in strict hardware order: issue `ENDTRANSFER | HIPRI_FORCERM`, write
    `ISO_PKT_SIZE16 = 0x80` to flush the streamer FIFO while `ISO_CTL` is still
    enabled, write `ISO_CTL = 0x80` to park, then wait ~200 us with ISR-local
    NOPs (`CMDIOC = 0`). Flushing after `ISO_CTL = 0x80` is a no-op and leaves
    internal FIFOs wedged full.
  - Rewrite `DMA_EP7_LINK_TRB` every time EP7 is re-armed.
  - Never run `CLEARSTALL` while `TRANSFER_STARTED == 1` or `ISO_CTL != 0x80`,
    and never issue `CLEARSTALL` on `hold_stream` resume (preserving `tSeq` lets
    DWC3 emit `ERDY TP` on `STARTTRANSFER`).
- **DWC3 control registers**: Mask `DCTL.ULSTCHNGREQ [8:5]` during unrelated
  writes, and clear `GUSB2PHYCFG0` `SUSPHY | ENBLSLPM` around `DEPCMD` when
  running at USB 2.0 High-Speed or below.
- **Open firmware USB class layout**: UVC exposes formats 1=YUY2, 2=MJPEG,
  3=NV12, 4=RGB24, with Processing Unit controls for brightness, contrast, hue,
  saturation (0..100), and sharpness (0..1). UAC topology is
  IT=1 -> FU=2 (master mute only) -> OT=3.
- **S-series 6-channel (5.1) UAC**: Hardware emits 6ch 48 kHz 16-bit PCM
  (576 B/ms, `AUD_CTRL = 0x40`, `0xD2A2/A4/A6 = 0x00`, `MUX4 = 2` HDMI RX
  direct) in CEA-861 slot order (`FL, FR, LFE, FC, BL, BR`; ch2/ch3 swapped vs
  Windows `FL, FR, FC, LFE, BL, BR`). Because Windows `usbaudio.sys` latches a
  single alt setting, `-Duac_6ch=true` exposes only Alt 1 (6ch) plus a 6ch LPCM
  / 5.1 (`0x0F`) speaker-allocation EDID.
