# HDMI and EDID

This document covers the DWC HDMI receiver, Gen3 PHY bring-up, deep color and HDR10 metadata handling, HDMI TX loop-out on MS2131 / MS2131S, and upstream/downstream EDID management.

## Architecture

Incoming TMDS video and audio enter the DWC HDMI RX controller while the upstream source reads EDID from the on-chip 256-byte EDID RAM on DDC address `0x50`. On TX-capable chips (MS2131 / MS2131S), a loop-out transmitter forwards the stream to a downstream sink and a hardware DDC master clones and filters the sink EDID into the upstream RAM.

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
| -> HDMI TX Shell (0xFB02..0xFB70) |      | -> CTA-861 / 340 MHz filter        |
| -> TX PHY Serial Master (0xFDE0..)|      |    writes filtered EDID -> 0xF900  |
+-----------------------------------+      +------------------------------------+
  | TMDS + DDC + Sink HPD (0xFB02[0])
  v
Downstream Sink (HDMI OUT)
```

## DWC HDMI RX and Gen3 PHY

The Synopsys DWC HDMI RX block occupies `0xE000..0xEFFF` and manages link detection, TMDS equalization via an indirect Gen3 PHY bus, timing measurement, and InfoFrame extraction.

### 32-Bit MMIO Latching and Gen3 PHY `IREG` Access

Every register in `0xE000..0xEFFF` is 32-bit little-endian and commits side-effects (FIFO pops, IRQ clears, and IREG triggers) when byte `+3` is accessed. Firmware always reads and writes bytes `+0..+3` in ascending order with `EA = 0` so HID `0xB5` inside `usb_isr` cannot split a 32-bit transaction.

| Register | Purpose |
|---|---|
| `RX_PHY_CTRL` (`0xE2C0`) | `0x52` reprogram/reset, `0x50` normal |
| `RX_PHY_I2C_ADDR` (`0xE2C8`) | 8-bit PHY internal register index |
| `RX_PHY_I2C_WDATA` / `RDATA` (`0xE2CC` / `0xE2D0`) | 16-bit write / read payload |
| `RX_PHY_I2C_CMD` (`0xE2D4`) | `1` = write, `2` = read |
| `RX_IRQ_LINK_STS` / `ICLR` (`0xEFE0` / `0xEFE8`) | `[30:28]` (`0x70000000`) = `1` done. Clear `0x70000000` before reading `RDATA` |
| `RX_PHY_I2C_TIMING` (`0xE2E0`) | Clock-scaled `(rate_a << 16) \| rate_b` (`0x0018001A` at 24 MHz, `0x00300034` at 48 MHz) |

### PHY Init and SDRAM Tap Calibration Order

HDMI RX initialization resets the controller (`RX_SW_RST = 1`), initializes AUPLL (`0xFC21..0xFC23`), enables `RX_SCDC_CFG = 1` and `RX_HDMI20_CFG`, and writes the 81-entry Gen3 PHY sequence (`0x0D`, `0x02 = 0x2260`, `0x27..0x2D`, `0x08 = 0x0020`, plus TMDS equalizer registers `0x32`/`0x52`/`0x72` and `0x31`/`0x51`/`0x71 = 0x111F`).

Separately, the SDRAM read-capture delay tap sweeps `REG_SDRAM_TAP` (`0xF5C1[4:0]` across `0..31`), pulsing `0xF5CF[7]` to load each tap and kicking `REG_SDRAM_TAP_TEST` (`0xF5C0[0]`). Firmware selects the midpoint of the longest circular passing run (or falls back to chip defaults). Because this sweep requires an active VPLL output pixel clock, V3 SDRAM/DDR PHY init (`0xF014 = 0x33 -> 0x23`, `0xF5EA`, `0xF5E5 = 0x51`, `0xF507..0xF514`, and `f5ed_f5cf_enable(1)`) must run before calibration.

### 10 ms HDMI RX Lock FSM

| State | Val | Behavior |
|---|---|---|
| `RX_ST_NO_SIGNAL` | `0` | Idle while `0xF024[0] == 0`. Enters `CLK_SETTLE` on `RX_IRQ_LINK_TMDS_CHG` or TMDS `>= 5` MHz (`500`) |
| `RX_ST_CLK_SETTLE` | `1` | 4 ticks (40 ms) without `RX_IRQ_LINK_TMDS_CHG` and TMDS drift `<= +/-2%` latches `locked_tmds` |
| `RX_ST_PHY_BRINGUP` | `2` | Sets `PHY_EQCTRL1_CH0..2` (`0x4445` if TMDS `> 200` MHz, else `0x4444`), tests EQ `0x111F`/`0x011F`/`0x211F` via SCDC error counters (`0xE824`/`0xE828`), enables `RX_SYNC_CTRL` |
| `RX_ST_MDT_DEBOUNCE` | `3` | Steps EQ on errors (PHY reinit after 2 steps, max 3 retries), applies deep-color divider, requires 5 identical valid timing reads |
| `RX_ST_LOCKED` | `4` | Monitors `0xF024`, `RX_IRQ_LINK_TMDS_CHG`, `MD_ISTS`, AVI/VSI/DRM/ACR `PDEC_ISTS`, color depth, `AFIFO_ISTS`, AUPLL watchdog, audio FIFO wedge, and GCP `AVMUTE` (5-tick unmute debounce) |

Clock measurements read `RX_CLKMON_VAL` (`0xE09C`, valid when bit 17 = 1) and `RX_TIM_HPER`:

```text
tmds_10khz = ((ckm_result & 0xFFFF) * 2400) / 4095
hfreq_hz   = (16 * 24000000) / (RX_TIM_HPER >> 16)
```

## Deep Color (10/12 bpc) Timing Rules

Deep color multiplies the TMDS link clock by `bpc / 8` relative to the pixel clock. The Gen3 PHY must divide the link clock down before mode detection, and horizontal timing must be read from post-divider counters rather than raw TMDS counters.

### Detection and PHY Divider

Color depth is read from `RX_LINK_STS` (`0xE0BC[31:28]`: `4` = 8b, `5` = 10b, `6` = 12b, `7` = 16b), gated on `RX_PKT_GCP` (`0xE380[7:4] != 0`, otherwise treated as 8 bpc). During `RX_ST_MDT_DEBOUNCE`, before evaluating mode widths, firmware writes `PHY_REG_SYS_CFG` (`IREG 0x03`, `[6:5] = color_depth`) while holding `PHYG3_CTRL_REPROGRAM`. `in_timing.pixclk` scales by `8 / bpc` while `locked_tmds` remains at raw TMDS for ACR recovery.

### Post-Divider vs Raw TMDS Timing Registers

`RX_TIM_HACT_RAW`/`2` (`0xE184`/`0xE188`), `0xE14C`, and `0xE150` count raw TMDS clocks (`h * bpc / 8`, such as 2400..2401 for 1920 pixels at 10 bpc). Always read horizontal active, blank, front porch, and sync width from the post-divider pixel-clock registers:

- `RX_TIM_HACT_BLK` (`0xE198`): `[15:0]` hactive, `[31:16]` hblank.
- `RX_TIM_HFP_SYNC` (`0xE19C`): `[15:0]` hfront, `[31:16]` hsync.

Host telemetry cross-checks allow +/-2 px tolerance when comparing `0xE184` against `0xE198 * bpc / 8`.

## HDR10 DRM InfoFrame

Under default `PDEC_CTRL` (`0xE300 = 0x00009000`), the DWC packet decoder automatically captures CTA-861 Dynamic Range and Mastering (DRM) InfoFrames (`0x87`) into dedicated shadow registers.

| Register | Contents |
|---|---|
| `RX_PKT_DRM_HDR` (`0xE4C0`) | `[7:0]` version (`0x01`), `[15:8]` length (`0x1A`) |
| `RX_PKT_DRM0` (`0xE4C4`) | `[7:0]` checksum, `[15:8]` PB1 EOTF (`[2:0]`: `0` SDR, `1` HDR Gamma, `2` PQ/HDR10, `3` HLG), `[23:16]` PB2 metadata ID, `[31:24]` PB3 |
| `RX_PKT_DRM1..6` (`0xE4C8..0xE4DC`) | PB4..PB26 (primaries, white point, luminance, MaxCLL, MaxFALL) |
| `RX_IRQ_PKT_STS` (`0xEF80`) | b30 `RX_IRQ_PKT_DRM_RCV`, b31 `RX_IRQ_PKT_DRM_CHG` |

**Stale hardware latch**: `0xE4C0..0xE4DC` stay latched until unplug even after a source returns to SDR. Firmware verifies `(0x87 + 0x01 + 0x1A + sum(PB0..PB26)) & 0xFF == 0`, sets `rx_hdr_valid = 1`, and expires it after 50 ticks (500 ms) without a DRM IRQ (or 150 ms after an AVI change without DRM). Always gate host HDR display on `TelemetryMirror.hdr_valid` (`0x1F24[7]`).

**Loop-out DRM TX forwarding**: HDMI TX (`0xFB09..0xFB0F`) has an independent per-frame DRM InfoFrame (`0x87`) slot enabled by `REG_TX_PKT_CTRL` (`0xFB0E`) bit 2 (`0x04`), separate from AVI (`0xFB0E[6]`), Audio (`0xFB0E[5]`), and VSIF (`0xFB0F[0]`). On MS2131/MS2131S, `hdmi_tx.c` forwards validated 26-byte DRM InfoFrames (`0x87`, version 1) to the loop-out sink on mode apply and live HDR/SDR transitions, and clears `0xFB0E[2]` when HDR expires. Downstream CTA-861 colorimetry (`0x05`) and HDR static metadata (`0x06`) EDID blocks and AVI BT.2020 colorimetry pass through intact when `edid_mode` is `auto`.

### Controlling HDR and EDID Modes

| Mechanism | Behavior | How to Set |
|---|---|---|
| `edid_mode = auto` (`0`, default) | On TX chips (MS2131 / MS2131S), downstream HW DDC clones the sink EDID through the CTA-861 filter, preserving colorimetry (`0x05`) and HDR static metadata (`0x06`) verbatim. | Default |
| `edid_mode = fallback` (`1`) | Disables downstream DDC cloning on TX chips and serves the compiled SDR-only `fallback_edid` (no CTA-861 `0x05`/`0x06` blocks). | `ms213xtool config set edid_mode fallback` (`config save` for NVS), UVC XU CS 6, or `ms213xtool image patch in.bin out.bin -s edid_mode=fallback` |
| Runtime EDID upload (`HID 0xA0 0x05`, `action = 1`) | Uploads a validated 128 B or 256 B EDID into `0xF900` + `0x2000`, sets `edid_runtime_override = 1` (`0x1F39[7]`), and pulses HPD. Bypasses `auto` DDC and `fallback_edid` on all 4 chips until `ms213xtool edid restore` (`action = 0`) or replug. | `ms213xtool edid write <file.edid \| --preset NAME>` (or bake into flash via `ms213xtool image patch --edid` / `--edid-preset`) |

## HDMI TX Loop-Out (MS2131 / MS2131S)

MS2131 and MS2131S include a loop-out HDMI transmitter (`0xFB02..0xFDFF`) driven by a color-space converter, an InfoFrame shell, and a serial-master TX PHY.

### Sink Capability Clamp

If downstream `sink_caps` lacks HDMI support, YCbCr 4:4:4 (`0x20`), or YCbCr 4:2:2 (`0x10`), firmware converts the loop-out stream to RGB through `REG_CSC_CTRL` (`0xF03C`: `[1:0]` input, `[3:2]` output) and forwards pixel repetition via `0xF03D[7:4]`.

### TX PHY Serial Master (`0xFDE0..0xFDEE`)

PHY writes load `REG_SERM_REG` and BE16 `REG_SERM_ARG`, trigger `REG_SERM_GO = 0x10`, poll `0xFD1C[1:0]`, and acknowledge `0xFD20 = 0x03`. Timing dividers `0xFDEB..0xFDEE` scale with `MS_CPU_MHZ` (`0x0060`/`0x0070` at 24 MHz, `0x00C0`/`0x00E0` at 48 MHz).

With `SERM_MODE[1:0] = 1`, firmware writes `0x17=0x0006`, `0x0E=0x018C`, `0x09=0x8039`, and `0x19=0x0003`, selects the TMDS octave band (`<=46.25`, `<=92.5`, `<185`, or `>=185` MHz) in PHY `0x06`, `0x10`, and `0x15`, and steps `SERM_MODE` from `0` to `2`.

### TX Shell (`0xFB02..0xFB70`) and V2 Idle Workaround

While holding `0xFD01[1:0] = 0`, firmware configures DVI/HDMI mode (`0xFB03[0]`), color space and depth (`0xFB08`), and one-hot audio rate (`0xFB31[6:0]`: `0x01`=192k, `0x02`=96k, `0x04`=44.1/48k, `0x08`=176.4k, `0x10`=88.2k, `0x40`=32k). It then releases reset, writes AVI (`0x82`), Audio (`0x84`), VSIF (`0x81`, 4K/3D), and HDR10/HLG DRM (`0x87`, via `0xFB0E[2]`) packets via `0xFB09..0xFB0D`, and clears AVMUTE (`0xFB07 &= ~0x06`).

On non-S V2 MS2131, stopping UVC powers off FracPLL (`0xD140`), which stalls the TX shell clock. After TX unmute, if `0xD140[2:0]` is off and `0xF00E[0] == 0`, firmware pulses FracPLL on for 10 ms (`spin2(10)`) and restores idle state so TX latches cleanly.

## Upstream EDID RAM and Live Upload

The upstream DDC slave exposes a 256-byte on-chip EDID RAM to the HDMI source. Because the hardware RAM cannot be read reliably while gated to the DDC bus, firmware maintains shadow and staging copies in XRAM.

- **EDID RAM (`0xF900..0xF9FF`)**: Served on DDC `0x50`. Set `REG_EDID_GATE` (`0xF062[7] = 1`) for CPU writes and `0` to hand access back to the DDC slave.
- **Shadow (`XRAM_EDID_SHADOW`, `0x2000..0x20FF`)**: Reading `0xF900` over HID returns garbage while `0xF062[7] == 0`, so every EDID write is mirrored to `0x2000..0x20FF`.
- **Fallback EDID (`fallback_edid[256]`)**: SDR-only EDID 1.3 + CTA-861 Rev 3 (`edid-decode --check` clean). `-Duac_6ch=true` advertises 6ch LPCM (`0x0D`) + 5.1 (`0x0F`, Block 1 csum `0x32`), while other builds advertise 2ch LPCM (`0x09`, `0x01`, csum `0x44`).
- **HPD and SCDC reset**: Dropping HPD clears `0xF063[3]` and `0xE000[0]` and pulses `RX_SCDC_CFG[1]` (`0xE808`) to reset upstream HDMI 2.0 scrambling and clock-ratio state. Boot holds HPD low non-blockingly for 100 ms (10 ticks).

### Live Runtime Upload (`HID 0xA0 0x05`)

Stage 128 or 256 bytes into `XRAM_EDID_STAGE` (`0x2100..0x21FF`) via `0xB6`, then send `A0 05 <action> <hold_ticks>` (`hold_ticks` in 10 ms units, default 30, clamped `10..100`):

| Action | Behavior |
|---|---|
| `0` | Clear override, reload `fallback_edid` (resuming downstream DDC when `edid_mode == 0`), and pulse HPD |
| `1` | Validate header (`00 FF..FF 00`) and Block 0/1 checksums, drop HPD, copy `0x2100` to `0xF900` + `0x2000`, set `edid_runtime_override = 1` (`0x1F39[7]`), and hold HPD low for `hold_ticks` |
| `2` | Pulse HPD only |

## Downstream HW DDC and CTA-861 Filter

On TX chips, when `cfg_live.edid_mode == 0` and `edid_runtime_override == 0`, a state machine monitors downstream sink HPD (`0xFB02[0]`), reads the sink EDID over hardware DDC, filters it to the bridge's 340 MHz / audio capabilities, and presents it upstream.

| State | Val | Behavior |
|---|---|---|
| `EDID_ST_FALLBACK` | `0` | Serves fallback EDID. 5 ticks (50 ms) sink HPD high (outside 1 s cooldown) transitions to `READ_SINK` |
| `EDID_ST_READ_SINK` | `1` | Reads sink EDID via HW DDC (max 2 tries). On OK, drops HPD, writes filtered EDID to `0xF900` + `0x2000`, enters `HPD_HOLD` 150 ms. On fail, backs off 1 s |
| `EDID_ST_HPD_HOLD` | `2` | Holds upstream HPD low for `hpd_hold_cnt` ticks, re-asserts if `0xF024[0] == 1`, and applies TX if locked |
| `EDID_ST_SINK_ACTIVE` | `3` | Serves filtered sink EDID. 20 ticks (200 ms) sink HPD low stops TX, reloads fallback, and pulses upstream HPD |

### Hardware DDC Master (`0xFD80..0xFDA7`)

The DDC master reads 128-byte blocks in sixteen 8-byte bursts (`0xFDA0..0xFDA7`). Blocks 0..1 use `REG_DDC_CMD = 0x04` (`0x50`, offsets `0x00`/`0x80`), and if Block 1 is a Block Map (`0xF0`), Blocks 2..3 use E-DDC `0x08` with `REG_DDC_SEG_POINTER = 0x30` and `INDEX = 1`. Each burst polls `0xFD17[1:0] == 2` and acknowledges `0xFD20 = 0x0C`.

### CTA-861 and 340 MHz Filter Rules

| Block / Field | Filter Behavior |
|---|---|
| 340 MHz pixel clock cap (`34000` in 10 kHz) | Retains DTDs `<= 340` MHz (including 2560x1080@60, 3440x1440@50/60), halves clocks `> 340` MHz, and caps Display Range Limits (`0xFD` byte 9) at `0x22` (340 MHz) |
| 4K60 VIC remap | Remaps 600 MHz VICs (`96, 97, 101, 102, 106, 107`) to 300 MHz (`94, 95, 99, 100, 104, 105`), emits a YCbCr 4:2:0 VDB (ext tag `0x0E`) for 297 MHz 4K60 4:2:0, and drops Y420CMDB (`0x0F`) and HF-VSDB (`D8 5D C4`) |
| HDMI 1.4 VSDB (`03 0C 00`) | Caps `Max_TMDS_Clock` at `0x44` (340 MHz) |
| Audio and Speaker (tags 1, 4) | Keeps LPCM (format 1) only, clamped to 2ch (or 6ch under `-Duac_6ch=true`), deduplicated. Synthesizes missing ADB, Speaker, VSDB, and VCDB (`0xE2 0x00`) |
| Extended blocks (tag 7) | Preserves colorimetry (`0x05`) and HDR static metadata (`0x06`) verbatim. Sets `QS = 1` on VCDB (`0x00`) |
| DVI sinks | Synthesizes CTA-861 Rev 3 extension and sets `sink_caps.is_hdmi = 0`, `ycc = 0` for DVI RGB loop-out |

## HDMI CEC (Not Supported)

Hardware HDMI CEC is absent across MS2130, MS2131, MS2130S, and MS2131S.

- **No CEC MMIO**: `0xE000..0xEFFF` maps only a 4 KiB HDMI RX aperture (`0xF000..0xFFFF` holds system, video, TX, and ID MMIO including `0xFF00..0xFF02` `REG_CHIP_ID`), and `0xE700..0xE7FF` is unallocated between `0xE600` and `0xE800..0xE828` (HDMI 2.0 / SCDC).
- **No CEC pin**: Neither QFN-64 nor LQFP-100 bonds a CEC pin, and HDMI pin 13 is NC on HDMI IN and OUT on tested boards. Custom PCBs require an external CEC bridge MCU or a 5 V-tolerant open-drain level shifter on a spare GPIO (`GPIO6`/`GPIO7` via `P2`/`P3` SFRs) for software bit-banging.

## Source Files

| File | Scope |
|---|---|
| `firmware/src/hdmi_rx.c` | DWC HDMI RX MMIO, Gen3 PHY sequence, 10 ms lock FSM, deep color, DRM |
| `firmware/src/hdmi_tx.c` | Loop-out CSC, TX PHY serial master, TX shell, V2 idle FracPLL pulse |
| `firmware/src/edid.c` | Upstream EDID RAM/shadow, HPD/SCDC reset, live upload, HW DDC FSM |
| `firmware/src/edid_filter.c` | 340 MHz / CTA-861 / 4K60 VIC / LPCM EDID sanitizer |
| `host/src/proto/hdmi.rs` | Host HDMI timing and deep-color cross-checks |
| `host/src/proto/edid.rs` | Host EDID upload, validation, and preset tooling |
