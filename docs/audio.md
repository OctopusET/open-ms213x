# Audio Pipeline, ACR, ASRC, Mixer, UAC, SPDIF, and CJC8988

Sources: `firmware/src/{audio_common,audio_v2,audio_v3,codec_cjc8988,codec_v2,uac,hdmi_rx,usb_desc}.c`, `host/src/proto/audio.rs`.

## Signal Flow

### Non-S (MS2130 / MS2131, V2)

```text
HDMI RX Audio Packets -> DWC RX ACR + FIFO (0xE240..0xE394)
                         |
                         +--> AUPLL (0xFC00..0xFC3B) [256*fs / 128*fs recovery]
                         |
                         +--> V2 Audio Mixer (0xF0A0..0xF0A6)
                         |      -> Audio Clock/ASRC (0xF0B0..0xF0B8)
                         |      -> USB Audio Streamer (0xF100..0xF10D)
                         |      -> EP5 Isochronous IN (0x82, 48 kHz 16-bit 2ch)
                         |
                         +--> Audio Serial Port (0xD090..0xD0AC, MS2131)
                         |      -> Pin 73 SPDIFOUT / I2S Out (CJC8988 DAC)
                         |
                         +--> HDMI TX Audio Shell (0xFB30..0xFB35, MS2131)

External CJC8988 (I2C 0x34, MS2131) I2S Mic In (P2.1 detect) -> MIX2 (0xF0A2)
```

### S-Series (MS2130S / MS2131S, V3)

```text
I2SIN1 (SD0, CJC8988 mic) --+-> MUX1 (0xD28D[2:1]) -> ASRC1 -> ChConv -> MUX4[0]
I2SIN2 (SD1, line in)     --+-> MUX2 (0xD28D[4:3]) -> ASRC2 -> MIX1 A (0xD284)
I2SIN3 (SD2)              --+-> MUX3 (0xD28D[6:5]) -> ASRC3 -> MIX1 B
                                                               |
HDMI RX Audio ----+--> SPDIFOUT (pin 73 via ASP 0xD090..0xD0AC) |
                  +--> HDMI TX Audio Selector (0xD28E[5:4]=2)   |
                  +--> ASRC(HD) --+--> MIX2 B (0xD286) <--------+
                                  |      |
                                  |      +--> MUX4[1] (mixed 2ch capture)
                                  +---------> MUX4[2] (HDMI RX direct: 6ch / MS2130S)
                                  +---------> MUX5[0] (HDMI RX to I2S OUT)

MUX4 (0xD28E[1:0]) -> AUD_CTRL (0xF0B0) -> USB Audio Streamer (0xF700..0xF70D)
                                        -> EP5 Isochronous IN (0x82)
                   -> MIX3 A (0xD288) -> MUX5[1] (0xD28E[3:2]) -> I2SOUT (CJC8988 DAC)
```

S-series routing constraints:
- `MIX1` accepts only `ASRC2` and `ASRC3` (`ASRC1` feeds channel conversion and HDMI TX input 0).
- `MIX2` feeds only `MUX4` (USB capture and `MIX3`). External I2S/mic cannot mix into HDMI TX because HDMI TX is a 3-way selector (`0xD28E[5:4]`: `0` ASRC1, `1` ASRC2, `2` HDMI RX).
- Because `MIX2` is 2ch, 6ch (5.1) UAC MUST bypass it: `MUX4 = 2` (`0xD28E[1:0] = 2`) and `0xD2A2 = 0xD2A4 = 0xD2A6 = 0x00`.

## HDMI RX ACR Recovery and Errata

Sample rate is recovered from 20-bit `RX_PKT_ACR_CTS` (`0xE390`), `RX_PKT_ACR_N` (`0xE394`), and raw `locked_tmds` (10 kHz units, never deep-color divided):

```text
fs_100hz = (((tmds_10khz * 100) >> 7) * N) / CTS
```

`hdmi_rx_audio_config()` snaps `fs_100hz` to IEC 60958-3 rates:

| Measured `fs_100hz` | Snapped Rate | `iec958_fs_code` |
|---|---|---|
| `< 376` | 32,000 Hz | `0x03` |
| `376..459` | 44,100 Hz | `0x00` |
| `460..621` | 48,000 Hz | `0x02` |
| `622..918` | 88,200 Hz | `0x08` |
| `919..1242` | 96,000 Hz | `0x0A` |
| `1243..1838` | 176,400 Hz | `0x0C` |
| `>= 1839` | 192,000 Hz | `0x0E` |

### ACR Errata

1. **Stale latched ACR across silence**: `PDEC_ACR_N`/`CTS` stay latched after audio stops or mode changes. Gate validity on `(RX_PKT_AUD_STS & 0x80) != 0 || (RX_AFIFO_STS & 0x1F) != 0` (`0xE364` / `0xE27C`). When invalid, program fallback 48 kHz AUPLL (`AUDIO_RATE_FALLBACK = 4800`) while keeping `locked_audio_fs_100hz = 0` so the first real packet forces reconfiguration.
2. **CTS jitter hysteresis (+/-2%)**: Minor +/-1..2 CTS drift raises `RX_IRQ_PKT_CTS_CHG` (`RX_IRQ_PKT_STS[22]`). When `RX_IRQ_PKT_N_CHG` is clear, `acr_within_hysteresis()` suppresses AUPLL/FIFO resets if `aud_fs_100hz` is within `+/- ref / 50` of `locked_audio_fs_100hz`. `rx_step_locked()` still polls `RX_IRQ_AFIFO_STS` (`0xEFB0`, mask `0x18`) and resets the FIFO on overflow or underflow.
3. **High-rate (88.2..192 kHz) FIFO wedge (`0xE27C == 0x1D`)**: `RX_AFIFO_STS[4:0]` can latch `0x1D` (zero fill, permanently wedged) while video and ACR remain valid. When `0x1D` persists for 5 ticks (50 ms), `rx_afifo_wedge_poll()` (`hdmi_rx.c`) performs a non-disruptive PHY CDR kick: write `PHY_REG_FSM_OVR2` (`0x08`) `= 0x0020`, rewrite active EQ preset to ch 0..2 (`0x31`, `0x51`, `0x71`), clear `RX_IRQ_AFIFO_CLR` (`0x18`), pulse `hdmi_rx_audio_fifo_reset(1 -> 0)` (`AUD_FIFO_CTRL[0] = 1` + `REG_AUPLL_FIFO_EN[0] = 0` for `delay_units(100)`), then wait 100 ticks (1 s) cooldown.

## AUPLL Clock Generator (`0xFC00..0xFC3B`)

| Register | Name | Purpose |
|---|---|---|
| `0xFC00` | `REG_AUPLL_FC00` | `[7:4]` `burst_sel` (`1`, `3`, `6`), `[2:0]` hold/reset (`0x07` held, `0x00` run) |
| `0xFC01` | `REG_AUPLL_FC01` | b1 run (`0x02`), **b4 MUST stay 0** (live `0x06`) |
| `0xFC03` | `REG_AUPLL_FC03` | `0x20` |
| `0xFC05` | `REG_AUPLL_FC05` | `fifo_sel` (`4`, `5`, `6`) |
| `0xFC07` | `REG_AUPLL_FC07` | V3 clears bit 5 (`0x20`) during divider programming |
| `0xFC08` | `REG_AUPLL_FC08` | Low byte of `pkt_size` (`0x40`, `0x80`, or `0x100` -> `0x00`) |
| `0xFC0F` / `0xFC10` | `REG_AUPLL_FC0F/10` | `0x00`, then `0x01` commit strobe |
| `0xFC16` | `REG_AUPLL_LOCK` | R/O lock (`0x07` locked, watchdog checks `(val & 0x03) == 0x03`) |
| `0xFC21..0xFC23` | `REG_AUPLL_COEF`, `REG_AUPLL_STEP_LO/HI` | Loop filter `0x0A`, update timer `0x0300` |
| `0xFC3B` | `REG_AUPLL_FIFO_EN` | b0 tracks `!fifo_reset` (`0` reset, `1` active) |

Rules enforced in `audio_clk_div_config()`:
- **Never set `0xFC01[4]`**: Unlocks AUPLL (`0xFC16` drops to `0x01`), breaking RX FIFO clocking and HDMI TX CTS. Keep `0xFC01 &= ~0x50` (live `0x06`).
- **16-bit quotient and `pkt_size` clamp**: `rate = (aud_fs_100hz * 256) / 100` (400..34000). Keep `n16 = 200000 / rate` 16-bit (avoids mod-256 wrap for `400..781`) and clamp `pkt_size <= 0x100` (`burst_sel = 6`).
- **Preserve `REG_EDID_GATE[7]`**: RMW `0xF062[4] = !wide` so bit 7 (EDID RAM gate) is untouched.
- **Lock watchdog**: After 50 polls with `(XBYTE[0xFC16] & 0x03) != 0x03`, pulse `REG_RX_SYS_F063[4]` low then high.

## V2 vs V3 ASRC, Mixer, and UAC Registers

### Non-S (V2) (`0xF0A0..0xF0A6`, `0xF0B0..0xF0B8`)

- FIFO watermarks: `0xF0B4 = 0xFF`, `0xF0B5 = 0x1F` (1/8), `0xF0B6 = 0xDF` (7/8), `0xF0B8 = 0x1F`. `REG_AUD_CTRL` (`0xF0B0 = 0x05`) stays active and muted until UAC starts.
- Mixer routes HDMI RX direct to USB: `MIX1 = 0x09 0x80`, `MIX2 = 0x08 0xFF`, `MIX3 = 0x08 0x00`, `0xF0A6 |= 0x01`. On MS2131 with an ACKed external CJC8988 codec, `codec_v2.c` clears `0xF0A4 = 0x00` and `0xF0A6[0] = 0`, keeps `MIX2 = 0x08` (HDMI direct) while mic is unplugged, and switches `MIX2 = 0x09` (HDMI + I2S mic sum) when `P2.1` detects a mic.
- Nominal 48 kHz N/M triplet is `0x40, 0x71, 0x02` (`64/625`) in `0xF084..0xF086`. While `alt_aud != 0`, `audio_v2_servo_poll()` compares Timer 0 ticks against `DWC3_DSTS.SOFFN` and steps `0xF084..0xF086` across a 10-entry exact N<=94/M<=1023 LUT (-186..+178 ppm) to absorb XTAL-vs-host SOF drift, resetting to `64/625` when `alt_aud == 0`. `audio_rate_publish()` mirrors the active rate and 192 kHz reference to `0xF841..0xF847`.

### S-Series (V3) (`0xD280..0xD2A7`, `0xF0B0..0xF0BB`)

- Rate triplet duplicated across `0xF025..0xF027` and `0xF084..0xF086`, bracketed by `REG_SYS_F00D[2] = 0 -> 1`:

| UAC Rate | Triplet (`0xF025..27` & `0xF084..86`) | Extra Flag |
|---|---|---|
| 48 kHz | `0x40, 0x71, 0x02` | None |
| 96 kHz | `0x80, 0x71, 0x02` | None |
| 192 kHz | `0xFF, 0x6F, 0x02` | `REG_AUD_PLL_F00A |= 0x02` |

- **`REG_AUD_CTRL` (`0xF0B0`)**: b0 active (`0x01`), b2 HW mute (`0x04`, mirrored to `REG_UAC_MUTE` `0xD09D`), b3 V3 stream enable (`0x08`), b4 24-bit PCM (`0x10`), b6 6ch PCM (`0x40`). Bits 6 and 4 combine cleanly (`0x59`, `MPS = 864 B = 0x0360`, `S24_3LE` 48 kHz 24-bit 6ch, `-Duac_6ch_24bit=true`).
- **6-channel HW crossbar (`0xF0B9..0xF0BB`)**: Each byte maps two UAC output slots from HDMI RX channels `0..5` (low nibble = even slot, high nibble = odd slot: `0xF0B9` = 1/0, `0xF0BA` = 3/2, `0xF0BB` = 5/4). Silicon reset `10 32 54` is CEA-861 (`FL, FR, LFE, FC, BL, BR`). `audio_init()` sets `0xF0BA = 0x23` (`10 23 54`) for native SMPTE 5.1 (`FL, FR, FC, LFE, BL, BR`) matching `wChannelConfig = 0x003F` (2ch uses only slots 0..1 via `0xF0B9 = 0x10`).
- **Channel packing (`0xD2A2`, `0xD2A4`, `0xD2A6`)**: `0x09` for 2ch, `0x00` for 6ch passthrough.
- **MS2130S**: `audio_init()` sets only `0xD28E[1:0] = 2` (HDMI RX direct) and leaves `0xD090..0xD0AC` and ASRC/mixer untouched.

## UAC 1.0 Capture and S-Series 6-Channel (5.1) Mode

All targets expose UAC 1.0 IF 2 (AC) + IF 3 (AS) on Sync Iso IN EP5 (`0x82`, `bmAttributes = 0x0D`, USB SOF-locked fixed nominal packets) with topology `IT(1, 0x0602) -> FU(2, Master Mute) -> OT(3, 0x0101)`. All 4 chips keep the UAC path at 0 dB bypass + Master Mute-only (`0xF0B0[2]` / `0xD09D`, no UAC hardware volume on `0xF0A3`/`0xD287`), leaving volume control to host mixing. On MS2131S (enabled by default in `ms2131s` / `ms2131s-hud`, or `-Duac_out=true`), UAC OUT on IF 4 / EP4 (`0x02`, Adaptive Iso OUT `bmAttributes = 0x09`, 48 kHz 16-bit 2ch, 192 B) likewise exposes Mute-only on `FU(5)`.

| Target / Build | IF 3 Alt Settings (EP `0x82`, 1 ms) | MPS | `0xF0B0` | `0xD2A2/A4/A6` | `0xD28E[1:0]` |
|---|---|---|---|---|---|
| MS2130 / MS2131 (V2) | Alt 1: 48 kHz, 16-bit, 2ch | 192 B | `0x01` | - | - |
| S-series (default) | Alt 1: 96 kHz, 24-bit, 2ch | 576 B | `0x19` | `0x09` | `1` (31S) / `2` (30S) |
| S-series (default) | Alt 2: 48 kHz, 16-bit, 2ch | 192 B | `0x09` | `0x09` | `1` (31S) / `2` (30S) |
| S-series (default) | Alt 3: 48 kHz, 16-bit, 6ch (5.1) | 576 B | `0x49` | `0x00` | `2` (HDMI RX direct) |
| S-series `-Duac_6ch=true` | Alt 1 only: 48 kHz, 16-bit, 6ch (5.1) | 576 B | `0x49` | `0x00` | `2` (HDMI RX direct) |
| S-series `-Duac_6ch_24bit=true` | Alt 1 only: 48 kHz, 24-bit, 6ch (5.1) | 864 B | `0x59` | `0x00` | `2` (HDMI RX direct) |

### 6-Channel Host and Channel-Order Notes

- **Composite UVC+UAC+HID preserved**: `-Duac_6ch=true` (`ms2131s-6ch`, or custom `-Dchip=ms2130s -Duac_6ch=true`) and `-Duac_6ch_24bit=true` drop only the stereo UAC alts from IF 3 and pair with a 6ch LPCM (`0x0D`) + 5.1 (`0x0F`) fallback EDID.
- **SMPTE 5.1 default**: With `0xF0BA = 0x23`, slots are `0:FL, 1:FR, 2:FC, 3:LFE, 4:BL, 5:BR` (no software channel swap needed). To restore raw CEA-861 (`LFE`/`FC`) order at runtime:
  ```sh
  ms213xtool reg write --apply xdata 0xF0BA 0x32
  ```
- **Windows `usbaudio.sys`**: Latches Alt 1 only (use `-6ch` builds) and caches endpoint format by VID/PID/serial. `MS_UAC_6CH=1` bumps `bcdDevice` (`0x3101`/`0x2101` vs `0x3100`/`0x2100`) and increments the last ASCII digit of the USB serial mod 10 (skipped if `serial_override` is explicitly set) so a replug or `--reboot` creates a fresh 6ch endpoint. Capture with WASAPI, not DirectShow (`dshow` forces 2ch).
- **Linux**: Default 3-alt S-series images already stream 6ch on Alt 3, but their fallback EDID advertises 2ch LPCM until a 6ch EDID is loaded (volatile until replug) or a `-6ch` image is flashed:
  ```sh
  ms213xtool edid write 6ch.edid
  arecord -D hw:CARD=MS213x,DEV=0 -f S16_LE -r 48000 -c 6 out.wav
  ```

## Audio Serial Port (`0xD090..0xD0AC`) and MS2131 Pin 73 SPDIF

Enabled by `-Dspdif=true` (`MS_ENABLE_SPDIF_I2S_OUT=1`, `MS_CAP_SPDIF_OUT = 0x02`) or runtime `MSCF` key 5 (`spdif_out_mode`).

### 7-Rate ASP Clock Table (`audio_spdif_i2s_apply()`)

`REG_ASP_MCLK_BY_800` (`0xD091..0xD092`, LE16 = `MCLK / 800`, with 44.1 kHz using exact 11.2896 MHz / 800 = `0x3720`) and `REG_ASP_MCLK_RATIO` (`0xD093`):

| Rate | `iec958_fs_code` | `0xD093` (`MCLK_RATIO`) | `0xD091..92` (`MCLK / 800`) | Effective MCLK |
|---|---|---|---|---|
| 32 kHz | `0x03` | `0x21` (256fs x2) | `0x5000` (20,480) | 16.384 MHz |
| 44.1 kHz | `0x00` | `0x20` (256fs) | `0x3720` (14,112) | 11.2896 MHz |
| 48 kHz | `0x02` | `0x20` (256fs) | `0x3C00` (15,360) | 12.288 MHz |
| 88.2 kHz | `0x08` | `0x10` (128fs) | `0x3720` (14,112) | 11.2896 MHz |
| 96 kHz | `0x0A` | `0x10` (128fs) | `0x3C00` (15,360) | 12.288 MHz |
| 176.4 kHz | `0x0C` | `0x00` (64fs) | `0x3720` (14,112) | 11.2896 MHz |
| 192 kHz | `0x0E` | `0x00` (64fs) | `0x3C00` (15,360) | 12.288 MHz |

### MS2131 Pin 73 (`SPDIFOUT`) Enable Sequence

1. Clear `RX_ASAO_CTRL` (`0xE260[10:1]`, mask `0x000007FE`) to unmask S/PDIF (`[4:1]`) and I2S (`[10:5]`).
2. Keep channel map `0xD097..0xD09A` at reset (`10 32 54 76`). Set `0xD0AB = 0x03`, `0xD0AC = 0x00`, `0xD0AA = 0x01`, `0xD09B = 0xFF`, `0xD0A8 = 0x30`, `0xD0A9 = 0x20`, `0xD0A7[7:4] = 0xB`.
3. Assert reset and power on: `0xF00C &= ~0x20`, `0xF004 |= 0x20`, `0xF005 |= 0x10`, `0xF015 &= ~0x14`.
4. Move `REG_ASP_CTRL` (`0xD090`) from reset `0x01` to `0x02` (`|= 0x02`, then `&= ~0x01`).
5. Write `0xD091..0xD093` and `REG_ASP_FORMAT` (`0xD096`: `0x11` 16-bit 2ch MS2131, `0x21` 24-bit 2ch MS2131S), release reset (`0xF00C |= 0x20`), enable output (`0xD09C |= 0x08`).
6. Clear `REG_PIN_MUX` (`0xF01F`) bits `[6:5]` while keeping bit 4 (`0x10`, SPI mux) set, and clear `0xF01D[3:0]` from `0x2` to `0x0`.

`audio_spdif_i2s_disable()` reverses `0xD090`/`0xD09C`/`0xD0AA` when `MS_HAS_EXT_CODEC=0`. On both MS2131 and MS2131S (`MS_HAS_EXT_CODEC=1`), ASP stays running for CJC8988 I2S clocks (`REG_ASP_FORMAT` = `0x11` 16-bit 2ch on MS2131, `0x21` 24-bit 2ch on MS2131S) and only `0xF01D[3:0]` returns to `0x2`. When `MS_HAS_EXT_CODEC=1`, `audio_init()` and `hdmi_rx_audio_config()` also keep ASP active unconditionally regardless of `spdif_out_mode`.

## External CJC8988 Analog Codec (MS2131 and MS2131S)

Enabled when `MS_HAS_EXT_CODEC=1` (`MS_CAP_EXT_CODEC = 0x04`): CJC8988 (WM8988-compatible) at 7-bit I2C `0x1A` (write `0x34`) for 3.5 mm mic ADC + headphone DAC (MS2131S also pairs with an ES7240 line-in ADC on `I2SIN_SD1`).

- **Shared GPIO lines**: `SDA` = `P2.3` (`SDA_IN`) / `P3.3` (open-drain), `SCL` = `P2.4` (`SCL_IN`) / `P3.4` (open-drain, up to 8 clock-stretch polls on MS2131S), shared with SPI bus pins. Mic jack detect differs by chip: MS2131S polls `P0.6` (LQFP-100 pin 56, active-low, 20-poll debounce), while non-S MS2131 MUST never access `P0` (`0x80`, pin 56 is `DVSS_6` GND) and instead polls `P2.1` (pull-up via `P3_CFG[1] = 1`, active-high, 20-poll debounce) only after `0x34` ACKs.
- **Bus arbitration and retry**: `audio_codec_init()` runs after `spi_init()` (so SPI CS# `P2.2` is high), sets `codec_i2c_busy = 1` (blocking HID SPI / `P2` / `PIN_MUX` writes and deferring main-loop NVS flash ops), saves `REG_PIN_MUX`, clears `0xF01F` bits 7 and 4 (`&= ~0x90`), and runs `i2c_bus_clear()` (START, 9 SCL clocks with SDA high, START, STOP). Because CJC8988 POR can lag cold USB plug-in, `audio_codec_poll()` retries `R15` up to 4 times at 500 ms intervals until ACK, then stops permanently if absent.
- **Non-S MS2131 (`codec_v2.c`, `MS_AUDIO_MIXER_CAPABLE=0`)**:
  - Leaves `MS_CAP2_AUDIO_MIXER = 0` (V2 lacks `0xD280..0xD2A7` and HID `0xA0 0x07/0x08` mixer commands). `aud_v2_init_seq` keeps `REG_UNIT_OFF[4] = 0` and `0xF0A6[0] = 1` at boot so codec-less V2 boards run unchanged until `0x34` ACKs `R15`.
  - On ACK, runs compact fixed-level bring-up (9-bit `(reg << 1) | b8` format): `R15` reset, `delay_units(250)`, muted PGAs/DAC/outputs/ADCs, `R7 = 0x0A` (24-bit I2S slave), `R8 = 0x00` (256fs), `R34..R37` DAC mixers, `R25 = 0x0C0` (`2x50k VMID + VREF`, AIN/ADC off), `R26 = 0x1F8` (DAC + LOUT1/ROUT1 + LOUT2/ROUT2 on), VMID settle `delay_units(50)`, unmutes `R10/R11 = 0xFE`, `R5 = 0x00`, and `R2/R3/R40/R41 = 0xEE` (`-11 dB` with `ZC=1`), then sets V2 codec routing (`REG_UNIT_OFF &= ~0x10`, `0xF0A4 = 0x00`, `0xF0A6 &= ~0x01`, `0xF0A2 = 0x08`, `0xF0A3 = 0xFF`).
  - Dynamic `P2.1` mic jack routing (only when `codec_inited != 0`): when `P2.1 == 1` for 20 polls, sets `R25 = 0xFC`, unmutes `R0/R1 = 0x23` and `R21/R22 = 0xC3`, and sets `0xF0A2 = 0x09` (HDMI + I2S mic sum). When `P2.1 == 0` (including boards where `P2.1` is tied low as an HDCP strap), sets `0xF0A2 = 0x08` and mutes `R0/R1 = 0xA3`, `R21/R22 = 0x00`, and `R25 = 0xC0`.
- **MS2131S (`codec_cjc8988.c`, `MS_AUDIO_MIXER_CAPABLE=1`)**:
  1. `audio_codec_hw_init()` (called from `audio_init()`) enables ASP (`0xD090 = 0x02`, `0xD096 = 0x21`), sets `0xD28E = 0x21` (`MUX4 = 1` MIX2 -> USB, `MUX5 = 0` HDMI RX -> DAC), and clears `0xD2A1[2]`.
  2. Sends 30-pair `cjc8988_init_table` (`byte0[7:1]` = reg, `byte0[0]` = bit 8): SW reset `R15` (aborts on NACK, else `delay_units(250)`), muted PGA/LOUT1/DAC/ADC/LOUT2 (`R0..R3`, `R10..R11`, `R21..R22`, `R40..R41`), zero-cross timeout (`R23 = 0x01`), 24-bit I2S slave (`R7 = 0x0A`), 256fs (`R8 = 0x00`), DAC mixers (`R34..R37`), power-up (`R25 = 0x0C0` 2x50k VMID + VREF with AIN/ADC off while mic idle, `R26 = 0x1E0` DAC + LOUT1/ROUT1 only), waits for VMID settle, programs digital DAC near 0 dB (`R10/R11 = 0xFE`), and ramps analog `LOUT1V/ROUT1V` (`R2/R3`, `ZC=1`) from `-73 dB` (`0x30`) to `-11 dB` (`0x6E`). Runtime `hp_vol` (`1..255`) splits attenuation across analog `R2/R3` (`0..-73 dB`, capped at `0 dB`) first and keeps digital `R10/R11` at `0.0/-0.5 dB` for `hp_vol >= 108`. Mic `AINL/R` + `ADCL/R` (`R25 = 0x0FC`) power on only when `mic_plugged != 0` or `capture` is `mic`/`mix` (and unmuted).
  3. Dynamic mic jack routing (`audio_codec_poll()`, 2ch UAC only): unplugged (Route 6) sets `MUX2 = SD1`, `MUX4 = MIX2`, `MIX1 = PASS_A` (`0xD284 = 0x08`), `MIX2 = SUM` (`0xD286 = 0x09`). Mic plugged (`P0.6 == 0` for 20 polls, Route 11) adds `MUX3 = SD0` (mic ADC), `MIX1 = SUM` (`0xD284 = 0x09`), `MIX2 = SUM` (`0xD286 = 0x09`), and sets `REG_SYS_F00D[5]`. 6ch UAC always forces `MUX4 = 2` (HDMI RX direct).
  4. **NVS mixer persistence**: `mixer_state` (capture/monitor routing, balance, mic gain/mute, ADC/HP vol/mute) is volatile in RAM by default. `ms213xtool mixer save` / `ms213xtool config save` (`0xA0 0x0B`) persists it alongside policy config in 2-sector SPI NVS (`NVS_F_MIXER`), `nvs_boot_load()` restores it at boot before `audio_hw_init()`/`audio_codec_init()`, and `ms213xtool config reset-saved` clears NVS and restores `MIXER_DEF_*` defaults.
