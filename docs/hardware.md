# MS213x Hardware Architecture and Errata

Hardware reference for the MacroSilicon MS2130, MS2131, MS2130S, and MS2131S
USB 3.0 HDMI capture chips as targeted by `open-ms213x`.

For companion references, see:

- [registers.md](registers.md) -- Dual-family SFR, XDATA MMIO, DWC3 Window A,
  and DMA RAM Window B register map
- [video-pipeline.md](video-pipeline.md) -- Input staging, CSC/VEHC color
  contract, scalers, SDRAM FRC, MJPEG, and V3b OSD
- [audio.md](audio.md) -- HDMI ACR, AUPLL, ASP, ASRC/mixer, UAC 2ch/6ch,
  SPDIF, and CJC8988 codec
- [edid-hdmi.md](edid-hdmi.md) -- DWC HDMI RX, Gen3 PHY, deep color, HDR10
  DRM, HDMI TX loop-out, and EDID/DDC
- [usb-hid-flash.md](usb-hid-flash.md) -- DWC3 endpoints, UVC/UAC descriptors,
  HID vendor protocol, MSCF config, and SPI flash layouts
- [development.md](development.md) -- Meson/SDCC/Cargo workflow, static hygiene
  rules, live debugging with `ms213x`, and failure triage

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

Two silicon generations span four product SKUs. Non-S parts (MS2130 and MS2131,
generation V2) use a flat 64 KiB 8051 code space and single-stage video scaler.
S-series parts (MS2130S and MS2131S, generation V3) expand to 96 KiB banked code
space, six uniform fractional-N PLLs, a two-stage scaler with NV12 and RGB24
output, an 8-slice MJPEG encoder, and a 6-channel audio ASRC/mixer.

| Chip | Default USB ID | Chip ID (`0xFF00..0xFF02`) | CPU Clock | Code SRAM & Flash Layout | Key Hardware Features | Package |
|---|---|---|---|---|---|---|
| MS2130 | 345f:2130 | `A7`/`B7 13 0A` | 24 MHz | 64 KiB flat, V2 (`<= 0xFC00` B code) | YUY2, MJPEG, V2 HW aspect-ratio borders | QFN-64 |
| MS2131 | 345f:2131 | `A7`/`B7 13 0A` | 24 MHz | 64 KiB flat, V2 (`<= 0xFC00` B code) | +HDMI TX loop-out, HW DDC, SPDIF/I2S, 8 GPIO | LQFP-100 |
| MS2130S | 345f:2132 | `C7 13 0A` | 24 MHz | 96 KiB banked, V3a (98,356 B) / V3b (116,736 B) | +NV12, RGB24, 6ch UAC, raster Q-table, V3b OSD | QFN-64 |
| MS2131S | 345f:2133 | `C7 13 0A` | 48 MHz | 96 KiB banked, V3a (98,356 B) / V3b (116,736 B) | +NV12, RGB24, 6ch UAC, HDMI TX, CJC8988, 10 GPIO | LQFP-100 |

### Die Identification and Boot Constraints

- **Chip ID distinguishes generation only**: `0xFF00..0xFF02` returns
  `A7 13 0A` (or `B7 13 0A`) on non-S V2 silicon and `C7 13 0A` on S-series V3
  silicon. It does not separate QFN-64 (30) from LQFP-100 (31). `0xDF00..0xDF0F`
  floats `0xFF` on all four chips. `0xFF10..0xFF13` reads `02 01 00 00` on V2
  (boot status, remap latch, reset control, `CPU_CLK_SEL`) and `FF FF FF FF` on
  V3, where the equivalent boot/reset/clock controls live in SFRs (`SFR 0xFD` =
  `0x02` R/O boot status, `SFR 0xFA` boot remap latch `0`=Mask ROM / `1`=CODE
  SRAM, `SFR 0xFC` CPU clock `0`=24 MHz / `1`=48 MHz, `SFR 0xFE` bit 0 MCU cold
  reset trigger).
- **RAM-copy boot (no XIP)**: On both generations, the mask boot ROM copies the
  entire firmware code payload from external SPI NOR into internal code SRAM at
  reset (64 KiB flat on V2, 96 KiB banked on V3) before jumping to `CODE 0x0000`.
  Fitting a larger SPI NOR chip provides more room for auxiliary flash assets
  (such as V3b OSD splash bitmaps) but never expands executable code space.
- **No hardware CEC**: None of the packages bond out HDMI CEC (pin 13 is NC on
  reference boards). Custom boards that require CEC must bit-bang it on a spare
  5V-tolerant GPIO (for example GPIO6 or GPIO7 via `P2`/`P3`) or attach an
  external MCU.

### LQFP-100 Pinout Delta (MS2131 to MS2131S)

Moving from MS2131 to MS2131S on the LQFP-100 package changes four pins:

| LQFP-100 Pin | MS2131 | MS2131S | Hardware Impact |
|---|---|---|---|
| 56 | `DVSS_6` (GND) | `GPIO14` / `PWM2` (`P0.6`) | Wired to 3.5 mm mic jack detect on MS2131S boards; drop-in ground hazard on MS2131 PCBs |
| 76 | `GPIO0` | `GPIO0` / `I2SIN_SD2` / `PWM0` | Adds alternate I2S input / PWM function |
| 77 | `GPIO1` | `GPIO1` / `I2SOUT_SD2` / `PWM1` | Adds alternate I2S output / PWM function |
| 99 | `DVSS_9` (GND) | `GPIO13` (`P0.5`) | Strapped on MS2131S boards; drop-in ground hazard on MS2131 PCBs |

### Board GPIO and Strap Map

MS213x pairs each data port SFR with a direction SFR (`1` = input/release,
`0` = output) and a pad configuration SFR:

- Port pair A: `P0` (`SFR 0x80`), direction `P1` (`SFR 0x90`), config `P1_CFG`
  (`SFR 0xA1`)
- Port pair B: `P2` (`SFR 0xA0`), direction `P3` (`SFR 0xB0`), config `P3_CFG`
  (`SFR 0xB1`)

| Pin | Dir Bit | Open Firmware Role (`firmware/src/board.c`, `spi.c`, `audio.c`) |
|---|---|---|
| `P0.6` | `P1.6` | MS2131S external mic jack detect input (20-tick low debounce in `audio_codec_poll()`) |
| `P2.0` | `P3.0` | Output initialized high in `board_init_gpio_strap()` (status LED on reference boards) |
| `P2.1` | `P3.1` | Input with pull-up (`P3_CFG[1] = 1`); tied low on many non-S and MS2130S boards, so open firmware always cold-boots normally and enters 345f:0001 only via HID `0xFC` |
| `P2.2` | `P3.2` | SPI NOR flash CS# (active-low; `P3.2 = 0` output, `P2.2 = 1` idle high) |
| `P2.3` | `P3.3` | External codec bit-banged I2C SDA (CJC8988 at `0x34` on MS2131S, shared with SPI bus pins) |
| `P2.4` | `P3.4` | External codec bit-banged I2C SCL (CJC8988 at `0x34` on MS2131S, shared with SPI bus pins) |
| `P2.6` | `P3.6` | Input released high at boot (`board_init_gpio_strap()`) |
| `P2.7` | `P3.7` | Input released high at boot (`board_init_gpio_strap()`) |

## 8051 Memory Architecture and Code Banking

### Address Spaces

The embedded 8051 core exposes the standard MCS-51 spaces plus two off-core
32-bit spaces accessed via SFR bridges and one paged window into external SDRAM:

| Space | Address Range | Size | Access Mechanism | Notes |
|---|---|---|---|---|
| DATA / IDATA | `0x00..0xFF` | 256 B | Direct (`0x00..0x7F`), `@Ri` (`0x00..0xFF`), bit (`0x20..0x2F`) | Stack grows upward from `__start__stack`; static audit requires >= 48 B free stack |
| SFR | `0x80..0xFF` | 128 B | Direct addressing only | Core 8051 SFRs, GPIO, 32-bit Timer 1, SPI master, Window A/B, S-only `0xFA`, `0xFC..0xFF` |
| CODE (V2) | `0x0000..0xFFFF` | 64 KiB | Instruction fetch, `MOVC` | Flat image loaded from flash `0x0030` (`<= 0xFC00` B in open firmware) |
| CODE (V3) | `0x0000..0x7FFF` + 2 x `0x8000..0xFFFF` | 96 KiB | Instruction fetch, `MOVC` (banked by `SFR 0xFF`) | 32 KiB always-mapped `HOME` + two 32 KiB upper banks (`BANK0`, `BANK1`) |
| XDATA SRAM | `0x0000..0x7FFF` | 32 KiB window | `MOVX @DPTR` only | Linker owns `0x0000..0x1EFF`; fixed mirrors sit at `0x1F00..0x21FF` and `0x3F02`/`0x7F02` |
| XDATA SDRAM Window | `0x8000..0x8FFF` | 4 KiB page | `MOVX @DPTR` when `0xF058[7] = 1` | Maps 1,024 x 32-bit words of external SDRAM per page |
| XDATA MMIO | `0xD000..0xFFFF` | 12 KiB | `MOVX @DPTR` (`0xE000..0xEFFF` 32-bit LE) | Peripheral registers; see [registers.md](registers.md) |
| DWC3 Regs (WinA) | `0xC110..0xC89F` | 32-bit LE | Indirect via `SFR 0xD1..0xD6` | Synopsys DWC3 global, event, device, and endpoint registers |
| USB DMA RAM (WinB) | `0x0000..0xFFFF` | 64 KiB | Indirect auto-inc via `SFR 0xD9..0xDE` | Separate controller-local RAM (not XDATA) for TRBs, events, and endpoint buffers |

### Flash-to-CODE Mapping (Flat V2 vs Banked V3)

```text
V2 Flat (MS2130 / MS2131):
  Flash Offset            Size        8051 Mapping
  0x00000..0x0002F        48 B        Not in CODE (mirrored to XDATA 0x1FD0..0x1FFF)
  0x00030..0x00030+N-1    <= 63 KiB   CODE 0x0000..N-1 (flat, unbanked)
  +0x0000..+0x0003        4 B         Trailer: BE16 header sum, BE16 code sum
  0x0FC40..0x0FC47        8 B         Factory ASCII USB serial (outside firmware image)

V3 Banked (MS2130S / MS2131S):
  Flash Offset            Size        8051 Mapping
  0x00000..0x0002F        48 B        Not in CODE (mirrored to XDATA 0x1FD0..0x1FFF)
  0x00030..0x0802F        32 KiB      HOME  0x0000..0x7FFF  (always visible)
  0x08030..0x0FFFF        32 KiB-48B  BANK0 0x8000..0xFFCF  (active when SFR 0xFF == 0)
  0x10000..0x1002F        48 B        BANK0 0xFFD0..0xFFFF  (MUST mirror HOME 0x7FD0..0x7FFF)
  0x10030..0x1802F        32 KiB      BANK1 0x8000..0xFFFF  (active when SFR 0xFF == 1)
  0x18030..0x18033        4 B         Trailer: BE16 header sum, BE16 code sum (V3a = 98,356 B)
  0x18040..0x1804F        16 B        Open-FW ASCII USB serial slot (preserved on erase)
  0x1A000..0x1C719        10,010 B    V3b OSD splash slot 0 (260x77 4bpp; V3b = 116,736 B)
```

### S-Series Code Banking Invariants

Open firmware builds V3 targets with SDCC `--model-huge` and custom banking
trampolines in [crt_ms213xs.asm](../firmware/crt/crt_ms213xs.asm):

1. **`SFR 0xFF` is write-only**: Never declare or read `SFR 0xFF` from C.
   `crt_ms213xs.asm` keeps a 1-byte DATA mirror (`__bank_shadow`) initialized
   to `0` alongside `CODEBANK` (`0xFF`) in `GSINIT1` (strictly after `GSINIT0`
   stack pointer setup).
2. **Shadow-first trampoline invariant**: `__sdcc_banked_call` updates
   `__bank_shadow` before writing `SFR 0xFF`, and `__sdcc_banked_ret` pops
   `__bank_shadow` before writing `SFR 0xFF`. Because every ISR lives in `HOME`
   and never switches banks, an interrupt firing between the shadow write and
   the `SFR 0xFF` write is harmless and resumes idempotently.
3. **`MOVC` follows `SFR 0xFF`**: On S-series silicon, `MOVC A, @A+DPTR` reads
   from whichever bank is currently selected in `0x8000..0xFFFF`. All banked
   translation units (`BANK0` and `BANK1`) are therefore compiled with
   `--constseg CONST` in [firmware/meson.build](../firmware/meson.build) so
   constant tables stay permanently mapped in `HOME` (`< 0x8000`).
4. **Bank boundaries**: `HOME` areas (`HOME`, `GSINIT*`, `CSEG`, `CONST`,
   `XINIT`) must end `<= 0x8000`, `BANK0` must end `<= 0x0FFD0` (leaving 48 B
   for the `B0:FFD0..FFFF` mirror of `C:7FD0..7FFF`), and `BANK1` must end
   `<= 0x20000`.
5. **Link order on V3**: `main.rel` must precede `crt_ms213xs.rel` on the
   `sdld` command line so `__interrupt_vect` stays pinned at `0x0000..0x001D`.

### Startup, `P2` / `MOVX @Ri` Hazard, and ISR Hygiene

- **`MOVX @Ri` is forbidden (`l_PSEG == 0`)**: Standard 8051 paged XDATA
  instructions (`0xE2`, `0xE3`, `0xF2`, `0xF3`) drive the upper address byte
  onto Port `P2` (`SFR 0xA0`). On MS213x hardware, `P2.2` is SPI NOR CS# and
  `P2.3`/`P2.4` are codec I2C SDA/SCL, so stock SDCC `crtxinit` / `__XPAGE`
  would toggle CS# and corrupt SPI/I2C traffic. Both
  [crt_ms213x.asm](../firmware/crt/crt_ms213x.asm) and
  [crt_ms213xs.asm](../firmware/crt/crt_ms213xs.asm) override
  `__mcs51_genXINIT` and `__mcs51_genXRAMCLEAR` using DPTR-only loops and zero
  only linker-owned `XSEG` below `0x1F00`.
- **Interrupt vectors and `HOME` residency**: Open firmware uses four 8051
  interrupt vectors ([irq.c](../firmware/src/irq.c)):

  | Vector | Source | Handler | Rules |
  |---|---|---|---|
  | `0x0003` | `INT0` (`EX0`, level-triggered) | `usb_isr` | Calls `dwc3_poll_events()`; entire call tree in `HOME`, `--nooverlay`, 0 `OSEG`, 0 SDCC helper calls |
  | `0x000B` | Timer 0 (`ET0`, 5 ms XDATA timer) | `timer0_isr` | Leaf ISR (0 calls, 0 `OSEG`); clears `0xF054` |
  | `0x0013` | `INT1` (`EX1`, video VSYNC) | `int1_isr` | Leaf ISR (0 calls, 0 `OSEG`); clears `0xF055`, increments 32-bit VSYNC counter |
  | `0x001B` | Timer 1 (`ET1`, 1 s SFR timer) | `fps_lock_irq` | Leaf ISR (0 calls, 0 `OSEG`); clears `TF1`, publishes VSYNC fps |

- **Bare `reti` override**: Both CRT files define
  `sdcc_atomic_maybe_rollback:: reti` in `HOME` so SDCC 4.6.0 does not pull
  library atomic helpers into ISRs under `--norestartseqatomics`.

### Reserved XDATA Map

Linker XDATA is capped at `--xram-loc 0x0000 --xram-size 0x1F00` so startup
zeroing never touches fixed hardware, telemetry, or boot-ROM regions:

| XDATA Range | Symbol (`firmware/include/ms213x.h`) | Owner / Purpose |
|---|---|---|
| `0x0000..0x1EFF` | `XSEG` / `XISEG` | Linker-allocated firmware globals (7,936 B max) |
| `0x1F00` | `XRAM_PATH_MODE` | S-series active video path mode bitmask (`0x01`/`0x02`/`0x04`/`0x08`/`0x10`/`0x20`/`0x40`) |
| `0x1F20..0x1F3F` | `XRAM_TELEMETRY_BASE` | 32-byte LE live telemetry mirror (`+0x00..0x1A` updated every 10 ms by `hdmi_rx_poll()`, `+0x1B` VSYNC fps from `fps_lock_irq()`, `+0x1C..0x1F` 32-bit VSYNC count from `int1_isr()`) |
| `0x1FC0..0x1FC3` | `XRAM_FW_DATE_*` | 4-byte build date stamp (`0x22, YY, MM, DD`) written by `board_init_clocks_timers()` |
| `0x1FD0..0x1FFF` | `XRAM_BOOT_HDR_BASE` | 48-byte flash header mirror copied by mask ROM at reset (never overwrite) |
| `0x2000..0x20FF` | `XRAM_EDID_SHADOW` | Shadow copy of active upstream EDID (`EDID_RAM` at `0xF900` does not read back valid bytes when `EDID_GATE[7] = 0`) |
| `0x2100..0x21FF` | `XRAM_EDID_STAGE` | 256-byte host staging buffer for live runtime EDID upload (`0xA0 0x05`) |
| `0x7F02` (V2) / `0x3F02` (V3) | `XRAM_REENUM_FLAG` | Soft USB re-enumeration flag (preserved across reset) |
| `0x8000..0x8FFF` | `XRAM_SDRAM_WIN_BASE` | 4 KiB paged word window into external SDRAM when `0xF058[7] = 1` |
| `0xD000..0xFFFF` | MMIO | Peripheral register space (see [registers.md](registers.md)) |

## Indirect Bus Bridges

Four indirect bridges connect the 8-bit 8051 core to wider internal buses:

1. **SFR Window A (`SFR 0xD1..0xD6`) -- DWC3 Registers (`0xC110..0xC89F`)**:
   Non-incrementing 32-bit little-endian bridge implemented in
   [sfr_win.c](../firmware/src/sfr_win.c). Write `REGA_ADDR_L` (`0xD5`) and
   `REGA_ADDR_H` (`0xD6`), then read or write `REGA_D0..REGA_D3`
   (`0xD1..0xD4`) in ascending order (writes commit on `REGA_D3`). Always
   bracket with `EA = 0` so `usb_isr` cannot corrupt the shared address latch.
2. **SFR Window B (`SFR 0xD9..0xDE`) -- USB DMA RAM (`0x0000..0xFFFF`)**:
   Auto-incrementing 32-bit little-endian bridge into the DWC3 controller's
   private 64 KiB DMA RAM (a distinct address space from 8051 XDATA). Write
   `REGB_ADDR_L` (`0xDD`) and `REGB_ADDR_H` (`0xDE`) once, then stream
   ascending `REGB_D0..REGB_D3` (`0xD9..0xDC`) quartets; each access to
   `REGB_D3` commits the 32-bit word and advances the address by 4. Always
   bracket with `EA = 0`.
3. **Paged SDRAM Word Window (`0xF057`/`0xF058` -> XDATA `0x8000..0x8FFF`)**:
   Maps one 4 KiB page (1,024 x 32-bit words) of external SDRAM into XDATA
   `0x8000..0x8FFF`. For a 24-bit SDRAM word index `w`:
   - `page = w >> 10`
   - `REG_WIN_PAGE_LO` (`0xF057`) `= page & 0xFF`
   - `REG_WIN_PAGE_HI` (`0xF058`) `= 0x80 | ((page >> 8) & 0x7F)`
   - Byte offset inside window `= (w & 0x3FF) << 2`
   - Close the window by writing `REG_WIN_PAGE_HI = 0x00` after use.
4. **32-bit HDMI RX MMIO Port (`0xE000..0xEFFF`)**:
   Registers in `0xE000..0xEFFF` are 32-bit little-endian words that latch and
   commit side-effects on byte `+3`. Always access `+0..+3` in ascending order
   with `EA = 0` (`hdmi_rx_read32()` / `hdmi_rx_write32()` in
   [hdmi_rx.c](../firmware/src/hdmi_rx.c)) so HID `0xB5` peeks inside `usb_isr`
   cannot split a 4-byte transaction.

## Clock Tree, PLLs, and Hardware Timers

Both generations run from a 24 MHz reference crystal.

```text
                       24 MHz Crystal Reference
                                  |
         +------------------------+------------------------+
         |                                                 |
    Non-S (V2)                                        S-Series (V3)
  +------------------------------+          +-------------------------------+
  | XTAL 24 MHz  -> 8051 CPU     |          | PLL0 (0xD100): 48 MHz -> CPU  |
  |   (0xFF13=0) -> Timer 0 / 1  |          |   (MS2131S, SFR 0xFC=1;       |
  |              -> HDMI RX cnt  |          |    MS2130S stays 24 MHz XTAL) |
  | Int Slot 1   -> 250 MHz USB  |          | PLL1 (0xD140): 150 MHz -> USB |
  |   (0xD110)      / system     |          |   / system / MJPEG tick ref   |
  | Int Slot 2   -> 180 MHz vid  |          | PLL2 (0xD180): 200 MHz -> vid |
  |   (0xD120)      pipeline     |          | PLL3 (0xD1C0): 4..600 MHz     |
  | Frac Slot 4  -> 4..340 MHz   |          |   direct OTG pixel clock      |
  |   (0xD140)   + 0xF006 div    |          | PLL4 (0xD200): unpopulated    |
  | AUPLL (0xFC00): audio clock  |          | PLL5 (0xD240): YUV420 fixed   |
  |                              |          | XTAL 24 MHz -> HDMI RX cnt    |
  |                              |          | AUPLL (0xFC00): audio clock   |
  +------------------------------+          +-------------------------------+
```

### Subsystem Clock Summary

| Clock Domain | Non-S (MS2130 / MS2131) | S-Series (MS2130S / MS2131S) |
|---|---|---|
| 8051 CPU | 24 MHz XTAL (`0xFF13 = 0x00`) | MS2130S: 24 MHz XTAL (`SFR 0xFC = 0x00`); MS2131S: 48 MHz via PLL0 (`SFR 0xFC = 0x01`) |
| USB / system | Integer PLL slot 1 (`0xD110`): 250 MHz (VCO 752 MHz / 3) | Frac PLL1 (`0xD140`): 150 MHz |
| Video pipeline | Integer PLL slot 2 (`0xD120`): 180 MHz (VCO 900 MHz / 5) | Frac PLL2 (`0xD180`): 200 MHz |
| Output pixel / OTG | Frac PLL slot 4 (`0xD140`, 4..340 MHz) + `0xF006` divider | Frac PLL3 (`0xD1C0`, 4..600 MHz, direct `htotal * vtotal * fps`) |
| YUV420 input helper | Input pre-decimation (`0xF030`/`0xF038`) | Frac PLL5 (`0xD240`, 31-byte fixed preset + `0xF006[2] = 1`, `0xF007[4] = 1`) |
| HDMI RX counters | 24 MHz XTAL / 384 MHz (`0xE09C`, `0xE148`, `0xE15C`, `0xE160`) | Strictly 24 MHz XTAL / 384 MHz even at 48 MHz CPU |
| HDMI RX PHY I2CM | `0xE2E0 = 0x0018001A` (24 MHz) | `0xE2E0 = 0x0018001A` (24 MHz) or `0x00300034` (48 MHz) |
| Audio PLL (AUPLL) | `0xFC00..0xFC3B` (keep `0xFC01[4] = 0`) | `0xFC00..0xFC3B` (keep `0xFC01[4] = 0`, clear `0xFC07[5]`) |

### Non-S Integer PLLs (`0xD110`, `0xD120`)

On V2 silicon, integer PLLs sit at `0xD100 + (slot << 4)` (slot 1 at `0xD110`
for 250 MHz USB/system in `board_init_usb_pll()`, slot 2 at `0xD120` for
180 MHz video in `video.c`). Power-up toggles the slot mask in `SLOT_HOLD`
(`0xF028`), `SLOT_PWR1` (`0xF026`), and `SLOT_PWR2` (`0xF027`), enables analog
power (`+0x00 |= 0x10`), writes seeds (`+0x07 = 0x2C`, `+0x08 = 0x90`), gates
off `CLK_GATE` (`0xF00E`: bit 2 for slot 1, bit 1 for slot 2), programs
pre-divider, feedback multiplier, VCO band, and post-divider, re-enables the
slot, and polls `+0x0B` bit 0 for lock.

### Fractional-N PLL Formula (V2 Slot 4 and V3 Instances 0..5)

Both V2 slot 4 (`0xD140..0xD156`) and V3 instances `n = 0..5`
(`0xD100 + 0x40 * n`, where `n = 4` is unpopulated and reads `0x00`) share the
same fractional-N divider architecture ([video.c](../firmware/src/video.c)):

```text
f_out = 24 MHz * (NINT + FRAC_EN * FRAC / 2^20) / 2^(SEL + 1)
```

Programming steps (all frequencies in 10 kHz units, `REF = 2400`):

1. Pick the largest `SEL` in `7..0` (`post_div = {2, 4, 8, 16, 32, 64, 128, 256}`)
   such that `VCO = clk_10k * post_div < 250000` (2.5 GHz).
2. Compute `NINT = VCO / 2400`, `rem = VCO % 2400`, and
   `FRAC = (rem << 20) / 2400` (20-bit LE at `+0x09..+0x0B`).
3. Set `+0x07` bit 0 if `FRAC != 0`, else clear it. On V3, also clear `+0x07`
   bit 5 after writing `POSTDIV_SEL` (`+0x05 = SEL`).
4. Select VCO band in `+0x00[7:4]`: `0x10` for `VCO <= 1.48 GHz`, `0x20` above
   1.48 GHz; write `+0x03 = 0x20`, `+0x0F = 0x00`, release power-down (`+0x00`
   bits `[2:0] = 0`), enable `CLK_GATE` (`0xF00E`: bit 0 on V2, bit `n` on V3),
   set `+0x01[1] = 1`, and strobe `+0x10 = 0x01`.
5. Poll `+0x16[2:0]` with a bounded timeout. On silicon, bit 2 tracks high VCO
   range (~2.0 to 2.4 GHz, reading `0x07`), while lower-VCO locked PLLs
   (1.28 to 1.61 GHz) read `0x03`, powered-down PLLs read `0x02`, and absent V3
   PLL4 reads `0x00`. Always bound the poll loop.

### Hardware Timers and Delay Scaling

Both timers in [board.c](../firmware/src/board.c) bypass standard MCS-51
`TL0`/`TH0` and `TL1`/`TH1`:

- **XDATA Timer 0 (`0xF051..0xF054`, vector `0x000B`)**: 5 ms system tick with
  16-bit LE reload `(cpu_mhz * 5000) / 1024`:
  - 24 MHz: `0x0075` (117)
  - 48 MHz: `0x00EA` (234)
  - Acknowledge inside `timer0_isr` by writing `REG_TIMER0_PEND_CLR` (`0xF054`)
    `= 0x00`.
- **32-bit SFR Timer 1 (`SFR 0xBC..0xBF`, vector `0x001B`)**: 1-second
  up-counter programmed to `0xFFFFFFFF - cpu_mhz * 1000000`:
  - 24 MHz: `0xFE91C9FF`
  - 48 MHz: `0xFD2393FF`
  - Reading `SFR 0xBC..0xBF` returns the live running counter, not the static
    reload value.
- **Busy-wait helpers**: `delay_units(n)` loops `((cpu_mhz + 6) / 12) * n`
  iterations (using 8-bit `DIV AB` so no runtime library helper is pulled), and
  `spin2(n)` runs `1000 * n` units (~1 ms per unit of `n`).

## Non-S to S-Series MMIO Block Shifts

Several peripheral blocks relocated or changed register layout between V2
(non-S) and V3 (S-series). Full per-register mappings are in
[registers.md](registers.md).

| Peripheral Block | Non-S (V2) | S-Series (V3) | Notes |
|---|---|---|---|
| PLL bank | `0xD100..0xD156` (int + frac4) | `0xD100..0xD25E` (6 x frac) | Stride `0x40`; `n = 4` unpopulated |
| Audio mixer / ASRC | `0xF0A0..0xF0A6` | `0xD280..0xD2A7` | `AUD_MIX1..3` move `-0x1E1C` to `0xD284..0xD289` |
| Input format staging | `0xF030..0xF03A` | `0xF130..0xF136` | `0xF03C`/`0xF03D` remain shared |
| USB audio/video streamer | `0xF100..0xF16F` | `0xF700..0xF76F` | Shifted `+0x600`; `0xF120..0xF12A` becomes SDRAM fill DMA on V3 |
| Scaler & OTG | `0xF601..0xF66B` (1-stage) | `0xF604..0xF664` (2-stage) | Overlapping addresses (`0xF622..0xF628`, `0xF660`) change meaning |
| VEHC picture controls | `0xF6B0..0xF6EA` | `0xFC80..0xFCBA` | Shifted `+0x5D0` |
| MJPEG encoder | `0xF800..0xF82B` (1-slice) | `0xFE00..0xFE67` (8-slice) | Shifted `+0x600`; adds slice banks `0xFE30..0xFE67` |
| SDRAM windows 2 & 3 | Unused | `0xF860..0xF89F`, `0xFE80..0xFEBF` | Direct MJPEG ring (win 2) and NV12 UV plane (win 3) |
| Boot / reset / CPU clock | `0xFF10..0xFF13` (`0xFF13[0]` clock) | `SFR 0xFD`, `0xFA`, `0xFE`, `0xFC` | `0xFF10..0xFF13` undecoded (`0xFF`) on V3; `SFR 0xFD`=0x02 R/O, `0xFA` remap, `0xFE[0]` cold reset, `0xFC[0]` clock |
| Window B DMA RAM | Video B `0x7800`, Aud `0xF000` | Video B `0x7400`, Aud `0xE800` | Separate 64 KiB DMA space; open V3 puts EP0 IN at `0xF000` (2 KiB) |

Blocks kept at identical addresses across both families: ASP (`0xD090..0xD0AC`),
DWC3 Window A (`0xC110..0xC89F`), DWC HDMI RX (`0xE000..0xEFFF`), core system
and timers (`0xF003..0xF024`, `0xF050..0xF065`, `0xF0B0..0xF0B8`), USB glue
(`0xF209..0xF221`), RX front-end / SDRAM win 0 / RX EQ (`0xF500..0xF5FF`),
EDID RAM (`0xF900..0xFAFF`), HDMI TX shell (`0xFB02..0xFB70`), AUPLL
(`0xFC00..0xFC3B`), TX misc / DDC / SERM (`0xFD00..0xFDEE`), and `CHIP_ID`
(`0xFF00..0xFF02`).

## Silicon Errata and Hardware Hazards

This section summarizes hardware quirks and software workarounds enforced across
`open-ms213x`. Detailed sequences live in the respective subsystem docs.

### USB HID and SPI Flash Hazards

See [usb-hid-flash.md](usb-hid-flash.md) for the full wire protocol and flash
layouts.

- **Report 0 bricks stock S-series and recovery mode**: Stock S firmware routes
  any HID `SET_REPORT` with `wValue != 0x0301` straight to `flash_write(0)`,
  corrupting the boot header. Always inspect the HID report descriptor length
  first: 54 bytes means numbered Report 1; 23 bytes means unnumbered Report 0
  (non-S only). Open S firmware rejects all non-Report-1 writes with STALL,
  while open V2 normal mode accepts `wValue = 0x03xx` (8 B unnumbered) for
  `libhsdaoh` compatibility. On multi-interface S-series hosts, prefer
  `usagePage == 0xFF00` and accept both 4095-byte and 4096-byte Report 3
  descriptor lengths.
- **Recovery mode (345f:0001) has zero endpoints**: Because `bNumEndpoints = 0`,
  Linux `usbhid` creates no hidraw node. `ms213x` accesses it over raw USB EP0.
  Always read the exact `wDescriptorLength` from the configuration descriptor
  before requesting the HID report descriptor so stock non-S firmware does not
  leak unrelated DMA memory.
- **Stock V2 recovery overwrites byte 0 on Report 1**: Stock non-S 345f:0001
  writes `0x01` into byte 0 without shifting the payload. Avoid `0xF5`/`0xF7`
  there; read flash with `0xE7` + Report 3 bulk transfers instead.
- **Stock MS2130S SPI hang**: Stock MS2130S boots with `PIN_MUX = 0x00`,
  `SPIM_CFG = 0x10`, and `P3.2 = 1`. Sending any SPI opcode (`0xF4`, etc.)
  wedges the chip until power-cycled unless SPI is muxed first. Open firmware
  always runs `spi_init()` at boot and guards SPI waits with a bounded poll.
- **Safe flash erase (`0xFE` / `0xFF`)**: Never send a full chip-erase to stock
  firmware; erase only the needed 4 KiB sectors via `0xFB` so the V2 factory
  serial at `0x00FC40` stays intact. Open firmware traps `0xFE`/`0xFF` inside
  `spi_erase_fw_region()`, erasing only the firmware sectors (`0x0000..0xFFFF`
  on V2, `0x00000..0x18FFF` on V3), preserving serials (`0x00FC40` on V2,
  `0x018040..0x01804F` on V3), and leaving `>= 0x019000` (including V3b OSD
  slots) untouched.
- **S-series Mask ROM cold reset requires atomic Bank 0 execution**: Writing
  `SFR 0xFC = 0`, `SFR 0xFA = 0` (Mask ROM remap), and `SFR 0xFE = 1` (cold
  reset) via separate host HID packets races with interrupts and upper-bank
  fetches once `SFR 0xFA` switches code space away from SRAM. Open V3 firmware
  exposes this only through the recovery-mode 4-byte command
  `0xFC 0x5A 0xA5 0x3C` (advertised by `GET_INFO2` `0xA0 0x06`
  `MS_CAP2_COLD_RESET = 0x01`), running `dwc3_disconnect() -> delay -> EA = 0
  -> spi_init() -> SFR 0xFC = 0 -> NOP -> SFR 0xFA = 0 -> NOP -> SFR 0xFE = 1`
  atomically inside `HOME` (Bank 0). Confirmed 20/20 on live `MS2131S` hardware
  with ~1.2 s Mask ROM SPI-to-SRAM reload. On V2 (`MS2130`/`MS2131`),
  `0xFF11 = 0 + 0xFFFF = 1` reloads SPI flash from a fresh cold boot (while
  `0xFF11 = 1 + 0xFFFF = 1` resets only the 8051 CPU from SRAM) but hangs
  deterministically once `usb_reenumerate()` (`0xFC 0x01`) has run, even when
  executed atomically inside firmware; cold reset is therefore V3-only.
- **Hard-brick Mask ROM recovery**: Shorting SPI Flash pin 1 (`CS#`) or pin 2
  (`SO` / `DO`) to GND during USB plug-in forces Mask ROM fallback on
  hard-bricked boards; release once enumerated and reflash.

### Audio and HDMI Errata

See [audio.md](audio.md) and [edid-hdmi.md](edid-hdmi.md) for complete flows.

- **AUPLL lock**: Keep `0xFC01[4] = 0` (`0x06`). Setting bit 4 unlocks the audio
  PLL and breaks both RX audio FIFO clocking and HDMI TX audio CTS.
- **Stale ACR and CTS jitter**: `PDEC_ACR_N` (`0xE394`) and `PDEC_ACR_CTS`
  (`0xE390`) stay latched after HDMI audio stops. Gate audio presence on
  `PDEC_AUD_STS[7]` (`0xE364`) or `AUD_FIFO_STS[4:0]` (`0xE27C`), keep
  `locked_audio_fs_100hz = 0` on fallback, and ignore `ACR_CTS_CHG_ISTS`-only
  fluctuations within +/-2% while still servicing `AFIFO_ISTS`.
- **High-rate (88.2 to 192 kHz) RX audio FIFO wedge**: `REG_AUD_FIFO_STS`
  (`0xE27C`) can latch `0x1D` (zero fill) until non-disruptive PHY CDR registers
  (`0x08`, `0x31`/`0x51`/`0x71`) are rewritten and `AUD_FIFO_CTRL[0]` is pulsed.
- **Deep color (10/12 bpc)**: Color depth appears in `0xE0BC[31:28]` and
  `0xE380[7:4]`. Scale `in_timing.pixclk` by `8 / bpc` (keep `locked_tmds` at
  raw TMDS clock for ACR math) and program `PHY_SYSTEM_CONFIG[6:5]`
  (`0x0100 | (cd << 5)`) before checking mode-detect widths. Use post-divider
  `REG_MD_HTIMING1_LL`/`2_LL` (`0xE198`/`0xE19C`) rather than raw TMDS
  `0xE184`/`0xE188` (`h * bpc / 8`) for horizontal timing, allowing +/-2 px
  scaled tolerance when cross-checking `0xE184` vs `0xE198`.
- **HDR10 DRM InfoFrame (`0x87`)**: Captured in `REG_PDEC_DRM_HB` (`0xE4C0`)
  and `PAYLOAD0..6` (`0xE4C4..0xE4DC`, EOTF in `PAYLOAD0[15:8]`) with
  `REG_PDEC_ISTS` (`0xEF80`) bits 30/31. Hardware holds the last packet until
  unplug, so gate host display on `TelemetryMirror.hdr_valid`. The HDMI TX
  shell (`0xFB09..0xFB0F`) only has packet slots for VSIF (`0x81`), AVI
  (`0x82`), and Audio (`0x84`), with no DRM (`0x87`) TX slot.
- **Pixel repetition on V2 (`0xF03A`)**: `REG_IN_PIXEL_REP` (`0xF03A[7:4]`)
  does not decimate pixels before `REG_SCALER_IN_W` (`0xF604`). Keep `0xF604`
  at the full TMDS link width and divide only the logical display width by
  `(clk_rpt + 1)` inside `scaler_compute_aspect()`.
- **Non-S MS2131 HDMI TX idle stall**: Call `fracpll_pulse_on()` after TX
  unmute so loop-out locks even when no host is streaming UVC.
- **CJC8988 external codec I2C**: Clear `0xD2A1[2]` and `PIN_MUX[7,4]` before
  running the 9-clock bus-clear and codec init, then restore `PIN_MUX`.
- **MS2131 pin 73 (`SPDIFOUT`) enable sequence**: Keep `AUD_SAO_CTRL`
  (`0xE260[10:1]`) clear, pulse `0xF00C[5]` (`0 -> 1`) around `0xF004[5] = 1`,
  clear `REG_UNIT_OFF` (`0xF015[4,2]`), move `0xD090` from reset `0x01` to
  `0x02`, clear `PIN_MUX[6:5]` while preserving bit 4, and clear `0xF01D[3:0]`
  from `0x2` to `0x0`.

### Video Pipeline, SDRAM, and OSD Errata

See [video-pipeline.md](video-pipeline.md) for the full pipeline and color
contract.

- **S-series SDRAM PHY init order**: Run SDRAM PHY initialization inside
  `source_scan()` before the HDMI RX equalizer sweep (`0xF5C0..0xF5E0`).
- **No-signal NV12 deadlock (S-series)**: Dual-buffer SDRAM mode
  (`0xF5BF = 0x07`, `0x2B`/`0xA0`) stalls OTG readout without a live HDMI
  signal. Switch to single-buffer mode (`0xF5BF = 0x00`, `0x23`/`0x80`) for
  no-signal colorbars and OSD splash.
- **OSD PLL3 clock limits**: Cap non-NV12 OSD PLL3 at 200 MHz. If PLL3 is
  running at >= 300 MHz, temporarily drop it to 160 MHz (`0xF510[3] = 0`)
  while blitting the OSD bitmap to SDRAM.
- **Dual-pixel NV12 mode**: Halves Stage 1/2 scaler widths and `OTG_HTOTAL`,
  while PLL3 uses the full horizontal total; line stride is `sc_win_w / 4`.
- **SDRAM fill DMA (`0xF120`, S-series)**: Write `0x03`, poll bit 1 up to 250
  times with `spin2(1U)`, then write `0x00`.
- **Stream stop cleanup**: Clear `0xF04C[1:0]` on V2 and `0xF04C[2:0]` on V3.
  On S-series, park capture in `uvc_s_video_park_isr()` whenever EP7 halts.
- **V2 horizontal 1:1 column blur filter (`0xF601[1:0]`)**: `REG_SCALER_HDECIM`
  (`0xF601`) bits `[1:0]` enable a horizontal half-pixel blur filter; clearing
  `[1:0]` to `0x00` on `ratio < 1U` (committed via `0xF600[0]` strobe) restores
  1:1 pixel-exact columns.
- **CSC, peaking, and VEHC bypass**: S-series RGB-to-YUV CSC is unity-gain
  BT.709 Full. On V2 (`0xF039`), bit 5 (`0x20`) selects BT.709 and bit 4
  (`0x10`) enables Full-to-Limited scaling (`0xB4` for Full RGB/DVI vs `0xA4`
  for Limited RGB). Keep neutral VEHC bypassed (`0x11` in
  `LUMA_PROC`/`CHROMA_PROC`) to avoid -1 LSB peak-chroma attenuation. When
  peaking (`0xF6B0`/`0xFC80` bit 0) is enabled, `0xF6B4`/`0xFC84` (`PK_GAIN_HP`)
  sets peaking gain (`0x7A` stock, `0x5A` natural, `0x00` minimum). On V3
  `raw_bypass_mode == 3`, YUY2 uses `0xF130 = 0x12`, `0xF135 = 0x0A`, and
  `0xF618 = 0x11` (disabling chroma interpolation) with VEHC bypassed, while
  RGB24 relaxes `s_vf_matched()` to stay in zero-SDRAM `PATH_MODE = 0x20` on
  non-60 Hz 1:1 progressive sources.
- **Hardware aspect ratio (V2 only)**: On V2, `REG_OTG_WIN2` (`0xF63A`) sets
  the outer UVC active area while `WIN1` (`0xF62E`) and `WIN3` (`0xF646`) set
  the centered picture box, `0xF668..0xF66B` (`0x10, 0x80, 0x80, 0x02`) fills
  limited-black borders, and `REG_SCALE_WIN_W`/`H` (`0xF660`/`0xF662`) take
  `sc_disp_w`/`h` to prevent a 2-pixel trailing artifact. On V3, top
  letterboxing stalls at 0 bytes, NV12 pillarbox drops `pad_x` bytes per frame,
  and `0xF668..0xF66B` are read-as-zero; `aspect_mode` is therefore restricted
  to V2 (`MS_CAP_ASPECT_MODE = 0x80`).
- **V2 SDRAM write-rate cliff (170 Mpx/s)**: V2 SDRAM input writes tear if
  `(in_pclk * win_w) / src_w` exceeds 170 Mpx/s. `scaler.c` clamps `sc_win_w`
  below this threshold (for example 3440x1440@60 drops `sc_win_w` to 1280 for
  119.0 Mpx/s), while `edid_filter.c` retains DTDs up to 340 MHz.
- **Hardware deinterlacer toggle (`MSCF` key 20, UVC XU CS 8)**: `deinterlace = 0`
  (auto) sets field overlap (`0xF582[6]` + `0xF5A4[2]` on V2;
  `0xF582[6]`/`0xF862[6]` + `0xFE82[6]` on V3) on interlaced inputs; `1`
  (bypass) keeps them cleared.

### USB DWC3, UVC, and UAC Errata

See [usb-hid-flash.md](usb-hid-flash.md) and [audio.md](audio.md) for details.

- **UVC payload header (`UVC_HDR_ACTIVE = 0x00008C0C`)**: Keeps the error bit
  clear (stock `0xCC` causes Linux `uvcvideo` to flag frame 0 with
  `V4L2_BUF_FLAG_ERROR`).
- **EP5 isochronous audio (`0x82`)**: Reject `SETSTALL` and `CLEARSTALL`. Park
  `AUD_SBLK_CTL = 0x00` before issuing `ENDTRANSFER | HIPRI_FORCERM | CMDIOC`
  and wait for `EPCmdCmplt` before restarting.
- **EP7 bulk video (`0x83`)**:
  - Stop in strict order: issue `ENDTRANSFER | HIPRI_FORCERM`, write
    `ISO_PKT_SIZE16 = 0x80` to flush the streamer FIFO while `ISO_CTL` is still
    enabled, write `ISO_CTL = 0x80` to park, then wait ~200 us with ISR-local
    NOPs (`CMDIOC = 0`). Flushing after `ISO_CTL = 0x80` is a no-op and leaves
    internal FIFOs wedged full.
  - Rewrite `DMA_EP7_LINK_TRB` on every re-arm.
  - Never issue `CLEARSTALL` while `TRANSFER_STARTED == 1` or `ISO_CTL != 0x80`,
    and never issue `CLEARSTALL` on `hold_stream` resume so DWC3 preserves
    `tSeq` and emits `ERDY TP` on `STARTTRANSFER`.
- **DWC3 control registers**: Mask `DCTL.ULSTCHNGREQ [8:5]` during unrelated
  writes, and clear `GUSB2PHYCFG0` `SUSPHY | ENBLSLPM` around `DEPCMD` at
  USB 2.0 High-Speed or below.
- **S-series 6-channel (5.1) UAC**: Hardware emits 6ch 48 kHz 16-bit PCM
  (576 B/ms, `AUD_CTRL = 0x40`, `0xD2A2/A4/A6 = 0x00`, `MUX4 = 2`). Silicon
  reset crossbar `0xF0B9..0xF0BB = 10 32 54` uses CEA-861 order (`FL, FR, LFE,
  FC, BL, BR`); `open-ms213x` sets `0xF0BA = 0x23` (`10 23 54`) by default so
  6ch UAC outputs native SMPTE 5.1 (`FL, FR, FC, LFE, BL, BR`) matching
  `wChannelConfig = 0x003F` with no software channel swap. Because Windows
  `usbaudio.sys` latches a single alternate setting, `-Duac_6ch=true` exposes
  only Alt 1 (6ch) plus a 6ch LPCM / 5.1 (`0x0F`) speaker-allocation fallback
  EDID.
