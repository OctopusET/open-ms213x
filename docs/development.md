# Development, Live Debugging, and Verification

Developer guide for building, auditing, emulating, live-debugging, and testing
`open-ms213x` firmware and the `ms213x` host CLI.

For silicon architecture and register definitions, see
[hardware.md](hardware.md) and [registers.md](registers.md).

## Toolchain and Repository Layout

Required build dependencies:

- SDCC 4.6.0 (`sdcc`, `sdas8051`, `sdld`, `sdobjcopy` with `--model-huge`
  libraries under `lib/huge`)
- Meson >= 1.1 and Ninja
- Python 3 (stdlib only; drives firmware packing and static checks)
- Rust toolchain (`cargo`, workspace in `host/Cargo.toml`; only required when
  `-Dhost=enabled`/`auto` for the `ms213x` CLI and `ms213x-emu` tests)
- `edid-decode` (from `v4l-utils`, optional; used by static firmware checks when present)
- Linux `libudev-dev` (for `hidapi` / USB device discovery in the host CLI)

Optional hardware verification tools:

- `v4l2-ctl` and `v4l2-compliance` (`v4l-utils`)
- `ffmpeg` and `ffprobe`
- `arecord` and `alsabat` (`alsa-utils`)
- `flashrom` and `uhubctl` (external SPI recovery and hub power cycling)

```text
open-ms213x/
  meson.build                  Top-level orchestration (host + firmware + udev)
  meson_options.txt            17 presets and single-image feature options
  firmware/
    meson.build                SDCC flags, segment assignments, static/emu tests
    crt/crt_ms213x*.asm        DPTR-only startup (V2 flat / V3 banked SFR 0xFF)
    include/*.h                Chip registers (ms213x.h, dwc3.h), policy (cfg.h)
    src/*.c                    8051 firmware modules (HOME, BANK0, BANK1)
    assets/no-signal.png       Default V3b OSD splash artwork (260x77 4bpp)
    tools/mkimage.py           Pure-stdlib 3C C3 V2/V3/V3b container packer
    tools/check_static.py      Pure-stdlib static binary, map, ISR, and EDID auditor
  host/crates/
    ms213x-proto/              Wire protocol, register constants, MSCF/container/EDID
    ms213x-hid/                hidapi and raw nusb EP0 transport + safety guards
    ms213x-chip/               High-level device probe, status, dump, guarded flasher
    ms213x/                    User CLI binary (ms213x)
    ms213x-fwtool/             3C C3 container packer (mkimage) + static auditor
    ms213x-emu/                8051 CPU + peripheral emulator & regression suites
  udev/71-macrosilicon-ms213x.rules
  docs/*.md
```

## Build and Test Workflow

### Full Build (Host CLI + All 17 Firmware Presets)

```sh
meson setup build
meson compile -C build
meson test -C build
```

Staged firmware images land in `build/firmware/artifacts/*.bin`. To install the
host CLI into your Cargo bin directory:

```sh
cargo install --path host/crates/ms213x
```

### Targeted Builds and Composed Single Images

To speed up edit-compile-test loops, restrict Meson to specific presets or
compose a single custom image (all options are declared in
[meson_options.txt](../meson_options.txt)):

```sh
# Build only two presets
meson setup build-fast -Dpresets=ms2131,ms2131s
meson compile -C build-fast && meson test -C build-fast

# Compose one custom S-series image with XU, SPDIF, hold_stream, and custom splash
meson setup build-custom \
  -Dchip=ms2131s \
  -Dxu=true \
  -Dspdif=true \
  -Dnosig=hold_stream \
  -Dsplash=path/to/splash.png \
  -Dname=my-ms2131s
meson compile -C build-custom && meson test -C build-custom

# Compose a 6-channel (5.1) S-series image (Alt 1 = 6ch + 6ch EDID)
meson setup build-6ch -Dchip=ms2131s -Duac_6ch=true
meson compile -C build-6ch && meson test -C build-6ch

# Firmware-only build (zero Rust/Cargo calls; runs all fw-static checks)
meson setup build-fw -Dhost=disabled
meson compile -C build-fw && meson test -C build-fw

# Host Rust workspace only (skip SDCC)
meson setup build-host -Dfirmware=disabled
meson compile -C build-host && meson test -C build-host

# Run Cargo tests directly during host crate work
cargo test --manifest-path host/Cargo.toml --workspace
```

Useful build options from `meson_options.txt`:

- `-Dhost=enabled|disabled|auto`, `-Dfirmware=enabled|disabled|auto`
- `-Dcargo_profile=release|debug`, `-Dcargo_offline=true` (passes `--frozen`)
- `-Dsdcc_lib_huge=<dir>` (override auto-detected SDCC `lib/huge` path)
- `-Dchip=ms2130|ms2131|ms2130s|ms2131s` paired with `-Dxu`, `-Dosd`,
  `-Dsplash=<file>`, `-Dspdif`, `-Duac_6ch`, `-Dnosig=colorbar|hold_stream`,
  `-Draw_bypass=0..3`, `-Dname=<basename>`
- `-Dinstall_firmware=true` (installs `.bin` files to
  `datadir/open-ms213x/firmware`)

### Built-In Presets (17 Images)

| Chip | Layout | Base features | Presets |
|---|---|---|---|
| MS2130 | V2 flat | YUY2/MJPEG, V2 HW aspect | `ms2130`, `-xu`, `-raw3` |
| MS2131 | V2 flat | +HDMI TX loop-out, runtime SPDIF | `ms2131`, `-xu`, `-xu-hold`, `-raw3` |
| MS2130S | V3a (V3b w/ `-osd`) | +NV12/RGB24, raster Q-table | `ms2130s`, `-xu`, `-xu-osd`, `-xu-hold`, `-6ch` |
| MS2131S | V3a (V3b w/ `-osd`) | +HDMI TX, NV12/RGB24, CJC8988, 48 MHz CPU, runtime SPDIF | `ms2131s`, `-xu`, `-xu-osd`, `-xu-osd-spdif-hold`, `-6ch` |

Suffix flags: `-xu` (`MS_ENABLE_UVC_XU=1`), `-osd` (`MS_ENABLE_OSD=1`, V3b
slot), `-spdif` (boot-default SPDIF/I2S ON), `-hold` (`nosig=hold_stream`),
`-6ch` (6ch-only UAC Alt 1, composite UVC+UAC+HID + 6ch EDID), `-raw3` (`raw_bypass=3`).

### Running Emulator and Static Suites Selectively

`meson test` registers two suites (`host` and `firmware`). Individual tests
can be run by name:

```sh
meson test -C build --suite host
meson test -C build fw-static-ms2131s fw-m5-ms2131s
meson test -C build fw-m1-ms2131 fw-m2-ms2131 fw-m3-ms2131
meson test -C build fw-cfg-ms2131s fw-flash-ms2131s fw-codec-ms2131s
```

The emulator binary (`ms213x-emu`, built in `build/firmware/ms213x-emu`)
provides these regression subcommands:

- `m1`: Flat MS2131 boot, USB enumeration, HID, colorbar streaming, and CRT guards
- `m2`: Flat MS2131 HDMI RX, PHY IREG, EDID, telemetry decoder, and preemption
- `m3`: Flat MS2130/MS2131 MJPEG, scaler, UAC/ACR/AUPLL, and HDMI TX/DDC
- `m4`: Cross-target offline stress (lock, format switches, zlen bursts, hotplug,
  loop EDID, randomized 4-vector IRQ HID concurrency)
- `m5`: Banked S-series MS2130S/MS2131S, banking IRQ fault injection, negative
  Report-0 flash safety, 2-stage scaler, NV12/RGB24, 3-alt UAC, and V3b OSD
- `cfg`: Offline MSCF patching, volatile HID `0xA0`, raw bypass, and UVC XU
- `flash`: USB re-flashing, `0xFC` HID-only mode, and `P2.1` cold-boot checks
- `codec`: MS2131S CJC8988 bit-banged I2C and `P0.6` mic-jack debounce
- `xcheck-banked`: Cross-checks the banked 8051 core against `ucsim_51` (`s51`)

## Firmware Segment Placement and Static Hygiene Rules

### Translation Unit to Segment Map (`firmware/meson.build`)

| Segment | Compiler Flags | Source Modules |
|---|---|---|
| `HOME` (startup / main) | Default (`--model-large` V2, `--model-huge` V3) | `crt_ms213x*.asm`, `main.c`, `board.c` |
| `HOME` (ISR-reachable) | `--nooverlay` (0 `OSEG`, `MS_NONBANKED`) | `irq.c`, `sfr_win.c`, `spi.c`, `dwc3.c`, `usb.c`, `usb_desc.c`, `cfg_blob.c`, `cfg.c`, `hid.c`, `uvc.c`, `uac.c` |
| `BANK0` (V3) / flat (V2) | V3: `--codeseg BANK0 --constseg CONST` | `video.c`, `scaler.c`, `mjpeg.c` |
| `BANK1` (V3) / flat (V2) | V3: `--codeseg BANK1 --constseg CONST` | `hdmi_rx.c`, `edid.c`, `audio.c`, plus `hdmi_tx.c` & `edid_filter.c` (TX), plus `osd.c` (V3b OSD) |

### Automated Checks in `firmware/tools/check_static.py`

Every build runs `firmware/tools/check_static.py`
([check_static.py](../firmware/tools/check_static.py)) against
the compiled `.raw`/`.code`, `.map`, `.mem`, `.asm`, and packed `.bin` files.
New firmware code must satisfy all of the following hard invariants:

1. **Zero warnings**: All C files compile with `--opt-code-size --norestartseqatomics --Werror`.
2. **Code and bank size limits**:
   - V2 flat: `0 < code_len <= 0xFC00` (64,512 B) and `code_len != 0x8000`
     (which signals V3 banked headers).
   - V3 banked: all `HOME`-resident areas (`HOME`, `GSINIT*`, `CSEG`, `CONST`,
     `XINIT`) `<= 0x8000`; `BANK0` in `[0x08000, 0x0FFD0)` (48 B reserved for
     the `B0:FFD0..FFFF` mirror of `C:7FD0..7FFF`); `BANK1` in
     `[0x18000, 0x20000)`; packed `.bin` exactly 98,356 B (V3a) or 116,736 B
     (V3b with OSD slot 0 at `0x1A000..0x1C719`).
3. **XRAM, PSEG, and IRAM stack budgets**:
   - `s_XSEG + l_XSEG + l_XISEG <= 0x1F00` (strictly below `XRAM_PATH_MODE`
     and `XRAM_TELEMETRY_BASE`).
   - `l_PSEG == 0` (no paged XDATA variables).
   - Free IRAM stack `0x100 - __start__stack >= 48` B (keep large temporaries
     in `static __xdata` rather than `DSEG`/`IDATA`).
4. **Forbidden instructions and symbols**:
   - **0 `MOVX @Ri`** opcodes (`0xE2`, `0xE3`, `0xF2`, `0xF3`) across all
     executable areas (protects `P2` SPI CS# and I2C lines).
   - On V3: **0 reads** and **exactly 4 CRT writes** to write-only `SFR 0xFF`.
   - None of these symbols/modules may appear in `.map`: `crtpagesfr`,
     `crtxinit`, `crtxclear`, `crtxstack`, `crtbank`, `__XPAGE`, `_gptrget`,
     `_gptrgetc`, `_gptrput`, `sdcc_atomic_exchange`. Always qualify pointers
     explicitly (`__xdata`, `__code`, `__idata`) so SDCC never emits 3-byte
     generic pointers.
5. **ISR call-graph hygiene**:
   - All four interrupt vectors (`0x0003` `_usb_isr`, `0x000B` `_timer0_isr`,
     `0x0013` `_int1_isr`, `0x001B` `_fps_lock_irq`) must point to `HOME`.
   - `_timer0_isr`, `_int1_isr`, and `_fps_lock_irq` must make 0 calls and use
     0 `OSEG` symbols.
   - Every function reachable from `_usb_isr` must stay in `HOME`, use 0 `OSEG`
     symbols, and never call any `__*` SDCC runtime helper (such as
     `__divuint` or `__mulint`). Use explicit `MS_NONBANKED` annotations and
     put shared ISR-reachable C files in `fw_isr_srcs` (`--nooverlay`).
6. **Explicit byte-wise endianness**: Never cast byte buffers to `uint16_t *`
   or `uint32_t *`; use `get_le16_x`, `get_le32_x`, `get_be16_x`, `put_le16_x`,
   `put_le32_x`, and `put_be32_x` from [ms213x.h](../firmware/include/ms213x.h).
7. **MSCF, container checksums, and EDID**: `_ms_cfg_default` CRC-16/CCITT-FALSE
   must match, `_fallback_edid` must pass `edid-decode --check` with 0 Warnings
   and 0 Failures, and `3C C3` container header/code checksums must roundtrip
   cleanly.

### Inspecting `.mem` and `.map` Output

When a change approaches a memory limit, inspect the linker outputs directly in
`build/firmware/`:

```sh
# V2 memory summary (IRAM, stack headroom, XRAM, CODE)
cat build/firmware/ms2131.mem

# V3 area table (HOME, CSEG, CONST, XINIT, BANK0, BANK1, XSEG, DSEG)
rg '^(HOME|CSEG|CONST|XINIT|BANK0|BANK1|XSEG|XISEG|PSEG|DSEG|ISEG|OSEG)\b' \
  build/firmware/ms2131s.map
```

## Live Non-Destructive Debugging with `ms213x`

Most bring-up and regression checks can be performed live over USB HID without
reflashing SPI NOR.

### Linux udev Rules and Device Selection

Install [71-macrosilicon-ms213x.rules](../udev/71-macrosilicon-ms213x.rules)
for non-root access to both hidraw and raw USB recovery nodes (`345f:2130..2133`,
`345f:0001`, `534d:2130/2131`):

```sh
sudo install -Dm644 udev/71-macrosilicon-ms213x.rules \
  /etc/udev/rules.d/71-macrosilicon-ms213x.rules
sudo udevadm control --reload && sudo udevadm trigger
```

When multiple MS213x units are attached, select a specific device on any
subcommand with `--port <PORT>` (e.g. `1-2.3`), `--path <DEV>`,
`--index <N>`, `--vid <HEX>`, `--pid <HEX>`, or `--serial <STR>`. Add global
`--json` for machine-readable output (status `--watch --json` emits one NDJSON
record per poll). CLI exit codes: `0` success, `1` operational/device error,
`2` CLI usage error, `3` no/ambiguous device.

### Telemetry and Register Peeking (`status`, `read`, `write`)

```sh
# 1. Enumerate attached devices and probe silicon ID, build date, and framing
ms213x list
ms213x info

# 2. Fast live telemetry (reads 32-byte XRAM mirror 0x1F20..0x1F3F; safe while capturing)
ms213x status
ms213x status -w 100 --json

# 3. Full raw MMIO dump (HDMI, audio, scaler, PLL, MJPEG, TX, OSD)
#    Refused while video capture is active unless --force is passed (min -w 200 ms)
ms213x status --full
ms213x status --full --force -w 500

# 4. Read raw XDATA (0x0100..0xFFFF), IDATA (0x00..0xFF), or whitelisted SFR
ms213x read xdata 0xFF00 4          # CHIP_ID (A7/B7 13 0A or C7 13 0A)
ms213x read xdata 0xE0BC 4          # HDMI_STS (32-bit LE)
ms213x read xdata 0xFC80 20         # S-series VEHC block
ms213x read sfr 0xC7                # SPIM_CFG (0xD0 when ready)
ms213x read sfr 0xFC                # S-series CPU_CLK_SFR (0x00=24MHz, 0x01=48MHz)
ms213x read idata 0x00 32           # Low IRAM / register banks
```

`ms213x write` is **dry-run by default** (reads the register and computes the
new byte without writing anything). Pass `--apply` to commit a volatile RAM or
MMIO byte, `--mask <HEX>` for read-modify-write, and `--force` only when
overriding built-in hazard guards (`0xE000..0xEFFF`, clearing `PIN_MUX` bit 4,
`0x1FD0..0x1FFF`, `XRAM_REENUM_FLAG`, `0xDDFF = 0x5A`, `P2`/`P3`/`SPIM_*`, or
recovery mode):

```sh
# Dry-run: preview clearing low nibble of 0xF01D (SPDIFOUT pad enable on MS2131)
ms213x write xdata 0xF01D 0x00 --mask 0x0F

# Apply the read-modify-write and verify readback (volatile; reverts on replug)
ms213x write xdata 0xF01D 0x00 --mask 0x0F --apply

# Toggle V2 hardware sharpness off live
ms213x write xdata 0xF6B0 0x00 --mask 0x01 --apply
```

### Live Volatile Config (`0xA0`) and Runtime EDID

All changes made via `ms213x config` and `ms213x edid` live strictly in RAM
and revert on replug (refused automatically on stock firmware):

```sh
# Inspect and tune live open-firmware policy keys
ms213x config get
ms213x config set nosig_mode hold_stream
ms213x config set raw_bypass_mode 3
ms213x config set aspect_mode aspect      # V2 only (MS_CAP_ASPECT_MODE)
ms213x config set deinterlace bypass      # Key 20 (auto or bypass)
ms213x config diff
ms213x config export -o my-profile.toml
ms213x config import my-profile.toml
ms213x config reset

# Live EDID read, upload (stages 0x2100..0x21FF + 0xA0 0x05 + HPD pulse), and restore
ms213x edid read -o live_edid.bin
edid-decode --check live_edid.bin
ms213x edid write custom_edid.bin --hold-ms 200
ms213x edid pulse --hold-ms 250
ms213x edid restore
```

### Offline Firmware Inspection and Patching

`ms213x inspect` and `ms213x patch` operate offline with zero USB access:

```sh
# Audit a firmware image or SPI backup and extract its embedded EDID
ms213x inspect build/firmware/artifacts/ms2131s-xu-osd.bin --extract-edid fw_edid.bin
edid-decode --check fw_edid.bin

# Patch MSCF defaults, USB strings, EDID, and V3b OSD splash slot 0 (0x1A000..0x1C719)
ms213x patch build/firmware/artifacts/ms2131s-xu-osd.bin \
  -o custom_ms2131s.bin \
  --nosig hold_stream \
  --deinterlace bypass \
  --edid custom_edid.bin \
  --splash my_logo.png \
  --splash-fit contain \
  --splash-dither
```

## Backup, Guarded Flashing, and Hardware Recovery

Always capture and verify a full SPI flash backup before writing flash:

```sh
# 1. Full flash dump via HID-only recovery mode (preserves serials and OSD slots)
ms213x dump -o backup.bin --recovery
sha256sum backup.bin > backup.sha256

# 2. Non-destructive dry-run verifying recovery entry and SHA-256 readback
ms213x flash --dry-run --backup backup.bin --reboot

# 3. Guarded flash (4 KiB sector erase + 100% SHA-256 readback verification)
ms213x flash --backup backup.bin --reboot build/firmware/artifacts/ms2131s.bin
```

If a development image fails to enumerate or hangs early:

1. **Parked 345f:0001 / Mask ROM**:
   ```sh
   ms213x flash --in-recovery --no-backup-check --reboot backup.bin
   ```
2. **Pin-2 SO rescue**: Hold SPI NOR pin 2 (SO) to GND while plugging USB in so
   the mask ROM fails flash load and enumerates as 534d:2130/2131 (non-S) or
   345f:0001 (S). Release pin 2, then run the `--in-recovery` flash command
   above.
3. **External 3.3V SPI programmer (`flashrom`)**: Disconnect USB power
   completely first (especially on MS2131S boards where `P2.3`/`P2.4` share the
   SPI bus with the CJC8988 I2C lines). Verify the programmer drives 3.3V logic
   (unmodified black CH341A boards drive 5V and can damage the flash or chip):
   ```sh
   flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -w backup.bin
   flashrom -p ft2232_spi:type=2232H,port=B,divisor=4 -v backup.bin
   ```

## Linux Verification Recipes

### USB Enumeration and Kernel Log Check

```sh
lsusb -v -d 345f:2133 | rg 'bcdUSB|idVendor|idProduct|iProduct|iSerial|bEndpointAddress|wMaxPacketSize'
dmesg -T --level=err,warn | rg -i 'usb|xhci|uvcvideo|hid|snd-usb-audio|345f|534d' || true
```

### V4L2 / UVC Compliance and Format Capture

Discard at least 45 settling frames after `STREAMON` when checking color or
range accuracy.

```sh
# List all advertised formats, sizes, and frame intervals
v4l2-ctl -d /dev/video0 --list-formats-ext

# Static ioctl, streaming (60 frames), and full format/size sweep compliance
v4l2-compliance -d /dev/video0 -v -E
v4l2-compliance -d /dev/video0 -s 60 -E
v4l2-compliance -d /dev/video0 -f 30 -E

# Dominant solid-color test (drive pure red/green/blue on HDMI source)
v4l2-compliance -d /dev/video0 -c color=red,skip=45,perc=90 -E

# Frame cadence jitter check (target 16.67 ms +/- 2.0 ms at 60 fps)
v4l2-ctl -d /dev/video0 --stream-mmap=4 --stream-count=600 --verbose \
  --stream-show-delta-now

# Raw YUYV capture (skip 45 settling frames, grab 60) + luma/chroma range audit
v4l2-ctl -d /dev/video0 --set-fmt-video=width=1920,height=1080,pixelformat=YUYV \
  --set-parm=60 --stream-mmap=4 --stream-skip=45 --stream-count=60 \
  --stream-to=cap_1080p60.yuyv
ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1920x1080 -r 60 -i cap_1080p60.yuyv \
  -vf "signalstats,metadata=mode=print:file=signalstats.txt" -f null -

# Objective PSNR/SSIM vs reference PNG and frame stability (framemd5)
ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1920x1080 -r 60 -i cap_1080p60.yuyv \
  -i ref_1080p.png \
  -filter_complex "[0:v]select='eq(n\,10)',setpts=0,format=rgb24[c];[1:v]format=rgb24[r];[c][r]ssim;[c][r]psnr" \
  -f null -
ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1920x1080 -r 60 -i cap_1080p60.yuyv \
  -f framemd5 cap_1080p60.md5

# MJPEG decode compliance and per-frame byte sizes
ffmpeg -v error -f v4l2 -input_format mjpeg -video_size 1920x1080 -framerate 60 \
  -i /dev/video0 -frames:v 120 -c:v copy cap_1080p60.mjpeg
ffmpeg -v error -i cap_1080p60.mjpeg -f null -
ffprobe -select_streams v:0 -show_entries frame=pix_fmt,pkt_size \
  -of csv=p=0 cap_1080p60.mjpeg | head -n 10
```

### EDID and DDC Reliability

```sh
# Validate EDID seen by a Linux HDMI source GPU
edid-decode --check /sys/class/drm/card1-HDMI-A-1/edid

# Validate active EDID mirrored by open firmware
ms213x edid read -o active_edid.bin
edid-decode --check active_edid.bin

# 60-second DDC I2C reliability soak from the HDMI source host
edid-decode -a /dev/i2c-X --i2c-test-reliability duration=60,sleep=50
```

### UAC / ALSA Audio Capture and Loopback Verification

```sh
# Identify ALSA capture card number
arecord -l

# Capture 2ch 48 kHz / 16-bit, 2ch 96 kHz / 24-bit (S), and 6ch 48 kHz / 16-bit (S)
arecord -D hw:CARD=MS213x,DEV=0 -f S16_LE  -r 48000 -c 2 -d 5 aud_48k_2ch.wav
arecord -D hw:CARD=MS213x,DEV=0 -f S24_3LE -r 96000 -c 2 -d 5 aud_96k_2ch.wav
arecord -D hw:CARD=MS213x,DEV=0 -f S16_LE  -r 48000 -c 6 -d 5 aud_48k_6ch.wav

# Automated HDMI-out -> UAC-in sine SNR and round-trip latency test
alsabat -P plughw:HDMI,0 -C plughw:MS213x,0 -f dat -F 997 -n 3s -k 3.0 --snr-db=60
alsabat -P plughw:HDMI,0 -C plughw:MS213x,0 -f dat --roundtriplatency
```

## Failure-Signature Triage Table

| Failure Signature | Likely Root Cause | Diagnostic Check | Fix / Workaround |
|---|---|---|---|
| `check-static` fails: `MOVX @Ri` or `l_PSEG != 0` | Paged XDATA access (`__pdata`) or stock SDCC `crtxinit` pulled in; corrupts `P2` SPI/I2C | Inspect `.map` for `PSEG` or `crtpagesfr`/`crtxinit`; check link order in `firmware/meson.build` | Use `__xdata` only; ensure `crt_ms213x*.rel` overrides startup |
| `check-static` fails: `_gptrget`/`_gptrput` or ISR `OSEG` / `__*` helper | Unqualified C pointer (3-byte generic ptr) or missing `--nooverlay` / runtime math inside `_usb_isr` | Search `.asm` for the reported function name and offending symbol | Add `__xdata`/`__code`/`__idata` qualifiers; put ISR-reachable TUs in `fw_isr_srcs`; avoid 16/32-bit div/mul in ISRs |
| `check-static` fails on V3: `SFR 0xFF` read/write or `BANK0 > 0x0FFD0` | C code touched `0xFF`, or `BANK0` grew into the 48 B `B0:FFD0..FFFF` boot-header mirror | Inspect `BANK0` end in `.map` and `crt_ms213xs.asm` | Never access `0xFF` in C; keep `BANK0 <= 0x0FFD0`; move cold helpers to `BANK1` or trim `BANK0` |
| `check-static` fails: `free_stack < 48 B` or `XRAM_end > 0x1F00` | Too many `DATA`/`IDATA` locals or `XSEG` globals spilled past `0x1EFF` | Inspect `.mem` (`Stack starts at`) and `XSEG`/`XISEG` in `.map` | Move large buffers/locals to `static __xdata`; place lookup tables in `const __code` |
| No `/dev/hidraw*` node in 345f:0001 recovery | Recovery descriptor has `bNumEndpoints = 0`, so Linux `usbhid` skips hidraw | `lsusb -d 345f:0001`; check udev rules | Normal hardware behavior; install `udev/71-macrosilicon-ms213x.rules` and let `ms213x` use raw USB EP0 |
| `ms213x` fails with permission error | udev rules missing or not reloaded | `ls -l /dev/hidraw* /dev/bus/usb/*/*` | Install `udev/71-macrosilicon-ms213x.rules`, reload udev, and replug device |
| Stock MS2130S wedges on SPI read/dump | Stock MS2130S boots with `PIN_MUX = 0x00`, `SPIM_CFG = 0x10`, `P3.2 = 1` | `ms213x read xdata 0xF01F 1` and `ms213x read sfr 0xC7` | Power-cycle to recover; use `ms213x dump --recovery` or external `flashrom` backup before flashing open FW |
| Frame drops on V2 during `ms213x status` | Heavy `--full` MMIO polling saturates 24 MHz 8051 during capture | Check whether `--full` was passed | Use default `ms213x status` (reads 32 B `0x1F20` mirror safely at `-w 100` ms) |
| Colorbars / no HDMI lock despite cable plugged | Source 5 V missing, HPD low, or EDID mismatch | `ms213x status`; `ms213x read xdata 0xF024 1` (5 V) and `0xE000 4` (HPD) | Check `0xF024 == 0x01`; pulse HPD via `ms213x edid pulse`; inspect EDID with `edid-decode --check` |
| Frame 0 flagged `V4L2_BUF_FLAG_ERROR` | UVC payload header error bit set (`0xCC` instead of `0x8C`) | Check `uvcvideo` trace / `v4l2-ctl --verbose` | Verify `UVC_HDR_ACTIVE = 0x00008C0C` in `firmware/include/uvc.h` |
| Black screen after UVC format/resolution switch | EP7 video streamer FIFO wedged full (`ISO_PKT_SIZE16 = 0x80` written after `ISO_CTL = 0x80`) or stale `DMA_EP7_LINK_TRB` | `ms213x read xdata 0xF120 12` (V2) or `0xF720 12` (V3) | Keep strict stop order in `dwc3.c`: `ENDTRANSFER`, flush `ISO_PKT_SIZE16 = 0x80`, park `ISO_CTL = 0x80`, rewrite `LINK_TRB` |
| S-series NV12 stalls at 0 fps on no-signal | SDRAM Window 0 left in dual-buffer mode (`0xF5BF = 0x07`) without live HDMI | `ms213x read xdata 0xF5BF 1` and `0xF06F 1` | Switch to single-buffer mode (`0xF5BF = 0x00`, `0x23`/`0x80`) during no-signal colorbars/OSD |
| V2 horizontal tearing on ultrawide / high pixel-clock input | Post-Stage-A SDRAM write rate `(in_pclk * win_w) / src_w` exceeds 170 Mpx/s | `ms213x status --full` (check `in_pixclk` and `SCALER_OUT_W` `0xF606`) | Ensure `scaler.c` clamps `sc_win_w` below 170 Mpx/s (e.g. 1280 for 3440x1440@60) |
| Wrong width or cropped frame on 10/12 bpc deep color | Reading raw TMDS `0xE184` (`h * bpc / 8`) instead of `0xE198` (`HTIMING1_LL`), or `PHY_SYSTEM_CONFIG[6:5]` unset | `ms213x status`; compare `0xE184` vs `0xE198` and `0xE0BC[31:28]` | Use `REG_MD_HTIMING1_LL`/`2_LL` (`0xE198`/`0xE19C`) and scale `in_timing.pixclk` by `8 / bpc` |
| Washed-out blacks or -1 LSB peak chroma | V2 `0xF039[4]` Full-to-Limited mismatch, or neutral VEHC not bypassed | `ms213x read xdata 0xF039 1`, `0xF6BE 2` (V2) or `0xFC8E 2` (V3) | Verify `0xF039` (`0xB4` Full RGB vs `0xA4` Limited) and `LUMA_PROC`/`CHROMA_PROC == 0x11` when PU is neutral |
| MS2131 HDMI TX loop-out stays blank when host is not capturing | TX FracPLL idle stall when UVC is stopped | `ms213x read xdata 0xFB02 6` (TX HPD & AVMUTE) | Ensure `fracpll_pulse_on()` runs after HDMI TX unmute in `hdmi_tx.c` |
| Silent HDMI audio at 88.2 to 192 kHz | RX audio FIFO wedged (`0xE27C == 0x1D`) or AUPLL unlocked (`0xFC01[4] = 1`) | `ms213x read xdata 0xE27C 4`, `0xE364 4`, `0xFC01 1`, `0xFC16 1` | Keep `0xFC01[4] = 0` (`0x06`); rewrite PHY CDR `0x08`/`0x31`/`0x51`/`0x71` and pulse `0xE240[0]` |
| Stale audio rate displayed after HDMI audio stops | `PDEC_ACR_N`/`CTS` (`0xE394`/`0xE390`) stay latched across silent transitions | Compare `0xE364[7]` and `0xE27C[4:0]` against `0xE390`/`0xE394` | Gate audio presence on `PDEC_AUD_STS[7]` or `AUD_FIFO_STS[4:0]` |
| 6ch UAC missing on Windows or Center/LFE swapped | Windows `usbaudio.sys` latches Alt 1 only (and caches by VID/PID/serial); DirectShow (`dshow`) forces 2ch; silicon defaults to CEA-861 order (`FL, FR, LFE, FC, BL, BR`) | `arecord -l`; `ms213x read xdata 0xF0B0 1` (`0x49`), `0xF0B9 3` (`10 32 54`), `0xD2A2 5` (`00`) | Use `ms2130s-6ch` / `ms2131s-6ch` (`-Duac_6ch=true`) with WASAPI (not `dshow`); swap slots 2/3 via `0xF0BA=0x23` or `ffmpeg -af "pan=5.1|c0=c0|c1=c1|c2=c3|c3=c2|c4=c4|c5=c5"` |
| No SPDIF signal on MS2131 pin 73 | `SPDIFOUT` pad disabled (`0xF01D[3:0] != 0`), `PIN_MUX[6:5]` set, or `0xD090` still `0x01` | `ms213x read xdata 0xD090 1`, `0xF015 1`, `0xF01D 3`, `0xE260 4` | Build with `-Dspdif=true` (or enable key `spdif_out`); verify `0xD090 = 0x02`, `0xF01D[3:0] = 0`, `0xE260[10:1] = 0` |
