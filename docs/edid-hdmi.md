# HDMI RX, HDMI TX Loop-Out, Deep Color, HDR10, and EDID/DDC

Hardware and firmware reference for the DWC HDMI RX controller and Synopsys
Gen3 TMDS PHY (`0xE000..0xEFFF`), analog equalizer and SDRAM PHY init order,
deep color (10/12 bpc) timing, HDR10 DRM InfoFrame detection, MS2131/MS2131S
HDMI TX loop-out (`0xFB02..0xFDFF`), upstream EDID RAM and live `0xA0 0x05`
upload, and downstream HW DDC hotplug EDID filtering.

Relevant firmware and host sources:
- `firmware/src/hdmi_rx.c` (32-bit RX MMIO, PHY Gen3 IREG, lock FSM, deep color, DRM)
- `firmware/src/hdmi_tx.c` (TX PHY serial master, TX shell, InfoFrames, V2 idle fix)
- `firmware/src/edid.c` (fallback EDID, upstream EDID RAM + shadow/stage, HPD/SCDC)
- `firmware/src/edid_filter.c` (HW DDC master, CTA-861 / 340 MHz filter, hotplug FSM)
- `host/crates/ms213x-proto/src/hdmi.rs` (RX timing, AVI/VSI/DRM decoders)
- `host/crates/ms213x-proto/src/edid.rs` (EDID 1.3/1.4 and CTA-861 parser)

## HDMI and EDID Architecture

```text
Upstream Source (HDMI IN)
  |  TMDS + DDC (I2C 0x50) + HPD (REG_RX_SYS_F063[3] + REG_HDMI_SETUP_CTRL[0])
  v
+-----------------------------------+      +------------------------------------+
| Upstream EDID RAM (0xF900..0xF9FF)|<-----| XRAM_EDID_SHADOW (0x2000..0x20FF)  |
| gated by REG_EDID_GATE (0xF062[7])|      | XRAM_EDID_STAGE  (0x2100..0x21FF)  |
+-----------------------------------+      | (live host upload via HID 0xA0 05) |
                                           +------------------------------------+
  | TMDS
  v
+-----------------------------------+
| DWC HDMI RX + Gen3 PHY (0xE000..) |---> Video Pipeline (Input Staging / Scaler)
| (32-bit LE MMIO, EA=0 bracketed)  |---> Audio Pipeline (ACR / AUPLL / ASRC)
+-----------------------------------+
  |
  | (MS2131 / MS2131S loop-out path)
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

## DWC HDMI RX Controller (`0xE000..0xEFFF`)

### 32-Bit Ascending Byte-Lane Latching (`EA = 0`)

Every register in `0xE000..0xEFFF` is 32-bit little-endian and commits hardware
side-effects (FIFO pops, interrupt clears, IREG triggers) when byte lane `+3`
is accessed. `hdmi_rx_read32()` and `hdmi_rx_write32()` in
`firmware/src/hdmi_rx.c` access bytes `+0`, `+1`, `+2`, `+3` in strict
ascending order while holding `EA = 0`.

Why `EA = 0` is mandatory:
- USB HID register peeks (`0xB5` in `usb_isr`) can read any XDATA address
  including `0xE000..0xEFFF`. Without `EA = 0`, an interrupt arriving between
  byte `+1` and byte `+3` splits a 4-byte transaction and corrupts the latch or
  triggers a premature commit.

### Synopsys Gen3 TMDS PHY IREG Access and Analog EQ Order

The Gen3 TMDS PHY exposes 16-bit internal registers (`IREG`) through an
indirect I2C master inside the DWC block:

| Register | Purpose |
|---|---|
| `REG_SNPS_PHYG3_CTRL` (`0xE2C0`) | `0x00000052` reprogram/reset mode; `0x00000050` normal operation |
| `REG_IREG_INDEX` (`0xE2C8`) | 8-bit PHY internal register index |
| `REG_IREG_WDATA` (`0xE2CC`) | 16-bit write payload |
| `REG_IREG_RDATA` (`0xE2D0`) | 16-bit read result |
| `REG_IREG_CMD` (`0xE2D4`) | `1` = write, `2` = read |
| `REG_HDMI_ISTS` / `ICLR` (`0xEFE0` / `0xEFE8`) | Bits `[30:28]` (`0x70000000`) signal IREG completion (`1` = done); MUST clear `0x70000000` before reading `REG_IREG_RDATA` |
| `REG_I2CM_PHYG3_SS_CNTS` (`0xE2E0`) | Clock-scaled timing `(rate_a << 16) | rate_b` from `MS_CPU_MHZ` |

During `hdmirx_init()`, firmware resets the RX core (`REG_SW_RST = 0x00001`),
configures AUPLL timing (`0xFC21..0xFC23`), writes DWC core registers (including
`REG_SCDC_CONFIG = 1` and `REG_HDMI20_CONTROL`), and sends the exact 81-write
Gen3 PHY bring-up sequence (`PHY_OVL_PROT_CTRL` `0x0D`, `PHY_CMU_CONFIG` `0x02`
= `0x2260`, `PHY_MPLL_PARAMETERS2..8` `0x27..0x2D`, `PHY_MAIN_FSM_OVERRIDE2`
`0x08` = `0x0020`, `PHY_EQCTRL1_CH0..2` `0x32`/`0x52`/`0x72`, and channel EQ
`0x31`/`0x51`/`0x71` = `0x111F`).

**S-series SDRAM PHY init order**:
- On V3 (MS2130S/MS2131S), SDRAM/DDR PHY initialization (`0xF014 = 0x33 -> 0x23`,
  `0xF5EA`, `0xF5E5 = 0x51`, `0xF507..0xF514`, `f5ed_f5cf_enable(1)`) MUST run
  inside `source_scan()` **before** the 32-tap analog equalizer sweep
  (`0xF5C0..0xF5E0`). `source_scan()` sweeps `REG_RX_EQ_TAP` (`0xF5C1[4:0]`,
  taps 0..31), pulses `REG_RX_F5CF[7]`, kicks `REG_RX_STREAM_KICK` (`0xF5C0[0]`),
  and picks the midpoint of the longest circular passing run (falling back to
  `rx_eq_defaults()` if no tap locks).

### Non-Blocking 10 ms HDMI RX Lock FSM (`hdmi_rx_poll()`)

| State | Value | Behavior |
|---|---|---|
| `RX_ST_NO_SIGNAL` | `0` | Idle when `REG_SRC_DETECT[0] == 0`; enters `CLK_SETTLE` on `CLK_CHANGE_ISTS` or TMDS >= 5 MHz (`500` in 10 kHz units) |
| `RX_ST_CLK_SETTLE` | `1` | Waits 4 ticks (40 ms) with no `CLK_CHANGE_ISTS` and TMDS drift <= +/-2%, then latches `locked_tmds` |
| `RX_ST_PHY_BRINGUP` | `2` | Sets `PHY_EQCTRL1` (`0x4445` if TMDS > 200 MHz else `0x4444`), tests 3 EQ presets (`0x111F`, `0x011F`, `0x211F`) against SCDC character error counters (`0xE824`/`0xE828`), enables sync/data (`REG_HDMI_SYNC_CTRL`) |
| `RX_ST_MDT_DEBOUNCE` | `3` | Steps PHY EQ on errors (escalating to `rx_phy_reinit()` after 2 steps, up to 3 retries), applies deep color clock divider if needed, requires 5 consecutive identical valid timing reads |
| `RX_ST_LOCKED` | `4` | Monitors `SRC_DETECT`, `CLK_CHANGE_ISTS`, `MD_ISTS`, AVI/VSI/DRM/ACR `PDEC_ISTS`, color depth changes, `AFIFO_ISTS`, AUPLL watchdog, high-rate audio FIFO wedge, and GCP `AVMUTE` (5-tick unmute debounce) |

TMDS clock calculation from `REG_HDMI_CKM_RESULT` (`0xE09C`):
- Stable when bit 17 (`0x20000`) is 1.
- `tmds_10khz = ((ckm_result & 0xFFFF) * 2400) / 4095` (24 MHz reference).
- Line frequency from `REG_MD_HT0[31:16]`: `hfreq_hz = (16 * 24000000) / n`.

## Deep Color (10/12 bpc) Timing Rules

Deep color HDMI modes run the TMDS link clock at `bpc / 8` times the pixel
clock (1.25x for 10 bpc, 1.5x for 12 bpc, 2.0x for 16 bpc). Two silicon details
must be handled together or mode detection fails or measures stretched widths:

1. **Color depth detection and PHY divider update**:
   - `hdmi_rx_read_color_depth()` reads `REG_HDMI_STS` (`0xE0BC[31:28]`: `4`=8 bpc,
     `5`=10 bpc, `6`=12 bpc, `7`=16 bpc) gated on `REG_PDEC_GCP_AVMUTE`
     (`0xE380[7:4] != 0`; when zero, color depth defaults to 8 bpc).
   - Inside `RX_ST_MDT_DEBOUNCE`, before checking mode-detect widths, firmware
     programs `PHY_SYSTEM_CONFIG` (`IREG 0x03`, bits `[6:5]` = `color_depth`,
     holding `PHYG3_CTRL_REPROGRAM` around the write) so the post-divider pixel
     clock domain matches the incoming packing phase.
   - `in_timing.pixclk` is scaled by `8 / bpc` (`scale_in_pixclk_dc()`), while
     `locked_tmds` remains at the raw TMDS frequency for ACR audio recovery.
2. **`0xE198`/`0xE19C` vs `0xE184`/`0xE188` horizontal timing registers**:
   - `REG_MD_HTIMING1` (`0xE184`), `REG_MD_HTIMING2` (`0xE188`), `REG_MD_HT1`
     (`0xE14C`), and `REG_MD_HACT_PX` (`0xE150`) count in **raw TMDS clocks**
     (`h * bpc / 8`, for example 2400..2401 active clocks for 1920 at 10 bpc).
   - `REG_MD_HTIMING1_LL` (`0xE198`: `[15:0]` `hactive`, `[31:16]` `hblank`)
     and `REG_MD_HTIMING2_LL` (`0xE19C`: `[15:0]` `hfront`, `[31:16]`
     `hsyncwidth`) count in **post-divider pixel clocks** (1920 + 280).
   - Firmware always reads `0xE198`/`0xE19C` for horizontal timing. Host
     coherence checks in `host/crates/ms213x-proto/src/hdmi.rs` cross-check
     `0xE184` against `0xE198 * bpc / 8` with a +/-2 pixel tolerance to allow
     for fractional TMDS clock rounding.

## HDR10 Dynamic Range and Mastering (DRM) InfoFrame (`0x87`)

DWC HDMI RX captures CTA-861-G DRM InfoFrames (packet type `0x87`, version
`0x01`, length `0x1A` = 26 payload bytes) under default `PDEC_CTRL`
(`0xE300 = 0x00009000`):

| Register | Contents |
|---|---|
| `REG_PDEC_DRM_HB` (`0xE4C0`) | `[7:0]` version (`0x01`), `[15:8]` length (`0x1A`) |
| `REG_PDEC_DRM_PAYLOAD0` (`0xE4C4`) | `[7:0]` checksum, `[15:8]` PB1 EOTF (`[2:0]`: `0` SDR, `1` HDR Gamma, `2` PQ/HDR10, `3` HLG), `[23:16]` PB2 Static Metadata ID, `[31:24]` PB3 |
| `REG_PDEC_DRM_PAYLOAD1..6` (`0xE4C8..0xE4DC`) | PB4..PB26 (CIE 1931 display primaries, white point, max/min mastering luminance, MaxCLL, MaxFALL) |
| `REG_PDEC_ISTS` (`0xEF80`) | Bit 30 (`PDEC_DRM_RCV_ISTS`), bit 31 (`PDEC_DRM_CKS_CHG_ISTS`) |

Firmware and host caveats:
- **Stale hardware latch**: DWC RX holds the last received DRM packet in
  `0xE4C0..0xE4DC` until unplug even after the source switches back to SDR.
  `rx_step_locked()` validates the CTA-861 checksum
  `(0x87 + 0x01 + 0x1A + sum(PB0..PB26)) & 0xFF == 0`, sets `rx_hdr_valid = 1`,
  and expires `rx_hdr_valid` back to 0 after 50 ticks (500 ms) without a fresh
  DRM interrupt (accelerated to 150 ms when an AVI InfoFrame change arrives
  without DRM). Host tools (`ms213x status`) gate HDR display on
  `TelemetryMirror.hdr_valid` (`XRAM_TELEMETRY_BASE + 0x04` bit 7) rather than
  trusting raw `0xE4C0..0xE4DC` alone.
- **No DRM TX packet slot**: The on-chip HDMI TX shell (`0xFB09..0xFB0F`) has
  dedicated packet slots only for VSIF (`0x81`), AVI (`0x82`), and Audio
  (`0x84`); it has no hardware slot for DRM (`0x87`). Downstream HDR displays
  still receive CTA-861 extended colorimetry (`0x05`) and HDR static metadata
  (`0x06`) EDID data blocks untouched through `edid_filter.c`, and AVI BT.2020
  colorimetry is forwarded intact by `tx_send_avi()`.

## MS2131 / MS2131S HDMI TX Loop-Out (`0xFB02..0xFDFF`)

Available on LQFP-100 chips (`MS_HAS_HDMI_TX=1`, `firmware/src/hdmi_tx.c`).

### Loop-Out CSC, TX PHY Serial Master, and TX Shell

1. **Sink capability clamp**: `hdmi_tx_apply()` checks `sink_caps.is_hdmi` and
   `sink_caps.ycc` (from downstream EDID). If the sink lacks YCbCr 4:4:4
   (`0x20`), YCbCr 4:2:2 (`0x10`), or HDMI support, loop-out converts to RGB
   via `REG_CSC_CTRL` (`0xF03C`: `[1:0]` input CSC, `[3:2]` output CSC) and
   forwards pixel repetition in `REG_PIXEL_REP_CTRL` (`0xF03D[7:4]`).
2. **TX PHY serial master (`0xFDE0..0xFDEE`)**: Writes 16-bit TX PHY registers
   via `serm_write16()` (write `REG_SERM_REG`, big-endian `REG_SERM_ARG`,
   trigger `REG_SERM_GO = 0x10`, poll `REG_SERM_STATUS` `0xFD1C[1:0]`, clear
   via `REG_SERIAL_STATUS_ACK = 0x03`). Timing registers `0xFDEB..0xFDEE` scale
   by `MS_CPU_MHZ` (`0x0060`/`0x0070` at 24 MHz, `0x00C0`/`0x00E0` at 48 MHz).
   `hdmi_tx_apply()` holds `REG_SERM_MODE[1:0] = 1`, writes fixed PHY setup
   (`0x17 = 0x0006`, `0x0E = 0x018C`, `0x09 = 0x8039`, `0x19 = 0x0003`), selects
   one of four octave bands by TMDS clock (`<= 46.25`, `<= 92.5`, `< 185`,
   `>= 185 MHz`) in PHY regs `0x06`, `0x10`, `0x15`, then releases
   `SERM_MODE = 0 -> 2`.
3. **TX shell (`0xFB02..0xFB70`)**: Under `REG_HD_TX_MISC_RST` (`0xFD01[1:0] = 0`),
   programs DVI vs HDMI (`0xFB03[0]`), color space + deep color (`0xFB08`),
   audio one-hot sample rate (`0xFB31[6:0]`: `0x01`=192k, `0x02`=96k,
   `0x04`=44.1k/48k, `0x08`=176.4k, `0x10`=88.2k, `0x40`=32k), releases reset,
   uploads AVI (`0x82`), Audio (`0x84`), and VSIF (`0x81`, when 4K/3D)
   InfoFrames via `0xFB09..0xFB0D`, and clears AVMUTE (`0xFB07 &= ~0x06`).

### Non-S MS2131 Idle Loop-Out Stall Workaround (`fracpll_pulse_on()`)

Why `fracpll_pulse_on()` exists on V2 MS2131:
- On non-S MS2131, `video_path_stop()` powers off the fractional pixel PLL
  (`0xD140`) when no host is streaming UVC. If an HDMI source locks while UVC
  is idle, the HDMI TX shell stalls with no clock output to the downstream
  monitor even after `hdmi_tx_apply()` unmutes TX.
- `fracpll_pulse_on()` checks whether `REG_FRACPLL_CTL[2:0]` is powered off and
  `REG_CLK_GATE[0]` is clear (so live UVC streaming is untouched), briefly
  enables the fractional PLL for 10 ms (`spin2(10)`), and restores the idle
  state. That single clock kick latches the TX shell so idle loop-out works
  reliably without a USB capture host.

## Upstream EDID RAM, Shadow/Stage Buffers, and Live Upload (`0xA0 0x05`)

The chip serves upstream HDMI DDC (I2C `0x50`) out of a 256-byte internal SRAM
at `REG_EDID_RAM` (`0xF900..0xF9FF`), gated by `REG_EDID_GATE` (`0xF062[7]`):
- Setting `0xF062[7] = 1` connects `0xF900..0xF9FF` to the 8051 XDATA bus for
  CPU programming; clearing `0xF062[7] = 0` returns ownership to the HDMI RX
  DDC slave.
- **Shadow buffer (`XRAM_EDID_SHADOW`, `0x2000..0x20FF`)**: Reading
  `0xF900..0xF9FF` over USB HID while `0xF062[7] == 0` returns bus garbage.
  Every firmware write to `0xF900..0xF9FF` mirrors the exact 256 bytes into
  `XRAM_EDID_SHADOW` so `ms213x status` / `ms213x edid read` can inspect the
  active EDID safely without disturbing DDC.
- **Fallback EDID (`fallback_edid[256]` in `firmware/src/edid.c`)**: EDID 1.3
  base + CTA-861 Rev 3 extension (verified clean with `edid-decode --check`).
  S-series `-Duac_6ch=true` builds advertise 6-channel LPCM (`0x0D`) and 5.1
  speaker allocation (`0x0F`, Block 1 checksum `0x32`); all other builds
  advertise 2-channel LPCM (`0x09`, speaker `0x01`, checksum `0x44`).
- **HPD and SCDC reset (`hdmi_rx_hpd_set()`)**: Dropping HPD clears both
  `REG_RX_SYS_F063[3]` and `REG_HDMI_SETUP_CTRL[0]`, and pulses
  `REG_SCDC_CONFIG[1]` (`0xE808`) so upstream HDMI 2.0 sources clear stale
  scrambling/clock-ratio state before re-reading EDID. Boot holds HPD low for
  100 ms (10 ticks) non-blockingly so USB enumeration never stalls.

### Live Runtime EDID Upload (`HID 0xA0 0x05`)

Host tools (`ms213x edid write <file>`, `ms213x edid restore`, `ms213x edid pulse`)
update the upstream EDID at runtime without reflashing:

1. Host writes 128 or 256 EDID bytes into `XRAM_EDID_STAGE` (`0x2100..0x21FF`)
   via standard XDATA writes (`0xB6`).
2. Host sends HID `0xA0 0x05 <action> <hold_ticks>` (`hold_ticks` in 10 ms
   units, default 30 = 300 ms, clamped to 10..100 = 100..1000 ms):
   - `action = 1` (apply staged EDID): `edid_stage_valid()` verifies the
     8-byte EDID header (`00 FF FF FF FF FF FF 00`) and Block 0 (+ Block 1 if
     `ext >= 1`) checksums, drops HPD, copies `0x2100..0x21FF` to both
     `0xF900..0xF9FF` and `0x2000..0x20FF`, sets `edid_runtime_override = 1`
     (reported in `XRAM_TELEMETRY_BASE + 0x19` bit 7), and holds HPD low for
     `hold_ticks`.
   - `action = 0` (restore default): clears `edid_runtime_override = 0`, drops
     HPD, reloads `fallback_edid` (and resumes downstream DDC auto-filter on
     HDMI TX chips when `edid_mode == 0`), and holds HPD low.
   - `action = 2` (HPD pulse only): drops HPD for `hold_ticks` without changing
     EDID contents.

## Downstream HW DDC Master and CTA-861 / 340 MHz Filter

On MS2131 and MS2131S (`firmware/src/edid_filter.c`), when `cfg_live.edid_mode == 0`
(auto) and `edid_runtime_override == 0`, `edid_task()` monitors downstream sink
HPD (`REG_HD_TX_SHELL_STATUS` `0xFB02[0]`) in a non-blocking 4-state FSM:

| State | Value | Behavior |
|---|---|---|
| `EDID_ST_FALLBACK` | `0` | Serves fallback EDID; after 5 ticks (50 ms) of sink HPD high (outside 1 s error cooldown), moves to `READ_SINK` |
| `EDID_ST_READ_SINK` | `1` | Reads sink EDID over HW DDC (up to 2 attempts); on success drops upstream HPD, writes filtered EDID to `0xF900` + `0x2000`, enters `HPD_HOLD` for 150 ms; on failure backs off 1 s |
| `EDID_ST_HPD_HOLD` | `2` | Holds upstream HPD low for `hpd_hold_cnt` ticks, then re-asserts HPD if upstream 5V (`REG_SRC_DETECT[0]`) is present and applies TX if locked |
| `EDID_ST_SINK_ACTIVE` | `3` | Serves filtered sink EDID; if sink HPD stays low for 20 ticks (200 ms), stops TX, reloads fallback EDID, and pulses upstream HPD |

### HW DDC Master (`0xFD80..0xFDA7`)

`ddc_read_block()` reads 128-byte EDID blocks in sixteen 8-byte hardware FIFO
bursts (`REG_DDC_FIFO` `0xFDA0..0xFDA7`), using `REG_DDC_CMD = 0x04` for
Blocks 0..1 (`0x50` offset `0x00`/`0x80`) and E-DDC segment read
`REG_DDC_CMD = 0x08` (`REG_DDC_SEG_POINTER = 0x30`, `REG_DDC_SEG_INDEX = 1`)
for Blocks 2..3 whenever Block 1 is an E-DDC Block Map (`0xF0`). Completion is
polled on `REG_DDC_STATUS` (`0xFD17[1:0]`, `0x02` = OK) and cleared via
`REG_SERIAL_STATUS_ACK = 0x0C`.

### CTA-861 and 340 MHz Filtering Rules (`edid_filter_256()`)

To keep upstream sources within the chip's HDMI 1.4/2.0 TMDS and LPCM capture
capabilities while preserving monitor modes and HDR/colorimetry metadata:

- **Pixel clock cap at 340 MHz (`34000` in 10 kHz units)**: Block 0 and CTA
  DTDs with `clk <= 34000` (including ultrawides such as 2560x1080@60 and
  3440x1440@50/60) are retained verbatim; DTDs > 340 MHz have their pixel clock
  halved, and Display Range Limits max clock (`0xFD` byte 9) is capped at
  340 MHz (`0x22`).
- **4K60 VIC remapping**: In Video Data Blocks (tag 2), 600 MHz 4K50/60 VICs
  (`96, 97, 101, 102, 106, 107`) are remapped to 300 MHz 4K25/30 VICs
  (`94, 95, 99, 100, 104, 105`) and collected into a YCbCr 4:2:0 Video Data
  Block (extended tag `0x0E`) so sources can still send 4K60 over 4:2:0 at
  297 MHz TMDS. Y420CMDB (`0x0F`) and HDMI Forum HF-VSDB (`D8 5D C4`, > 340 MHz
  / FRL) are dropped.
- **HDMI 1.4 VSDB (`03 0C 00`)**: Preserved with `Max_TMDS_Clock` capped at
  `0x44` (340 MHz).
- **Audio Data Block (tag 1) and Speaker Allocation (tag 4)**: Keeps only LPCM
  (format code 1), clamping max channels to 2ch (or 6ch when `-Duac_6ch=true`)
  and deduplicating SADs; synthesizes default LPCM ADB, Speaker Allocation,
  HDMI VSDB, and VCDB (`0xE2 0x00`) if missing.
- **Extended data blocks (tag 7)**: Preserves CTA-861 colorimetry (`0x05`) and
  HDR Static Metadata (`0x06`) blocks verbatim; sets `QS = 1` (selectable RGB
  quantization) on VCDB (`0x00`).
- **DVI sinks (no CTA-861 block)**: Synthesizes a compliant CTA-861 Rev 3
  extension block (matching any standard 1080p/720p/480p DTDs to VICs) and sets
  `sink_caps.is_hdmi = 0`, `sink_caps.ycc = 0` so loop-out outputs DVI RGB.
