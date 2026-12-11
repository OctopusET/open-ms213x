# Audio Pipeline, ACR, ASRC, Mixer, UAC, SPDIF, and CJC8988

Hardware and firmware reference for HDMI RX Audio Clock Regeneration (ACR),
AUPLL clocking, the Audio Serial Port (SPDIF/I2S), V2 vs V3 ASRC/mixer routing,
UAC 1.0 USB capture (including S-series 6-channel 5.1 PCM), and external
CJC8988 analog codec control.

Relevant firmware and host sources:
- `firmware/src/audio.c` (ACR rate recovery, AUPLL, ASRC/mixer, SPDIF/I2S, CJC8988)
- `firmware/src/uac.c` (ISR-resident UAC 1.0 class requests and alt-setting control)
- `firmware/src/hdmi_rx.c` (ACR/AFIFO interrupts and high-rate FIFO wedge recovery)
- `firmware/src/usb_desc.c` (UAC 1.0 descriptors for V2 2ch and V3 2ch/6ch)
- `host/crates/ms213x-proto/src/audio.rs` (ACR, Audio InfoFrame, and UAC decoders)

## Audio Architecture and Signal Flow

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
                         |      -> Pin 73 SPDIFOUT / I2S Out
                         |
                         +--> HDMI TX Audio Shell (0xFB30..0xFB35, MS2131)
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

Architectural note on S-series mixing:
- `MIX1` accepts only `ASRC2` and `ASRC3` (`ASRC1` feeds only channel conversion
  and HDMI TX selector input 0).
- `MIX2` feeds only `MUX4` (USB capture and `MIX3`). External I2S/mic inputs
  cannot be mixed into HDMI TX loop-out; HDMI TX audio is a 3-way selector
  (`0xD28E[5:4]`: `0` ASRC1, `1` ASRC2, `2` HDMI RX).
- Because `MIX2` is a 2-channel mixer, 6-channel (5.1) UAC capture MUST bypass
  `MIX2` by routing `MUX4 = 2` (`0xD28E[1:0] = 2`, HDMI RX direct) and setting
  `0xD2A2 = 0xD2A4 = 0xD2A6 = 0x00`.

## HDMI RX ACR Recovery and Rate Snapping

HDMI audio sample rate is recovered from the DWC HDMI RX 20-bit ACR registers
`REG_PDEC_ACR_CTS` (`0xE390`) and `REG_PDEC_ACR_N` (`0xE394`) together with the
raw TMDS clock `locked_tmds` (in 10 kHz units, never divided for deep color):

```text
fs_100hz = (((tmds_10khz * 100) >> 7) * N) / CTS
```

`hdmi_rx_audio_config()` snaps `fs_100hz` to one of seven standard IEC 60958-3
sampling frequencies:

| Measured `fs_100hz` Range | Snapped Rate | `iec958_fs_code` |
|---|---|---|
| `< 376` | 32,000 Hz | `0x03` |
| `376..459` | 44,100 Hz | `0x00` |
| `460..621` | 48,000 Hz | `0x02` |
| `622..918` | 88,200 Hz | `0x08` |
| `919..1242` | 96,000 Hz | `0x0A` |
| `1243..1838` | 176,400 Hz | `0x0C` |
| `>= 1839` | 192,000 Hz | `0x0E` |

### ACR Errata and Workarounds

Three silicon behaviors in the DWC HDMI RX audio path require explicit firmware
handling:

1. **Stale latched ACR across silence**: `PDEC_ACR_N` and `PDEC_ACR_CTS` remain
   latched after HDMI audio stops and even across video mode changes while
   `REG_PDEC_AUD_STS` (`0xE364`) bit 7 drops to 0 and `REG_AUD_FIFO_STS`
   (`0xE27C[4:0]`) drops to 0.
   - `hdmi_rx_audio_config()` gates ACR validity on
     `(PDEC_AUD_STS & 0x80) != 0 || (AUD_FIFO_STS & 0x1F) != 0`.
   - When invalid, firmware configures the fallback 48 MHz AUPLL rate
     (`AUDIO_RATE_FALLBACK = 4800`) while keeping `locked_audio_fs_100hz = 0` so
     the first real audio packet always triggers a clean reconfiguration.
2. **ACR CTS jitter hysteresis (+/-2%)**: Minor +/-1..2 count CTS drift raises
   `ACR_CTS_CHG_ISTS` (`REG_PDEC_ISTS[22]`). Reprogramming AUPLL and resetting
   the RX audio FIFO on every CTS tick causes audible clicks.
   - When only `ACR_CTS_CHG_ISTS` fires (`ACR_N_CHG_ISTS` clear),
     `acr_within_hysteresis()` suppresses reconfiguration whenever the newly
     computed `aud_fs_100hz` is within +/-2% (`ref / 50`) of
     `locked_audio_fs_100hz`, leaving the anchor unshifted.
   - Even when ACR reconfiguration is suppressed, `rx_step_locked()` still polls
     `REG_AFIFO_ISTS` (`0xEFB0`, error bits `0x18`) and pulses
     `hdmi_rx_audio_fifo_reset()` if the FIFO overflows or underflows.
3. **High-rate (88.2 to 192 kHz) RX audio FIFO wedge (`0xE27C == 0x1D`)**: At
   higher HDMI PCM sample rates (88.2, 96, 176.4, 192 kHz), `REG_AUD_FIFO_STS`
   (`0xE27C[4:0]`) can latch `0x1D` (zero fill, permanently wedged) even while
   video stays locked and ACR registers are valid.
   - `rx_afifo_wedge_poll()` in `firmware/src/hdmi_rx.c` watches for
     `(REG_AUD_FIFO_STS & 0x1F) == 0x1D` persisting for 5 ticks (50 ms) with
     valid signal (and valid ACR when UAC is idle).
   - Recovery performs a non-disruptive PHY CDR kick without dropping video:
     write `PHY_MAIN_FSM_OVERRIDE2` (`0x08`) = `0x0020`, rewrite the active EQ
     preset across channels 0..2 (`0x31`, `0x51`, `0x71`), clear
     `REG_AFIFO_ICLR` (`0x18`), and pulse `hdmi_rx_audio_fifo_reset(1 -> 0)`
     (holding `AUD_FIFO_CTRL[0] = 1` and `REG_AUPLL_F0_LATCH[0] = 0` for
     `delay_units(100)`), followed by a 100-tick (1 s) cooldown.

## AUPLL Clock Generator (`0xFC00..0xFC3B`)

Both V2 and V3 share the audio clock generator and AUPLL at `0xFC00..0xFC3B`:

| Register | Name | Purpose |
|---|---|---|
| `0xFC00` | `REG_AUPLL_FC00` | `[7:4]` `burst_sel` (`1`, `3`, or `6`); `[2:0]` hold/reset (`0x07` held, `0x00` run) |
| `0xFC01` | `REG_AUPLL_FC01` | Bit 1 run enable (`0x02`); **bit 4 MUST stay 0** (live value `0x06`) |
| `0xFC03` | `REG_AUPLL_FC03` | `0x20` |
| `0xFC05` | `REG_AUPLL_FC05` | `fifo_sel` (`4`, `5`, or `6`) |
| `0xFC07` | `REG_AUPLL_FC07` | S-series clears bit 5 (`0x20`) during divider programming |
| `0xFC08` | `REG_AUPLL_FC08` | Low byte of `pkt_size` (`0x40`, `0x80`, or `0x100` -> `0x00`) |
| `0xFC0F` | `REG_AUPLL_FC0F` | `0x00` |
| `0xFC10` | `REG_AUPLL_FC10` | `0x01` commit strobe |
| `0xFC16` | `REG_AUPLL_LOCK` | Read-only lock status (`0x07` locked; watchdog checks `(val & 0x03) == 0x03`) |
| `0xFC21..0xFC23` | `REG_AUPLL_CFG_COEF`, `UPD_TIMER` | Loop filter coefficient (`0x0A`) and update timer (`0x0300`) |
| `0xFC3B` | `REG_AUPLL_F0_LATCH` | Bit 0 tracks `!fifo_reset` (`0` held in reset, `1` active) |

Key AUPLL rules and bugs fixed in `audio_clk_div_config()`:
- **Never set `0xFC01[4]`**: Setting bit 4 unlocks the AUPLL (`0xFC16` drops to
  `0x01`) and breaks both RX audio FIFO clocking and HDMI TX audio CTS. Always
  clear `0xFC01 &= ~0x50` and keep `0xFC01 = 0x06` live.
- **16-bit quotient and bounded `pkt_size`**: `rate = (aud_fs_100hz * 256) / 100`
  (256*fs in 10 kHz units, valid 400..34000). `n16 = 200000 / rate` is kept
  16-bit so `400 <= rate <= 781` never wraps modulo 256, and `pkt_size` is
  clamped at `<= 0x100` (`burst_sel = 6`) so `n = 0x80, wide = 0` never leaves
  `burst_sel` uninitialized.
- **Preserving `REG_EDID_GATE[7]`**: `hdmi_rx_audio_config()` writes
  `REG_EDID_GATE[4]` (`0xF062[4] = !wide`) using read-modify-write so bit 7
  (EDID RAM access gate) is never disturbed.
- **Lock watchdog**: `audio_watchdog_poll()` checks `(XBYTE[0xFC16] & 0x03) == 0x03`.
  After 50 consecutive unlocked polls, it pulses `REG_RX_SYS_F063[4]` low then
  high to relock the AUPLL.

## V2 vs V3 ASRC, Mixer, and UAC Registers

### Non-S (V2) Mixer (`0xF0A0..0xF0A6`) and Clock Block (`0xF0B0..0xF0B8`)

- `audio_init()` programs `0xF0B1..0xF0B8` with FIFO watermarks (`0xF0B4 = 0xFF`,
  `0xF0B5 = 0x1F` [1/8], `0xF0B6 = 0xDF` [7/8], `0xF0B8 = 0x1F`) and
  `REG_AUD_CTRL` (`0xF0B0 = 0x05`, active + muted until UAC starts).
- Mixer `0xF0A0..0xF0A6` routes HDMI RX directly to USB capture (`MIX1 = 0x09 0x80`,
  `MIX2 = 0x08 0xFF`, `MIX3 = 0x08 0x00`, `0xF0A6 |= 0x01`) with no external
  codec required.
- Fixed 48 kHz rate triplet `0x40, 0x71, 0x02` is written to `0xF084..0xF086`,
  and `audio_rate_publish()` mirrors the active HDMI input rate and 192 kHz
  reference to `0xF841..0xF847`.

### S-Series (V3) ASRC/Mixer (`0xD280..0xD2A7`) and Rate Triplets

- V3 duplicates the 3-byte UAC sample-rate triplet across `0xF025..0xF027` and
  `0xF084..0xF086` while bracketing the update with `REG_SYS_F00D[2] = 0 -> 1`:

| UAC Sample Rate | Triplet (`0xF025..27` & `0xF084..86`) | Extra Flag |
|---|---|---|
| 48 kHz | `0x40, 0x71, 0x02` | None |
| 96 kHz | `0x80, 0x71, 0x02` | None |
| 192 kHz | `0xFF, 0x6F, 0x02` | `REG_AUD_PLL_F00A |= 0x02` |

- `REG_AUD_CTRL` (`0xF0B0`) bitfields on V3:
  - Bit 0 (`0x01`): UAC audio active
  - Bit 2 (`0x04`): hardware mute (driven by `audio_mute_update()` and mirrored
    to `REG_UAC_MUTE` `0xD09D`)
  - Bit 3 (`0x08`): S-series stream enable
  - Bit 4 (`0x10`): 24-bit PCM (`0` = 16-bit, `1` = 24-bit)
  - Bit 6 (`0x40`): 6-channel PCM (`0` = 2ch, `1` = 6ch)
  - Bits 6 and 4 are independent on S-series silicon: combining them
    (`0xF0B0 = 0x59` with `MPS = 864 B = 0x0360`, `S24_3LE`) streams glitch-free
    48 kHz / 24-bit / 6ch PCM with full 24-bit dynamic range (verified on
    MS2131S silicon), while stock and release descriptors expose 16-bit 576 B
    for broad UAC 1.0 host compatibility.
- 6-channel hardware crossbar (`REG_AUD_CLK_F0B9..F0BB`, `0xF0B9..0xF0BB`):
  - Verified on MS2131S silicon: each byte maps two UAC output slots from HDMI
    RX input channels `0..5` (low nibble `[3:0]` = even slot, high nibble
    `[7:4]` = odd slot: `0xF0B9` = slots 1/0, `0xF0BA` = slots 3/2, `0xF0BB` =
    slots 5/4).
  - Silicon reset default `0x10, 0x32, 0x54` passes HDMI channels through in
    CEA-861 order (`FL, FR, LFE, FC, BL, BR`). `open-ms213x` sets
    `0xF0BA = 0x23` (`10 23 54`) by default in `audio_init()`, swapping slots 2
    and 3 in hardware into native SMPTE 5.1 order (`FL, FR, FC, LFE, BL, BR`)
    matching `wChannelConfig = 0x003F` with zero crosstalk (2ch UAC uses only
    slots 0..1 via `0xF0B9 = 0x10`, so stereo is unaffected).
- Channel packing / mixer coefficients (`0xD2A2`, `0xD2A4`, `0xD2A6`):
  - `0x09` for 2-channel modes (stereo).
  - `0x00` for 6-channel passthrough mode.
- On MS2130S (no HDMI TX, no external codec), `audio_init()` only routes
  `0xD28E[1:0] = 2` (HDMI RX direct) and does not touch `0xD090..0xD0AC` or
  ASRC/mixer registers.

## UAC 1.0 USB Audio Capture and S-Series 6-Channel (5.1) Mode

All targets expose a UAC 1.0 AudioControl interface (IF 2) and AudioStreaming
interface (IF 3) using asynchronous Isochronous IN endpoint EP5 (`0x82`) and
topology `IT(1, 0x0602 Digital Audio) -> FU(2, Master Mute only) -> OT(3, 0x0101 USB Streaming)`.

| Target / Build | IF 3 Alt Settings (EP `0x82`, 1 ms interval) | Packet Size | `REG_AUD_CTRL` (`0xF0B0`) | `0xD2A2/A4/A6` | `0xD28E[1:0]` (`MUX4`) |
|---|---|---|---|---|---|
| MS2130 / MS2131 (V2) | Alt 1: 48 kHz, 16-bit, 2ch | 192 B | `0x01` (unmuted) | -- | -- |
| MS2130S / MS2131S (default) | Alt 1: 96 kHz, 24-bit, 2ch | 576 B | `0x19` | `0x09` | `1` (MS2131S) / `2` (MS2130S) |
| MS2130S / MS2131S (default) | Alt 2: 48 kHz, 16-bit, 2ch | 192 B | `0x09` | `0x09` | `1` (MS2131S) / `2` (MS2130S) |
| MS2130S / MS2131S (default) | Alt 3: 48 kHz, 16-bit, 6ch (5.1) | 576 B | `0x49` | `0x00` | `2` (HDMI RX direct) |
| S-series `-Duac_6ch=true` | 6ch-only UAC Alt 1 (composite UVC+UAC+HID): 48 kHz, 16-bit, 6ch (5.1) | 576 B | `0x49` | `0x00` | `2` (HDMI RX direct) |

### S-Series 6-Channel (5.1) Channel Order, Windows WASAPI/OBS, and Linux Notes

- **Composite UVC+UAC+HID stays active**: Building with `-Duac_6ch=true`
  (`ms2130s-6ch.bin`, `ms2131s-6ch.bin`) trims only the two stereo UAC alt
  settings from IF 3 so IF 3 exposes `Alt 0` (idle) and `Alt 1` (48 kHz,
  16-bit, 6ch), paired with a 6-channel LPCM (`0x0D`) + 5.1 (`0x0F`) fallback
  EDID. Full UVC video capture (IF 0..1) and HID control (IF 4) remain active.
- **Native SMPTE 5.1 channel slot order (`0xF0BA = 0x23`)**: HDMI RX delivers
  6-channel 48 kHz 16-bit PCM (576 bytes per 1 ms frame, `MUX4 = 2`) in
  CEA-861 / HDMI speaker-allocation `0x0F` slot order (`FL, FR, LFE, FC, BL, BR`).
  Because `open-ms213x` programs the S-series hardware crossbar to
  `0xF0B9..0xF0BB = 10 23 54` (`0xF0BA = 0x23`) by default, UAC slots 2 and 3
  are swapped in hardware into native SMPTE 5.1 / Windows WAVEFORMATEXTENSIBLE
  order matching `wChannelConfig = 0x003F`:
  ```text
  Slot 0: FL   (Front Left)
  Slot 1: FR   (Front Right)
  Slot 2: FC   (Front Center)
  Slot 3: LFE  (Low Frequency Effects / Subwoofer)
  Slot 4: BL   (Back/Surround Left)
  Slot 5: BR   (Back/Surround Right)
  ```
  No software `ffmpeg pan` channel swap is needed on `open-ms213x`. To restore
  raw CEA-861 (`LFE`/`FC`) slot order at runtime if a pipeline expects it,
  write `ms213x write --apply xdata 0xF0BA 0x32`.
- **Windows `usbaudio.sys` cache and USB power cycle**:
  - On default 3-alt S-series builds (Alt 1 = 96 kHz 2ch, Alt 2 = 48 kHz 2ch,
    Alt 3 = 48 kHz 6ch), Windows `usbaudio.sys` latches Alt 1 and cannot easily
    switch to the 6-channel alt. Use `-Duac_6ch=true` (`ms2130s-6ch.bin` /
    `ms2131s-6ch.bin`) on Windows.
  - Because Windows caches audio endpoint formats by USB device instance ID
    (`VID/PID/Serial`), `MS_UAC_6CH=1` automatically bumps `bcdDevice`
    (`0x3101` SS / `0x2101` HS vs `0x3100`/`0x2100`) and increments the last
    ASCII digit of the USB serial modulo 10 (both the 16-digit SPI flash serial
    at `0x018040` and `STR_SERIAL_FALLBACK` `"20210623" -> "20210624"`, skipped
    when `cfg_live.serial_override` is explicitly set) so Windows creates a
    fresh 6ch endpoint instead of reusing a cached 2ch endpoint.
  - Perform a full USB replug/power cycle (or S-series `ms213x flash --reboot`
    cold reset) after flashing so Windows re-enumerates the updated descriptors.
    If you pass an explicit `ms213x patch --serial` that matches a previous 2ch
    install, uninstall the audio device in Device Manager or pick a new serial.
- **Windows WASAPI and OBS Studio 5.1 setup**:
  - Avoid DirectShow (`dshow`) for 5.1 capture: Windows `dshow` forces stereo
    (2ch) audio even when the USB endpoint is 6ch. Use WASAPI instead.
  - In Windows Sound settings (Recording -> capture card -> Advanced), confirm
    the format is set to 6 channel, 16-bit, 48000 Hz.
  - In OBS Studio: set **Settings -> Audio -> Channels** to **5.1**, disable
    audio capture inside the UVC **Video Capture Device** source (do not use its
    embedded DirectShow audio), and add a separate **Audio Input Capture
    (WASAPI)** source pointing to `USB3 Digital Audio` (or `USB2 Digital Audio`).
- **Linux Alt 3 and runtime `ms213x edid` upload**:
  - On Linux ALSA/PipeWire, default 3-alt S-series images (`ms2130s.bin`,
    `ms2131s.bin`) already expose 6ch on IF 3 Alt 3 (`arecord -D hw:CARD=...,DEV=0
    -f S16_LE -r 48000 -c 6`), so flashing `-6ch` is not required for 6ch USB
    streaming.
  - However, non-`-6ch` fallback EDIDs advertise only 2ch LPCM (`0x09` + SADB
    `0x01`), so HDMI sources will output stereo until you upload a 6ch LPCM /
    5.1 EDID at runtime via `ms213x edid upload <6ch.edid>` (volatile; reverts
    on power cycle) or flash a `-6ch` image.

## Audio Serial Port (`0xD090..0xD0AC`) and Verified MS2131 Pin 73 SPDIF

The Audio Serial Port (ASP) at `0xD090..0xD0AC` drives digital SPDIFOUT (pin 73
on LQFP-100 MS2131 and MS2131S) and I2S Out. It is enabled at compile time with
`-Dspdif=true` (`MS_ENABLE_SPDIF_I2S_OUT=1`, `MS_CAP_SPDIF_OUT = 0x02`) and
toggled at runtime via `MSCF` key 5 (`spdif_out_mode`).

### Corrected 7-Rate ASP Clock Table

`audio_spdif_i2s_apply()` in `firmware/src/audio.c` programs `REG_ASP_MCLK_BY_800`
(`0xD091..0xD092`, LE16 = MCLK / 800) and `REG_ASP_MCLK_RATIO` (`0xD093`) across
all 7 IEC 60958 rates, fixing the 400 Hz rounding typo present in legacy
44.1 kHz tables (true 45.1584 MHz / 4 -> 11.2896 MHz / 800 = `0x3720`):

| Rate | `iec958_fs_code` | `REG_ASP_MCLK_RATIO` (`0xD093`) | `REG_ASP_MCLK_BY_800` (`0xD091..92`) | Effective MCLK |
|---|---|---|---|---|
| 32 kHz | `0x03` | `0x21` (256fs x2) | `0x5000` (20,480) | 16.384 MHz |
| 44.1 kHz | `0x00` | `0x20` (256fs) | `0x3720` (14,112) | 11.2896 MHz |
| 48 kHz | `0x02` | `0x20` (256fs) | `0x3C00` (15,360) | 12.288 MHz |
| 88.2 kHz | `0x08` | `0x10` (128fs) | `0x3720` (14,112) | 11.2896 MHz |
| 96 kHz | `0x0A` | `0x10` (128fs) | `0x3C00` (15,360) | 12.288 MHz |
| 176.4 kHz | `0x0C` | `0x00` (64fs) | `0x3720` (14,112) | 11.2896 MHz |
| 192 kHz | `0x0E` | `0x00` (64fs) | `0x3C00` (15,360) | 12.288 MHz |

### Verified MS2131 Pin 73 (`SPDIFOUT`) Enable Sequence

Verified on MS2131 silicon (`audio_spdif_i2s_apply()` in `firmware/src/audio.c`):

1. Clear `REG_AUD_SAO_CTRL` (`0xE260[10:1]`, mask `0x000007FE`) so DWC HDMI RX
   keeps both S/PDIF (`[4:1]`) and I2S (`[10:5]`) serial outputs unmasked.
2. Program ASP static channel/interface registers (leave channel map
   `0xD097..0xD09A` at silicon reset `10 32 54 76`):
   `0xD0AB = 0x03`, `0xD0AC = 0x00`, `0xD0AA = 0x01`, `0xD09B = 0xFF`,
   `0xD0A8 = 0x30`, `0xD0A9 = 0x20`, `0xD0A7[7:4] = 0xB`.
3. Hold ASP reset and enable clocks/power:
   - `REG_SYS_F00C &= ~0x20` (assert ASP reset)
   - `REG_SYS_F004 |= 0x20` (enable ASP clock)
   - `REG_SYS_GATE |= 0x10` (ungate audio peripheral)
   - `REG_UNIT_OFF &= ~0x14` (power on units 4 and 2)
4. Switch `REG_ASP_CTRL` (`0xD090`) from silicon reset `0x01` to active `0x02`
   (`|= 0x02`, then `&= ~0x01`).
5. Write `REG_ASP_MCLK_BY_800` (`0xD091..0xD092`), `REG_ASP_MCLK_RATIO`
   (`0xD093`), and `REG_ASP_FORMAT` (`0xD096 = 0x11` 16-bit 2ch on MS2131,
   `0x21` 24-bit 2ch on MS2131S with CJC8988), then release
   ASP reset (`REG_SYS_F00C |= 0x20`) and enable output (`REG_ASP_D09C |= 0x08`).
6. Route pad mux and enable the pin 73 output driver:
   - `REG_PIN_MUX` (`0xF01F`): clear bits `[6:5]` (`~0x60`) while keeping bit 4
     (`0x10`) set so SPI flash remains muxed.
   - `REG_PAD_F01D` (`0xF01D[3:0]`): clear low nibble from `0x2` (pull-up /
     output disabled) to `0x0` (output enabled) when `spdif_out_mode` is on.

`audio_spdif_i2s_disable()` reverses the active state (`0xD090 = (val & ~0x02) | 0x01`,
`0xD09C &= ~0x08`, `0xD0AA = 0x00`) on builds without an external codec; on
MS2131S (`MS_HAS_EXT_CODEC=1`), ASP stays running to supply CJC8988 I2S clocks
and only `0xF01D[3:0]` is returned to `0x2`.

## External CJC8988 Analog Codec (MS2131S)

MS2131S boards commonly carry a CJC8988 (WM8988-compatible) I2S analog audio
codec at 7-bit I2C address `0x1A` (8-bit write address `0x34`) for 3.5 mm mic
input and headphone/line output, alongside an ES7240 line-in ADC on `I2SIN_SD1`.
`firmware/src/audio.c` includes the bit-banged I2C driver when
`MS_HAS_EXT_CODEC=1` (default on MS2131S; verified on live MS2131S hardware
across cold-boot I2C init, ES7240 line-in, CJC8988 mic ADC with `P0.6` jack
detect, and CJC8988 headphone DAC output).

### Bit-Banged I2C, `PIN_MUX` Guard, and Cold-Boot POR Retry

The codec I2C lines share GPIO port pins with SPI/alternate functions:
- `SDA`: `P2.3` (paired with `P3.3` output driver)
- `SCL`: `P2.4` (paired with `P3.4` output driver, with up to 8 polls of clock
  stretching support)
- Mic jack detect: `P0.6` (LQFP-100 pin 56, active low, debounced over 20 polls)

Initialization sequence in `audio_init()` and `audio_codec_init()`:
1. `audio_init()` brings up ASP (`0xD090 = 0x02`, `0xD096 = 0x21` 24-bit 2ch
   I2S) unconditionally, sets `0xD28E = 0x21` (`MUX4 = 1` MIX2 to USB IN,
   `MUX5 = 0` HDMI RX direct to headphone DAC), and clears `0xD2A1[2]`.
2. In `main()`, `audio_codec_init()` runs after `board_init_usb_pll()` and
   `spi_init()` so SPI flash CS# (`P2.2`) is actively driven high before
   toggling shared `P2.3`/`P2.4`.
3. `audio_codec_init()` saves `REG_PIN_MUX` (`0xF01F`), clears bits 7 and 4
   (`&= ~0x90`) to release `P2.3`/`P2.4` into GPIO mode, and runs
   `i2c_bus_clear()` (START, 9 SCL clocks with SDA high, START, STOP).
4. Write the 30-pair `cjc8988_init_table` (7-bit register address in
   `byte0[7:1]`, 9th data bit in `byte0[0]`): software reset `R15` (stopping
   immediately if `R15` NACKs, otherwise pausing `delay_units(250)`), input and
   output volumes (`R0..R3`, `R21..R22`, `R40..R41`), 24-bit I2S slave
   (`R7 = 0x0A`), 256fs normal sample rate (`R8 = 0x00`), DAC-only output mixers
   (`R34..R37`), and power-up (`R25 = 0x7C`, `R26 = 0xF8`).
5. If the codec ACKed, softly ramp DAC digital volume (`R10 = 0x15`,
   `R11 = 0x17`) up to `0xE8` in steps of `0x08` and mark `codec_inited = 1`.
6. Restore the saved `REG_PIN_MUX` value so SPI flash access resumes
   immediately.
7. Because CJC8988 power-on reset can lag cold USB plug-in (stock firmware waits
   500 ms before calling `codec_init()`), `audio_codec_poll()` retries
   `audio_codec_init()` up to 4 times at 500 ms intervals until the codec ACKs,
   then stops permanently on boards without a codec fitted.

### Dynamic Mic Jack Routing (`audio_codec_poll()`)

When running 2-channel UAC (`alt_aud != 3`, or `alt_aud == 0` in 6ch builds),
`audio_codec_poll()` switches the S-series mixer between two routes based on
debounced `P0.6`:
- **Unplugged (Route 6)**: `MUX2 = SD1` (line-in), `MUX4 = MIX2`, `MIX1 = PASS_A`
  (`0xD284 = 0x08`), `MIX2 = SUM` (`0xD286 = 0x09`).
- **Mic plugged (`P0.6 == 0` for 20 polls, Route 11)**: Adds `MUX3 = SD0`
  (CJC8988 mic ADC) with `MIX1 = SUM` (`0xD284 = 0x09`) and `MIX2 = SUM`
  (`0xD286 = 0x09`), asserting `REG_SYS_F00D[5]`.
- Switching to 6-channel UAC (Alt 3 or `-Duac_6ch=true`) always overrides
  `MUX4 = 2` (HDMI RX direct) so 5.1 channel mapping is never collapsed by the
  2-channel mixer.
