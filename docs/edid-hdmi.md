# HDMI RX, HDMI TX Loop-Out, Deep Color, HDR10, and EDID/DDC

Sources: `src/{hdmi_rx,hdmi_tx,edid,edid_filter}.c`, `host/crates/ms213x-proto/src/{hdmi,edid}.rs`.

## Architecture

```text
Upstream Source (HDMI IN)
  |  TMDS + DDC (0x50) + HPD (0xF063[3] + 0xE000[0])
  v
+-----------------------------------+      +------------------------------------+
| Upstream EDID RAM (0xF900..0xF9FF)|<-----| XRAM_EDID_SHADOW (0x2000..0x20FF)  |
| gated by REG_EDID_GATE (0xF062[7])|      | XRAM_EDID_STAGE  (0x2100..0x21FF)  |
+-----------------------------------+      | (live host upload via HID 0xA0 05) |
  | TMDS                                   +------------------------------------+
  v
+-----------------------------------+
| DWC HDMI RX + Gen3 PHY (0xE000..) |---> Video Pipeline
| (32-bit LE MMIO, EA=0 bracketed)  |---> Audio Pipeline
+-----------------------------------+
  | (MS2131 / MS2131S loop-out)
  v
+-----------------------------------+      +------------------------------------+
| Loop-out CSC (0xF03C..0xF03D)     |      | Downstream HW DDC (0xFD80..0xFDA7) |
| -> HDMI TX Shell (0xFB02..0xFB70) |      | -> edid_filter.c (CTA-861, 340 MHz)|
| -> TX PHY Serial Master (0xFDE0..)|      |    writes filtered EDID -> 0xF900  |
+-----------------------------------+      +------------------------------------+
  | TMDS + DDC + Sink HPD (0xFB02[0])
  v
Downstream Sink (HDMI OUT)
```

## DWC HDMI RX (`0xE000..0xEFFF`) and Gen3 PHY

- **32-bit ascending byte-lane latching (`EA = 0`)**: Every register in `0xE000..0xEFFF` is 32-bit LE and commits side-effects (FIFO pops, IRQ clears, IREG triggers) on byte `+3`. `hdmi_rx_read32()` and `hdmi_rx_write32()` access `+0..+3` ascending under `EA = 0` so HID `0xB5` inside `usb_isr` cannot split a transaction.
- **Gen3 PHY indirect `IREG` access**:

| Register | Purpose |
|---|---|
| `RX_PHY_CTRL` (`0xE2C0`) | `0x52` reprogram/reset, `0x50` normal |
| `RX_PHY_I2C_ADDR` (`0xE2C8`) | 8-bit PHY internal register index |
| `RX_PHY_I2C_WDATA` / `RDATA` (`0xE2CC` / `0xE2D0`) | 16-bit write / read payload |
| `RX_PHY_I2C_CMD` (`0xE2D4`) | `1` = write, `2` = read |
| `RX_IRQ_LINK_STS` / `ICLR` (`0xEFE0` / `0xEFE8`) | `[30:28]` (`0x70000000`) = `1` done. Clear `0x70000000` before reading `RDATA` |
| `RX_PHY_I2C_TIMING` (`0xE2E0`) | Clock-scaled `(rate_a << 16) \| rate_b` (`0x0018001A` at 24 MHz, `0x00300034` at 48 MHz) |

- **PHY init and SDRAM read-capture tap calibration order**: `hdmirx_init()` resets RX (`RX_SW_RST = 1`), sets AUPLL (`0xFC21..0xFC23`), `RX_SCDC_CFG = 1`, `RX_HDMI20_CFG`, and sends the 81-write Gen3 PHY sequence (`0x0D`, `0x02 = 0x2260`, `0x27..0x2D`, `0x08 = 0x0020`, plus Gen3 PHY TMDS equalizer controls in `0x32`/`0x52`/`0x72` and `0x31`/`0x51`/`0x71 = 0x111F`). Separately, the 32-tap sweep on `REG_SDRAM_TAP` (`0xF5C1[4:0]` 0..31, pulsing `0xF5CF[7]` to load and kicking `REG_SDRAM_TAP_TEST` `0xF5C0[0]`, picking the midpoint of the longest circular passing run or `sdram_tap_defaults()`) calibrates the SDRAM read-capture delay tap and requires an active VPLL output pixel clock (on V3, SDRAM/DDR PHY init `0xF014 = 0x33 -> 0x23`, `0xF5EA`, `0xF5E5 = 0x51`, `0xF507..0xF514`, `f5ed_f5cf_enable(1)` MUST run in `source_scan()` **before** this tap sweep).

### 10 ms HDMI RX Lock FSM (`hdmi_rx_poll()`)

| State | Val | Behavior |
|---|---|---|
| `RX_ST_NO_SIGNAL` | `0` | Idle if `0xF024[0] == 0`. Enters `CLK_SETTLE` on `RX_IRQ_LINK_TMDS_CHG` or TMDS `>= 5` MHz (`500`) |
| `RX_ST_CLK_SETTLE` | `1` | 4 ticks (40 ms) without `RX_IRQ_LINK_TMDS_CHG` and TMDS drift `<= +/-2%` latches `locked_tmds` |
| `RX_ST_PHY_BRINGUP` | `2` | Sets `PHY_EQCTRL1` (`0x4445` if TMDS `> 200` MHz, else `0x4444`), tests EQ `0x111F`/`0x011F`/`0x211F` via SCDC error counters (`0xE824`/`0xE828`), enables `RX_SYNC_CTRL` |
| `RX_ST_MDT_DEBOUNCE` | `3` | Steps EQ on errors (`rx_phy_reinit()` after 2 steps, max 3 retries), applies deep-color divider, requires 5 identical valid timing reads |
| `RX_ST_LOCKED` | `4` | Monitors `0xF024`, `RX_IRQ_LINK_TMDS_CHG`, `MD_ISTS`, AVI/VSI/DRM/ACR `PDEC_ISTS`, color depth, `AFIFO_ISTS`, AUPLL watchdog, audio FIFO wedge, GCP `AVMUTE` (5-tick unmute debounce) |

Clock formulas (`RX_CLKMON_VAL` `0xE09C`, valid when bit 17 = 1):
- `tmds_10khz = ((ckm_result & 0xFFFF) * 2400) / 4095`
- `hfreq_hz = (16 * 24000000) / (RX_TIM_HPER >> 16)`

## Deep Color (10/12 bpc) Timing Rules

1. **Detection and PHY divider**: `hdmi_rx_read_color_depth()` reads `RX_LINK_STS` (`0xE0BC[31:28]`: `4`=8b, `5`=10b, `6`=12b, `7`=16b) gated on `RX_PKT_GCP` (`0xE380[7:4] != 0`, otherwise 8 bpc). In `RX_ST_MDT_DEBOUNCE`, before checking mode widths, write `PHY_REG_SYS_CFG` (`IREG 0x03`, `[6:5] = color_depth`, holding `PHYG3_CTRL_REPROGRAM`). Scale `in_timing.pixclk` by `8 / bpc` while keeping `locked_tmds` at raw TMDS for ACR.
2. **Post-divider vs raw TMDS timing**: `RX_TIM_HACT_RAW`/`2` (`0xE184`/`0xE188`), `0xE14C`, and `0xE150` count raw TMDS clocks (`h * bpc / 8`, e.g. 2400..2401 for 1920 at 10 bpc). Always use `RX_TIM_HACT_BLK` (`0xE198`: `[15:0]` hactive, `[31:16]` hblank) and `RX_TIM_HFP_SYNC` (`0xE19C`: `[15:0]` hfront, `[31:16]` hsync), which count post-divider pixel clocks. Host cross-checks (`hdmi.rs`) allow +/-2 px tolerance when comparing `0xE184` to `0xE198 * bpc / 8`.

## HDR10 DRM InfoFrame (`0x87`)

Captured under default `PDEC_CTRL` (`0xE300 = 0x00009000`):

| Register | Contents |
|---|---|
| `RX_PKT_DRM_HDR` (`0xE4C0`) | `[7:0]` version (`0x01`), `[15:8]` length (`0x1A`) |
| `RX_PKT_DRM0` (`0xE4C4`) | `[7:0]` checksum, `[15:8]` PB1 EOTF (`[2:0]`: `0` SDR, `1` HDR Gamma, `2` PQ/HDR10, `3` HLG), `[23:16]` PB2 metadata ID, `[31:24]` PB3 |
| `RX_PKT_DRM1..6` (`0xE4C8..0xE4DC`) | PB4..PB26 (primaries, white point, luminance, MaxCLL, MaxFALL) |
| `RX_IRQ_PKT_STS` (`0xEF80`) | b30 `RX_IRQ_PKT_DRM_RCV`, b31 `RX_IRQ_PKT_DRM_CHG` |

- **Stale hardware latch**: `0xE4C0..0xE4DC` stay latched until unplug even after switching back to SDR. `rx_step_locked()` verifies `(0x87 + 0x01 + 0x1A + sum(PB0..PB26)) & 0xFF == 0`, sets `rx_hdr_valid = 1`, and expires it after 50 ticks (500 ms) without a DRM IRQ (or 150 ms after an AVI change without DRM). Gate host HDR display on `TelemetryMirror.hdr_valid` (`0x1F24[7]`).
- **No DRM TX slot**: HDMI TX (`0xFB09..0xFB0F`) only has packet slots for VSIF (`0x81`), AVI (`0x82`), and Audio (`0x84`). Downstream CTA-861 colorimetry (`0x05`) and HDR static metadata (`0x06`) EDID blocks and AVI BT.2020 colorimetry pass through intact when `edid_mode` is `auto`.

### Controlling HDR and EDID Filtering (`edid_mode` and `ms213x edid write`)

- **`edid_mode = auto` (`0`, default)**: On TX chips (MS2131 / MS2131S), downstream HW DDC clones the connected sink's EDID through `edid_filter_256()`, which preserves CTA-861 colorimetry (`0x05`) and HDR static metadata (`0x06`) blocks verbatim. Connecting an HDR monitor on HDMI OUT advertises HDR to the upstream source.
- **`edid_mode = fallback` (`1`)**: Disables downstream DDC cloning on TX chips and forces the compiled SDR-only `fallback_edid` (which has no CTA-861 `0x05` or `0x06` blocks), preventing HDR negotiation even when an HDR monitor is attached. Set live via `ms213x config set edid_mode fallback` (add `--save` to persist in NVS), via UVC XU CS 6, or offline via `ms213x patch --edid-mode fallback`.
- **`ms213x edid write <file.edid | --preset NAME>` (`HID 0xA0 0x05`, `action = 1`)**: Uploads a validated 128-byte or 256-byte EDID into `0xF900` + `0x2000`, sets `edid_runtime_override = 1` (`0x1F39[7]`), and pulses HPD. This bypasses both `auto` DDC filtering and `fallback_edid` on all four chips (for example, to force an SDR-only preset or load a custom HDR EDID on MS2130 / MS2130S) until `ms213x edid restore` (`action = 0`) or replug. Use `ms213x patch --edid` or `--edid-preset` to bake a custom EDID into flash.

## MS2131 / MS2131S HDMI TX Loop-Out (`0xFB02..0xFDFF`)

1. **Sink capability clamp**: If `sink_caps` lacks HDMI, YCbCr 4:4:4 (`0x20`), or 4:2:2 (`0x10`), `hdmi_tx_apply()` converts to RGB via `REG_CSC_CTRL` (`0xF03C`: `[1:0]` in, `[3:2]` out) and forwards pixel repetition via `0xF03D[7:4]`.
2. **TX PHY serial master (`0xFDE0..0xFDEE`)**: `serm_write16()` writes `REG_SERM_REG`, BE16 `REG_SERM_ARG`, triggers `REG_SERM_GO = 0x10`, polls `0xFD1C[1:0]`, and acks `0xFD20 = 0x03`. `0xFDEB..0xFDEE` scale by `MS_CPU_MHZ` (`0x0060`/`0x0070` at 24 MHz, `0x00C0`/`0x00E0` at 48 MHz). Under `SERM_MODE[1:0] = 1`, write `0x17=0x0006`, `0x0E=0x018C`, `0x09=0x8039`, `0x19=0x0003`, select octave band (`<=46.25`, `<=92.5`, `<185`, `>=185` MHz) in PHY `0x06`/`0x10`/`0x15`, then set `SERM_MODE = 0 -> 2`.
3. **TX shell (`0xFB02..0xFB70`)**: Under `0xFD01[1:0] = 0`, configure DVI/HDMI (`0xFB03[0]`), color space/depth (`0xFB08`), one-hot audio rate (`0xFB31[6:0]`: `0x01`=192k, `0x02`=96k, `0x04`=44.1/48k, `0x08`=176.4k, `0x10`=88.2k, `0x40`=32k), release reset, write AVI (`0x82`), Audio (`0x84`), and VSIF (`0x81`, 4K/3D) via `0xFB09..0xFB0D`, then clear AVMUTE (`0xFB07 &= ~0x06`).
4. **V2 MS2131 idle stall workaround (`fracpll_pulse_on()`)**: When UVC is idle on V2, `video_path_stop()` powers off FracPLL (`0xD140`), stalling the TX shell clock. After TX unmute, if `0xD140[2:0]` is off and `0xF00E[0] == 0`, `fracpll_pulse_on()` enables FracPLL for 10 ms (`spin2(10)`) and restores idle state so TX latches cleanly.

## Upstream EDID RAM, Shadow/Stage, and Live Upload (`0xA0 0x05`)

- **EDID RAM (`0xF900..0xF9FF`)**: Served on DDC `0x50`. Set `REG_EDID_GATE` (`0xF062[7] = 1`) for CPU writes, `0` for DDC slave.
- **Shadow (`XRAM_EDID_SHADOW`, `0x2000..0x20FF`)**: `0xF900` returns garbage over HID when `0xF062[7] == 0`. Firmware mirrors every EDID write to `0x2000..0x20FF`.
- **Fallback EDID (`fallback_edid[256]`)**: SDR-only EDID 1.3 + CTA-861 Rev 3 (`edid-decode --check` clean). `-Duac_6ch=true` advertises 6ch LPCM (`0x0D`) + 5.1 (`0x0F`, Block 1 csum `0x32`). Other builds advertise 2ch LPCM (`0x09`, `0x01`, csum `0x44`).
- **HPD and SCDC reset (`hdmi_rx_hpd_set()`)**: Dropping HPD clears `0xF063[3]` and `0xE000[0]` and pulses `RX_SCDC_CFG[1]` (`0xE808`) to clear upstream HDMI 2.0 scrambling and clock-ratio state. Boot holds HPD low non-blockingly for 100 ms (10 ticks).
- **Live runtime upload (`HID 0xA0 0x05`)**: Stage 128 or 256 bytes into `XRAM_EDID_STAGE` (`0x2100..0x21FF`) via `0xB6`, then send `A0 05 <action> <hold_ticks>` (10 ms units, default 30, clamped `10..100`):
  - `action = 1`: validates header (`00 FF..FF 00`) and Block 0/1 checksums, drops HPD, copies `0x2100` to `0xF900` + `0x2000`, sets `edid_runtime_override = 1` (`0x1F39[7]`), holds HPD low for `hold_ticks`.
  - `action = 0`: clears override, reloads `fallback_edid` (resuming downstream DDC when `edid_mode == 0`), pulses HPD.
  - `action = 2`: HPD pulse only.

## Downstream HW DDC and CTA-861 / 340 MHz Filter (`edid_filter.c`)

Active on TX chips when `cfg_live.edid_mode == 0` and `edid_runtime_override == 0`, monitoring sink HPD (`0xFB02[0]`):

| State | Val | Behavior |
|---|---|---|
| `EDID_ST_FALLBACK` | `0` | Serves fallback. 5 ticks (50 ms) sink HPD high (outside 1 s cooldown) transitions to `READ_SINK` |
| `EDID_ST_READ_SINK` | `1` | Reads sink EDID via HW DDC (max 2 tries). On OK, drops HPD, writes filtered EDID to `0xF900` + `0x2000`, enters `HPD_HOLD` 150 ms. On fail, backs off 1 s |
| `EDID_ST_HPD_HOLD` | `2` | Holds upstream HPD low for `hpd_hold_cnt` ticks, re-asserts if `0xF024[0] == 1`, applies TX if locked |
| `EDID_ST_SINK_ACTIVE` | `3` | Serves filtered sink EDID. 20 ticks (200 ms) sink HPD low stops TX, reloads fallback, pulses upstream HPD |

- **HW DDC master (`0xFD80..0xFDA7`)**: Reads 128 B blocks in sixteen 8 B bursts (`0xFDA0..0xFDA7`): `REG_DDC_CMD = 0x04` for Blocks 0..1 (`0x50` `0x00`/`0x80`), E-DDC `0x08` (`REG_DDC_SEG_POINTER = 0x30`, `INDEX = 1`) for Blocks 2..3 if Block 1 is Block Map (`0xF0`). Poll `0xFD17[1:0] == 2`, ack `0xFD20 = 0x0C`.
- **CTA-861 / 340 MHz filter (`edid_filter_256()`)**:
  - **340 MHz cap (`34000` in 10 kHz)**: Retains DTDs `<= 340` MHz (including 2560x1080@60, 3440x1440@50/60). Halves clocks `> 340` MHz and caps Display Range Limits (`0xFD` byte 9) at `0x22` (340 MHz).
  - **4K60 VIC remap**: Remaps 600 MHz VICs (`96, 97, 101, 102, 106, 107`) to 300 MHz (`94, 95, 99, 100, 104, 105`) and emits a YCbCr 4:2:0 VDB (ext tag `0x0E`) for 297 MHz 4K60 4:2:0. Drops Y420CMDB (`0x0F`) and HF-VSDB (`D8 5D C4`).
  - **HDMI 1.4 VSDB (`03 0C 00`)**: Caps `Max_TMDS_Clock` at `0x44` (340 MHz).
  - **Audio / Speaker (tags 1, 4)**: Keeps LPCM (format 1) only, clamped to 2ch (or 6ch under `-Duac_6ch=true`), deduplicated. Synthesizes missing ADB, Speaker, VSDB, and VCDB (`0xE2 0x00`).
  - **Extended blocks (tag 7)**: Preserves colorimetry (`0x05`) and HDR static metadata (`0x06`) verbatim. Sets `QS = 1` on VCDB (`0x00`).
  - **DVI sinks**: Synthesizes CTA-861 Rev 3 extension and sets `sink_caps.is_hdmi = 0`, `ycc = 0` for DVI RGB loop-out.

## HDMI CEC Hardware Feasibility Audit

Hardware HDMI CEC is **not supported** on MS2130, MS2131, MS2130S, or MS2131S silicon or tested boards:

1. **No hardware CEC register aperture in XDATA (`0xE000..0xEFFF`)**:
   - MS213x maps only a 4 KiB (`0x1000`-byte) HDMI RX window at `0xE000..0xEFFF`. Addresses above `0xEFFF` belong to system, video, HDMI TX, and chip-ID MMIO (`0xF000..0xFFFF`, with `0xFF00..0xFF02` as `REG_CHIP_ID`).
   - Within `0xE000..0xEFFF`, `0xE700..0xE7FF` is unallocated between `0xE600` and `0xE800..0xE828` (HDMI 2.0 / SCDC). No CEC control, address, or payload registers exist.
2. **No bonded CEC pin**:
   - Neither QFN-64 (MS2130 / MS2130S) nor LQFP-100 (MS2131 / MS2131S) exposes a hardware CEC pin.
   - HDMI pin 13 (CEC) on both HDMI IN and HDMI OUT is NC on tested boards.
   - Custom PCBs requiring CEC need an external CEC bridge MCU or an open-drain 5V-tolerant level shifter wired to a spare GPIO (`GPIO6`/`GPIO7` via `P2`/`P3` SFRs) for software bit-banging.
