# Development, Live Debugging, and Verification

See [hardware.md](hardware.md) and [registers.md](registers.md) for silicon and register details.

## Toolchain and Layout

Build dependencies:
- SDCC 4.6.0 (`sdcc`, `sdas8051`, `sdld`, `sdobjcopy` + `lib/huge`)
- Meson >= 1.1, Ninja, Python 3 (stdlib only)
- Rust / Cargo (`host/Cargo.toml`) + Linux `libudev-dev` (not required with `-Dhost=disabled`)
- Optional: `edid-decode` (`v4l-utils`, used by static checks when present), `v4l2-ctl`, `v4l2-compliance`, `ffmpeg`, `arecord`, `alsabat`, `flashrom`, `uhubctl`

```text
libre213x/
  meson.build                  Top-level build (firmware + host + udev + tests)
  meson_options.txt            6 presets and single-image compose options
  firmware/
    src/                       8051 C/ASM modules (HOME, BANK0, BANK1)
      crt/crt_ms213x*.asm      DPTR-only startup (V2 flat / V3 banked SFR 0xFF)
    include/*.h                Chip/DWC3/policy headers
    data/                      Declarative JSON specs and no-signal.png splash
  host/
    Cargo.toml                 Single ms213xtool crate (proto, hid, chip, cli)
    src/                       Rust library + ms213xtool CLI binary
    udev/71-libre213x.rules    Linux udev rule for non-root USB/HID access
  tests/
    harness/                   8051 emulator, peripheral models, fwtool (publish = false)
    hw/                        Hardware verification runner (suite: tools)
    test_check_static.py       Unit tests for tools/check_static.py
  tools/
    mkimage.py                 Build-time 3C C3 V2/V3a/V3b packer + MSCF stamper
    check_static.py            Build-time binary, map, ISR, BSEG, and EDID auditor
    gen_fw_data.py             JSON-to-C header generator
  web/                         Static WebHID flasher, config, and patcher (libre213x.org)
  docs/                        Hardware, register, pipeline, and developer docs
```

## Build and Test Workflow

```sh
# Full build (host CLI + 6 firmware presets)
meson setup build && meson compile -C build && meson test -C build
cargo install --path host

# Subset of presets
meson setup build-fast -Dpresets=ms2131,ms2131s && meson compile -C build-fast && meson test -C build-fast

# Custom single image (see meson_options.txt)
meson setup build-custom -Dchip=ms2131s -Dxu=true -Dspdif=true \
  -Dnosig=hold_stream -Dsplash=path/to/splash.png -Dname=my-ms2131s
meson compile -C build-custom && meson test -C build-custom

# 6ch S-series image (16-bit: -Duac_6ch=true, 24-bit: -Duac_6ch_24bit=true)
meson setup build-6ch -Dchip=ms2131s -Duac_6ch=true && meson compile -C build-6ch && meson test -C build-6ch

# Firmware-only (no Rust/Cargo) / Host-only (no SDCC)
meson setup build-fw -Dhost=disabled && meson compile -C build-fw && meson test -C build-fw
meson setup build-host -Dfirmware=disabled && meson compile -C build-host && meson test -C build-host
cargo test --manifest-path host/Cargo.toml
cargo test --manifest-path tests/harness/Cargo.toml
```

Options in [meson_options.txt](../meson_options.txt): `-Dhost`, `-Dfirmware`, `-Dcargo_profile=release|debug`, `-Dcargo_offline=true` (`--frozen`), `-Dsdcc_lib_huge=<dir>`, `-Dinstall_firmware=true`, `-Dchip=ms2130|ms2131|ms2130s|ms2131s` with `-Dxu`, `-Dosd`, `-Dsplash=<file>`, `-Dspdif`, `-Duac_6ch`, `-Duac_6ch_24bit`, `-Duac_out`, `-Dnosig=colorbar|hold_stream|hud` (`hud` is V3-only and mutually exclusive with `-Dosd`/`-Dsplash`), `-Draw_bypass=0..3`, `-Dname=<basename>`.

### Built-In Presets (6 Images)

| Image | Chip | Layout | Features |
|---|---|---|---|
| `ms2130.bin` | MS2130 | V2 flat | YUY2/MJPEG, V2 HW aspect, UVC XU, runtime config/EDID/nosig, SPI UID, NVS, boot-loop guard |
| `ms2131.bin` | MS2131 | V2 flat | +HDMI TX, CJC8988, runtime SPDIF, UVC XU, SPI UID, NVS |
| `ms2130s.bin` | MS2130S | V3b (+OSD) | +NV12/RGB24, raster Q-table, UVC XU, V3b OSD splash, AV pattern gen, live OSD, NVS |
| `ms2131s.bin` | MS2131S | V3b (+OSD) | +HDMI TX, CJC8988, 48 MHz CPU, runtime SPDIF, UVC XU, V3b OSD splash, UAC OUT, mixer, AV pattern gen, live OSD, NVS |
| `ms2131s-6ch.bin` | MS2131S | V3b (+OSD) | 6ch (5.1) 16-bit UAC IN Alt 1 + 6ch EDID, UVC XU, V3b OSD splash, NVS |
| `ms2131s-hud.bin` | MS2131S | V3a | Live no-signal diagnostic HUD overlay (mutually exclusive with OSD), UVC XU, UAC OUT, NVS |

Custom combinations (such as `-Duac_6ch_24bit=true`, `-Dnosig=hold_stream`, `-Dspdif=true`, `-Draw_bypass=3`, or custom `-Dsplash=<file>`) are built with `-Dchip=<ms2130|ms2131|ms2130s|ms2131s>`.

### Selective Test Suites and Emulator Subcommands

`meson test` registers three suites (`host`, `firmware`, `tools`):

```sh
meson test -C build --suite host --suite tools
meson test -C build fw-static-ms2131s fw-m5-ms2131s
meson test -C build fw-m1-ms2131 fw-m2-ms2131 fw-m3-ms2131
meson test -C build fw-cfg-ms2131s fw-flash-ms2131s fw-codec-ms2131s
```

`ms213x-emu` (`build/ms213x-emu`) subcommands:
- `m1`: V2 boot, USB enum, HID, colorbar streaming, CRT guards
- `m2`: V2 HDMI RX, PHY IREG, EDID, telemetry, preemption
- `m3`: V2 MJPEG, scaler, UAC/ACR/AUPLL, HDMI TX/DDC
- `m4`: Cross-target stress (lock, format switches, zlen bursts, hotplug, loop EDID, 4-vector IRQ HID)
- `m5`: V3 banked, banking IRQ fault injection, negative Report-0 flash safety, 2-stage scaler, NV12/RGB24, 3-alt UAC, V3b OSD
- `cfg`: `MSCF` patching, `0xA0` config/NVS, raw bypass, UVC XU
- `flash`: USB reflashing, `0xFC` recovery, `P2.1` cold-boot, NVS rollover/power-cut
- `codec`: MS2131 (`--v2`, `P2.1`) and MS2131S (`P0.6`) CJC8988 bit-banged I2C + mic-jack debounce
- `xcheck-banked`: Cross-checks banked 8051 core against `ucsim_51` (`s51`)

## Segment Placement and Static Hygiene (`check_static.py`)

| Segment | Compiler Flags | Modules (`meson.build`) |
|---|---|---|
| `HOME` (startup / main) | `--model-large` (V2) / `--model-huge` (V3) | `crt_ms213x*.asm`, `main.c`, `board.c`, `reg_ops.c` |
| `HOME` (ISR-reachable) | `--nooverlay` (0 `OSEG`, `MS_NONBANKED`) | `irq.c`, `sfr_win.c`, `spi.c`, `dwc3.c`, `usb.c`, `usb_desc.c`, `cfg_blob.c`, `cfg.c`, `hid.c`, `uvc.c`, `uac.c`, `testgen_isr.c` & `testgen_isr_asm.asm` (V3) |
| `BANK0` (V3) / flat (V2) | V3: `--codeseg BANK0 --constseg BANK0_CONST` | `video_common.c`, `video_v2.c`/`video_v3.c`, `scaler_v2.c`/`scaler_v3.c`, `mjpeg.c`, `cfg_nvs.c`, plus `osd.c` (V3b) or `hud.c` (`-Dnosig=hud`), `edid_filter.c` (TX) |
| `BANK1` (V3) / flat (V2) | V3: `--codeseg BANK1 --constseg BANK1_CONST` | `hdmi_rx.c`, `edid.c` (`CONST` in `HOME`), `audio_common.c`, `audio_v2.c`/`audio_v3.c`, `codec_v2.c` (MS2131), plus `dwc3_init.c`, `testgen.c` & `testgen_asm.asm` (V3), `codec_cjc8988.c` (MS2131S), `hdmi_tx.c` (TX) |

Hard invariants enforced by [check_static.py](../tools/check_static.py) on every build:

1. **Zero warnings**: `--opt-code-size --norestartseqatomics --Werror`.
2. **Code/bank bounds**:
   - V2: `0 < code_len <= 0xFC00` and `code_len != 0x8000`.
   - V3: `HOME` + `GSINIT*` + `CSEG` + `CONST` + `XINIT` `<= 0x8000`, `BANK0` in `[0x08000, 0x0FFD0)` (48 B reserved for `B0:FFD0..FFFF` mirror of `C:7FD0..7FFF`), `BANK1` in `[0x18000, 0x20000)`, `.bin` exact size 98,356 B (V3a) or 116,736 B (V3b).
3. **RAM / bit / stack budgets**:
   - `s_XSEG + l_XSEG + l_XISEG <= 0x1F00`
   - `l_PSEG == 0`
   - `l_BSEG <= 16` bits (`l_BSEG_BYTES <= 2` B)
   - Free IRAM stack `0x100 - __start__stack >= 80` B
4. **Forbidden instructions and symbols**:
   - **0 `MOVX @Ri`** (`0xE2`, `0xE3`, `0xF2`, `0xF3`) across all code (protects `P2` SPI CS# / I2C).
   - V3: **0 reads** and **exactly 4 CRT writes** to write-only `SFR 0xFF`.
   - Forbidden in `.map`/`.asm`: `crtpagesfr`, `crtxinit`, `crtxclear`, `crtxstack`, `crtbank`, `__XPAGE`, `_gptrget`, `_gptrgetc`, `_gptrput`, `sdcc_atomic_exchange`, and `__reentrant`/`_bp`/`_spx` software-stack frames. Always qualify pointers (`__xdata`, `__code`, `__idata`).
5. **ISR hygiene**:
   - All 4 vectors (`0x0003` `_usb_isr`, `0x000B` `_timer0_isr`, `0x0013` `_int1_isr`, `0x001B` `_fps_lock_irq`) in `HOME`.
   - `_timer0_isr`, `_int1_isr`, `_fps_lock_irq`: 0 calls, 0 `OSEG`.
   - Everything reachable from `_usb_isr`: `HOME`-resident, 0 `OSEG`, 0 `__*` SDCC helpers, and 0 calls to NVS or 4 KiB flash write/erase functions (`_nvs_do_save`, `_nvs_do_reset`, `_spi_erase_4k_only`, etc.). Keep ISR code in `fw_isr_srcs` (`--nooverlay`, `MS_NONBANKED`).
6. **Explicit byte endianness**: Never cast byte buffers to `uint16_t *` or `uint32_t *`. Use `get_le16_x`, `put_le16_x`, and helpers from [ms213x.h](../firmware/include/ms213x.h).
7. **Checksums, caps, and EDID**: `_ms_cfg_default` CRC-16 matches, `MS_CAP_FLASH_SAVE` (`0x10`) is set in `cap_flags`, `_fallback_edid` passes `edid-decode --check` (0 warnings/failures), `3C C3` container sums roundtrip.

Inspecting linker memory usage:

```sh
cat build/ms2131.mem
rg '^(HOME|CSEG|CONST|XINIT|BANK0|BANK1|XSEG|XISEG|PSEG|BSEG|DSEG|ISEG|OSEG)\b' \
  build/ms2131s.map
```

## Live Debugging with `ms213xtool`

Install udev rules per [README.md](../README.md#usage). Multi-device selectors: `--port <PORT>`, `--path <DEV>`, `--index <N>`, `--vid <HEX>`, `--pid <HEX>`, `--serial <STR>`. Global `--json` emits JSON (`status -w --json` emits NDJSON). Exit codes: `0` ok, `1` device/op error, `2` usage, `3` no/ambiguous device.

### Telemetry and Register Peeking (`status`, `reg`)

```sh
ms213xtool list
ms213xtool doctor

# Device info + safe live telemetry (reads 64 B 0x1F20..0x1F5F mirror on open FW, static info on stock/recovery)
ms213xtool status
ms213xtool status -w 100 --json

# Full MMIO dump (refused during active capture unless --force, warns if -w < 200 ms on stock)
ms213xtool status --full
ms213xtool status --full --force -w 500

# Raw XDATA / IDATA / whitelisted SFR reads
ms213xtool reg read xdata 0xFF00 4      # CHIP_ID (A7/B7 13 0A or C7 13 0A)
ms213xtool reg read xdata 0xE0BC 4      # HDMI_STS (LE32)
ms213xtool reg read xdata 0xFC80 20     # V3 VEHC
ms213xtool reg read sfr 0xC7            # SPIM_CFG (0xD0 ready)
ms213xtool reg read sfr 0xFC            # V3 CPU_CLK_SFR (0=24MHz, 1=48MHz)
ms213xtool reg read idata 0x00 32
```

`ms213xtool reg write` is **dry-run by default**. Pass `--apply` to commit and `--mask <HEX>` for RMW. It rejects `idata` and non-writable SFRs (`0xFF`) unconditionally, and requires `--force` for `0xE000..0xEFFF`, clearing `PIN_MUX[4]` (`0xF01F`), `0x1FD0..0x1FFF`, `XRAM_REENUM_FLAG`, `0xDDFF = 0x5A`, `P2`/`P3`/`SPIM_*`, or recovery mode:

```sh
ms213xtool reg write xdata 0xF01D 0x00 --mask 0x0F          # dry-run preview
ms213xtool reg write xdata 0xF01D 0x00 --mask 0x0F --apply  # commit + readback
```

### Config (`0xA0` + SPI NVS), Live EDID, and Offline Patching

```sh
# Live RAM config (reverts on replug until `config save`, open firmware only)
ms213xtool config get
ms213xtool config set nosig_mode hold_stream
ms213xtool config set deinterlace bypass
ms213xtool config preset hsdaoh
ms213xtool config save
ms213xtool config reset-saved
ms213xtool mixer set capture mix
ms213xtool mixer save
ms213xtool pattern smpte
ms213xtool osd upload brb.png --dither
ms213xtool config diff
ms213xtool config export profile.toml
ms213xtool config import profile.toml
ms213xtool config reset

# Live EDID (stages 0x2100..0x21FF + 0xA0 0x05 + HPD pulse)
ms213xtool edid presets
ms213xtool edid read live_edid.bin && edid-decode --check live_edid.bin
ms213xtool edid write --preset 1080p60-2ch --hold-ms 200
ms213xtool edid write custom_edid.bin --hold-ms 200
ms213xtool edid pulse --hold-ms 250
ms213xtool edid restore

# Offline inspection and patching (zero USB access)
ms213xtool image inspect build/artifacts/ms2131s.bin --extract-edid fw_edid.bin
ms213xtool image patch build/artifacts/ms2131s.bin custom.bin \
  -s nosig_mode=hold_stream -s deinterlace=bypass --edid custom_edid.bin \
  --splash logo.png --splash-fit contain --splash-dither
```

## Backup, Flashing, and Recovery

```sh
# 1. Backup via recovery mode (preserves serials and OSD slots)
ms213xtool flash dump backup.bin --recovery
sha256sum backup.bin > backup.sha256

# 2. Dry-run + guarded flash (4 KiB sector erase + 100% SHA-256 readback)
ms213xtool flash write --dry-run --backup backup.bin --reboot
ms213xtool flash write --backup backup.bin --reboot build/artifacts/ms2131s.bin

# 3. Parked 345f:0001 / Mask ROM recovery (hold SPI pin 2 SO to GND on plug-in if bricked, then release)
ms213xtool flash write --in-recovery --no-backup-check --reboot backup.bin

# 4. External 3.3 V SPI programmer (disconnect USB completely first, never use 5 V logic)
flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -w backup.bin
flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -v backup.bin
```

## Linux Verification Commands

Discard >= 45 settling frames after `STREAMON` for color and range checks.

```sh
# USB enum & kernel log
lsusb -v -d 345f:2133 | rg 'bcdUSB|idVendor|idProduct|iProduct|iSerial|bEndpointAddress|wMaxPacketSize'
dmesg -T --level=err,warn | rg -i 'usb|xhci|uvcvideo|hid|snd-usb-audio|345f|534d' || true

# V4L2 compliance, cadence, raw YUYV signalstats, MJPEG decode
v4l2-ctl -d /dev/video0 --list-formats-ext
v4l2-compliance -d /dev/video0 -v -E
v4l2-compliance -d /dev/video0 -s 60 -E
v4l2-compliance -d /dev/video0 -f 30 -E
v4l2-ctl -d /dev/video0 --stream-mmap=4 --stream-count=600 --verbose --stream-show-delta-now
v4l2-ctl -d /dev/video0 --set-fmt-video=width=1920,height=1080,pixelformat=YUYV \
  --set-parm=60 --stream-mmap=4 --stream-skip=45 --stream-count=60 --stream-to=cap.yuyv
ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1920x1080 -r 60 -i cap.yuyv -vf signalstats -f null -
ffmpeg -v error -f v4l2 -input_format mjpeg -video_size 1920x1080 -framerate 60 \
  -i /dev/video0 -frames:v 120 -c:v copy cap.mjpeg && ffmpeg -v error -i cap.mjpeg -f null -

# EDID & DDC soak
edid-decode --check /sys/class/drm/card1-HDMI-A-1/edid
edid-decode -a /dev/i2c-X --i2c-test-reliability duration=60,sleep=50

# UAC / ALSA capture & loopback SNR/latency
arecord -l
arecord -D hw:CARD=MS213x,DEV=0 -f S16_LE  -r 48000 -c 2 -d 5 aud_48k_2ch.wav
arecord -D hw:CARD=MS213x,DEV=0 -f S24_3LE -r 96000 -c 2 -d 5 aud_96k_2ch.wav
arecord -D hw:CARD=MS213x,DEV=0 -f S16_LE  -r 48000 -c 6 -d 5 aud_48k_6ch.wav
alsabat -P plughw:HDMI,0 -C plughw:MS213x,0 -f dat -F 997 -n 3s -k 3.0 --snr-db=60
alsabat -P plughw:HDMI,0 -C plughw:MS213x,0 -f dat --roundtriplatency
```

## Failure-Signature Triage Table

| Failure Signature | Likely Root Cause | Check | Fix |
|---|---|---|---|
| `check_static` fails: `MOVX @Ri` or `l_PSEG != 0` | `__pdata` or stock SDCC `crtxinit` pulled in (toggles `P2` SPI/I2C) | Check `.map` for `PSEG` / `crtpagesfr` / `crtxinit` | Use `__xdata` only and keep `crt_ms213x*.rel` overriding startup |
| `check_static` fails: `_gptr*`, ISR `OSEG`, or `__*` helper | Unqualified pointer or missing `--nooverlay` / runtime math in `_usb_isr` | Grep `.asm` for reported function | Qualify pointers (`__xdata`/`__code`/`__idata`), add TU to `fw_isr_srcs`, avoid div/mul in ISRs |
| `check_static` fails on V3: `SFR 0xFF` or `BANK0 > 0x0FFD0` | C touched `0xFF`, or `BANK0` spilled into 48 B `B0:FFD0..FFFF` mirror | Inspect `BANK0` end in `.map` | Never touch `0xFF` in C and keep `BANK0 <= 0x0FFD0` |
| `check_static` fails: `free_stack < 80`, `l_BSEG > 16`, or `XRAM > 0x1F00` | Too many `DATA`/`IDATA`/`__bit`/`XSEG` symbols | Inspect `.mem` and `.map` | Move buffers to `static __xdata`, tables to `const __code`, flags to `uint8_t` bitmasks |
| No `/dev/hidraw*` in `345f:0001` recovery | `bNumEndpoints = 0` (`usbhid` skips hidraw) | `lsusb -d 345f:0001` | Normal. Install udev rules so `ms213xtool` uses raw USB EP0 |
| Stock MS2130S wedges on SPI read | Boots with `PIN_MUX=0x00`, `SPIM_CFG=0x10`, `P3.2=1` | Read `0xF01F`, `SFR 0xC7` | Power-cycle, then use `ms213xtool flash dump backup.bin --recovery` or `flashrom` |
| Frame drops on V2 during `ms213xtool status` | `--full` MMIO polling saturates 24 MHz CPU | Check if `--full` passed | Use default `ms213xtool status` (64 B `0x1F20..0x1F5F` mirror) |
| Colorbars / no HDMI lock | 5 V missing, HPD low, or EDID mismatch | Read `0xF024` (5 V), `0xE000` (HPD) | Check `0xF024 == 1`, pulse HPD (`ms213xtool edid pulse`), validate EDID |
| Frame 0 has `V4L2_BUF_FLAG_ERROR` | UVC header ERR bit set (`0xCC` vs `0x8C`) | `v4l2-ctl --verbose` | Verify `UVC_HDR_ACTIVE = 0x00008C0C` in `uvc.h` |
| Black screen after UVC format switch | `ISO_PKT_SIZE16 = 0x80` written after `ISO_CTL = 0x80` or stale `LINK_TRB` | Read `0xF120..2B` (V2) / `0xF720..2B` (V3) | Enforce stop order: `ENDTRANSFER` -> `ISO_PKT_SIZE16=0x80` -> `ISO_CTL=0x80` -> rewrite `LINK_TRB` |
| V3 NV12 stalls at 0 fps on no-signal | Window 0 left in dual-buffer (`0xF5BF = 0x07`) without live HDMI | Read `0xF5BF`, `0xF06F` | Switch to single-buffer (`0xF5BF = 0x00`, `0x23`/`0x80`) |
| V2 horizontal tearing on ultrawide | Post-Stage-A SDRAM write rate `(in_pclk * win_w) / src_w > 170` Mpx/s | Check `in_pixclk` and `0xF606` | Clamp `sc_win_w` below 170 Mpx/s (e.g. 1280 for 3440x1440@60) |
| Wrong width on 10/12 bpc deep color | Reading raw TMDS `0xE184` instead of `0xE198` (`HTIMING1_LL`), or `IREG 0x03[6:5]` unset | Compare `0xE184` vs `0xE198`, `0xE0BC[31:28]` | Use `0xE198`/`0xE19C` and scale `in_timing.pixclk` by `8 / bpc` |
| Washed-out blacks or -1 LSB chroma | V2 `0xF039[4]` Full/Limited mismatch or neutral VEHC active (`0x00`) | Read `0xF039`, `0xF6BE..BF` / `0xFC8E..8F` | Verify `0xF039` (`0xB4` Full vs `0xA4` Limited) and `0x11` VEHC bypass |
| MS2131 HDMI TX blank when UVC idle | V2 FracPLL powered off while UVC stopped | Read `0xFB02..07` | Call `fracpll_pulse_on()` after TX unmute in `hdmi_tx.c` |
| Silent HDMI audio at 88.2..192 kHz | RX audio FIFO wedge (`0xE27C == 0x1D`) or AUPLL unlock (`0xFC01[4] = 1`) | Read `0xE27C`, `0xE364`, `0xFC01`, `0xFC16` | Keep `0xFC01[4] = 0` (`0x06`), kick PHY CDR `0x08`/`0x31`/`0x51`/`0x71` + pulse `0xE240[0]` |
| 6ch UAC missing on Windows or FC/LFE swapped | `usbaudio.sys` latches Alt 1, `dshow` forces 2ch, stock silicon default `0xF0BA = 0x32` is CEA-861 (`LFE, FC`) | `arecord -l`, read `0xF0B0` (`0x49`/`0x59`), `0xF0B9..BB` (`10 23 54`), `0xD2A2..A6` (`00`) | Flash `-6ch` or `-6ch24` build and use WASAPI (`libre213x` sets `0xF0BA = 0x23` SMPTE 5.1 by default) |
| No SPDIF on MS2131 pin 73 | `0xF01D[3:0] != 0`, `PIN_MUX[6:5]` set, or `0xD090 == 0x01` | Read `0xD090`, `0xF015`, `0xF01D..1F`, `0xE260` | Enable `-Dspdif=true` (or `spdif_out_mode=1`) and verify `0xD090=0x02`, `0xF01D[3:0]=0`, `0xE260[10:1]=0` |
