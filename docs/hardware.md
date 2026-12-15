# MS213x Hardware Architecture

Hardware reference for MacroSilicon MS2130, MS2131 (V2), MS2130S, and MS2131S (V3).

- [registers.md](registers.md): SFR, XDATA MMIO, DWC3 Window A, DMA RAM Window B, telemetry mirror
- [video-pipeline.md](video-pipeline.md): input staging, CSC/VEHC, scalers, SDRAM FRC, MJPEG, OSD/HUD
- [audio.md](audio.md): ACR, AUPLL, ASP, ASRC/mixer, UAC 2ch/6ch, SPDIF, CJC8988 codec
- [edid-hdmi.md](edid-hdmi.md): DWC HDMI RX, Gen3 PHY, deep color, HDR10, HDMI TX, EDID/DDC
- [usb-hid-flash.md](usb-hid-flash.md): DWC3, UVC/UAC, HID protocol, `MSCF`, SPI flash, recovery
- [development.md](development.md): build/test workflow, static checks, live debugging, triage

## System Block Diagram

```text
                       +-----------------------+
                       |   24 MHz XTAL Input   |
                       +-----------+-----------+
                                   |
        +--------------------------+--------------------------+
        |                          |                          |
        v                          v                          v
+---------------+        +-------------------+      +-------------------+
| V2 Int/Frac   |        |  8051 MCU Core    |      | DWC HDMI RX       |
| or V3 6x Frac |------->|  V2: 24 MHz       |      | (0xE000..0xEFFF,  |
| PLLs (0xD1xx) |        |  V3: 24 or 48 MHz |      |  24/384 MHz base) |
+---------------+        +----+----+----+----+      +---------+---------+
                              |    |    |                     |
         +--------------------+    |    +-----------+         | Video + Audio
         |                         |                |         v
         v                         v                |  +--------------+
+-----------------+     +--------------------+      |  | Input Stage  |
| Code SRAM       |     | XDATA Bus          |      |  | Scaler / OTG |
| V2: 64 KiB flat |     | 0x0000..0x7FFF RAM |      |  | VEHC / MJPEG |
| V3: 96 KiB bank |     | 0x8000..0x8FFF WIN |<-----+--+------+-------+
| (RAM-copy boot  |     | 0xD000..0xFFFF REG |      |         |
|  from SPI NOR)  |     +---------+----------+      |         v
+--------+--------+               |                 |  +--------------+
         ^                        |                 |  | External     |
         | SPI Master             | Window A/B      |  | SDRAM (FRC,  |
         | SFR 0xC7..0xCA         | SFR 0xD1..0xDE  |  | OSD, MJPEG)  |
+--------+--------+               v                 |  +------+-------+
| External        |     +--------------------+      |         |
| SPI NOR Flash   |     | Synopsys DWC3 USB  |<-----+---------+
| (P2.2 = CS#)    |     | + 64 KiB DMA RAM   |      |  USB Streamer
+-----------------+     +---------+----------+      |  (0xF100 / 0xF700)
                                  |                 |
                           USB 3.0 / 2.0            +-> HDMI TX Loop-Out
                                                    |   (MS2131 / MS2131S)
                                                    +-> ASP / SPDIF / I2S
                                                        + Ext Codec (I2C)
```

## Chip Matrix and Packaging

| Chip | Default USB ID | Chip ID (`0xFF00..0xFF02`) | CPU Clock | Code SRAM & Flash Layout | Key Hardware Features | Package |
|---|---|---|---|---|---|---|
| MS2130 | 345f:2130 | `A7`/`B7 13 0A` | 24 MHz | 64 KiB flat, V2 (`<= 0xFC00` B code) | YUY2, MJPEG, V2 HW aspect borders | QFN-64 |
| MS2131 | 345f:2131 | `A7`/`B7 13 0A` | 24 MHz | 64 KiB flat, V2 (`<= 0xFC00` B code) | +HDMI TX loop-out, HW DDC, SPDIF/I2S, CJC8988, 8 GPIO | LQFP-100 |
| MS2130S | 345f:2132 | `C7 13 0A` | 24 MHz | 96 KiB banked, V3a (98,356 B) / V3b (116,736 B) | +NV12, RGB24, 6ch UAC, raster Q-table, V3b OSD | QFN-64 |
| MS2131S | 345f:2133 | `C7 13 0A` | 48 MHz | 96 KiB banked, V3a (98,356 B) / V3b (116,736 B) | +NV12, RGB24, 6ch UAC, HDMI TX, CJC8988, 10 GPIO | LQFP-100 |

### Die Identification and Boot Constraints

- **Generation ID only**: `0xFF00..0xFF02` returns `A7`/`B7 13 0A` (V2) or `C7 13 0A` (V3) and does not distinguish QFN-64 from LQFP-100. `0xDF00..0xDF0F` floats `0xFF` on all four chips. `0xFF10..0xFF13` reads `02 01 00 00` on V2 (boot status, remap latch, reset control, `CPU_CLK_SEL`) and `FF FF FF FF` on V3, where boot, reset, and clock live in SFRs (`0xFD` = `0x02` R/O boot status, `0xFA` remap `0`=Mask ROM / `1`=CODE SRAM, `0xFC` CPU clock `0`=24 MHz / `1`=48 MHz, `0xFE[0]` cold reset).
- **RAM-copy boot (no XIP)**: Mask ROM copies the code payload from SPI NOR into internal code SRAM at reset (64 KiB flat V2, 96 KiB banked V3) before jumping to `CODE 0x0000`. Larger SPI NOR expands only auxiliary asset space (such as V3b OSD slots), never executable code size.
- **No hardware CEC**: HDMI CEC is not bonded out (LQFP-100 pin 13 is NC).

### LQFP-100 Pinout Delta (MS2131 to MS2131S)

| LQFP-100 Pin | MS2131 | MS2131S | Hardware Impact |
|---|---|---|---|
| 56 | `DVSS_6` (GND) | `GPIO14` / `PWM2` (`P0.6`) | 3.5 mm mic jack detect on MS2131S (MS2131 uses `P2.1`), GND short hazard if `P0` is driven or read on MS2131 PCBs |
| 76 | `GPIO0` | `GPIO0` / `I2SIN_SD2` / `PWM0` | Adds alternate I2S input / PWM |
| 77 | `GPIO1` | `GPIO1` / `I2SOUT_SD2` / `PWM1` | Adds alternate I2S output / PWM |
| 99 | `DVSS_9` (GND) | `GPIO13` (`P0.5`) | Strapped on MS2131S, GND short hazard on MS2131 PCBs |

### Board GPIO and Strap Map

Each port pairs a data SFR with a direction SFR (`1` = input/release, `0` = output) and pad config SFR: `P0` (`0x80`) / `P1` (`0x90`) / `P1_CFG` (`0xA1`), and `P2` (`0xA0`) / `P3` (`0xB0`) / `P3_CFG` (`0xB1`).

| Pin | Dir Bit | Role (`board.c`, `spi.c`, `audio_v2.c`, `audio_v3.c`, `codec_v2.c`, `codec_cjc8988.c`) |
|---|---|---|
| `P0.6` | `P1.6` | MS2131S mic jack detect input (active-low, 20-tick debounce in `audio_codec_poll()`, never access `P0` on MS2131) |
| `P2.0` | `P3.0` | Output high at boot (status LED) |
| `P2.1` | `P3.1` | Input with pull-up (`P3_CFG[1] = 1`): MS2131 mic jack detect (active-high when codec `0x34` ACKs), tied low as HDCP strap on many V2/MS2130S boards (ignored at cold boot, `345f:0001` entered only via HID `0xFC`) |
| `P2.2` | `P3.2` | SPI NOR CS# (active-low, `P3.2 = 0` output, `P2.2 = 1` idle high) |
| `P2.3` | `P3.3` | CJC8988 bit-banged I2C SDA (`P2.3` `SDA_IN`, `P3.3` open-drain `SDA`, MS2131 and MS2131S, shared with SPI bus pins) |
| `P2.4` | `P3.4` | CJC8988 bit-banged I2C SCL (`P2.4` `SCL_IN`, `P3.4` open-drain `SCL`, MS2131 and MS2131S, shared with SPI bus pins) |
| `P2.6`, `P2.7` | `P3.6`, `P3.7` | Inputs released high at boot |

## 8051 Memory Architecture and Code Banking

### Address Spaces

| Space | Address Range | Size | Access Mechanism | Notes |
|---|---|---|---|---|
| DATA / IDATA | `0x00..0xFF` | 256 B | Direct (`0x00..0x7F`), `@Ri` (`0x00..0xFF`), bit (`0x20..0x2F`) | Stack grows up from `__start__stack`. Static audit requires `>= 80` B free stack and `l_BSEG <= 16` bits (`<= 2` B) |
| SFR | `0x80..0xFF` | 128 B | Direct only | Core 8051 SFRs, GPIO, 32-bit Timer 1, SPI master, Window A/B, V3 `0xFA`/`0xFC..0xFF` |
| CODE (V2) | `0x0000..0xFFFF` | 64 KiB | Fetch, `MOVC` | Flat image loaded from flash `0x0030` (`<= 0xFC00` B) |
| CODE (V3) | `0x0000..0x7FFF` + 2 x `0x8000..0xFFFF` | 96 KiB | Fetch, `MOVC` (banked via `SFR 0xFF`) | 32 KiB always-mapped `HOME` + `BANK0` / `BANK1` |
| XDATA SRAM | `0x0000..0x7FFF` | 32 KiB | `MOVX @DPTR` only | Linker owns `0x0000..0x1EFF`. Fixed mirrors at `0x1F00..0x21FF`, `0x3F02`/`0x7F02` |
| XDATA SDRAM Window | `0x8000..0x8FFF` | 4 KiB page | `MOVX @DPTR` when `0xF058[7] = 1` | 1,024 x 32-bit words of external SDRAM per page (see silicon law below) |
| XDATA MMIO | `0xD000..0xFFFF` | 12 KiB | `MOVX @DPTR` (`0xE000..0xEFFF` 32-bit LE) | See [registers.md](registers.md) |
| DWC3 Regs (WinA) | `0xC110..0xC89F` | 32-bit LE | Indirect via `SFR 0xD1..0xD6` | Synopsys DWC3 global/event/device/endpoint registers |
| USB DMA RAM (WinB) | `0x0000..0xFFFF` | 64 KiB | Indirect auto-inc via `SFR 0xD9..0xDE` | Separate controller-local RAM (not XDATA) for TRBs, events, EP buffers |

### Flash-to-CODE Mapping

Container header fields and checksums are documented in [usb-hid-flash.md](usb-hid-flash.md#v2-v3a-and-v3b-flash-container-layouts-and-checksums).

```text
V2 Flat (MS2130 / MS2131):
  0x00000..0x0002F    48 B        Header (mirrored to XDATA 0x1FD0..0x1FFF)
  0x00030..+N-1       <= 63 KiB   CODE 0x0000..N-1 (flat)
  +0x0000..+0x0003    4 B         Trailer (BE16 hsum16, BE16 csum16)
  0x0FC40..0x0FC47    8 B         Factory ASCII USB serial

V3 Banked (MS2130S / MS2131S):
  0x00000..0x0002F    48 B        Header (mirrored to XDATA 0x1FD0..0x1FFF)
  0x00030..0x0802F    32 KiB      HOME  0x0000..0x7FFF (always visible)
  0x08030..0x0FFFF    32 KiB-48B  BANK0 0x8000..0xFFCF (SFR 0xFF == 0)
  0x10000..0x1002F    48 B        BANK0 0xFFD0..0xFFFF (MUST mirror HOME 0x7FD0..0x7FFF)
  0x10030..0x1802F    32 KiB      BANK1 0x8000..0xFFFF (SFR 0xFF == 1)
  0x18030..0x18033    4 B         Trailer (V3a = 98,356 B)
  0x18040..0x1804F    16 B        Open-FW ASCII USB serial slot (preserved on erase)
  0x1A000..0x1C719    10,010 B    V3b OSD splash slot 0 (260x77 4bpp, V3b = 116,736 B)
```

### S-Series Code Banking Invariants

V3 builds use SDCC `--model-huge` and custom trampolines in [crt_ms213xs.asm](../firmware/src/crt/crt_ms213xs.asm):

1. **`SFR 0xFF` is write-only**: Never read or write `SFR 0xFF` in C. `crt_ms213xs.asm` keeps a 1-byte DATA mirror (`__bank_shadow`) initialized to `0` alongside `CODEBANK` (`0xFF`) in `GSINIT1` (after `GSINIT0` stack pointer setup).
2. **Shadow-first trampoline**: `__sdcc_banked_call` updates `__bank_shadow` before writing `SFR 0xFF`, and `__sdcc_banked_ret` pops `__bank_shadow` before writing `SFR 0xFF`. Because every ISR lives in `HOME` and never switches banks, preemption between the two writes is idempotent.
3. **`MOVC` follows `SFR 0xFF`**: `MOVC A, @A+DPTR` reads from the currently mapped upper bank. In [meson.build](../meson.build), `BANK0`/`BANK1` TUs place module-local tables in `BANK0_CONST`/`BANK1_CONST`, while `edid.c` compiles with `--constseg CONST` so `_fallback_edid` stays in `HOME` (`< 0x8000`) for the `MSCF` pointer.
4. **Bank boundaries**: `HOME` + `GSINIT*` + `CSEG` + `CONST` + `XINIT` `<= 0x8000`, `BANK0 <= 0x0FFD0` (reserving 48 B for the `B0:FFD0..FFFF` mirror of `C:7FD0..7FFF`), and `BANK1 <= 0x20000`.
5. **Link order on V3**: `main.rel` must precede `crt_ms213xs.rel` on `sdld` so `__interrupt_vect` stays pinned at `0x0000..0x001D`.

### Startup, `P2` / `MOVX @Ri` Hazard, and ISR Hygiene

- **`MOVX @Ri` forbidden (`l_PSEG == 0`)**: Paged XDATA opcodes (`0xE2`, `0xE3`, `0xF2`, `0xF3`) drive the upper address onto Port `P2` (`SFR 0xA0`), toggling SPI CS# (`P2.2`) and codec I2C (`P2.3`/`P2.4`). Both [crt_ms213x.asm](../firmware/src/crt/crt_ms213x.asm) and [crt_ms213xs.asm](../firmware/src/crt/crt_ms213xs.asm) override `__mcs51_genXINIT` and `__mcs51_genXRAMCLEAR` with DPTR-only loops that zero only linker `XSEG` below `0x1F00`.
- **Interrupt vectors (`HOME`-resident, [irq.c](../firmware/src/irq.c))**:

  | Vector | Source | Handler | Constraints |
  |---|---|---|---|
  | `0x0003` | `INT0` (`EX0`, level) | `usb_isr` | Calls `dwc3_poll_events()`. Full call tree in `HOME`, `--nooverlay`, 0 `OSEG`, 0 `__*` helpers |
  | `0x000B` | Timer 0 (`ET0`, 5 ms XDATA) | `timer0_isr` | Leaf ISR (0 calls, 0 `OSEG`), clears `0xF054` |
  | `0x0013` | `INT1` (`EX1`, VSYNC) | `int1_isr` | Leaf ISR (0 calls, 0 `OSEG`), clears `0xF055`, increments 32-bit VSYNC count |
  | `0x001B` | Timer 1 (`ET1`, 1 s SFR) | `fps_lock_irq` | Leaf ISR (0 calls, 0 `OSEG`), clears `TF1`, publishes VSYNC fps |

- **Bare `reti` override**: Both CRT files define `sdcc_atomic_maybe_rollback:: reti` in `HOME` so SDCC 4.6.0 does not pull library atomic helpers into ISRs under `--norestartseqatomics`.

### Reserved XDATA Map

Linker XDATA is capped at `--xram-loc 0x0000 --xram-size 0x1F00`:

| XDATA Range | Symbol (`ms213x.h`) | Purpose |
|---|---|---|
| `0x0000..0x1EFF` | `XSEG` / `XISEG` | Linker globals (7,936 B max) |
| `0x1F00` | `XRAM_PATH_MODE` | V3 active video path mode bitmask (`0x01`/`0x02`/`0x04`/`0x08`/`0x10`/`0x20`/`0x40`) |
| `0x1F20..0x1F3F` | `XRAM_TELEMETRY_BASE` | 32 B LE telemetry mirror (`+0x00..0x1A` `hdmi_rx_poll()`, `+0x1B` fps, `+0x1C..0x1F` VSYNC count) |
| `0x1F40..0x1F5F` | `XRAM_TELEMETRY_EXT_BASE` | 32 B extended LE telemetry mirror (`"T2"`, TMDS/VSI/AVI/HDR/ACR/lock counters) |
| `0x1FC0..0x1FC3` | `XRAM_FW_DATE_*` | Build date stamp (`0x22, YY, MM, DD`) |
| `0x1FD0..0x1FFF` | `XRAM_BOOT_HDR_BASE` | 48 B flash header mirror copied by Mask ROM (never overwrite) |
| `0x2000..0x20FF` | `XRAM_EDID_SHADOW` | Active upstream EDID mirror (`0xF900` is unreadable when `EDID_GATE[7] = 0`) |
| `0x2100..0x21FF` | `XRAM_EDID_STAGE` | Host staging buffer for live EDID upload (`0xA0 0x05`) |
| `0x7F02` (V2) / `0x3F02` (V3) | `XRAM_REENUM_FLAG` | Soft USB re-enumeration flag (preserved across reset) |
| `0x7F04..0x7F09` (V2) / `0x3F04..0x3F09` (V3) | `XRAM_BOOT_GUARD` | 6 B warm-reset boot-loop guard (`"BGRD"`, strike count, `strikes ^ 0xA5`) |
| `0x8000..0x8FFF` | `XRAM_SDRAM_WIN_BASE` | 4 KiB paged SDRAM word window when `0xF058[7] = 1` |
| `0xD000..0xFFFF` | MMIO | Peripheral registers ([registers.md](registers.md)) |

## Indirect Bus Bridges

1. **SFR Window A (`SFR 0xD1..0xD6`) -> DWC3 MMIO (`0xC110..0xC89F`)**: Non-incrementing 32-bit LE ([sfr_win.c](../firmware/src/sfr_win.c)). Write `REGA_ADDR_L/H` (`0xD5`/`0xD6`), then read/write ascending `REGA_D0..D3` (`0xD1..0xD4`, commits on `D3`). Bracket with `EA = 0`.
2. **SFR Window B (`SFR 0xD9..0xDE`) -> USB DMA RAM (`0x0000..0xFFFF`)**: Auto-incrementing 32-bit LE into the DWC3 private 64 KiB DMA RAM. Write `REGB_ADDR_L/H` (`0xDD`/`0xDE`) once, then stream ascending `REGB_D0..D3` (`0xD9..0xDC`, commits and advances +4 on `D3`). Bracket with `EA = 0`.
3. **Paged SDRAM Word Window (`0xF057`/`0xF058` -> XDATA `0x8000..0x8FFF`)**: Maps 1,024 x 32-bit SDRAM words per 4 KiB page. For 24-bit word index `w`, set `page = w >> 10`, `REG_WIN_PAGE_LO` (`0xF057`) `= page & 0xFF`, `REG_WIN_PAGE_HI` (`0xF058`) `= 0x80 | ((page >> 8) & 0x7F)`, byte offset `= (w & 0x3FF) << 2`, and close with `REG_WIN_PAGE_HI = 0x00`. **Silicon law**: ZERO XRAM accesses are allowed while `0xF058[7] == 1`. Stage page, address, and data bytes in `__data` registers and bracket the open-write-close sequence with `EA = 0` so no ISR can touch XRAM while the aperture is open.
4. **32-bit HDMI RX MMIO (`0xE000..0xEFFF`)**: 32-bit LE words that latch reads and commit write side-effects on byte `+3`. Always access `+0..+3` in ascending order with `EA = 0` ([hdmi_rx.c](../firmware/src/hdmi_rx.c)) so HID `0xB5` inside `usb_isr` cannot split a transaction.

## Clock Tree, PLLs, and Hardware Timers

Both generations run from a 24 MHz crystal.

| Clock Domain | Non-S (V2) | S-Series (V3) |
|---|---|---|
| 8051 CPU | 24 MHz XTAL (`0xFF13 = 0x00`) | MS2130S: 24 MHz XTAL (`SFR 0xFC = 0x00`), MS2131S: 48 MHz PLL0 (`SFR 0xFC = 0x01`) |
| USB / system | Int PLL slot 1 (`0xD110`): 250 MHz (752 MHz / 3) | Frac PLL1 (`0xD140`): 150 MHz (also MJPEG tick ref) |
| Video pipeline | Int PLL slot 2 (`0xD120`): 180 MHz (900 MHz / 5) | Frac PLL2 (`0xD180`): 200 MHz |
| Output pixel / OTG | Frac PLL slot 4 (`0xD140`, 4..340 MHz) + `0xF006` div | Frac PLL3 (`0xD1C0`, 4..600 MHz, direct `htotal * vtotal * fps`) |
| YUV420 helper | Input pre-decimation (`0xF030`/`0xF038`) | Frac PLL5 (`0xD240`, 31-byte preset + `0xF006[2]=1`, `0xF007[4]=1`) |
| HDMI RX counters | 24 MHz XTAL / 384 MHz (`0xE09C`, `0xE148`, `0xE15C`, `0xE160`) | Strictly 24 MHz XTAL / 384 MHz even at 48 MHz CPU |
| HDMI RX PHY I2CM | `0xE2E0 = 0x0018001A` (24 MHz) | `0x0018001A` (24 MHz) or `0x00300034` (48 MHz) |
| Audio PLL (AUPLL) | `0xFC00..0xFC3B` (keep `0xFC01[4] = 0`) | `0xFC00..0xFC3B` (keep `0xFC01[4] = 0`, clear `0xFC07[5]`) |

### Non-S Integer PLLs (`0xD110`, `0xD120`)

V2 integer PLLs sit at `0xD100 + (slot << 4)` (slot 1 `0xD110` 250 MHz USB, slot 2 `0xD120` 180 MHz video). Bring-up toggles the slot mask in `SLOT_HOLD` (`0xF028`), `SLOT_PWR1` (`0xF026`), and `SLOT_PWR2` (`0xF027`), sets `+0x00 |= 0x10`, writes seeds (`+0x07 = 0x2C`, `+0x08 = 0x90`), clears `CLK_GATE` (`0xF00E`: bit 2 slot 1, bit 1 slot 2), programs pre-div/feedback/VCO/post-div, re-enables the slot, and polls `+0x0B[0]` for lock.

### Fractional-N PLL Formula (V2 Slot 4 and V3 Instances 0..5)

V2 slot 4 (`0xD140..0xD156`) and V3 instances `n = 0..5` (`0xD100 + 0x40 * n`, where `n = 4` is unpopulated and reads `0x00`) share the same divider ([video_v2.c](../firmware/src/video_v2.c), [video_v3.c](../firmware/src/video_v3.c)):

```text
f_out = 24 MHz * (NINT + FRAC_EN * FRAC / 2^20) / 2^(SEL + 1)
```

In 10 kHz units (`REF = 2400`):

1. Pick largest `SEL` in `7..0` (`post_div = {2, 4, 8, 16, 32, 64, 128, 256}`) where `VCO = clk_10k * post_div < 250000` (2.5 GHz).
2. `NINT = VCO / 2400`, `rem = VCO % 2400`, `FRAC = (rem << 20) / 2400` (20-bit LE at `+0x09..+0x0B`).
3. Set `+0x07[0]` iff `FRAC != 0`. On V3, also clear `+0x07[5]` after writing `+0x05 = SEL`.
4. Set VCO band `+0x00[7:4]` (`0x10` for `VCO <= 1.48 GHz`, `0x20` above), write `+0x03 = 0x20`, `+0x0F = 0x00`, clear `+0x00[2:0]`, enable `CLK_GATE` (`0xF00E`: bit 0 on V2, bit `n` on V3), set `+0x01[1] = 1`, strobe `+0x10 = 0x01`.
5. Poll `+0x16[2:0]` with a bounded timeout (`0x07` high-VCO ~2.0..2.4 GHz lock, `0x03` lower-VCO ~1.28..1.61 GHz lock, `0x02` off, `0x00` unpopulated PLL4).

### Hardware Timers and Delay Scaling

Both timers ([board.c](../firmware/src/board.c)) bypass standard `TL0`/`TH0`/`TL1`/`TH1`:

- **XDATA Timer 0 (`0xF051..0xF054`, vector `0x000B`)**: 5 ms tick, LE16 reload `(cpu_mhz * 5000) / 1024` (`0x0075` at 24 MHz, `0x00EA` at 48 MHz). Clear inside `timer0_isr` via `REG_TIMER0_PEND_CLR` (`0xF054`) `= 0x00`.
- **32-bit SFR Timer 1 (`SFR 0xBC..0xBF`, vector `0x001B`)**: 1 s up-counter loaded with `0xFFFFFFFF - cpu_mhz * 1000000` (`0xFE91C9FF` at 24 MHz, `0xFD2393FF` at 48 MHz). Reads return the live counter, not the reload value.
- **Busy-wait helpers**: `delay_units(n)` loops `((cpu_mhz + 6) / 12) * n` iterations (8-bit `DIV AB`, zero runtime helpers). `spin2(n)` runs `1000 * n` units (~1 ms/unit).

## Non-S to S-Series MMIO Block Shifts

| Peripheral Block | Non-S (V2) | S-Series (V3) | Notes |
|---|---|---|---|
| PLL bank | `0xD100..0xD156` (int + frac4) | `0xD100..0xD25E` (6 x frac) | Stride `0x40`, `n = 4` unpopulated |
| Audio mixer / ASRC | `0xF0A0..0xF0A6` | `0xD280..0xD2A7` | `AUD_MIX1..3` move `-0x1E1C` to `0xD284..0xD289` |
| Input format staging | `0xF030..0xF03A` | `0xF130..0xF136` | `0xF03C`/`0xF03D` remain shared |
| USB audio/video streamer | `0xF100..0xF16F` | `0xF700..0xF76F` | Shifted `+0x600`. `0xF120..0xF12A` becomes SDRAM fill DMA on V3 |
| Scaler & OTG | `0xF601..0xF66B` (1-stage) | `0xF604..0xF664` (2-stage) | Overlapping addresses (`0xF622..0xF628`, `0xF660`) change meaning |
| VEHC picture controls | `0xF6B0..0xF6EA` | `0xFC80..0xFCBA` | Shifted `+0x5D0` |
| MJPEG encoder | `0xF800..0xF82B` (1-slice) | `0xFE00..0xFE67` (8-slice) | Shifted `+0x600`, adds slice banks `0xFE30..0xFE67` |
| SDRAM windows 2 & 3 | Unused | `0xF860..0xF89F`, `0xFE80..0xFEBF` | Direct MJPEG ring (win 2) and NV12 UV plane (win 3) |
| Boot / reset / CPU clock | `0xFF10..0xFF13`, `0xFFFF` | `SFR 0xFD`, `0xFA`, `0xFE`, `0xFC` | `0xFF10..0xFF13` undecoded (`0xFF`) on V3 |
| Window B DMA RAM | Video B `0x7800`, Aud `0xF000` | Video B `0x7400`, Aud IN `0xE800` | Separate 64 KiB DMA space. V3 EP0 IN at `0xF000` (2 KiB), or `0xDC00` when `MS_UAC_OUT` uses `0xF000..0xF7FF` |

Unchanged across V2 and V3: ASP (`0xD090..0xD0AC`), DWC3 Window A (`0xC110..0xC89F`), DWC HDMI RX (`0xE000..0xEFFF`), core system/timers (`0xF003..0xF024`, `0xF050..0xF065`, `0xF0B0..0xF0B8`), USB glue (`0xF209..0xF221`), RX front-end / SDRAM win 0 / read-capture delay tap (`0xF500..0xF5FF`), EDID RAM (`0xF900..0xFAFF`), HDMI TX shell (`0xFB02..0xFB70`), AUPLL (`0xFC00..0xFC3B`), TX misc / DDC / SERM (`0xFD00..0xFDEE`), `CHIP_ID` (`0xFF00..0xFF02`).
