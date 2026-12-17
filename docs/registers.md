# Register Reference

Dual-family register map for MacroSilicon MS2130/MS2131 (V2) and MS2130S/MS2131S (V3), matching [ms213x.h](../firmware/include/ms213x.h), `firmware/include/reg_*.h`, [dwc3.h](../firmware/include/dwc3.h), and [regs.rs](../host/src/proto/regs.rs).
See [hardware.md](hardware.md) for memory spaces, code banking, PLL formulas, and bus bridges.

## Bus Access Conventions and Hazards

Firmware accesses on-chip registers through direct 8051 SFRs, XDATA MMIO (`MOVX @DPTR`), and two SFR indirect windows for the DWC3 USB controller.
Host debugging via `ms213xtool` uses HID vendor opcodes (`0xB5`/`0xB6` for XDATA, `0xC5`/`0xC6` for whitelisted SFRs) and enforces safety rules around multi-byte and non-readable windows.

| Bus / Space | Addressing | Ordering Rule | Host Access (`ms213xtool`) |
|---|---|---|---|
| 8051 SFR (`0x80..0xFF`) | Direct 8-bit | Single-byte atomic. `SFR 0xFF` is write-only on V3 | `reg read sfr` (`0xC5`), `reg write sfr` (`0xC6`) on whitelisted SFRs |
| XDATA MMIO (`0xD000..0xFFFF`) | `MOVX @DPTR` | 8-bit unless noted. Multi-byte fields are LE unless marked BE | `reg read xdata` (`0xB5`), `reg write xdata` (`0xB6`) |
| HDMI RX MMIO (`0xE000..0xEFFF`) | `MOVX @DPTR` (32-bit LE) | Commits on byte `+3`. Bracket `+0..+3` with `EA = 0` | `0xB5` returns 4 B aligned, 1 B unaligned. Single-byte `write` needs `--force` |
| DWC3 Regs (`0xC110..0xC89F`) | SFR Window A (`0xD1..0xD6`) | Non-incrementing 32-bit LE, commits on `REGA_D3` (`0xD4`) under `EA = 0` | Internal to firmware (`sfr_win.c`) |
| USB DMA RAM (`0x0000..0xFFFF`) | SFR Window B (`0xD9..0xDE`) | Auto-incrementing 32-bit LE, advances +4 on `REGB_D3` (`0xDC`) under `EA = 0` | Internal to firmware (`sfr_win.c`) |

### Multi-Byte Commit and Indirect Read Rules

- **HDMI RX (`0xE000..0xEFFF`)**: 32-bit LE words latch reads and commit writes on byte `+3`. Firmware accesses `+0..+3` ascending under `EA = 0` ([hdmi_rx.c](../firmware/src/hdmi_rx.c)). HID `0xB5` ([hid.c](../firmware/src/hid.c)) pre-reads aligned `addr` plus 4 NOPs before reading 4 bytes (or double-reads the aligned base on unaligned reads, stride 1). Single-byte host writes split transactions and require `--force`.
- **PHY Gen3 indirect reads (`0xE2C8..0xE2D4`)**: Clear `RX_IRQ_LINK_CLR` (`0xEFE8`) `= 0x70000000` before writing `IREG_CMD = 2`, then poll `RX_IRQ_LINK_STS` (`0xEFE0[30:28] == 1`) before reading `RX_PHY_I2C_RDATA` (`0xE2D0`).

### Double-Read Windows and Unreadable Ranges

Some XDATA windows have pipeline lag, clock-gating, or floating decode behavior (`xdata_read_stride()` in [wire.rs](../host/src/proto/wire.rs)):

| Address Range | Applies To | Behavior / Workaround |
|---|---|---|
| `0xF300..0xF4FF` | V2 and V3 | HID `0xB5` performs 2 reads with 1 ms delay (stride 1) |
| `0xF800..0xF83F` | V2 MJPEG | HID `0xB5` performs 2 reads + 4 NOPs (stride 1, stock V2 has 1-transfer pipeline lag) |
| `0xFE00..0xFE6F` | V3 MJPEG | HID `0xB5` performs 2 reads + 4 NOPs (stride 1). Clock-gated when UVC stopped (`0xF004=0`, `0xF00B=7`, `0xF00C=0`) and echoes last latched byte |
| `SFR 0xFF` (`CODEBANK`) | V3 | Write-only. Never readable from C or HID |
| `0xF900..0xFAFF` (`REG_EDID_RAM`) | V2 and V3 | Unreadable over HID when `EDID_GATE` (`0xF062[7]`) is `0`. Read `XRAM_EDID_SHADOW` (`0x2000..0x20FF`) instead |
| `0xDF00..0xDF0F` | V2 and V3 | Undecoded, floats `0xFF` on all four chips |
| `0xFF10..0xFF13` | V3 | Reads `02 01 00 00` on V2, undecoded `FF` on V3 (use `SFR 0xFD`, `0xFA`, `0xFE`, `0xFC`) |

## 8051 Special Function Registers (`SFR 0x80..0xFF`)

Special Function Registers are directly addressable 8-bit control registers in the 8051 core.
HID `0xC5`/`0xC6` whitelists 23 R/W SFRs on V2 and 27 R / 26 W on V3 (`0xFD` is read-only, `0xFF` is never exposed, matching `READABLE_SFRS` in [wire.rs](../host/src/proto/wire.rs)).

| Address | Name | HID | Bits / Notes |
|---|---|---|---|
| `0x80` | `P0` | V2/V3 R/W | R/W. Port 0 data (`P0.6` mic jack detect on MS2131S, never touch on MS2131) |
| `0x81` | `SP` | None | R/W. 8051 stack pointer |
| `0x82` | `DPL` | None | R/W. Data pointer low byte |
| `0x83` | `DPH` | None | R/W. Data pointer high byte |
| `0x87` | `PCON` | None | R/W. Power control |
| `0x88` | `TCON` | V2/V3 R/W | R/W. Timer/INT control (`IT0`, `IE0`, `IT1`, `IE1`, `TR0`, `TF0`, `TR1`, `TF1`) |
| `0x89` | `TMOD` | V2/V3 R/W | R/W. Standard timer mode |
| `0x8A..0x8D` | `TL0`/`TL1`/`TH0`/`TH1` | None | R/W. Unused by MS213x timers (Timer 0 uses `0xF051..0xF054`, Timer 1 uses `0xBC..0xBF`) |
| `0x8E` | `SFR_8E` | V2/V3 R/W | R/W. MOVX wait-state/stretch control around paged SDRAM window (`\|= 0x07` / `&= 0xF9`) |
| `0x90` | `P1` | V2/V3 R/W | R/W. Port 0 direction (`1` = input/release, `0` = output) |
| `0x98` | `SCON` | V2/V3 R/W | R/W. 8051 UART control |
| `0x99` | `SBUF` | V2/V3 R/W | R/W. 8051 UART data buffer |
| `0xA0` | `P2` | V2/V3 R/W | R/W. Port 2 data (`P2.0` LED, `P2.1` strap / V2 mic detect, `P2.2` SPI CS#, `P2.3`/`P2.4` codec I2C) |
| `0xA1` | `P1_CFG` | V2/V3 R/W | R/W. Port 0 pad pull-up / config |
| `0xA2` | `SFR_A2` | V2/V3 R/W | R/W. Vendor SFR (idle `0x00` on V2, `0x64` on V3) |
| `0xA8` | `IE` | None | R/W. Interrupt enable (`EX0`, `ET0`, `EX1`, `ET1`, `EA`) |
| `0xAA` | `SFR_AA` | V2/V3 R/W | R/W. Vendor SFR (idle `0xD9` on all four chips) |
| `0xB0` | `P3` | V2/V3 R/W | R/W. Port 2 direction (`1` = input/release, `0` = output, `P3.2 = 0` drives SPI CS#) |
| `0xB1` | `P3_CFG` | V2/V3 R/W | R/W. Port 2 pad pull-up / config (`P3_CFG[1] = 1` pull-up on `P2.1`) |
| `0xB2` | `SFR_B2` | V2/V3 R/W | R/W. Vendor SFR (idle `0x00` on all four chips) |
| `0xB8` | `IP` | None | R/W. Interrupt priority |
| `0xBA` | `SFR_BA` | V2/V3 R/W | R/W. Vendor SFR (idle `0x03` on all four chips) |
| `0xBC` | `T1_BC` | V2/V3 R/W | R/W. 32-bit Timer 1 byte 0 (LSB), reads back live running counter |
| `0xBD` | `T1_BD` | V2/V3 R/W | R/W. 32-bit Timer 1 byte 1 |
| `0xBE` | `T1_BE` | V2/V3 R/W | R/W. 32-bit Timer 1 byte 2 |
| `0xBF` | `T1_BF` | V2/V3 R/W | R/W. 32-bit Timer 1 byte 3 (MSB). 1 s reload `0xFE91C9FF` (24 MHz) / `0xFD2393FF` (48 MHz) |
| `0xC7` | `SPIM_CFG` | V2/V3 R/W | R/W. SPI master config (`\|= 0xD0` enables controller, stock MS2130S boots `0x10`) |
| `0xC8` | `SPIM_CMD` | V2/V3 R/W | R/W. SPI command/status: bit 7 `SPIM_DONE` (poll and write 1 to ack), `0xC0` arm next |
| `0xC9` | `SPIM_DATA` | V2/V3 R/W | R/W. SPI master TX/RX data register (1 B single or 4 B burst) |
| `0xCA` | `SPIM_CTRL` | V2/V3 R/W | R/W. SPI master control (`[7:6]` burst mode) |
| `0xD0` | `PSW` | None | R/W. 8051 program status word |
| `0xD1..0xD4` | `REGA_D0..D3` | None | R/W. SFR Window A data bytes 0..3 (32-bit LE DWC3 MMIO, commits on `REGA_D3`) |
| `0xD5..0xD6` | `REGA_ADDR_L/H` | None | W. SFR Window A 16-bit DWC3 register offset |
| `0xD9..0xDC` | `REGB_D0..D3` | None | R/W. SFR Window B data bytes 0..3 (32-bit LE DMA RAM, auto-inc +4 on `REGB_D3`) |
| `0xDD..0xDE` | `REGB_ADDR_L/H` | None | W. SFR Window B 16-bit USB DMA RAM address |
| `0xE0` | `ACC` | None | R/W. 8051 accumulator |
| `0xF0` | `B` | None | R/W. 8051 B register |
| `0xFA` | `SFR_FA` | V3 R/W | R/W. V3 boot remap latch (`0x00` = Mask ROM at `0x0000`, `0x01` = CODE SRAM, idle `0x01`, mirrors V2 `0xFF11`) |
| `0xFC` | `CPU_CLK_SFR` | V3 R/W | R/W. V3 CPU clock select (`0x00` = 24 MHz XTAL, `0x01` = 48 MHz PLL0, mirrors V2 `0xFF13`) |
| `0xFD` | `SFR_FD` | V3 R/O | R. V3 read-only boot status (`0x02` after Mask ROM boot, mirrors V2 `0xFF10`) |
| `0xFE` | `SFR_FE` | V3 R/W | R/W. V3 MCU cold reset trigger (write bit 0 = `0x01` to reset into `SFR 0xFA` mapping, idle `0x00`, mirrors V2 `0xFF12`) |
| `0xFF` | `CODEBANK` | None | W. V3 upper 32 KiB CODE bank select (`0` or `1`), write-only, CRT only |

## XDATA MMIO Register Map (`0xD090..0xFFFF`)

Registers are 8-bit R/W unless tagged with width (`LE16`, `LE24`, `LE32`, `BE16`) or access (`R`, `W`, `W1C`).
In dual-family tables, `-` indicates a register is absent on that silicon generation.

### Audio Serial Port and UAC Mute (`0xD090..0xD0AC`)

Shared digital audio serial output (SPDIF/I2S) and UAC Feature Unit mute mirror.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xD090` | `REG_ASP_CTRL` | Run/reset: write `0x01` to reset, `0x02` (bit 1 set, bit 0 clear) to enable SPDIF/I2S output |
| `0xD091` | `REG_ASP_MCLK_BY_800` | LE16 R/W. `MCLK / 800` (e.g. `0x3C00` for 12.288 MHz) |
| `0xD093` | `REG_ASP_MCLK_RATIO` | `[1:0]` 8.192 MHz shift, `[6:4]` `log2(MCLK / (64 * fs))` |
| `0xD095` | (V3 ASP init) | V3 only. Bit 5 cleared during S-series ASP init |
| `0xD096` | `REG_ASP_FORMAT` | `[2:0]` channels (`0..3` = 1/2/6/8 ch), `[6:4]` bit width (`0..3` = 8/16/24/32 bit) |
| `0xD09B` | `REG_ASP_D09B` | ASP configuration byte (written `0xFF`) |
| `0xD09C` | `REG_ASP_D09C` | V2 only. Aux control (bit 3 set on init) |
| `0xD09D` | `REG_UAC_MUTE` | UAC Feature Unit mute state mirror (`1` = muted, `0` = unmuted) |
| `0xD0A7..0xD0AC` | `REG_ASP_D0A7..D0AC` | ASP init constants (`A7[7:4]=0xB`, `A8=0x30`, `A9=0x20`, `AA=0x01`, `AB=0x03`, `AC=0x00`) |

### Clock PLLs (`0xD100..0xD25E`)

V2 provides two integer PLLs (`0xD110` USB, `0xD120` video) and one fractional-N PLL at `0xD140`.
V3 replaces them with six fractional-N PLLs at `0xD100 + 0x40 * n` (`n = 0..5`, with `n = 4` at `0xD200` unpopulated and `n = 5` at `0xD240` used for YUV420).

#### V2 Integer PLLs (`0xD110`, `0xD120`)

Slot 1 (`REG_PLL1_BASE` = `0xD110`) generates 250 MHz for USB and slot 2 (`REG_PLL2_BASE` = `0xD120`) generates 180 MHz for video.

| Address (Slot 1 / Slot 2) | Name | Bits / Notes |
|---|---|---|
| `0xD110` / `0xD120` | `PLL_OFF_CTL` (`+0x00`) | Bit 0 run, bit 4 analog power |
| `0xD111` / `0xD121` | `PLL_OFF_PREDIV` (`+0x01`) | W. Pre-divider `prediv - 1` (`2` -> /3, `3` -> /4) |
| `0xD112` / `0xD122` | `PLL_OFF_FB_LSB` (`+0x02`) | W. Feedback bit 0 of `(mult - 1)` |
| `0xD113` / `0xD123` | `PLL_OFF_FB_HI` (`+0x03`) | W. Feedback `(mult - 1) >> 1` |
| `0xD114` / `0xD124` | `PLL_OFF_POSTDIV` (`+0x04`) | `[2:0]` `post_div - 1`, `[7:4]` VCO band |
| `0xD117..0xD11A` / `0xD127..0xD12A` | `PLL_OFF_SEED7..PROF10` (`+0x07..+0x0A`) | W. Analog seed (`0x2C`, `0x90`) and VCO loop profile (`0x10`, `0x04`) |
| `0xD11B` / `0xD12B` | `PLL_OFF_LOCK` (`+0x0B`) | R. Bit 0 = integer PLL lock indicator |

#### Fractional-N PLLs (V2 `0xD140` / V3 `0xD100 + 0x40 * n`)

Shared fractional divider layout across V2 slot 4 (`0xD140..0xD156`) and V3 instances `n = 0..5` (`base = 0xD100 + 0x40 * n`).

| V2 | V3 | Name | Bits / Notes |
|---|---|---|---|
| `0xD140` | `base + 0x00` | `REG_FRACPLL_CTL` / `SPLL_OFF_CTL` | `[7:4]` VCO band (`0x10` <= 1.48 GHz, `0x20` above), `[2:0]` power-down (`0x00` on, `0x07` off) |
| `0xD141` | `base + 0x01` | `REG_FRACPLL_CTL1` / `SPLL_OFF_CTL1` | Bit 1 tracks enable, bit 6 cleared before reprogramming |
| `0xD143` | `base + 0x03` | `REG_FRACPLL_CTL3` / `SPLL_OFF_CTL3` | W. Loop gain / fine band (written `0x20`) |
| `0xD145` | `base + 0x05` | `REG_FRACPLL_POSTDIV_SEL` / `SPLL_OFF_POSTDIV_SEL` | Post-divider index `0..7` (`post_div = 2^(sel + 1)`) |
| `0xD147` | `base + 0x07` | `REG_FRACPLL_FRAC_EN` / `SPLL_OFF_FRAC_EN` | Bit 0 enables 20-bit fraction. V3 clears bit 5 after `POSTDIV_SEL` |
| `0xD148` | `base + 0x08` | `REG_FRACPLL_NINT` / `SPLL_OFF_NINT` | Integer multiplier `floor(VCO / 24 MHz)` |
| `0xD149` | `base + 0x09` | `REG_FRACPLL_FRAC` / `SPLL_OFF_FRAC` | LE24 R/W. 20-bit fractional numerator `((VCO % 2400) << 20) / 2400` |
| `0xD14F` | `base + 0x0F` | `REG_FRACPLL_CTL15` / `SPLL_OFF_CTL15` | W. Written `0x00` before re-enabling PLL |
| `0xD150` | `base + 0x10` | `REG_FRACPLL_CTL16` / `SPLL_OFF_CTL16` | W. Written `0x01` last after enable to latch parameters |
| `0xD156` | `base + 0x16` | `REG_FRACPLL_STATUS` / `SPLL_OFF_STATUS` | R. Lock status: `0x07` high-VCO (~2.0..2.4 GHz), `0x03` lower-VCO, `0x02` off, `0x00` unpopulated (PLL4) |

### Audio ASRC and Mixer (`0xF0A0..0xF0A6` / `0xD280..0xD2A7`)

V3 relocates the three 2-byte audio mixers from `0xF0A0..0xF0A5` to `0xD284..0xD289` and adds ASRC controls, I2S routing muxes, and 6-channel enable registers.

| V2 | V3 | Name | Bits / Notes |
|---|---|---|---|
| `-` | `0xD280..0xD282` | `REG_ASRC_0..2_CTL` | ASRC channel enables (bit 0 set on MS2131S init) |
| `0xF0A0` | `0xD284` | `REG_AUD_MIX1` / `REG_AUD_MIX_D284` | 2 B R/W. Mixer 1 (`+0` mode `0x08` pass / `0x09` sum, `+1` select `0x00` A / `0xFF` B) |
| `0xF0A2` | `0xD286` | `REG_AUD_MIX2` / `REG_AUD_MIX_D286` | 2 B R/W. Mixer 2 (`+0` mode, `+1` select) |
| `0xF0A4` | `0xD288` | `REG_AUD_MIX3` / `REG_AUD_MIX_D288` | 2 B R/W. Mixer 3 (`+0` mode, `+1` select) |
| `0xF0A6` | `-` | `REG_AUD_MIX_SRC` | V2 bit 0 selects I2S1 source |
| `-` | `0xD28D` | `REG_AUD_MIX_D28D` | I2S input muxes: `[2:1]` MUX1, `[4:3]` MUX2, `[6:5]` MUX3 |
| `-` | `0xD28E` | `REG_AUD_MIX_D28E` | Output muxes: `[1:0]` MUX4 (`2` = HDMI RX direct for 6ch), `[3:2]` MUX5, `[5:4]` HDMI TX |
| `-` | `0xD292` | `REG_AUD_MIX_D292` | Audio pad/mixer init mask (written `0xFF`) |
| `-` | `0xD2A1` | `REG_AUD_MCLK_D2A1` | Clear bit 2 before CJC8988 external codec I2C init (`codec_cjc8988.c`) |
| `-` | `0xD2A2`, `0xD2A4`, `0xD2A6` | `REG_AUD_CH_EN_D2A2/A4/A6` | Channel enable / mix coefficients (`0x09` for 2ch UAC, `0x00` for 6ch 5.1 UAC) |

### Synopsys DWC HDMI RX (`0xE000..0xEFFF`)

All registers in this block are 32-bit LE and identical on V2 and V3.
Counters run from the 24 MHz XTAL / 384 MHz clock base regardless of CPU clock.

#### Link Control and Clock Monitor (`0xE000..0xE0FC`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xE000` | `RX_SETUP_CTRL` | R/W. Bit 0 = HDMI RX HPD assert (`1` = asserted) |
| `0xE080` | `RX_MODE_CTRL` | R/W. HDMI/DVI mode recovery thresholds (`0x30150020`) |
| `0xE084` | `RX_ERR_PROTECT` | R/W. Error protection config (`0x00003F18`) |
| `0xE090` | `RX_SYNC_CTRL` | R/W. `[29:28]` data sync enable (`0x10000000` on, `0x20000000` off) |
| `0xE094` | `RX_CLKMON_CFG` | R/W. TMDS clock measurement evaluation window |
| `0xE098` | `RX_CLKMON_RANGE` | R/W. TMDS clock measurement min/max range |
| `0xE09C` | `RX_CLKMON_VAL` | R. Bit 17 stable, `[15:0]` count (`f_TMDS = count * 24 MHz / 4095`) |
| `0xE0A8` | `RX_DEEPCOLOR_CTRL` | R/W. Deep-color mode control (`[5:2] = 2` clears after 2 frames) |
| `0xE0B0` | `RX_MUTE_CH01` | R/W. Video mute fill ch 0/1 (bit 15 = `0x8000` mid-chroma for YCbCr) |
| `0xE0B4` | `RX_MUTE_CH2` | R/W. Video mute fill ch 2 (bit 15 = `0x8000` mid-chroma for YCbCr) |
| `0xE0BC` | `RX_LINK_STS` | R. `[31:28]` color depth (`4`=8b, `5`=10b, `6`=12b, `7`=16b), `[9:8]` H/V sync polarity |
| `0xE0FC` | `RX_HDCP_STS` | R. Bit 9 = HDCP active status |

#### Video Timing and Mode Detect (`0xE144..0xE19C`)

Use post-divider `0xE198`/`0xE19C` for deep-color-safe horizontal active and sync values.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xE144` | `RX_TIM_HCTRL` | R/W. Mode-detect horizontal control (`0x0000223A`) |
| `0xE148` | `RX_TIM_HPER` | R. `[31:16]` line period in 384 MHz ticks (`hfreq = 384e6 / val`) |
| `0xE14C` | `RX_TIM_HTOT` | R. `[31:16]` raw TMDS `htotal` (`h * bpc / 8` in deep color) |
| `0xE15C` | `RX_TIM_VSC` | R. Vertical sync width in 24 MHz clocks |
| `0xE160` | `RX_TIM_VCNT` | R. 24-bit frame period in 24 MHz clocks (`fps = 24e6 / val`) |
| `0xE168` | `RX_TIM_VACT` | R. `[15:0]` vertical active lines |
| `0xE16C` | `RX_TIM_VTHRESH` | R/W. Vertical mode-detect thresholds (`0x00000A92`) |
| `0xE170` | `RX_TIM_VTOT` | R. `[15:0]` vertical total lines |
| `0xE174` | `RX_TIM_ILACE` | R/W. Interlace detection control (`[31:24] = 0x11`) |
| `0xE180` | `RX_TIM_STS` | R. Sync valid when `(val & 0x1107) == 0x1107`, bit 3 = interlaced |
| `0xE184` | `RX_TIM_HACT_RAW` | R. Raw TMDS clocks: `[15:0]` h active, `[31:16]` h blank |
| `0xE188` | `RX_TIM_HFP_RAW` | R. Raw TMDS clocks: `[15:0]` h front porch, `[31:16]` h sync |
| `0xE18C` | `RX_TIM_VACT_BLK` | R. `[15:0]` v active, `[31:16]` v blank |
| `0xE190` | `RX_TIM_VSYNC` | R. `[15:0]` v front porch, `[31:16]` v sync |
| `0xE194` | `RX_TIM_VBACK` | R. `[15:0]` v back porch |
| `0xE198` | `RX_TIM_HACT_BLK` | R. Post-divider pixel clocks (deep-color safe): `[15:0]` h active, `[31:16]` h blank |
| `0xE19C` | `RX_TIM_HFP_SYNC` | R. Post-divider pixel clocks (deep-color safe): `[15:0]` h front porch, `[31:16]` h sync |

#### RX Audio FIFO and Output (`0xE240..0xE27C`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xE240` | `RX_AFIFO_CTRL` | R/W. Bit 0 audio FIFO reset pulse. V3 also sets bit 17 during RX init |
| `0xE258` | `RX_AMUTE_CTRL` | R/W. `[6:5]` auto-mute select (cleared during RX init) |
| `0xE260` | `RX_ASAO_CTRL` | R/W. `[10:1]` I2S/SPDIF output disable mask (keep clear for SPDIFOUT) |
| `0xE27C` | `RX_AFIFO_STS` | R. `[4:0]` audio FIFO status (`0x00` silent, `0x06` active PCM, `0x1D` high-rate wedge) |

#### PHY Gen3 Indirect Control (`0xE2C0..0xE2E4`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xE2C0` | `RX_PHY_CTRL` | R/W. PHY Gen3 control (`0x52` reprogram, `0x50` normal) |
| `0xE2C8` | `RX_PHY_I2C_ADDR` | R/W. Indirect PHY Gen3 8-bit register index |
| `0xE2CC` | `RX_PHY_I2C_WDATA` | W. Indirect PHY Gen3 16-bit write data |
| `0xE2D0` | `RX_PHY_I2C_RDATA` | R. Indirect PHY Gen3 16-bit read data (valid when `0xEFE0[30:28] == 1`) |
| `0xE2D4` | `RX_PHY_I2C_CMD` | W. Indirect PHY Gen3 trigger (`1` = write, `2` = read) |
| `0xE2E0` | `RX_PHY_I2C_TIMING` | R/W. PHY I2CM SCL timing (`0x0018001A` at 24 MHz CPU, `0x00300034` at 48 MHz CPU) |
| `0xE2E4` | `RX_PHY_EQ_SLOT` | R/W. Active PHY band/mode index (low nibble) |

Indirect PHY Gen3 registers accessed via `RX_PHY_I2C_ADDR` (`0xE2C8`, [hdmi_rx.c](../firmware/src/hdmi_rx.c)):

| IREG Index | Name | Bits / Notes |
|---|---|---|
| `0x02` | `PHY_REG_CMU_CFG` | Clock management unit config |
| `0x03` | `PHY_REG_SYS_CFG` | `[6:5]` deep color depth (`0x0100 \| (cd << 5)`) |
| `0x08` | `PHY_REG_FSM_OVR2` | Rewritten during non-disruptive high-rate audio FIFO wedge recovery |
| `0x0D` | `PHY_REG_OVL_CTRL` | Overload protection control |
| `0x27..0x2D` | `PHY_MPLL_PARAMETERS2..8` | TMDS MPLL range parameters |
| `0x31`, `0x51`, `0x71` | `PHY_EQ_CH0..2` | Per-channel equalizer word (`0x111F`, `0x011F`, `0x211F`) |
| `0x32`, `0x52`, `0x72` | `PHY_EQCTRL1_CH0..2` | Per-channel equalizer control 1 |

#### Packet Decoder, InfoFrames, and Video Output (`0xE330..0xE4DC`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xE330` | `RX_PKT_ACR_CTRL` | R/W. `[4:2] = 5` CTS change interrupt threshold |
| `0xE33C` | `RX_PKT_ERR_FILT` | R/W. `[11:0]` packet error filter enable |
| `0xE360` | `RX_PKT_STS` | R. Bit 28 = `DVIDET` (`1` = DVI, `0` = HDMI) |
| `0xE364` | `RX_PKT_AUD_STS` | R. Bit 7 = live HDMI audio present (gate stale ACR with this bit) |
| `0xE368` | `RX_PKT_VSI0` | R. HDMI VSI InfoFrame (`[7:5]` format, `[15:8]` HDMI VIC, `[23:20]` 3D) |
| `0xE380` | `RX_PKT_GCP` | R. Bit 1 = AVMUTE, `[7:4]` deep-color code |
| `0xE390` | `RX_PKT_ACR_CTS` | R. 20-bit ACR CTS (latched, stays stale after audio stops) |
| `0xE394` | `RX_PKT_ACR_N` | R. 20-bit ACR N (latched, stays stale after audio stops) |
| `0xE3A0` | `RX_PKT_AVI_HDR` | R. AVI InfoFrame header (`[27:24]` pixel repetition PR, `[31:30]` YQ) |
| `0xE3A4` | `RX_PKT_AVI_DATA` | R. AVI InfoFrame PB1..PB4 (`[30:24]` VIC, `[19:18]` RGB quantization Q) |
| `0xE3C8` | `RX_PKT_AIF0` | R. Audio InfoFrame PB0 (`[2:0]` CC, `[9:8]` SS, `[12:10]` SF, `[31:24]` CA) |
| `0xE400` | `RX_VID_OUT_CFG` | R/W. Bit 31 video FIFO reset, bit 1 mode control |
| `0xE4C0` | `RX_PKT_DRM_HDR` | R. HDR10 Dynamic Range and Mastering InfoFrame (`0x87`) header |
| `0xE4C4..0xE4DC` | `RX_PKT_DRM0..6` | R. HDR10 DRM payload bytes (`PAYLOAD0[15:8]` = EOTF: `0` SDR, `2` PQ/HDR10, `3` HLG) |

#### HDMI 2.0, SCDC, Interrupts, and Soft Reset (`0xE800..0xEFF0`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xE800` | `RX_HDMI20_CFG` | R/W. Character error detector control (`[12:8]` read en, bit 15 clear) |
| `0xE808` | `RX_SCDC_CFG` | R/W. Bit 0 errdet enable, bit 1 pulsed on HPD drop to clear stale SCDC state |
| `0xE824` | `RX_SCDC_ERR0` | R. `[31:16]` TMDS ch 0 character error count (bit 31 valid) |
| `0xE828` | `RX_SCDC_ERR1` | R. `[15:0]` ch 1, `[31:16]` ch 2 character error counts |
| `0xEF80` / `0xEF88` | `RX_IRQ_PKT_STS` / `RX_IRQ_PKT_CLR` | R / W1C. PDEC IRQ (b18 AVI, b22 ACR CTS, b23 ACR N, b24 AVI CKS, b27 VSI CKS, b30 DRM RCV, b31 DRM CKS) |
| `0xEFB0` / `0xEFB8` | `RX_IRQ_AFIFO_STS` / `RX_IRQ_AFIFO_CLR` | R / W1C. Audio FIFO IRQ (`0x18` overflow/underflow) |
| `0xEFC8` / `0xEFD0` | `RX_IRQ_TIM_STS` / `RX_IRQ_TIM_CLR` | R / W1C. Mode-detect IRQ |
| `0xEFE0` / `0xEFE8` | `RX_IRQ_LINK_STS` / `RX_IRQ_LINK_CLR` | R / W1C. HDMI link IRQ (bit 6 clock change, `[30:28]` IREG completion) |
| `0xEFF0` | `RX_SW_RST` | W. Soft reset (`0x01` main, `0x02` modet, `0x04` HDMI, `0x10` audio on V3) |

### System Control, Pads, Timers, and Audio (`0xF000..0xF0FF`)

Core chip gates, pad muxing, V2 input staging, hardware Timer 0, the paged SDRAM aperture, and UAC audio routing live in `0xF000..0xF0FF`.

#### Clocks, Gates, and Resets (`0xF003..0xF028`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF003..0xF005` | `REG_SYS_F003/F004`, `REG_SYS_GATE` | Block enable/gate bytes paired with `0xF00B..0xF00D` (`0xF005[6]` set on V2 USB init, cleared on V3) |
| `0xF006` | `REG_PIXCLK_DIV` | V2 pixel divider (`0xF0` during update, then `div - 1`). V3 bit 2 enables YUV420 PLL5 |
| `0xF007` | `REG_CAPTURE_CTL` | `[1:0]` capture run. V2 `[6:4]` pixel mux. V3 bit 7 run, bit 4 YUV420, `[6:5]` half-width |
| `0xF008` | `REG_SYS_F008` | Bit 2 cleared on V2, set on high-rate V3 MJPEG |
| `0xF00A` | `REG_AUD_PLL_F00A` | V3 only. Audio bring-up (bit 3 init, bit 1 set at 192 kHz) |
| `0xF00B..0xF00D` | `REG_USB_RST_CTL`, `REG_SYS_F00C/F00D` | Reset-release controls (`0xF00C[5]` pulsed for SPDIFOUT, `0xF00D[2]` wraps V3 rate triplet) |
| `0xF00E` | `REG_CLK_GATE` | V2 PLL slot gate (`0->0x08`, `1->0x04`, `2->0x02`, `frac4->0x01`). V3 bit `n` gates frac PLL `n = 0..5` (`0x3F`) |
| `0xF014` | `REG_PATH_STATE` | Capture path state (`0x33`/`0x23` active, `0x32` stopped) |
| `0xF015` | `REG_UNIT_OFF` | Bit 0 stream stop, bit 3 HPD, bits 2 and 4 audio/SPDIF/TX route power-off |
| `0xF025..0xF027` | `REG_AUD_RATE_F025` (V3) | V3 3 B UAC rate triplet mirror (`40 71 02` 48k, `80 71 02` 96k, `FF 6F 02` 192k) |
| `0xF026..0xF028` | `REG_SLOT_PWR1/2`, `REG_SLOT_HOLD` | V2 only. Integer PLL power/hold masks (`slot 0->0x04`, `1->0x01`, `2->0x02`) |

#### Pads, Pin Mux, and Source Detect (`0xF010..0xF024`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF010..0xF013` | `REG_PAD_F010..F013` | V2 only. Pad init constants (`44 44 44 04`), absent on V3 |
| `0xF016` | `REG_DDC_PAD_F016` | Bit 6 enables HW DDC pads on TX parts |
| `0xF017..0xF01D` | `REG_PAD_F017..F01D` | Pad drive/mux nibbles (`0xF01D[3:0] = 0x0` enables MS2131 pin 73 `SPDIFOUT`, default `0x6`) |
| `0xF01F` | `REG_PIN_MUX` | Bit 4 = SPI master mux (keep `1` for SPI), `[6:5]` cleared for SPDIFOUT, bit 7 cleared for codec I2C |
| `0xF024` | `REG_SRC_DETECT` | R. Bit 0 = HDMI 5 V source present (`0x01` plugged, `0x00` unplugged) |

#### V2 Input Format Staging and Shared CSC (`0xF030..0xF03D`)

V3 moves input staging (`0xF030..0xF03A`) to `0xF130..0xF136` while keeping `0xF03C` and `0xF03D` shared.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF030` | `REG_IN_FORMAT_A` | V2 only. Bit 0 UHD/4:2:0, bit 1 4:2:2, bit 4 enable, bit 5 4:2:0 |
| `0xF031` | `REG_IN_WIN_CTRL` | V2 only. Bit 7 custom window valid, bit 0 enable |
| `0xF032` | `REG_IN_HSYNC` | V2 only. LE16 R/W. Input hsync width |
| `0xF034` | `REG_IN_HWIN_END` | V2 only. LE16 R/W. Input horizontal active end |
| `0xF036` | `REG_IN_HWIN_START` | V2 only. LE16 R/W. Input horizontal active start |
| `0xF038` | `REG_IN_COLOUR_CTRL` | V2 only. Bit 1 non-RGB, bit 5 1920x2160 line-double |
| `0xF039` | `REG_IN_FORMAT_B` | V2 only. `[1:0]` color code, bit 4 Full-to-Limited RGB (`0xB4` Full vs `0xA4` Limited), bit 5 BT.709 |
| `0xF03A` | `REG_IN_PIXEL_REP` | V2 only. `[7:4]` AVI pixel repetition (does not pre-decimate `0xF604`) |
| `0xF03C` | `REG_CSC_CTRL` | Shared. `[1:0]` input / `[3:2]` output CSC (`0` RGB, `1` 4:4:4, `2` 4:2:2) |
| `0xF03D` | `REG_PIXEL_REP_CTRL` | Shared. `[7:4]` pixel repetition, bit 3 set |

#### Capture Control, Timer 0, and Paged SDRAM Window (`0xF041..0xF070`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF041` | `REG_CAP_ACT_F041` | R. Input frame activity watchdog |
| `0xF04C` | `REG_CAP_PATH_F04C` | Bit 0 capture path, bit 1 MJPEG mux, bit 2 V3 direct MJPEG |
| `0xF04D` | `REG_CAP_WIN_F04D` | V2 only. `[6:5]` set on capture release, cleared on park |
| `0xF050` | `REG_CAP_HOLD_F050` | Bit 0 set on capture park, cleared on release |
| `0xF051` | `REG_TIMER0_EN` | XDATA Timer 0 run enable (`0` stop, `1` run) |
| `0xF052..0xF053` | `REG_TIMER0_RELOAD_L/H` | LE16 R/W. Timer 0 5 ms reload (`0x0075` at 24 MHz, `0x00EA` at 48 MHz) |
| `0xF054` | `REG_TIMER0_PEND_CLR` | W. Write `0x00` in `timer0_isr` to clear pending interrupt |
| `0xF055` | `REG_INT1_PEND_CLR` | W. Write `0x00` in `int1_isr` to clear VSYNC interrupt |
| `0xF056` | `REG_FRONT_F056` | Front-end init enable (bit 0 set once at bring-up) |
| `0xF057` | `REG_WIN_PAGE_LO` | W. Paged SDRAM word window page `[7:0]` (maps XDATA `0x8000..0x8FFF`) |
| `0xF058` | `REG_WIN_PAGE_HI` | W. Bit 7 enable, `[6:0]` page `[14:8]`, write `0x00` to close. Zero XRAM accesses while bit 7 = 1 (`EA = 0`, `__data` staging) |
| `0xF060..0xF061` | `REG_RX_SYS_F060/F061` | RX system/audio clock enables |
| `0xF062` | `REG_EDID_GATE` | Bit 7 (`0x80`) opens CPU writes to `REG_EDID_RAM` (`0xF900..0xFAFF`) |
| `0xF063` | `REG_RX_SYS_F063` | Bit 3 RX HPD pin control, bit 1 audio DLL reset, bits 2 and 4 AUPLL reset |
| `0xF065` | `REG_RX_SYS_F065` | Bit 3 TX audio from RX, bit 4 audio route, V3 bit 0 direct high-res |
| `0xF06C..0xF06F` | `REG_S_PATH_F06C..F06F` | V3 only. `F06C[0]` bypass, `F06C[2:1]` single-px in/out (`0x02` dual-px NV12), `F06F[0]` NV12 |
| `0xF070..0xF072` | `REG_FRAME_BYTES` | V2 only. LE24 R. Live frame byte counter |

#### Audio Control and 6-Channel Crossbar (`0xF082..0xF0BB`)

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF082` | `REG_USB_GLUE_F082` | W. Written `0x00` on USB init |
| `0xF084..0xF086` | `REG_AUD_TRIPLE_0..2` | 3 B R/W. Audio rate preset triplet (`40 71 02` 48k, `80 71 02` 96k, `FF 6F 02` 192k) |
| `0xF090` | (V2 TX HPD mirror) | V2 only. R. Bit 6 = inverted MS2131 loop-through HDMI OUT HPD (canonical sink HPD is `0xFB02[0]`) |
| `0xF098` | `REG_AUD_GATE_F098` | V2 only. Audio init gate (`0x11`) |
| `0xF0B0` | `REG_AUD_CTRL` | Bit 0 enable, bit 2 mute. V3: bit 3 run, `[5:4]` width (`0x10` = 24-bit), bit 6 (`0x40`) = 6ch |
| `0xF0B1..0xF0B8` | `REG_AUD_CLK_F0B1..F0B8` | Shared audio clock/FIFO block |
| `0xF0B9..0xF0BB` | `REG_AUD_CLK_F0B9..F0BB` | V3 only. 6ch crossbar nibble map (low/high nibble = even/odd UAC slot source `0..5`). Silicon reset `10 32 54` (CEA-861). `libre213x` sets `0xF0BA = 0x23` (`10 23 54`) for native SMPTE 5.1 matching `wChannelConfig = 0x003F` |

### USB Streamers and V3 Staging / Fill DMA (`0xF100..0xF16F` / `0xF700..0xF76F`)

V3 shifts the USB audio/video streamers `+0x600` to `0xF700..0xF76F`, reusing `0xF119..0xF151` for capture staging, SDRAM fill DMA, and direct-MJPEG tick timing.

#### USB Audio and Video Streamers

| V2 | V3 | Name | Bits / Notes |
|---|---|---|---|
| `0xF100` | `0xF700` | `REG_AUD_SBLK_CTL` | EP5 audio streamer control (`0x00` park before `ENDTRANSFER`) |
| `0xF102` | `0xF702` | `REG_AUD_SBLK_BUF` | LE16 R/W. EP5 Window B DMA ring base (`0xF000` V2 / `0xE800` V3) |
| `0xF104` | `0xF704` | `REG_AUD_SBLK_LEN` | LE16 R/W. EP5 ring length (`0x0400` V2 / `0x0800` V3) |
| `0xF106` | `0xF706` | `REG_AUD_SBLK_XFER` | LE16 R/W. EP5 transfer byte size per interval |
| `0xF108` | `0xF708` | `REG_AUD_SBLK_TRB` | LE16 R/W. EP5 TRB DMA address (`0xF8C0`) |
| `0xF10C..0xF10D` | `0xF70C..0xF70D` | `REG_SBLK_EVBUF_L/H` | LE16 R/W. DWC3 event buffer mirror |
| `0xF120` | `0xF720` | `REG_ISO_CTL` | EP7 video streamer control (`0x80` parked, active while streaming) |
| `0xF122` | `0xF722` | `REG_ISO_DMA_ADDR` | LE16 R/W. EP7 video DMA base (`0x0000`) |
| `0xF124` | `0xF724` | `REG_ISO_WINDOW` | LE16 R/W. EP7 double-buffer window bytes (`0x7800` V2 / `0x8000` V3) |
| `0xF126` | `0xF726` | `REG_ISO_BYTES` | LE16 R/W. EP7 single-buffer transfer bytes (`0x3C00` V2 / `0x4000` V3) |
| `0xF128` | `0xF728` | `REG_ISO_BUF_ADDR` | LE16 R/W. EP7 TRB DMA address (`0xF920`) |
| `0xF12A` | `0xF72A` | `REG_ISO_PKT_SIZE16` | Packet size in 16 B units. Write `0x80` before parking `ISO_CTL = 0x80` to flush FIFO |
| `-` | `0xF73C..0xF73D` | `REG_SBLK_F73C/F73D` | V3-only USB streamer init registers |
| `-` | `0xF740..0xF74B` | `REG_AUD_OUT_SBLK_*` | MS2131S EP4 UAC OUT streamer (`+0x00` ctl, `+0x02` buf `0xF000`, `+0x04` len `0x0800`, `+0x06` xfer `0x00C0`, `+0x08` trb `0xF890`, `+0x0B` aux `0x8A`, `MS_UAC_OUT=1`) |

#### V3 Capture Staging, SDRAM Fill DMA, and MJPEG Tick (`0xF119..0xF151`)

Present on V3 only.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF119..0xF11D` | `REG_S_CAP_F119/11B/OUT_W` | 8 / LE16 R/W. V3 capture staging control and output width mirror |
| `0xF120` | `REG_SDRAM_FILL_CTRL` | Write `0x03` to start, poll bit 1 busy (`<= 250` ms), write `0x00` |
| `0xF121..0xF123` | `REG_SDRAM_FILL_CNT_0..2` | LE24 W. 32-bit word count |
| `0xF124..0xF126` | `REG_SDRAM_FILL_ADDR_0..2` | LE24 W. Base 32-bit word address |
| `0xF127..0xF12A` | `REG_SDRAM_FILL_DATA_0..3` | LE32 W. 32-bit constant fill pattern |
| `0xF130..0xF136` | `REG_S_IN_FMT/WIN/CSC/OUT` | `F130[1:0]` 0=RGB/1=444/2=422/3=420, `0x12` forces 4:2:2, `F131[5]` 420 flag, `F135` `0x08` normal / `0x0A` YUY2 transparent bypass, `F136` RGB24 `0x08`/`0x0C` |
| `0xF141..0xF151` | `REG_S_MJPEG_TICK_*` | LE32 / 8 R/W. Direct-MJPEG frame tick timer (150 MHz PLL1 reference) |

### USB PHY and Bring-Up Glue (`0xF200..0xF223`)

Shared DWC3 wrapper glue programmed during USB initialization and soft re-enumeration.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF209` | `REG_USB_PHY_F209` | Written `0x02` in `dwc3_init()` |
| `0xF215` | `REG_USB_GLUE_F215` | Written `0x01` once per `dwc3_init()` |
| `0xF21B` | `REG_USB_STARTUP_WIN` | Written `0x3F` during USB startup window, `0x3C` after `usb_idle_timeout` |
| `0xF21E` | `REG_USB_REENUM_F21E` | Written `0x58` during `usb_reenumerate()` after ~400 ms pull-up off (`main.c`) |
| `0xF221` | `REG_USB_PHY_F221` | Written `0x03` in `dwc3_init()` |

### RX Front-End, SDRAM Windows, and Delay Tap (`0xF500..0xF5FF`, `0xF860`, `0xFE80`)

All SDRAM window blocks share the same internal offset layout: `+0x01` enable, `+0x02` mode/interlace/freeze, `+0x04..+0x1A` 21-bit LE bounds and 16-bit strides, and `+0x0E` FRC.
Window 0 (`0xF580`) is shared on V2 and V3, while Window 2 (`0xF860`) and Window 3 (`0xFE80`) exist on V3 only.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF507..0xF514` | `REG_RX_F507..F514` | RX front-end setup (`F510[3] = 0` drops PLL3 to 160 MHz during V3b OSD blit) |
| `0xF581..0xF5BF` | `REG_RX_F581..F5BF` | SDRAM Window 0 (`F582[7]` FRC, `[6]` interlace, `[3]` freeze, `F584..F5AA` win1..3 bounds, `F5BF` `0x07` dual-buf vs `0x00` single-buf) |
| `0xF5C0` | `REG_SDRAM_TAP_TEST` | SDRAM read-capture tap self-test trigger/status (bit 0: `1` = pass, requires active VPLL) |
| `0xF5C1` | `REG_SDRAM_TAP` | `[4:0]` SDRAM read-capture delay tap (`0..31`, PLL2-rate-dependent, loaded via `0xF5CF[7]`) |
| `0xF5C2..0xF5ED` | `REG_RX_F5C2..F5ED` | SDRAM PHY bring-up and BIST (`F5CF[7]` tap load pulse, `F5CF[5]` / `F5ED[0]` enable pair, `F5E0` SDRAM BIST) |
| `0xF860..0xF89F` | `REG_S_MJPEG_SDRAM_BASE` | V3 only. SDRAM Window 2 (direct MJPEG ring, same offset layout as `0xF580`) |
| `0xFE80..0xFEBF` | `REG_S_NV12_UV_SDRAM` | V3 only. SDRAM Window 3 (NV12 UV plane, `0xFE82[6]` interlace, `[3]` freeze) |

### Scaler, OTG, and V2 Aspect Borders (`0xF600..0xF66B`)

V2 has a single-stage scaler plus OTG timing starting at `0xF622`.
V3 inserts a Stage-2 scaler at `0xF622..0xF637` and moves OTG timing to `0xF638..0xF65D`, so `0xF622..0xF628` and `0xF660` have different meanings across generations.

#### Stage-1 Scaler (`0xF600..0xF618`)

| V2 | V3 | Name | Bits / Notes |
|---|---|---|---|
| `0xF600` | `0xF600` | `REG_SCALER_STROBE` | Bit 0 commits scaler update. V2 bit 7 raw bypass |
| `0xF601` | `0xF604` | `REG_SCALER_HDECIM` / `REG_S_SC1_DECIM` | `[5:2]` taps. V2 `[1:0]` horizontal half-pixel column blur (`0x00` = 1:1 pixel-exact, cleared on `ratio < 1U` with `0xF600[0]` strobe) |
| `0xF604` | `0xF610` | `REG_SCALER_IN_W` / `REG_S_SC1_IN_W` | LE16 R/W. Stage-1 input width (V2 keeps raw TMDS width under pixel repetition) |
| `0xF606` | `0xF614` | `REG_OUT_WIDTH` / `REG_S_SC1_OUT_W` | LE16 R/W. Stage-1 output / SDRAM window width |
| `0xF609` | `0xF605..0xF606` | `REG_SCALER_VDECIM` / `REG_S_SC1_COEF0/1` | Stage-1 vertical decimation / coefficients |
| `0xF60C` | `0xF612` | `REG_SCALER_IN_H` / `REG_S_SC1_IN_H` | LE16 R/W. Stage-1 input height |
| `0xF60E` | `0xF616` | `REG_OUT_HEIGHT` / `REG_S_SC1_OUT_H` | LE16 R/W. Stage-1 output / SDRAM window height |
| `-` | `0xF618` | `REG_S_SC1_FMT` | V3 `[2:0]` mode (`3` NV12, `1` scaler YUY2/MJPEG, `0` RGB24/direct MJPEG), bit 4 (`0x10`) disables chroma interp (`0x11` in YUY2 transparent bypass) |

#### V3 Stage-2 Scaler (`0xF622..0xF637`)

Present on V3 only. Addresses `0xF622..0xF628` collide with V2 OTG timing registers.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF622` | `REG_S_SC2_IN_W` | LE16 R/W. Stage-2 input width (collides with V2 `REG_OTG_HTOTAL`) |
| `0xF624` | `REG_S_SC2_OUT_W` | LE16 R/W. Stage-2 output width (collides with V2 `REG_OTG_VTOTAL`) |
| `0xF626` | `REG_S_SC2_IN_H` | LE16 R/W. Stage-2 input height (collides with V2 `REG_OTG_HSYNC`) |
| `0xF628` | `REG_S_SC2_OUT_H` | LE16 R/W. Stage-2 output height (collides with V2 `REG_OTG_VSYNC`) |
| `0xF62E` / `0xF630` | `REG_HSCALE` / `REG_VSCALE` | LE16 R/W. Q12 upscale ratios (`0x1000` = 1:1, unused when `0xF632/33[7] = 1`) |
| `0xF632..0xF633` | `REG_S_SC2_HMODE/VMODE` | Bit 7 direct size mode, bit 1 bypass (`0x82` 1:1, `0x80` scale) |
| `0xF636..0xF637` | `REG_S_SC2_PACK0/1` | Output packing (`12/01` YUY2/MJPEG, `42/00` NV12, `0A/04` RGB24) |

#### OTG Timing, Windows, and V2 Borders (`0xF620..0xF66B`)

| V2 | V3 | Name | Bits / Notes |
|---|---|---|---|
| `0xF620` | `0xF620` | `REG_OTG_STROBE` | Bit 0 OTG update strobe (self-clearing, polled on V3) |
| `0xF621` | `0xF621` | `REG_OTG_CTRL` | OTG enable / control |
| `0xF622` | `0xF638` | `REG_OTG_HTOTAL` / `REG_S_OTG_HTOTAL` | LE16 R/W. Output `htotal` (halved on V3 dual-pixel NV12) |
| `0xF624` | `0xF63A` | `REG_OTG_VTOTAL` / `REG_S_OTG_VTOTAL` | LE16 R/W. Output `vtotal` (`vtotal + vactive/2` on V3 NV12) |
| `0xF626` | `0xF63C` | `REG_OTG_HSYNC` / `REG_S_OTG_HSYNC` | LE16 R/W. Output `hsync` width |
| `0xF628` | `0xF63E` | `REG_OTG_VSYNC` / `REG_S_OTG_VSYNC` | LE16 R/W. Output `vsync` width |
| `0xF62E` | `0xF640` | `REG_OTG_WIN1` / `REG_S_OTG_WIN1` | 12 B (V2) / 8 B (V3) R/W. Active picture window copy 1 (V2 inner box for aspect mode) |
| `0xF63A` | `0xF648` | `REG_OTG_WIN2` / `REG_S_OTG_WIN2` | 12 B (V2) / 8 B (V3) R/W. Active picture window copy 2 (V2 outer UVC canvas for aspect mode) |
| `0xF646` | `-` | `REG_OTG_WIN3` | 12 B R/W. V2 active picture window copy 3 (matches `WIN1`) |
| `0xF65B` / `0xF65D` | `0xF62E` / `0xF630` | `REG_HSCALE` / `REG_VSCALE` | LE16 R/W. Q12 upscale ratios (`0x1000` = 1:1) |
| `-` | `0xF65A..0xF65D` | `REG_S_OTG_VEND/VBLANK` | LE16 R/W. V3 OTG vertical end and vertical blank count (`vtotal - vend`) |
| `0xF660` / `0xF662` | `-` | `REG_SCALE_WIN_W/H` | LE16 R/W. V2 scaler display window (`sc_disp_w/h`). On V3, `0xF660[0]` is direct high-res flag |
| `0xF668..0xF66B` | `-` | `REG_OTG_BORDER_Y/CB/CR/CTRL` | V2 border fill (`0x10, 0x80, 0x80, 0x02` limited black), RAZ/WI on V3 |

### VEHC Picture Controls and Test Pattern (`0xF6B0..0xF6EA` / `0xFC80..0xFCBA`)

V3 shifts `REG_VEHC_BASE` by `+0x5D0` from `0xF6B0` to `0xFC80`.

| V2 | V3 | Name | Bits / Notes |
|---|---|---|---|
| `0xF6B0` | `0xFC80` | `REG_SHARPNESS` | Bit 0 enables hardware peaking/sharpness |
| `0xF6B4` | `0xFC84` | `REG_PIC_F6B4` (`PK_GAIN_HP`) | Peaking gain (`0x7A` stock, `0x5A` natural, `0x00` minimum) when sharpness bit 0 is set |
| `0xF6B5` | `0xFC85` | `REG_PIC_F6B5` | VEHC picture default |
| `0xF6BE` | `0xFC8E` | `REG_LUMA_PROC` | `0x11` bypasses luma VEHC (neutral), `0x00` enables brightness/contrast |
| `0xF6BF` | `0xFC8F` | `REG_CHROMA_PROC` | `0x11` bypasses chroma VEHC (neutral), `0x00` enables saturation/hue |
| `0xF6C0` | `0xFC90` | `REG_BRIGHTNESS` | i8 R/W. Signed brightness offset (`0x00` neutral) |
| `0xF6C1` | `0xFC91` | `REG_CONTRAST` | u8 R/W. Unsigned contrast gain (`0x80` neutral) |
| `0xF6C2` | `0xFC92` | `REG_SATURATION` | u8 R/W. Unsigned saturation gain (`0x80` neutral) |
| `0xF6C3` | `0xFC93` | `REG_HUE` | i8 R/W. Signed hue rotation (`0x00` neutral) |
| `0xF6E9` | `0xFCB9` | `REG_VIDEO_MUTE` | Bit 0 mutes video output (`1` = muted/colorbar, `0` = live HDMI) |
| `0xF6EA` | `0xFCBA` | `REG_TST_PAT_SEL` | Test pattern selector / video status (`[4:0]`) |

### MJPEG Encoder and V2 Audio Rate Shadow (`0xF800..0xF847` / `0xFE00..0xFE67`)

V3 shifts `REG_MJPEG_BASE` by `+0x600` from `0xF800` to `0xFE00` and adds 7 slice descriptor banks (`0xFE30..0xFE67`).
See the access hazards table above for HID `0xB5` double-read rules and V3 clock-gating.

| V2 | V3 | Name | Bits / Notes |
|---|---|---|---|
| `0xF800` | `0xFE00` | `REG_MJPEG_HEAD` | 4 B R/W. Encoder header (`00 00 00 01` active) |
| `0xF804` | `0xFE04` | `REG_MJPEG_FRAME_HEIGHT` | BE16 R/W. Slice 0 / frame height (big-endian) |
| `0xF806` | `0xFE06` | `REG_MJPEG_CFG_A` | 4 B R/W. Config A (`01 E2 00 00` V2, `01 E6 00 00` V3) |
| `0xF80A` | `0xFE0A` | `REG_MJPEG_128PX_LAST` | BE16 R/W. Last MCU index `W * H / 128 - 1` (big-endian) |
| `0xF80C` | `0xFE0C` | `REG_MJPEG_FRAME_WIDTH` | BE16 R/W. Frame width (big-endian) |
| `0xF80E` | `0xFE0E` | `REG_MJPEG_CFG_B` | 4 B R/W. Config B (`00 01 00 00` V2, `00 00 00 00` V3) |
| `0xF812..0xF81D` | `0xFE12..0xFE1D` | `REG_MJPEG_BLK0..2` | 3 x 4 B R/W. Luma/Cb/Cr sampling blocks (`21 10 00 00`, `11 07 00 00`, `11 07 00 00`) |
| `0xF81E` | `0xFE1E` | `REG_MJPEG_CFG_C` | 2 B R/W. Config C (`00 01`) |
| `0xF820` | `0xFE20` | `REG_MJPEG_CTRL` | Reset/enable (`02`, 8 NOPs, `00`, `01`). V3 `[7:6]` slice mode |
| `0xF821` / `0xF823` | `0xFE21` / `0xFE23` | `REG_MJPEG_ENC_WIDTH/HEIGHT` | LE16 R/W. Encoder width / height mirror (little-endian) |
| `0xF826` / `0xF827` | `0xFE26` / `0xFE27` | `REG_MJPEG_QTAB_INDEX/DATA` | W. Write index `0`, then stream 128 Q-table bytes (zigzag on V2/MS2131S, raster on MS2130S) |
| `0xF828..0xF82B` | `0xFE28..0xFE2A` | (MJPEG byte count) | LE24 R. Live compressed JPEG byte count (`0xF82B` status on V2) |
| `-` | `0xFE30..0xFE67` | `REG_MJPEG_SLICE1_BASE` | 7 x 8 B R/W. V3 additional 8-byte slice descriptor banks (slices 1..7) |
| `0xF841` | `-` | `REG_AUD_RATE_STS` | V2 audio rate shadow status |
| `0xF842` / `0xF845` | `-` | `REG_AUD_RATE_HZ` / `REG_AUD_RATE2_HZ` | LE24 R/W. V2 published UAC audio sample rate and 192 kHz reference |

### Upstream EDID RAM (`0xF900..0xFAFF`)

512-byte SRAM served to the upstream HDMI source over DDC, identical on V2 and V3.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xF900..0xFAFF` | `REG_EDID_RAM` | 512 B W. Set `REG_EDID_GATE` (`0xF062[7] = 1`) around writes. Read active copy from `XRAM_EDID_SHADOW` (`0x2000..0x20FF`) |

### HDMI TX Shell (`0xFB02..0xFB70`)

Present on MS2131 and MS2131S with identical addresses across both generations.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xFB02` | `REG_TX_STATUS` | R. Bit 0 = downstream HDMI sink HPD detect |
| `0xFB03` | `REG_TX_DVI_MODE` | Bit 0: `1` = DVI mode, `0` = HDMI mode |
| `0xFB05` | `REG_TX_DC_CTRL` | Deep-color debug / init bit 0 |
| `0xFB06` | `REG_TX_SW_RST` | `[2:1]` TX audio software reset |
| `0xFB07` | `REG_TX_AVMUTE` | Bit 1 video mute, bit 2 audio mute (`0x00` unmuted) |
| `0xFB08` | `REG_TX_VID_FMT` | `[7:6]` color space, `[2:0]` color depth |
| `0xFB09..0xFB0B` | `REG_TX_PKT_VER/TYPE/LEN` | InfoFrame version, type (`0x81` VSIF, `0x82` AVI, `0x84` Audio, `0x87` DRM), length |
| `0xFB0D` | `REG_TX_PKT_DATA` | W. InfoFrame checksum + payload FIFO write port |
| `0xFB0E` | `REG_TX_PKT_CTRL` | Bit 6 AVI send enable, bit 5 Audio InfoFrame send enable, bit 2 DRM (`0x87`) periodic send enable |
| `0xFB0F` | `REG_TX_PKT_CFG` | Bit 0 VSIF send enable |
| `0xFB30` | `REG_TX_AUD_CFG` | Bit 0: `1` = SPDIF, `0` = I2S |
| `0xFB31` | `REG_TX_AUD_RATE` | Bit 7 enable, `[6:0]` one-hot rate (`0x01` 192k, `0x02` 96k, `0x04` 44.1/48k, `0x08` 176.4k, `0x10` 88.2k, `0x40` 32k) |
| `0xFB32` | `REG_TX_AUD_CH_MASK` | `[3:0]` I2S channel pair enable mask (`1`, `3`, `7`, `15`) |
| `0xFB35` | `REG_TX_AUD_I2S` | `[5:4]` I2S sample word length |
| `0xFB70` | `REG_TX_TMDS_CFG` | TX volume/audio shell init bit 0 |

### Audio PLL (`0xFC00..0xFC3B`)

Dedicated audio fractional PLL and FIFO reset control, identical on V2 and V3.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xFC00` | `REG_AUPLL_FC00` | Band/power control |
| `0xFC01` | `REG_AUPLL_FC01` | Control: keep bit 4 clear (`0x06`). Setting bit 4 unlocks AUPLL |
| `0xFC03`, `0xFC05`, `0xFC07`, `0xFC08`, `0xFC0F`, `0xFC10` | `REG_AUPLL_FC*` | Divider and enable registers (V3 clears `0xFC07[5]`) |
| `0xFC16` | `REG_AUPLL_LOCK` | R. Lock status (`0x07` or `(val & 0x03) == 0x03` locked, `0x00` idle) |
| `0xFC21` | `REG_AUPLL_COEF` | Loop filter coefficient (`0x0A`) |
| `0xFC22..0xFC23` | `REG_AUPLL_STEP_LO/HI` | Update timer (`0x00`, `0x03`) |
| `0xFC3B` | `REG_AUPLL_FIFO_EN` | Bit 0 toggled `!hold` on RX audio FIFO reset (`0x03` active) |

### HDMI TX Misc, Hardware DDC Master, and Serial Master (`0xFD00..0xFDEE`)

Present on MS2131 and MS2131S with identical addresses on V2 and V3.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xFD00` | `REG_TX_CLK_EN` | Bits 0 and 2: TX video/audio clock enables (`0x05` active) |
| `0xFD01` | `REG_TX_RST_CTRL` | `[1:0]` TX video/audio reset release (`1` = released), bit 2 audio mode |
| `0xFD02` | `REG_TX_AUD_CLK` | `[1:0]` TX audio clock source select |
| `0xFD04` | `REG_SERM_MODE` | `[1:0]` TX PHY serial master mode (`1` hold, `0`/`2` run) |
| `0xFD05..0xFD06` | `REG_TX_FD05/FD06` | TX misc init (`FD05[3:0] = 0xF`, `FD06 = 0x55` on TX parts) |
| `0xFD17` | `REG_DDC_STATUS` | R. `[1:0]` HW DDC transaction status (`2` = valid, ack via `0xFD20 = 0x0C`) |
| `0xFD1C` | `REG_SERM_STATUS` | R. `[1:0]` TX serial master status (`2` = valid, ack via `0xFD20 = 0x03`) |
| `0xFD1F` | `REG_SERIAL_STATUS_EN` | W. Status enable (`0x0F` on TX parts) |
| `0xFD20` | `REG_SERIAL_STATUS_ACK` | W. Write `0x03` to ack `SERM_STATUS`, `0x0C` to ack `DDC_STATUS` |
| `0xFD80` | `REG_DDC_SLAVE` | 7-bit downstream DDC I2C slave (`0x50` for sink EDID) |
| `0xFD81` | `REG_DDC_OFFSET` | Byte offset inside DDC slave |
| `0xFD83` | `REG_DDC_DATA` | R. Single-byte DDC read result |
| `0xFD84` | `REG_DDC_CMD` | W. DDC trigger (`1` = 1 B, `4` = 8 B FIFO, `2`/`8` = E-DDC segmented) |
| `0xFD87` | `REG_DDC_CTRL` | Clear bit 3 before updating DDC timing |
| `0xFD88` / `0xFD8A` | `REG_DDC_SEG_POINTER/INDEX` | E-DDC segment pointer (`0x30`) and segment index (`1` for blocks 2..3) |
| `0xFD8B` / `0xFD8D` | `REG_DDC_TIMING_A/B` | BE16 R/W. DDC SCL timing counts (20.0 us / 23.5 us, 5x `SERM_TIMING`) |
| `0xFDA0..0xFDA7` | `REG_DDC_FIFO` | 8 B R. 8-byte DDC burst read FIFO |
| `0xFDE0` | `REG_SERM_BASE` | W. TX PHY serial master enable (`0x55` on TX parts) |
| `0xFDE1` | `REG_SERM_REG` | TX PHY serial master target register index |
| `0xFDE2` | `REG_SERM_ARG` | BE16 R/W. TX PHY serial master 16-bit write data (big-endian) |
| `0xFDE4` | `REG_SERM_RESULT` | BE16 R. TX PHY serial master 16-bit read data (big-endian) |
| `0xFDE6` | `REG_SERM_GO` | W. Serial master trigger (`0x01` read, `0x10` write) |
| `0xFDE9` | `REG_SERM_CTRL` | Clear bit 3 before updating serial timing |
| `0xFDEB` / `0xFDED` | `REG_SERM_TIMING_A/B` | BE16 R/W. Serial clock timing counts (4.0 us / 4.7 us) |

### Chip Identity, V2 CPU Clock Select, and V2 Reset (`0xFF00..0xFFFF`)

`0xFF00..0xFF02` is shared across both generations.
`0xFF10..0xFFFF` applies to V2 only (replaced by `SFR 0xFD`, `0xFA`, `0xFC`, and `0xFE` on V3).

| Address | Name | Bits / Notes |
|---|---|---|
| `0xFF00..0xFF02` | `REG_CHIP_ID_213X` | 3 B R. Generation ID: `A7`/`B7 13 0A` (V2 non-S) vs `C7 13 0A` (V3 S-series) |
| `0xFF10..0xFF12` | `REG_V2_BOOT_REMAP` (`0xFF11`), `REG_V2_RST_CTL` (`0xFF12`) | V2 only (3 B R/W, reads `02 01 00` on V2, `FF FF FF` on V3). `0xFF10` boot status, `0xFF11` remap (`0`=Mask ROM / `1`=CODE SRAM), `0xFF12` reset control |
| `0xFF13` | `REG_V2_CPU_CLK_SEL` | V2 only. Bit 0 selects integer PLL slot 0 (`0x00` = 24 MHz XTAL) |
| `0xFFFF` | `REG_V2_MCU_RESET` | V2 only. Write `0x01` to reset 8051 into `0xFF11` mapping |

On V2, writing `0xFF11 = 0x00` followed by `0xFFFF = 0x01` reloads SPI flash via Mask ROM when `REG_USB_RST_CTL` (`0xF00B[1:0] = 0`) is held, `SUSPHY` is cleared before `CSFTRST`, and the SPI RX FIFO is drained.
See [usb-hid-flash.md](usb-hid-flash.md#safe-erase-0xfe-and-recovery-paths) for the full sequence.

## DWC3 Controller Registers via SFR Window A (`0xC110..0xC89F`)

Firmware accesses Synopsys DWC3 registers as 32-bit LE words via `dwc3_read32()` and `dwc3_write32()` ([sfr_win.c](../firmware/src/sfr_win.c), [dwc3.h](../firmware/include/dwc3.h)).
Offsets are identical on V2 and V3.

| Address | Name | Bits / Notes |
|---|---|---|
| `0xC110` | `DWC3_GCTL` | R/W. Global control (`[13:12]` `PRTCAPDIR`: `2` = device) |
| `0xC11C` | `DWC3_GUCTL1` | R/W. Global user control 1 (bit 1 cleared after init) |
| `0xC14C` | `DWC3_GHWPARAMS3` | R. Reads `0x0514A085` (10 physical EPs, 5 IN EPs, 10 transfer resources) |
| `0xC19C` | `DWC3_GUCTL2` | R/W. Global user control 2 (bit 14 `RST_ACTBITLATER`) |
| `0xC200` | `DWC3_GUSB2PHYCFG0` | R/W. USB 2.0 PHY config (clear `SUSPHY` bit 6 and `ENBLSLPM` bit 8 around `DEPCMD` at `<=` HS) |
| `0xC2C0` | `DWC3_GUSB3PIPECTL0` | R/W. USB 3.0 PIPE control (bit 24 `REQP1P2P3`, bit 17 `SUSPHY`) |
| `0xC400` / `0xC404` | `DWC3_GEVNTADRLO0/HI0` | R/W. Event buffer 0 DMA address (`0x0000FA00` in Window B space) |
| `0xC408` | `DWC3_GEVNTSIZ0` | R/W. Event buffer 0 size (256 B = 64 x 4 B events) + bit 31 `INTMASK` |
| `0xC40C` | `DWC3_GEVNTCOUNT0` | R/W. Pending byte count (write consumed bytes to ack) |
| `0xC700` | `DWC3_DCFG` | R/W. `[2:0]` max speed (`4` SS, `0` HS, `1` FS), `[9:3]` 7-bit USB address |
| `0xC704` | `DWC3_DCTL` | R/W. Bit 31 `RUN_STOP`, bit 30 `CSFTRST`, `[12:9]` U1/U2, `[8:5]` `ULSTCHNGREQ` (mask on unrelated writes) |
| `0xC708` | `DWC3_DEVTEN` | R/W. Device event enables (`USBRST`, `CONNECTDONE`, `WKUP`, `EOPF`, `OVERFLOW`) |
| `0xC70C` | `DWC3_DSTS` | R. `[2:0]` `CONNECTSPD`, `[16:3]` `SOFFN`, `[21:18]` `USBLNKST`, bit 22 `DEVCTRLHLT` |
| `0xC720` | `DWC3_DALEPENA` | R/W. Active physical endpoint enable bitmask (`BIT(ep)`) |
| `0xC800 + (ep << 4)` | `DWC3_DEP_BASE(ep)` | R/W. Endpoint command block for `ep = 0..9`: `+0x00` `DEPCMDPAR2`, `+0x04` `DEPCMDPAR1`, `+0x08` `DEPCMDPAR0`, `+0x0C` `DEPCMD` |

### `DEPCMD` Opcodes, Endpoints, and TRB Control Words

| Category | Name (`dwc3.h`) | Value | Notes |
|---|---|---|---|
| Physical EPs | `DWC3_EP_AUDIO_OUT` / `AUDIO_IN` / `VIDEO_IN` / `HID_IN` | `4` / `5` / `7` / `9` | EP0 OUT/IN = `0`/`1`, EP2 OUT = `4` (`0x02`, `MS_UAC_OUT=1`), EP2 IN = `5` (`0x82`), EP3 IN = `7` (`0x83`), EP4 IN = `9` (`0x84`) |
| `DEPCMD` ops | `SETEPCONFIG` / `SETTRANSFRESOURCE` / `SETSTALL` / `CLEARSTALL` / `STARTTRANSFER` / `UPDATETRANSFER` / `ENDTRANSFER` / `DEPSTARTCFG` | `0x01`, `0x02`, `0x04`, `0x05`, `0x06`, `0x07`, `0x08`, `0x09` | Bit 8 `CMDIOC`, bit 10 `CMDACT`, bit 11 `HIPRI_FORCERM` / `CLEARPENDIN`, `[31:16]` resource index |
| TRB control | `NORMAL_NOIOC` / `NORMAL` / `ISOC_FIRST` / `ISOC_OUT_FIRST` / `LINK` | `0x00000011`, `0x00000811`, `0x00000461`, `0x00000469`, `0x00000081` | Data, isochronous, and link TRB templates |
| EP0 TRBs | `SETUP` / `STATUS2` / `STATUS3` / `DATA` | `0x00000C23`, `0x00000C33`, `0x00000C43`, `0x00000C53` | Control transfer TRB templates |

## USB Controller DMA RAM Map via SFR Window B (`0x0000..0xFFFF`)

The DWC3 controller owns a private 64 KiB DMA RAM separate from 8051 XDATA ([dwc3.h](../firmware/include/dwc3.h)).
Because `DMA_HID_BULK_OUT` (`0x0000`) and `DMA_HID_BULK_IN` (`0x4000`) alias `DMA_VIDEO_A`, open firmware rejects HID bulk reports while UVC video is streaming (`DMA_HID_IN_BUF` is dedicated).
On V3, `DMA_EP0_IN_BUF` lives at `0xF000` (2 KiB for SuperSpeed descriptors), or relocates to `0xDC00` when `MS_UAC_OUT=1` uses `0xF000..0xF7FF`.

| V2 | V3 | Name (`dwc3.h`) | Size / Consumer |
|---|---|---|---|
| `0x0000` | `0x0000` | `DMA_VIDEO_A` / `DMA_HID_BULK_OUT` | `0x7800` (V2) / `0x7400` (V3). EP7 video ping-pong half A (shared with HID Report 2/3 OUT when idle) |
| `0x4000` | `0x4000` | `DMA_HID_BULK_IN` | 4,096 B. HID Report 2/3 bulk IN staging (flash reads) |
| `0x7800` | `0x7400` | `DMA_VIDEO_B` | `0x7400` (V2) / `0x7000` (V3). EP7 video ping-pong half B |
| `-` | `0xDC00` (`MS_UAC_OUT=1`) | `DMA_EP0_IN_BUF` | 2,048 B. Relocated EP0 IN control data stage when `0xF000..0xF7FF` holds UAC OUT ring |
| `0xEC00` | `0xE400` | `DMA_HID_IN_BUF` | 1,024 B. Dedicated EP9 HID interrupt IN buffer |
| `0xF000` / `0xF200` | `0xE800` / `0xEC00` | `DMA_AUD_IN_A` / `DMA_AUD_IN_B` | 2 x 512 B (V2) / 2 x 1,024 B (V3). EP5 UAC isochronous IN ring (`DMA_AUD_IN_RING_LEN`: `0x0400` V2 / `0x0800` V3) |
| `-` | `0xF000` / `0xF400` (`MS_UAC_OUT=1`) | `DMA_AUD_OUT_A` / `DMA_AUD_OUT_B` | 2 x 1,024 B. EP4 UAC isochronous OUT ring (`DMA_AUD_OUT_RING_LEN = 0x0800`) |
| `0xF400` | `0xF000` (`MS_UAC_OUT=0`) | `DMA_EP0_IN_BUF` | 1,024 B (V2) / 2,048 B (V3). EP0 IN control data stage (descriptors, `GET_REPORT`) |
| `0xF800` | `0xF800` | `DMA_EP0_TRB` | 48 B. EP0 control TRB pool |
| `-` | `0xF890..0xF8BF` (`MS_UAC_OUT=1`) | `DMA_EP4_TRB`, `TRB1`, `LINK_TRB` | 48 B (3 x 16 B). EP4 audio OUT TRB ring |
| `0xF8C0..0xF8EF` | `0xF8C0..0xF8EF` | `DMA_EP5_TRB`, `TRB1`, `LINK_TRB` | 48 B (3 x 16 B). EP5 audio IN TRB ring |
| `0xF920..0xF94F` | `0xF920..0xF94F` | `DMA_EP7_TRB`, `TRB1`, `LINK_TRB` | 48 B (3 x 16 B). EP7 video bulk IN TRB ring (rewrite `LINK_TRB` on every re-arm) |
| `0xF950..0xF96F` | `0xF950..0xF96F` | `DMA_EP9_TRB`, `LINK_TRB` | 32 B (2 x 16 B). EP9 HID interrupt IN TRB ring |
| `0xFA00..0xFAFF` | `0xFA00..0xFAFF` | `DMA_EVENT_BUF` | 256 B (`DMA_EVENT_BUF_LEN`). DWC3 hardware event ring (64 x 4 B events) |
| `0xFB00..0xFCFF` | `0xFB00..0xFCFF` | `DMA_EP0_OUT_BUF` | 512 B. EP0 SETUP packets and OUT data stage |

## Open-Firmware Fixed XRAM Structures

Open firmware publishes live HDMI, video, audio, and boot metadata in fixed XDATA mirrors outside linker `XSEG` (`0x1F20..0x1FFF`) so `ms213xtool status` can poll telemetry safely during active capture without touching `0xE000..0xEFFF`.

### Live Telemetry Mirror (`0x1F20..0x1F3F`)

Updated every 10 ms by `hdmi_rx_poll()` (`+0x00..+0x1A`), `fps_lock_irq()` (`+0x1B`), and `int1_isr()` (`+0x1C..+0x1F`). Decoded by `decode_telemetry_mirror()` in [regs.rs](../host/src/proto/regs.rs).

| Address | Offset | Field | Type / Bits / Notes |
|---|---|---|---|
| `0x1F20..0x1F21` | `+0x00..0x01` | `magic` | 2 B ASCII. `"TM"` (`0x54, 0x4D`), rejects stock firmware |
| `0x1F22` | `+0x02` | `ver` | `u8`. Schema version (`1`) |
| `0x1F23` | `+0x03` | `seq` | `u8`. Wrapping update counter (`tm_seq`) |
| `0x1F24` | `+0x04` | `flags` | `u8`. b0 `signal_present`, b1 `hdmi_flag`, b2 `av_muted`, b3 `video_running`, b4 `interlaced`, b5 `hsync_pos`, b6 `vsync_pos`, b7 `hdr_valid` |
| `0x1F25` | `+0x05` | `rx_state` | `u8`. HDMI RX FSM state (`0..4`) |
| `0x1F26..0x1F2D` | `+0x06..0x0D` | `in_timing` | 4 x `LE16`. `hactive`, `vactive`, `vfreq` (0.01 Hz), `pixclk` (10 kHz, post-deep-color) |
| `0x1F2E` | `+0x0E` | `cs_cd_pr` | `u8`. `[1:0]` color space, `[3:2]` color depth code, `[7:4]` pixel repetition |
| `0x1F2F` | `+0x0F` | `colorimetry` | `u8`. AVI colorimetry code |
| `0x1F30` | `+0x10` | `vic` | `u8`. AVI VIC |
| `0x1F31` | `+0x11` | `avi_q_yq` | `u8`. `[1:0]` `avi_q`, `[5:4]` `avi_yq` (mask `0x33`), b6 `hdcp_encrypted` (`HDCP_STS[9]`), b7 `gcp_avmute` |
| `0x1F32..0x1F35` | `+0x12..0x15` | `out_timing` | 2 x `LE16`. Active UVC `out_hactive`, `out_vactive` |
| `0x1F36` | `+0x16` | `stream_fps` | `u8`. Negotiated UVC fps |
| `0x1F37` | `+0x17` | `cur_format` | `u8`. `1` = YUY2, `2` = MJPEG, `3` = NV12, `4` = RGB24 |
| `0x1F38` | `+0x18` | `hdr_eotf` | `u8`. HDR10 DRM EOTF (`0` SDR, `1` HDR gamma, `2` PQ/HDR10, `3` HLG, `0xFF` when `!hdr_valid`) |
| `0x1F39` | `+0x19` | `edid_state` | `u8`. `[6:0]` EDID FSM state (`0..3`), b7 `edid_runtime_override` |
| `0x1F3A` | `+0x1A` | `iec958_fs_code` | `u8`. Active IEC 60958-3 sample rate code |
| `0x1F3B` | `+0x1B` | `vsync_fps_last` | `u8`. Measured OTG VSYNC fps (1 s latch, `fps_lock_irq()`) |
| `0x1F3C..0x1F3F` | `+0x1C..0x1F` | `vsync_cnt` | `LE32`. Monotonic OTG VSYNC counter (`int1_isr()`) |

### Extended Live Telemetry Mirror (`0x1F40..0x1F5F`)

Updated alongside `0x1F20..0x1F3F` every 10 ms by `hdmi_rx_poll()` and decoded by `decode_telemetry_ext()` in [regs.rs](../host/src/proto/regs.rs).

| Address | Offset | Field | Type / Bits / Notes |
|---|---|---|---|
| `0x1F40..0x1F41` | `+0x00..0x01` | `magic` | 2 B ASCII. `"T2"` (`0x54, 0x32`), absent on stock or older open firmware |
| `0x1F42` | `+0x02` | `ver` | `u8`. Schema version (`1`) |
| `0x1F43` | `+0x03` | `vsi_raw` | `u8`. `[1:0]` `raw_bypass_mode`, `[3:2]` VSI `video_format` (`1`=4K, `2`=3D), `[7:4]` VSI `structure_3d` |
| `0x1F44` | `+0x04` | `vsi_hdmi_vic` | `u8`. VSI HDMI 1.4b 4K VIC (`1..4`) |
| `0x1F45` | `+0x05` | `avi_ext` | `u8`. `[1:0]` AVI `scan_info`, `[3:2]` `aspect_ratio`, `[6:4]` `it_content`, b7 `cable_present` (`0xF024[0]`) |
| `0x1F46..0x1F47` | `+0x06..0x07` | `tmds_clk_10k` | `LE16`. Raw TMDS clock in 10 kHz (`locked_tmds` when locked, else `live_tmds`) |
| `0x1F48..0x1F49` | `+0x08..0x09` | `lock_acq_cnt` | `LE16`. Monotonic HDMI RX lock acquisitions (`rx_commit_lock()`) |
| `0x1F4A..0x1F4B` | `+0x0A..0x0B` | `lock_loss_cnt` | `LE16`. Monotonic HDMI RX lock losses from `RX_ST_LOCKED` |
| `0x1F4C..0x1F4D` | `+0x0C..0x0D` | `sig_loss_cnt` | `LE16`. Monotonic transitions into `RX_ST_NO_SIGNAL` |
| `0x1F4E..0x1F55` | `+0x0E..0x15` | `hdr_lum` | 4 x `LE16`. `max_display_mastering_lum`, `min_display_mastering_lum`, `max_cll`, `max_fall` (`0` when `!hdr_valid`) |
| `0x1F56` | `+0x16` | `hdr_aif` | `u8`. `[2:0]` DRM `metadata_id`, `[6:4]` AIF `CC` (`+1` ch when non-zero), b7 `acr_active` |
| `0x1F57` | `+0x17` | `cfg_bits` | `u8`. b0 `nosig_hold`, b1 `sharpness`, b2 `edid_fallback`, b3 `deinterlace_bypass` |
| `0x1F58..0x1F5D` | `+0x18..0x1D` | `acr_n`, `acr_cts` | 2 x `LE24`. 20-bit HDMI ACR `N` and `CTS` (`0` when `!acr_active`) |
| `0x1F5E..0x1F5F` | `+0x1E..0x1F` | `clk_chg_cnt` | `LE16`. Monotonic TMDS `RX_IRQ_LINK_TMDS_CHG` events while locked |

### Boot Info Block (`0x1FC0..0x1FFF`)

Read-only firmware build date and Mask ROM flash header mirror.

| Address | Name | Bits / Notes |
|---|---|---|
| `0x1FC0..0x1FC3` | `XRAM_FW_DATE_*` | Build date stamp: `0x22` marker (`FW_DATE_MARK`), `YY`, `MM`, `DD` |
| `0x1FD0..0x1FFF` | `XRAM_BOOT_HDR_BASE` | 48-byte copy of SPI flash `0x0000..0x002F` written by Mask ROM (`0x1FD4` VID, `0x1FD6` PID, `0x1FE0` video string, `0x1FF0` audio string) |
