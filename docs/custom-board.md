# Custom Board and System Integration Guide

Hardware and system integration reference for teams designing custom Linux or conference capture boards around the MacroSilicon `MS2131S` and `MS2130S` USB 3.0 HDMI capture bridges (such as a dual-channel `MS2131S` + `MS2130S` capture board paired with an embedded Linux SBC like Radxa and an external audio mixer, MCU, or S/PDIF receiver).

## Related Documentation

| Document | Scope |
|---|---|
| [hardware.md](hardware.md) | Packaging, LQFP-100 pinout delta, GPIO ports, memory spaces, PLLs |
| [audio.md](audio.md) | ACR recovery, AUPLL, ASRC/mixer matrix (`0xD280..0xD2A7`), UAC, ASP, CJC8988 |
| [edid-hdmi.md](edid-hdmi.md) | DWC HDMI RX, deep color, HDR10 DRM forwarding, HDMI TX loop-out, EDID/DDC |
| [usb-hid-flash.md](usb-hid-flash.md) | DWC3 endpoints, UVC/UAC topology, HID protocol, `MSCF`, SPI NVS, recovery |
| [video-pipeline.md](video-pipeline.md) | Staging, CSC, SDRAM buffering, bit-exact RGB24 bypass, 8-slice MJPEG |
| [tested-boards.md](tested-boards.md) | Chip identification, verified hardware catalog, USB 2.0 / MS2109 traps |

## 1. Chip Selection and Bandwidth Limits

Both S-series (V3) parts share the same silicon die (`CHIP_ID` `C7 13 0A` at `0xFF00..0xFF02`), 96 KiB banked code SRAM, and UVC format set (YUY2, MJPEG, NV12, RGB24). Package bonding separates the full-featured `MS2131S` from the compact capture-only `MS2130S`.

| Attribute | `MS2131S` (LQFP-100) | `MS2130S` (QFN-64) |
|---|---|---|
| Default USB ID | `345f:2133` | `345f:2132` |
| CPU clock | 48 MHz (PLL0) | 24 MHz (XTAL) |
| HDMI TX loop-out + HW DDC | Yes (HDMI 1.4b, 340 MHz max) | No |
| External audio interfaces | 3x I2S IN + 3x ASRC, 3x I2S OUT, S/PDIF OUT (pin 73), CJC8988 I2C | None |
| Hardware audio mixer + UAC OUT | Yes (`0xD280..0xD2A7`, optional EP4 playback) | No (HDMI RX direct to USB IN) |
| Board GPIOs | 10 GPIOs (watch pins 56/99) | Minimal strap/LED pins |
| Typical board role | Presenter/main input with local loop-out and audio routing | Secondary camera/feed capture-only channel |

### Dual-Channel BOM Trade-Off

- **Asymmetric `MS2131S` + `MS2130S`**: Use `MS2131S` on the presenter laptop channel (local projector/monitor loop-out, downstream EDID cloning, external audio injection/mixing) and `MS2130S` on the camera channel (capture-only, smaller QFN-64 footprint, lower BOM cost, simpler PCB routing).
- **Unified `2x MS2131S`**: Simplifies procurement, assembly, and firmware management to one SoC part number and one firmware image, at the cost of extra PCB area and unused TX/audio pins on the camera channel.

### Hardware Ceilings and Absent Features

Design system video/audio pipelines inside the hard silicon ceilings below rather than relying on host software workarounds.

| Subsystem | Hard Ceiling | Fits Within Ceiling | Exceeds Ceiling (Unsupported) |
|---|---|---|---|
| USB 3.0 / 3.2 Gen 1 UVC | 5 Gbps PHY, ~3.0-3.3 Gbps effective UVC bulk ceiling | `1080p60` RGB24 (2.99 Gbps), `1440p50` YUY2 (2.95 Gbps), `1440p60` NV12 (2.65 Gbps), `1440p30` RGB24 (2.65 Gbps), `4K30` YUY2/NV12 | Uncompressed `1080p120` YUY2 (~3.98 Gbps), `4K30` RGB24 (~5.97 Gbps) - use NV12 or 8-slice MJPEG |
| HDMI 1.4b TX loop-out | 340 MHz TMDS max ([edid-hdmi.md](edid-hdmi.md)) | `1080p60` 10/12-bit HDR10 (185.6/222.8 MHz), `4K30` 10-bit 4:2:2 HDR10 (297 MHz), `4K60` 8-bit 4:2:0 (297 MHz) | `4K60` 10-bit 4:4:4 HDR (~742.5 MHz TMDS) |

Explicitly absent silicon features across the entire MS213x family (full table in [hardware.md](hardware.md#hardware-absent-and-silicon-impossible-features)):

- **No HDMI CEC**: No CEC MMIO block exists and HDMI pin 13 is NC on all packages. Use an external CEC MCU if CEC is required.
- **No HDMI ARC or eARC**: Neither return channel is implemented in the HDMI RX or TX blocks.
- **No native S/PDIF IN**: Only S/PDIF OUT (pin 73) exists. Ingest S/PDIF via an external receiver such as a TI DIR9001 or SRC4392 into `I2SIN` (Section 3).
- **No hardware audio delay line**: Lip-sync delay compensation cannot be performed inside the chip.
- **No hardware H/V flip, rotation, or loop-out alpha OSD**: Image mirroring/rotation and alpha overlays must happen upstream or on the host CPU/GPU (HDMI TX supports solid-color blanking only via `0xFB10..0xFB13`).
- **No MJPEG 4:4:4 DCT or CJC8988 notch filter**: `0xFE12` alters SOF0 headers only (hardware DCT stays 4:2:2), and CJC8988 has no notch filter.

## 2. LQFP-100 Pinout Highlights and MS2131 to MS2131S Drop-In Hazards

Key `MS2131S` (LQFP-100) pins for custom board audio, status, and flash/codec integration:

| LQFP-100 Pin | Signal Name | Direction / Mode | Integration Notes |
|---|---|---|---|
| 63 | `I2SIN_WS` | Digital I/O | Shared word select for all 3 `I2SIN` lanes. Default master, software-configurable slave |
| 64 | `I2SIN_SCLK` | Digital I/O | Shared bit clock for all 3 `I2SIN` lanes. Default master, software-configurable slave |
| 65 | `I2SIN_SD0` | Digital IN | I2S IN lane 0 (typical CJC8988 mic ADC or primary digital input) |
| 62 | `I2SIN_SD1` | Digital IN | I2S IN lane 1 (typical ES7240 line-in ADC or secondary digital input) |
| 76 | `I2SIN_SD2` / `GPIO0` / `PWM0` | Digital I/O | Alternate I2S IN lane 2 / PWM0 (added on `MS2131S`) |
| 66 | `I2S_MCLKOUT` | Digital OUT | 12.288 MHz MCLK output (48 kHz family) for external codec/ADC/MCU |
| 69 | `I2SOUT_WS` | Digital OUT | I2S OUT word select |
| 70 | `I2SOUT_SCLK` | Digital OUT | I2S OUT bit clock |
| 72 | `I2SOUT_SD0` | Digital OUT | I2S OUT lane 0 (typical CJC8988 headphone DAC) |
| 71 | `I2SOUT_SD1` | Digital OUT | I2S OUT lane 1 |
| 77 | `I2SOUT_SD2` / `GPIO1` / `PWM1` | Digital I/O | Alternate I2S OUT lane 2 / PWM1 (added on `MS2131S`) |
| 73 | `SPDIFOUT` | Digital OUT | IEC 60958 S/PDIF output via ASP (`0xD090..0xD0AC`) |
| 22, 23 | `GPIO6`, `GPIO7` | Digital I/O | Board status LEDs / general-purpose I/O (`P2`/`P3`) |
| SPI / I2C | `P2.2` (`CS#`), `P2.3` (`SDA`), `P2.4` (`SCL`) | Shared bus | CJC8988 bit-banged I2C (`0x1A`, write `0x34`) shares pins with SPI NOR. Firmware arbitrates via `REG_PIN_MUX` (`0xF01F`) and `codec_i2c_busy` |

> [!CAUTION]
> **MS2131 to MS2131S Drop-In Ground Hazard (Pins 56 and 99)**:
> Two ground pins on legacy `MS2131` become active GPIOs on `MS2131S`.
> Never drop an `MS2131S` onto an unmodified `MS2131` footprint without isolating pins 56 and 99, and never drive Port 0 (`P0`/`P1`) if either pin is tied straight to ground.

| LQFP-100 Pin | Legacy `MS2131` (V2) | `MS2131S` (V3) | PCB Hazard |
|---|---|---|---|
| 56 | `DVSS_6` (GND) | `GPIO14` / `PWM2` (`P0.6`) | Hard GND short if driven high on a legacy `MS2131` PCB. Used as active-low 3.5 mm mic jack detect on `MS2131S` |
| 99 | `DVSS_9` (GND) | `GPIO13` (`P0.5`) | Hard GND short if driven high on a legacy `MS2131` PCB |

## 3. External Audio, I2S / ASRC, DIR9001 S/PDIF IN, and HDMI Loop-Out Replacement

`MS2131S` provides three independent hardware Asynchronous Sample Rate Converters (`ASRC1..3`, enabled via `0xD280..0xD282`) behind `I2SIN_SD0..2`, feeding a fixed mixer matrix (`0xD284..0xD28E`).

```text
  Shared Clocks: I2SIN_WS (pin 63), I2SIN_SCLK (pin 64) [master default / slave cfg]
                 I2S_MCLKOUT (pin 66, 12.288 MHz)

  I2SIN_SD0 (pin 65) --+-> MUX1 (0xD28D[2:1]) -> ASRC1 (0xD280) ----> HDMI TX Sel[0] (and MUX4[0])
  I2SIN_SD1 (pin 62) --+-> MUX2 (0xD28D[4:3]) -> ASRC2 (0xD281) -+--> HDMI TX Sel[1]
  I2SIN_SD2 (pin 76) --+-> MUX3 (0xD28D[6:5]) -> ASRC3 (0xD282) -+-> MIX1 (0xD284: ASRC2 + ASRC3)
                                                                      |
  HDMI RX Audio --+--> SPDIFOUT (pin 73 via ASP)                      v
                  +--> HDMI TX Sel[2] (0xD28E[5:4], 0xF065[3])       MIX2 (0xD286: MIX1 + HDMI RX)
                  +--> ASRC(HD) ------------------------------------->+
                                  |                                   |
                                  |       +---------------------------+
                                  |       v
                                  +--> MUX4 (0xD28E[1:0]) -> USB UAC IN (EP5)
                                  |      |
                                  |      +--> MIX3 (0xD288) -> MUX5 (0xD28E[3:2]) -> I2SOUT (DAC)
                                  +--------------------------> MUX5[0] (HDMI RX direct to DAC)
```

### Routing Capabilities and Hard Constraints

| Destination | Hardware Control | Supported Behavior | Hard Limitation / Status |
|---|---|---|---|
| USB UAC IN (`EP5`) | `MUX4` (`0xD28E[1:0]`), `MIX1`/`MIX2` (`0xD284`/`0xD286`) | Additive mixing of HDMI RX + external I2S/analog in 2ch mode, or direct HDMI RX (`MUX4 = 2`) for 6ch 5.1 | `MIX2` is stereo-only. 6ch UAC must bypass `MIX2` (`MUX4 = 2`). Implemented in firmware |
| 3.5 mm headphone / I2S OUT | `MUX5` (`0xD28E[3:2]`), `MIX3` (`0xD288`), `I2SOUT_SD0..2` | Direct HDMI RX monitor (`MUX5 = 0`) or mixed monitor (`MIX3`) + optional UAC OUT (`EP4`) | Implemented in firmware |
| HDMI TX loop-out | `0xD28E[5:4]` (`0=ASRC1`, `1=ASRC2`, `2=HDMI RX`) + `0xD28D[2:1]` (`MUX1`) + `0xF065[3]` | Full **replacement** of HDMI TX loop-out audio with `mic` (`ASRC1` SD0), `line` (`ASRC2` SD1), or `i2s2` (`ASRC1` SD2) via `ms213xtool tx audio-src` or UVC XU CS `13` (works standalone at 5 V with no USB host, automatically powering CJC8988 `AIN/ADC` when `mic` is selected) | **No** additive mixing with HDMI RX on HDMI TX, and **no** direct USB UAC OUT (`EP4`) injection. **Implemented** in `3de3c92` / `91b9ea9` |
| `I2SIN_SD0..2` clock bus | `I2SIN_WS` (pin 63), `I2SIN_SCLK` (pin 64) | Up to 3 stereo digital inputs into `ASRC1..3` | All 3 data lanes share one `I2SIN_WS`/`I2SIN_SCLK` clock pair |

### External Audio Wiring Patterns

Choose the wiring pattern that matches your board layout, noise environment, and audio source clock ownership:

| Pattern | Latency | Clock Sync | Signal Path and Trade-Offs |
|---|---|---|---|
| **3.5 mm analog line-in / mic** (CJC8988 / ES7240) | ~2-4 ms | None (MS2131S drives codec as I2S slave via `I2S_MCLKOUT` / `I2SIN_WS` / `I2SIN_SCLK`) | Zero clock integration risk and accepts any analog mixer or mic, at the cost of an extra DAC-to-ADC conversion stage and analog noise floor |
| **Direct digital I2S from MCU / mixer** (e.g. Teensy) | ~1-2 ms | Cleanest as I2S slave to MS2131S `I2SIN_WS` (pin 63), `I2SIN_SCLK` (pin 64), and `I2S_MCLKOUT` (pin 66) | Bit-exact lossless path. Running the MCU as I2S master requires MS2131S `I2SIN` slave mode (register bit pending bench verification). Keep traces short (< 10 cm) on the same PCB |
| **S/PDIF IN via external receiver** (e.g. TI DIR9001) | ~1-2 ms | DIR9001 is strictly I2S master, recovering clocks from S/PDIF | Noise-immune long-run coax or optical TOSLINK link from a remote audio mixer board. Wire DIR9001 `LRCK` -> `I2SIN_WS` (pin 63), `BCK` -> `I2SIN_SCLK` (pin 64), `DOUT` -> `I2SIN_SD0`/`SD1` (`ASRC1`/`ASRC2`). Requires MS2131S `I2SIN` slave mode (exact slave-mode register bit still to be bench-verified), and all 3 `I2SIN` data lines share that clock pair |

### A/V Lip-Sync Latency Note

HDMI TX video loop-out is a wire-speed bypass (~0.1 ms latency), and `MS2131S` contains no hardware audio delay line.
If an upstream SBC, scaler, or switcher introduces 1-3 frames of video latency (16-50 ms) before HDMI IN, apply the matching audio delay inside the upstream audio mixer or DSP rather than expecting delay compensation on the `MS2131S`.

## 4. SPI NOR Flash, Multi-Board Identification, and Recovery Design

Because all MS213x chips use RAM-copy boot from external SPI NOR into internal code SRAM (`96 KiB` banked on V3, no XIP), larger flash parts do not enlarge code space, but they are essential for NVS persistence, OSD assets, and future headroom.

### SPI NOR Sizing and Part Selection

| Requirement | V3 Minimum | Custom Board Recommendation |
|---|---|---|
| Flash capacity | `256 KiB` (`0x40000`) for V3b OSD + 2-sector NVS (`0x1D000..0x1EFFF`) | **2-4 MiB** (16-32 Mbit) 3.3 V SOIC-8 SPI NOR (e.g. W25Q16/W25Q32 or GD25Q16/GD25Q32) |
| Required JEDEC opcodes | `0x03` Read, `0x02` PP, `0x05` RDSR, `0x06` WREN, `0x20` 4 KiB Sector Erase, `0x9F` RDID | Add `0x4B` Unique ID (64-bit or 128-bit) for automatic unique USB `iSerial` |

2-4 MiB parts cost nearly the same as 128-256 KiB parts while providing full headroom for V3b OSD splash slots (`0x1A000..0x217FF`), 2-sector ping-pong NVS (`v0.5.4+`, `6ee272e`), and future multi-profile or recovery storage.

### Deterministic Multi-Board USB Identification (`iSerial`)

When `MSCF` `serial_override` and the explicit flash serial slot (`0x018040` on V3) are unset, `libre213x` automatically reads the SPI NOR JEDEC `0x4B` Unique ID (`v0.5.4+`, `fcad0ac`, trimmed to 16 uppercase hex chars for 64-bit UIDs in `719df79`) and publishes it as USB `iSerial`.
On dual-channel or multi-chip boards attached to one Linux host, every chip enumerates with a factory-unique serial number out of the box, letting udev bind stable `/dev/v4l/by-id/...`, `/dev/snd/by-id/...`, or custom role symlinks across reboots and USB hub re-enumeration.

### Unbrickable Bench Recovery and Safe Field Flashing

Include two zero-cost hardware hooks on every custom board so bad firmware or interrupted bench experiments never require desoldering:

1. **2-pin recovery jumper on SPI `CS#` (pin 1 to GND)**: Holding SPI NOR pin 1 (`CS#`, or pin 2 `SO`) low during USB plug-in or power-on forces the Mask ROM bootloader (`345f:0001` on V3). Release the jumper after enumeration and recover over USB with `ms213xtool flash write --in-recovery --no-backup-check --reboot <img.bin>`.
2. **2x4 (8-pin) SPI/debug header**: Expose `CS#`, `CLK`, `MOSI`, `MISO`, `3V3`, and `GND` so an external 3.3 V SPI programmer (`flashrom`) can read or write flash with USB power completely disconnected.

For normal field updates over USB, open firmware and `ms213xtool` provide two software safety layers:

- **Zero-replug atomic cold reset (`0xFC 0x5A 0xA5 0x3C`)**: After 100% SHA-256 readback verification, `ms213xtool flash write --reboot` triggers a Mask ROM reload in ~1.0-1.2 s with no physical USB replug (`v0.5.0+` / `v0.5.2+`, hardened in `v0.6.4`, commit `1e0984a`).
- **Sector-0-last programming and dual-read backup verification**: `ms213xtool` and the WebHID flasher verify flash backups with two independent reads and write sector 0 (`0x00000`, containing the `3C C3` boot header) last (`v0.6.5`, commit `e2713bb`) so a mid-flash power loss falls straight back to Mask ROM recovery rather than executing a half-written image.

## 5. Power, USB 3.0 Integrity, and Unattended Linux Deployment

### Power Budget and Rail Integrity

- **Per-chip current budget**: Plan **300-450 mA per chip** at 5 V (including HDMI RX/TX, SDRAM, SPI NOR, and external audio codec). For dual-chip boards, supply at least **1.0 A** on a dedicated low-impedance 5 V rail with local bulk capacitance rather than daisy-chaining through a current-limited unpowered USB hub.
- **Core and I/O rails**: Generate clean `3.3 V` and `1.15 V` (`DVDD11`, ~280 mA per chip) rails with proper decoupling at every supply pin. Use a low-ripple buck converter for `1.15 V` `DVDD11` to avoid linear-regulator heat dissipation, and keep analog/PLL supply filtering isolated from digital switching noise.
- **USB 3.0 SuperSpeed layout**: Route `SSTX+/-` and `SSRX+/-` as 90-ohm differential pairs with tight intra-pair length matching, continuous ground reference, 100 nF AC coupling capacitors on TX, and low-capacitance ESD protection (< 0.5 pF). Power-rail droop or poor SuperSpeed impedance causes DWC3 to fall back silently to USB 2.0 High-Speed (480 Mbps), locking out uncompressed 1080p60 capture. Verify `5000 Mbps` link negotiation on every board revision with `ms213xtool doctor`.

### Unattended Linux / Conference Host Deployment

- **SBC build compatibility**: The `libre213x` Rust host workspace enforces **Rust 1.85 MSRV** (`v0.6.3`, commit `14decd3`, verified in CI on Debian 13 Trixie in `80fc2a0` and `51f3b2d`), so `ms213xtool` builds cleanly from distribution toolchains on Debian 13 Trixie and Alpine Linux SBC images.
- **Non-root udev permissions**: Install [71-libre213x.rules](../host/udev/71-libre213x.rules) (must sort before `73-seat-late.rules` for `TAG+="uaccess"`) to grant non-root `usb_device` and `hidraw` access for both normal (`345f:2130..2133`) and recovery (`345f:0001`) PIDs. Pair with `ATTRS{serial}` rules for deterministic dual-channel V4L2/ALSA naming.
- **Recommended conference capture policies** (persist to SPI NVS with `ms213xtool config save`):
  - `nosig_mode=hold_stream`: holds the UVC pipeline cleanly during presenter laptop hot-plugs and mode switches instead of injecting colorbars or tearing down capture.
  - `edid_mode=auto` (default on `MS2131S`): clones and filters the downstream display EDID through the 340 MHz CTA-861 filter and forwards HDR10/HLG DRM InfoFrames (`0x87`) verbatim (`v0.6.5`, commit `8cc117d`).
  - `edid_mode=fallback`: disables downstream DDC cloning and serves the deterministic SDR-only `fallback_edid` when a venue display has a malformed EDID or when HDR output must be suppressed.
- **Non-intrusive fleet telemetry**: Use `ms213xtool watch` (`3cd43bb`) or `ms213xtool status --changes` (`v0.6.2`, `19bd586`) for read-only JSON/event monitoring of signal lock, resolution, HDR, and audio rate changes without interrupting active UVC/UAC streams.

## 6. Verified Firmware Support and Provenance

Every hardware and host capability referenced in this guide maps to the verified `libre213x` release tags and commits below:

| Capability | Status | Release / Commit |
|---|---|---|
| HDR10 / HLG DRM InfoFrame loop-out (`0x87` via `0xFB0E[2]`) | Implemented | `v0.6.5` (`8cc117d`) |
| 48 kHz 24-bit UAC Alt 4 and `1440p30` RGB24 | Implemented | `v0.6.5` (`f8d7539`) |
| Sector-0-last flash write and dual-read backup verification | Implemented | `v0.6.5` (`e2713bb`) |
| Zero-replug atomic Mask ROM cold reset (V2 and V3) | Implemented | `v0.5.0` (`9f0d565`), `v0.5.2` (`e63ad10`), hardened `v0.6.4` (`1e0984a`) |
| Rust 1.85 MSRV (Debian 13 Trixie / Alpine Linux host builds) | Implemented | `v0.6.3` (`14decd3`), CI `80fc2a0`, `51f3b2d` |
| Read-only telemetry event monitoring (`status --changes`, `watch`) | Implemented | `v0.6.2` (`19bd586`), `main` (`3cd43bb`) |
| 2-sector ping-pong SPI NVS persistence | Implemented | `v0.5.4` (`6ee272e`) |
| Automatic JEDEC `0x4B` SPI UID USB `iSerial` | Implemented | `v0.5.4` (`fcad0ac`, `719df79`) |
| HDMI TX loop-out audio replacement (`0xD28E[5:4]`, `0xD28D[2:1]`, `0xF065[3]`, standalone 5 V CJC8988) | Implemented | `main` (`3de3c92`, `91b9ea9`, `cbdf704`) |
| HDMI TX / capture privacy blanking, GCP AVMUTE, TX audio vol/swap, UVC XU CS 9..16, `freeze_frame` | Implemented | `main` (`3de3c92`, `91b9ea9`, `cbdf704`, `bd85cab`, `d07d19b`) |
| Low-latency genlock (`low_latency`) and V3 `rgb_limit` (`0xF135[0]`) | Implemented | `main` (`6f014d2`, `55a214b`, `6821630`) |
| `640x360` 16:9 UVC preset and RGB24 `VS_COLORFORMAT` matrix fix | Implemented | `main` (`6699c36`, `fe0ff1c`) |
| Precompiled 6-target `ms213xtool` release binaries and IQ verifier (`iq_verify.py`) | Implemented | `main` (`27731aa`, `5e6edfb`) |
| Custom board integration guide (`docs/custom-board.md`) | Implemented | `main` (`02db886`) |
| `I2SIN` slave mode on pins 63/64 (DIR9001 / external I2S master) | Hardware-verified / Planned | Pin I/O direction verified, exact slave-mode register bit pending bench verification |
