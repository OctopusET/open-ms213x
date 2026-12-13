# USB DWC3, UVC/UAC, HID Protocol, Config, Telemetry, and SPI Flash

Hardware and firmware reference for the Synopsys DWC3 USB 3.0/2.0 device
controller, SFR Window A/B bridges, UVC/UAC class interfaces, HID vendor
transport and hazards, the 48-byte `MSCF` config block and volatile `0xA0`
protocol, the 32-byte `XRAM_TELEMETRY_BASE` mirror, SPI NOR master, V2/V3a/V3b
flash container layouts, safe erase, and recovery.

Relevant firmware and host sources:
- `firmware/src/dwc3.c`, `firmware/include/dwc3.h` (DWC3 core, event ring, EPs)
- `firmware/src/uvc.c`, `firmware/include/uvc.h` (UVC VC/VS/PU/XU, EP7 streamer)
- `firmware/src/usb_desc.c` (SS/HS/recovery descriptors, UVC/UAC/HID layout)
- `firmware/src/hid.c` (HID feature reports, memory/SFR/SPI opcodes)
- `firmware/src/cfg.c`, `firmware/include/cfg.h` (`MSCF` blob, `0xA0` protocol)
- `firmware/src/spi.c` (SPI master, `spi_erase_fw_region()`)
- `host/crates/ms213x-proto/src/{wire,cfg,image}.rs` (framing, config, containers)
- `host/crates/ms213x-chip/src/{flash,flash_ops,status}.rs` (host flasher/status)
- `host/crates/ms213x/src/cmd/{read,write}.rs` (`ms213x read` and `ms213x write`)

## DWC3 Architecture and SFR Windows A/B

The 8051 core does not map DWC3 registers or USB DMA RAM directly into XDATA.
Instead, it reaches them through two 32-bit little-endian SFR bridges:

```text
8051 Core (HOME, EA=0 around multi-byte bridge access)
  |
  +-- Window A (SFR 0xD1..0xD6: REGA_D0..D3, REGA_ADDR_L/H)
  |     -> Non-incrementing 32-bit LE DWC3 MMIO (0xC110..0xC89F)
  |     -> Commits on D3 access
  |
  +-- Window B (SFR 0xD9..0xDE: REGB_D0..D3, REGB_ADDR_L/H)
        -> Auto-incrementing 32-bit LE 64 KiB USB DMA RAM (0x0000..0xFFFF)
        -> Holds Event Buffer, TRBs, EP0/HID/Audio/Video DMA buffers
```

### Window B DMA RAM Map

| Region | Non-S (V2) | S-Series (V3) | Purpose |
|---|---|---|---|
| `DMA_VIDEO_A` | `0x0000` (15 KiB) | `0x0000` (16 KiB) | EP7 video double-buffer half A (also `DMA_HID_BULK_OUT` at `0x0000`) |
| `DMA_HID_BULK_IN` | `0x4000` | `0x4000` | HID Report 2/3 bulk SPI read staging (4096 B) |
| `DMA_VIDEO_B` | `0x7800` (15 KiB) | `0x7400` (16 KiB) | EP7 video double-buffer half B |
| `DMA_HID_IN_BUF` | `0xEC00` (64 B) | `0xE400` (64 B) | EP9 HID Interrupt IN buffer (zeroed before arm) |
| `DMA_AUD_IN_A` / `B` | `0xF000` / `0xF200` (1 KiB ring) | `0xE800` / `0xEC00` (2 KiB ring) | EP5 UAC Isochronous IN ping-pong ring |
| `DMA_EP0_IN_BUF` | `0xFD00` (768 B) | `0xF000` (2048 B) | EP0 IN control/descriptor staging (V3 fits 1494 B SS desc) |
| `DMA_EP0_TRB` | `0xF800` | `0xF800` | EP0 Setup/Data/Status TRB |
| `DMA_EP5_TRB..LINK` | `0xF8C0..0xF8EF` | `0xF8C0..0xF8EF` | EP5 audio ring TRB0, TRB1, Link TRB |
| `DMA_EP7_TRB..LINK` | `0xF920..0xF94F` | `0xF920..0xF94F` | EP7 video ring TRB0, TRB1, Link TRB |
| `DMA_EP9_TRB..LINK` | `0xF950..0xF96F` | `0xF950..0xF96F` | EP9 HID IN TRB + Link TRB |
| `DMA_EVENT_BUF` | `0xFA00` (256 B) | `0xFA00` (256 B) | DWC3 Event Buffer 0 (64 x 32-bit events) |
| `DMA_EP0_OUT_BUF` | `0xFB00` | `0xFB00` | EP0 Setup packet and OUT data stage |

### Physical Endpoint Map and DWC3 Errata

| Physical EP | USB Address | Class / Transfer | TX FIFO | Max Packet (SS / HS / FS) |
|---|---|---|---|---|
| 0 / 1 | `0x00` / `0x80` | Control EP0 | 0 | 512 B / 64 B / 64 B |
| 5 | `0x82` | UAC 1.0 Async Iso IN | 2 | 192 B (V2 / V3 Alt 2) or 576 B (V3 Alt 1/3 / 6ch) |
| 7 | `0x83` | UVC Bulk IN | 3 | 1024 B (burst 16) / 512 B / 64 B |
| 9 | `0x84` | HID Interrupt IN | 4 | 64 B |

Critical DWC3 hardware rules enforced in `firmware/src/dwc3.c` and `uvc.c`:
- **Mask `DCTL.ULSTCHNGREQ [8:5]`**: `dwc3_dctl_write_safe()` always clears
  bits `[8:5]` before writing `DWC3_DCTL` (`0xC704`) so unrelated writes never
  trigger a spurious USB link state change.
- **USB 2.0 PHY suspend guard**: When `dwc.speed <= USB_SPEED_HIGH`,
  `dwc3_send_ep_cmd()` clears `GUSB2PHYCFG0` (`0xC200`) bits
  `SUSPHY | ENBLSLPM` (`(1<<6) | (1<<8)`) around `DEPCMD` execution and
  restores them afterward so `DEPCMD.CMDACT` never hangs waiting for a
  suspended UTMI clock.
- **EP5 isochronous audio (`0x82`)**:
  - `dwc3_ep_set_halt()` refuses `SETSTALL` and `CLEARSTALL` on isochronous EPs
    (`type == 1`).
  - `dwc3_audio_in_stop()` writes `REG_AUD_SBLK_CTL = 0x00` to stop the
    hardware audio streamer from touching TRBs **before** issuing
    `ENDTRANSFER | HIPRI_FORCERM | CMDIOC`, and keeps
    `DWC3_EP_TRANSFER_STARTED | DWC3_EP_END_TRANSFER_PENDING` set until
    `EPCmdCmplt` arrives so a new `STARTTRANSFER` cannot race the teardown.
  - On `XferNotReady`, `dwc3_audio_in_start()` arms `REG_AUD_SBLK_CTL = 0x05`
    and retries `STARTTRANSFER` in 8-uframe steps using pure bit shifts
    (zero multiply/divide inside `usb_isr`) on `BUS_EXPIRY` (`status == 2`).
- **EP7 bulk video (`0x83`) strict stop-flush-restart order**:
  - `UVC_HDR_ACTIVE = 0x00008C0C` (`bHeaderLength=12`, `EOH | SCR | PTS`,
    `ERR=0`). Keeping the ERR bit clear prevents Linux `uvcvideo` from flagging
    frame 0 with `V4L2_BUF_FLAG_ERROR`.
  - Stopping EP7 in `uvc_stream_stop_ep7()` MUST follow this exact sequence:
    1. Issue `ENDTRANSFER | HIPRI_FORCERM` (`CMDIOC = 0`).
    2. Write `REG_ISO_PKT_SIZE16 = 0x80` to flush the hardware video streamer
       FIFO while `REG_ISO_CTL` is still active (`0x89`).
    3. Write `REG_ISO_CTL = 0x80` to park the streamer.
    4. Wait ~200 us with an ISR-local NOP loop (`t = 800` at 48 MHz, `400` at
       24 MHz; satisfies DWC3 >= 100 us settle without touching main-loop timers).
    Why: writing `REG_ISO_PKT_SIZE16 = 0x80` *after* `REG_ISO_CTL = 0x80` is a
    no-op in silicon and leaves the internal FIFOs wedged full on restart.
  - `uvc_stream_start()` unconditionally rewrites `DMA_EP7_LINK_TRB` every time
    EP7 is re-armed.
  - On S-series, `uvc_on_ep7_clear_halt()` calls `uvc_s_video_park_isr()` in
    `HOME` whenever EP7 halts live, parking capture, MJPEG, and `0xF860` clocks
    before clearing halt.
  - Never run `CLEARSTALL` while `TRANSFER_STARTED == 1` or `ISO_CTL != 0x80`,
    and never issue `CLEARSTALL` on `hold_stream` resume: preserving the USB 3.0
    bulk `tSeq` sequence number lets DWC3 emit `ERDY TP` cleanly when
    `STARTTRANSFER` runs.

## UVC and UAC Class Topology

Normal mode exposes 5 composite interfaces (IAD `EF/02/01`):
- **IF 0 (VideoControl)** + **IF 1 (VideoStreaming, Bulk IN EP `0x83`)**:
  - Entity graph: `IT(1)` -> `PU(2)` -> `[optional XU(4)]` -> `OT(3)`.
  - Formats (strictly ascending `bFormatIndex`):
    1. `1`: YUY2 (V2: 5 frames up to 1080p60; V3 SS: 7 frames up to 4K30/25)
    2. `2`: MJPEG (V2: 5 frames up to 1080p60; V3 SS: 8 frames up to 1080p240 / 1440p144 / DCI 4K60)
    3. `3`: NV12 (V3 only; SS: 7 frames up to 1080p120 / 1440p60 / 4K30)
    4. `4`: RGB24 (V3 only; 5 frames up to 1080p60)
  - Processing Unit (`PU`, entity 2) controls: Brightness (`0x02`), Contrast
    (`0x03`), Hue (`0x06`), Saturation (`0x07`) on range 0..100 (default 50),
    plus Sharpness (`0x08`) on range 0..1.
  - Optional Extension Unit (`XU`, entity 4, `-Dxu=true`, GUID ASCII
    `"MS213XCFGXU00001"`): exposes 8 single-byte controls (`GET_CUR`,
    `SET_CUR`, `GET_MIN`, `GET_MAX`, `GET_RES`, `GET_LEN`, `GET_INFO`,
    `GET_DEF`) mapped 1:1 to `MSCF` policy keys:

| XU Control Selector (`CS`) | `MSCF` Key | Policy Field | Range |
|---|---|---|---|
| `1` | `0` | `nosig_mode` | `0`=colorbar, `1`=hold_stream |
| `2` | `1` | `raw_bypass_mode` | `0..3` |
| `3` | `2` | `sharpness` | `0..1` |
| `4` | `3` | `mjpeg_q_default` | `0`=auto, `1..4`=fixed Q0..Q3 |
| `5` | `5` | `spdif_out_mode` | `0..1` (max `0` if unsupported) |
| `6` | `6` | `edid_mode` | `0`=auto DDC, `1`=fallback |
| `7` | `19` | `aspect_mode` | `0`=stretch, `1`=aspect (V2 only) |
| `8` | `20` | `deinterlace` | `0`=auto, `1`=bypass |

- **IF 2 (AudioControl)** + **IF 3 (AudioStreaming, Async Iso IN EP `0x82`)**:
  Topology `IT(1, 0x0602)` -> `FU(2, Master Mute only)` -> `OT(3, 0x0101)`.
  See [audio.md](audio.md) for V2/V3/6ch alt settings.
- **IF 4 (HID, Intr IN EP `0x84`)**: Vendor command channel.

## HID Vendor Transport, Hazards, and Opcodes

### Framing and Stock Firmware Hazards

Every vendor command is an 8-byte payload sent via HID Feature `SET_REPORT`
and read back via `GET_REPORT` on EP0. Host tools MUST inspect the HID report
descriptor length first:

| Descriptor Length | Framing | `wValue` | Wire Length | Targets |
|---|---|---|---|---|
| 23 bytes | Unnumbered Report 0 | `0x0300` (accepts `0x03xx`) | 8 B (`payload[0..8]`) | Non-S V2 normal mode only |
| 54 bytes | Numbered Report 1 (+ Bulk Reports 2/3) | `0x0301` (`0x0302` 64 B, `0x0303` 4096 B or 4097 B) | 9 B (`[0x01, payload[0..8]]`) | S-series normal mode, and ALL 345f:0001 recovery modes |

Why strict descriptor-driven framing is non-negotiable:
- **Report 0 bricks stock S-series and recovery mode**: Stock S firmware routes
  any HID `SET_REPORT` with `wValue != 0x0301` straight into `flash_write(0)`,
  corrupting the SPI boot header. Open S firmware strictly STALLs `0x0300` and
  malformed reports with zero SPI writes.
- **V2 `libhsdaoh` `wValue = 0x03xx` compatibility**: `libhsdaoh` sends
  unnumbered 8-byte V2 feature reports with `wValue = 0x0300 | payload[0]`
  (for example `0x03B6` for `0xB6`). Matching stock V2 behavior, open V2
  normal-mode firmware accepts any `wValue_hi == 0x03` with `wLength == 8`,
  while keeping V2 recovery mode (`345f:0001`) strictly `0x0301` / 9 bytes.
- **Multi-interface S-series `usagePage == 0xFF00` and Report 3 sizing**: On
  multi-interface S-series devices (Windows/macOS), host HID discovery prefers
  collections advertising vendor `usagePage == 0xFF00` over `0` and does not
  reject vendor-page collections solely because `interface_number != 4`. For
  bulk Report 3 (`0x0303`), stock descriptors declare either `Report Count 4095`
  (`96 FF 0F`, 4096 B wire transfer with Report ID) or `Report Count 4096`
  (`96 00 10`, 4097 B on Windows); host tools parse the exact Report 3 payload
  length (`4095` or `4096`) rather than assuming one fixed size.
- **Recovery mode (`345f:0001`) has zero endpoints**: Because `bNumEndpoints = 0`,
  Linux `usbhid` creates no `/dev/hidraw*` node. `ms213x` talks to it over raw
  USB EP0 via `nusb`, reading the exact `wDescriptorLength` from the
  configuration descriptor before requesting the report descriptor (requesting
  an oversized length from stock non-S leaks unrelated DMA RAM).
- **Stock V2 recovery unshifted Report 1**: Stock non-S 345f:0001 writes `0x01`
  over byte 0 of replies without shifting the payload. Avoid `0xF5`/`0xF7` on
  stock V2 recovery; use `0xE7` + Report 1 (8 bytes) or Report 3 bulk transfers
  instead. Open firmware stages replies into a separate `hid_tx[9]` buffer so
  numbered Report 1 is properly shifted and idempotent across repeated reads.
- **Stock MS2130S SPI hang**: Stock MS2130S boots with `PIN_MUX = 0x00`,
  `SPIM_CFG = 0x10`, and `P3.2 = 1`. Sending any SPI opcode (`0xF4`, `0xF5`,
  etc.) spins forever inside EP0 `while (!SPIM_DONE);` until power-cycled.
  `ms213x-chip` checks `PIN_MUX` (`0xF01F`) and `SPIM_CFG` (`SFR 0xC7`) before
  any SPI command, and open firmware always calls `spi_ensure_ready()` with a
  bounded poll timeout.

### HID Vendor Opcode Table (`firmware/src/hid.c`)

| Opcode | Name | Request Payload (`cmd_buf[0..7]`) | Behavior / Reply |
|---|---|---|---|
| `0x34` | `WRITE_FLASH_4` | `34 A2 A1 A0 D0 D1 D2 D3` | Program 4 bytes to 24-bit SPI address |
| `0xA0` | `OPEN_CFG` | `A0 sub arg0 arg1 ...` | Open-firmware volatile config, extended caps (`0x06`), and live EDID (`0x00..0x06`) |
| `0xB5` | `READ_DATA` | `B5 aH aL 00 ...` | Read 4 bytes from IDATA (`aH == 0`) or XDATA (`aH != 0`); reply in `[3..6]`. Double-read windows (`0xF800..0xF83F` V2, `0xFE00..0xFE6F` V3, `0xF300..0xF4FF`) return 1 valid byte in `[3]`. `0xE000..0xEFFF` performs word-base pre-read |
| `0xB6` | `WRITE_ONE_BYTE` | `B6 aH aL val ...` | Write 1 byte to XDATA (`aH != 0`; `0xF202` remaps to `0xD002`). Special escape `B6 DD FF 5A` or writing non-zero to `XRAM_REENUM_FLAG` triggers soft USB re-enumeration |
| `0xC5` | `READ_SFR_DATA` | `C5 sfr 00 ...` | Read whitelisted 8051 SFR (23 SFRs on V2, 27 on V3; never `0xFF`); reply in `[2]` |
| `0xC6` | `WRITE_SFR_DATA` | `C6 sfr val ...` | Write whitelisted 8051 SFR (23 V2 / 26 V3; `0xFD` RO, never `0xFF`) |
| `0xE7` | `BULK_ARM` | `E7 00 A2 A1 A0 lenH lenL sel` | Arm SPI bulk read/write for Report 2 (63 B) or Report 3 (4095 B); `sel != 0` ignored on V3 |
| `0xF4` | `FLASH_SIZE` | `F4 00 ...` | JEDEC `0x9F` capacity in bytes (BE32): `[1..4]` on V3 (`cmd_buf[0]=0xF4`), `[2..5]` on V2 (`cmd_buf[1]=0xF4`) |
| `0xF5` | `READ_FLASH_8` | `F5 A2 A1 A0 ...` | Read 8 bytes from SPI flash into `cmd_buf[0..7]` |
| `0xF6` | `WRITE_FLASH_1` | `F6 A2 A1 A0 D0 ...` | Program 1 byte to SPI flash |
| `0xF7` | `READ_FLASH_BURST` | `F7 01 A2 A1 A0 ...` / `F7 00 ... oH oL` | Set base (`[1] != 0`) or read 8 bytes at `base + offset` (`<= 4088`) |
| `0xF8` | `WRITE_FLASH_BRST` | `F8 01 A2 A1 A0 lH lL` / `F8 00 D0..D5` | Set base/len (`<= 4096`) then stream up to 6 bytes per packet |
| `0xFB` | `ERASE_SECTOR` | `FB A2 A1 A0 ...` | Erase 4 KiB sector (`0x20`, fallback `0xD8`/`0x52`) |
| `0xFC` | `HID_ONLY_SET` | `FC flag ...` | `0x00` = exit recovery, `0x01` = enter 345f:0001 recovery via soft re-enumeration. On S-series in recovery mode only, exact 4-byte `FC 5A A5 3C` triggers atomic Mask ROM cold reset (ignored in normal mode, on wrong magic, and on V2) |
| `0xFD` | `ERASE_PENDING` | `FD 00 ...` | Disarms `hid_spi_todo = 0` and reports `erase_pending` in `[2]` |
| `0xFE` | `ERASE_CHIP` | `FE 00 ...` | Open firmware traps this into safe `spi_erase_fw_region()` (never full chip erase!) |
| `0xFF` | `ERASE_DEFER` | `FF 00 ...` | Arms deferred `spi_erase_fw_region()` in main loop |

### Live Peek and Poke via `ms213x read` / `ms213x write`

`ms213x` wraps `0xB5`/`0xB6`/`0xC5`/`0xC6` safely for non-destructive live
debugging without reflashing:

```sh
ms213x read xdata 0x1F20 32
ms213x read sfr 0xC7
ms213x write xdata 0xF015 0x00 --mask 0x04           # dry-run default
ms213x write xdata 0xF015 0x00 --mask 0x04 --apply   # read-modify-write + readback
```

- `ms213x read` supports `xdata`, `idata` (`0x00..0xFF`), and `sfr` (`0x80..0xFE`,
  1 byte) with optional `--json`.
- `ms213x write` defaults to **dry-run** (no bytes written without `--apply`),
  rejects `idata` and non-writable SFRs (such as `0xFF`) even with `--force`,
  and requires `--force` for hazardous addresses: `0xE000..0xEFFF` (32-bit HDMI
  RX MMIO where a single-byte write splits a 4-byte transaction),
  `0x1FD0..0x1FFF` (boot header mirror), `0xDDFF = 0x5A` or `XRAM_REENUM_FLAG`
  (`0x7F02`/`0x3F02`), clearing `PIN_MUX[4]` (`0xF01F`), `SFR P2`/`P3`,
  `SPIM_CFG`/`SPIM_CTRL`, or any write while in 345f:0001 recovery mode.

## 48-Byte `MSCF` Config Block and Volatile `0xA0` Protocol

Open firmware embeds a discoverable 48-byte `struct ms_cfg_blob` in `__code`
(`firmware/src/cfg_blob.c`), read exclusively via a `volatile __code` pointer
in `cfg.c` so offline patches (`ms213x patch`) are never constant-folded by
SDCC. `ms213x-fwtool` stamps `edid_code_addr` and `crc16` at build time.

| Offset | Length | Field | Value / Description |
|---|---|---|---|
| `0x00` | 4 B | `magic` | `"MSCF"` (`4D 53 43 46`) |
| `0x04` | 1 B | `schema_ver` | `1` |
| `0x05` | 1 B | `struct_len` | `48` (`0x30`) |
| `0x06` | 1 B | `target_id` | `0x30` MS2130, `0x31` MS2131, `0x32` MS2130S, `0x33` MS2131S |
| `0x07` | 1 B | `cap_flags` | Bit 0 `HDMI_TX`, 1 `SPDIF_OUT`, 2 `EXT_CODEC`, 3 `UVC_XU`, 4 `FLASH_SAVE`, 5 `S_SERIES`, 6 `OSD`, 7 `ASPECT_MODE` |
| `0x08` | 3 B | `fw_ver` | `{major, minor, patch}` |
| `0x0B` | 1 B | `policy_offset` | `22` (`0x16`) |
| `0x0C` | 2 B | `edid_code_addr` | LE16 CODE address of `fallback_edid` |
| `0x0E` | 2 B | `edid_len` | LE16 `256` |
| `0x10` | 6 B | `meta_reserved` | `0x00` |
| `0x16` | 24 B | `body` | Mutable `struct ms_cfg_body` (mirrored to `cfg_live` in XRAM): `[0]` `nosig_mode`, `[1]` `raw_bypass_mode`, `[2]` `sharpness`, `[3]` `mjpeg_q_default`, `[4]` `mjpeg_vehc_mode`, `[5]` `spdif_out_mode`, `[6]` `edid_mode`, `[7..10]` `pu_def[4]` (B/C/H/S), `[11..18]` `serial_override[8]` (ASCII digits or `0xFF`x8), `[19]` `aspect_mode`, `[20]` `deinterlace`, `[21..23]` `reserved` |
| `0x2E` | 2 B | `crc16` | LE16 CRC-16/CCITT-FALSE (poly `0x1021`, init `0xFFFF`) over bytes `[0..45]` |

### Volatile `0xA0` Subcommands (`0x00..0x06`)

All `0xA0` replies echo `0xA0` in byte 0 and `sub | 0x80` in byte 1, and never
touch SPI flash. Writes happen inside `usb_isr` into `cfg_live` and set dirty
flags consumed atomically by `cfg_apply_pending()` in the main loop:

| Subcommand | Request `[0..3]` | Reply `[2..7]` |
|---|---|---|
| `0x00` `GET_INFO` | `A0 00 ...` | `schema_ver, target_id, cap_flags, cfg_source (0=code, 1=ram, 2=fallback, 3=recovery), fw_major, fw_minor` |
| `0x01` `GET_LIVE` | `A0 01 ofs ...` | `ofs, live[ofs..ofs+3], err` |
| `0x02` `GET_DEFAULT` | `A0 02 ofs ...` | `ofs, default[ofs..ofs+3], err` |
| `0x03` `SET_KEY` | `A0 03 key val` | `key, val_or_0, 0, 0, 0, err` (`0` OK, `1` bad key, `2` range, `3` unsupported, `4` recovery) |
| `0x04` `RESET_RAM` | `A0 04 ...` | `0, 0, 0, 0, 0, err` (reloads `ms_cfg_default` and resets runtime EDID override) |
| `0x05` `EDID_CMD` | `A0 05 act hold` | `act, hold, 0, 0, 0, err` (`0`=restore default, `1`=apply `XRAM_EDID_STAGE`, `2`=HPD pulse; `hold` in 10 ms ticks) |
| `0x06` `GET_INFO2` | `A0 06 ...` | `cap2_flags, fw_patch, 0, 0, 0, err` (`0` OK; works in both normal and recovery modes without bank switches; `cap2_flags` bit 0 = `MS_CAP2_COLD_RESET` `0x01` on V3 S-series, `0x00` on V2) |

`GET_INFO2` (`0xA0 0x06`) leaves the 48-byte `MSCF` schema v1 layout and
`cap_flags` (`0x01..0x80`, including `MS_CAP_ASPECT_MODE = 0x80`) unchanged.
Older open firmware (`<= 0.4.x`) replies with `err = 1` (`CFG_ERR_BAD_KEY`) and
stock firmware does not return `[0xA0, 0x86, ..., 0x00]`, so host tools treat
any non-matching reply as `cap2_flags = 0`.

## Live Telemetry Mirror (`XRAM_TELEMETRY_BASE`, `0x1F20..0x1F3F`)

Updated every 10 ms by `hdmi_rx_poll()` (`+0x00..+0x1A`) and by ISRs
(`+0x1B..+0x1F`), allowing `ms213x status` to read coherent state in a single
32-byte XDATA read without touching 32-bit HDMI RX MMIO:

| Offset | Addr | Width | Writer | Field |
|---|---|---|---|---|
| `+0x00..0x01` | `0x1F20..0x1F21` | 2 B | `hdmi_rx_poll` | Magic `"TM"` (`0x54, 0x4D`) |
| `+0x02` | `0x1F22` | 1 B | `hdmi_rx_poll` | Version (`1`) |
| `+0x03` | `0x1F23` | 1 B | `hdmi_rx_poll` | Wrapping update sequence counter `tm_seq` |
| `+0x04` | `0x1F24` | 1 B | `hdmi_rx_poll` | Flags: bit 0 `signal_present`, 1 `hdmi_flag`, 2 `av_muted`, 3 `video_running`, 4 `interlaced`, 5 `hsync_pos`, 6 `vsync_pos`, 7 `hdr_valid` |
| `+0x05` | `0x1F25` | 1 B | `hdmi_rx_poll` | `rx_state` (`0..4`) |
| `+0x06..0x0D` | `0x1F26..0x1F2D` | 4 x LE16 | `hdmi_rx_poll` | `in_timing`: `hactive`, `vactive`, `vfreq` (x100 Hz), `pixclk` (10 kHz) |
| `+0x0E` | `0x1F2E` | 1 B | `hdmi_rx_poll` | Packed input format: `[1:0]` `color_space`, `[3:2]` `color_depth`, `[7:4]` `clk_rpt` |
| `+0x0F..0x10` | `0x1F2F..0x1F30` | 2 B | `hdmi_rx_poll` | `colorimetry`, `vic` |
| `+0x11` | `0x1F31` | 1 B | `hdmi_rx_poll` | `[5:4]` `avi_yq`, `[1:0]` `avi_q` (masked `0x33`), bit 6 `hdcp_encrypted` (`HDCP_STS[9]`), bit 7 `gcp_avmute` |
| `+0x12..0x15` | `0x1F32..0x1F35` | 2 x LE16 | `hdmi_rx_poll` | `out_timing`: `hactive`, `vactive` |
| `+0x16..0x17` | `0x1F36..0x1F37` | 2 B | `hdmi_rx_poll` | `stream_fps`, `cur_format` (`1..4`) |
| `+0x18` | `0x1F38` | 1 B | `hdmi_rx_poll` | `rx_hdr_eotf` (`0..3`, or `0xFF` when `!hdr_valid`) |
| `+0x19` | `0x1F39` | 1 B | `hdmi_rx_poll` | `[6:0]` `edid_fsm_state` (`0..3`), bit 7 `edid_runtime_override` |
| `+0x1A` | `0x1F3A` | 1 B | `hdmi_rx_poll` | `iec958_fs_code` |
| `+0x1B` | `0x1F3B` | 1 B | `fps_lock_irq` | Measured OTG VSYNC fps (latched every 1 s by Timer 1) |
| `+0x1C..0x1F` | `0x1F3C..0x1F3F` | LE32 | `int1_isr` | Monotonic OTG VSYNC counter |

## SPI NOR Master, Flash Container Layouts, Safe Erase, and Recovery

### SPI Master (`SFR 0xC7..0xCA`)

The hardware SPI master (`firmware/src/spi.c`) uses four SFRs and GPIO `P2.2`
as active-low chip select (CS#):
- `SPIM_CFG` (`SFR 0xC7`): enable/clock config (`|= 0xD0` active).
- `SPIM_CMD` (`SFR 0xC8`): bit 7 `SPIM_DONE` (write `1` to clear/ack, `0xC0`
  at init).
- `SPIM_DATA` (`SFR 0xC9`): TX/RX shift register.
- `SPIM_CTRL` (`SFR 0xCA`): mode/burst control (`&= ~0xC0` for single-byte).
- Mux requirement: `REG_PIN_MUX` (`0xF01F`) bit 4 = 1, bit 7 = 0, and `P3.2 = 0`
  (SPI output enable).

Page programming (`spi_write_cur()`) splits writes automatically on 256-byte
page boundaries (`0x02`), issuing `WREN` (`0x06`) before each page and polling
`RDSR` (`0x05`) bit 0 (`WIP`) afterward. Sector erase (`spi_erase_sector_cur()`)
tries 4 KiB `0x20` first (writing a witness byte `0x55` if byte 0 is already
`0xFF` to verify the opcode took effect), falling back to 64 KiB `0xD8` or
32 KiB `0x52` if a flash chip lacks 4 KiB erase.

### V2, V3a, and V3b Flash Container Layouts and Checksums

All MS213x SPI NOR images begin with a 48-byte (`0x30`) header mirrored by the
Mask ROM into XDATA `0x1FD0..0x1FFF` at boot:

| Header Offset | Length | Field | Notes |
|---|---|---|---|
| `0x00..0x01` | 2 B | `magic` | `0x3C 0xC3` (SPI flash boot magic) |
| `0x02..0x03` | 2 B | `code_len` | BE16 (`<= 0xFC00` on V2; `0x8000` on V3 indicating 3 x 32 KiB = `0x18000` banked) |
| `0x04..0x07` | 4 B | `vid`, `pid` | BE16 USB VID/PID overrides (`0xFFFF` uses firmware default) |
| `0x08` | 1 B | `flags` | Bit 7 (`0x80`) = external SPI flash |
| `0x0C..0x0F` | 4 B | `build_stamp` | Excluded from header checksum |
| `0x10..0x1F` | 16 B | `video_slot` | Length-prefixed ASCII USB video name override (`0xFF` = unused) |
| `0x20..0x2F` | 16 B | `audio_slot` | Length-prefixed ASCII USB audio name override (`0xFF` = unused) |

Container layouts and checksums (`hsum16` = 16-bit wrapping byte sum over
`hdr[0x02..0x0B]` + `hdr[0x10..0x2F]`, BE16; `csum16` = 16-bit wrapping byte
sum over code bytes, BE16):

| Layout | Targets | Flash Map | Trailer Offset | Serial Offset |
|---|---|---|---|---|
| **V2 Flat** | MS2130, MS2131 | `0x00000..0x0002F` header, `0x00030..0x00030+len-1` flat code (`<= 63 KiB`), 4 B trailer (`hsum16`, `csum16`) | `0x30 + code_len` | `0x00FC40` (8 B) |
| **V3a Banked** | MS2130S, MS2131S | `0x00000..0x0002F` header, `0x00030..0x1802F` 96 KiB code (`HOME` 32 KiB + `BANK0` 32 KiB with `0xFFD0..0xFFFF` mirroring `HOME 0x7FD0..0x7FFF` + `BANK1` 32 KiB), 4 B trailer (total 98,356 B) | `0x18030..0x18033` | `0x018040` (16 B ASCII in open FW; 8 B decimal in factory dumps) |
| **V3b Banked + OSD** | MS2130S, MS2131S (`-Dosd=true`) | V3a (`0x00000..0x18033`) + `0xFF` pad (`0x18034..0x19FFF`) + OSD slot 0 at `0x1A000..0x1C719` (260x77 4 bpp, 10,010 B, unchecksummed) + page pad to `0x1C800` (116,736 B total) | `0x18030..0x18033` | `0x018040` |

### Safe Erase (`0xFE`) and Recovery Paths

- **Never send full chip erase to stock firmware**: `ms213x flash` always
  erases only the required 4 KiB sectors via `0xFB`, preserving the per-unit
  serial (`0x00FC40` on V2, `0x018040` on V3) and data at `>= 0x019000`.
- **Open firmware `0xFE`/`0xFF` trap (`spi_erase_fw_region()`)**: Even if a
  legacy tool sends `0xFE` or `0xFF`, open firmware saves the per-unit serial,
  erases only the firmware sectors (`0x0000..0xFFFF` [16 sectors] on V2;
  `0x00000..0x18FFF` [25 sectors] on V3), restores the serial, and leaves
  `>= 0x019000` (including V3b OSD splash slots) untouched.
- **Software recovery (`345f:0001`)**: Opcode `0xFC 0x01` sets `hid_only = 1`
  and soft-reenumerates as 345f:0001 with numbered Report 1 and bulk Reports
  2/3. Flash with `ms213x flash --in-recovery --no-backup-check --reboot <img.bin>`.
- **S-series atomic Mask ROM cold reset (`0xFC 0x5A 0xA5 0x3C`)**: Soft USB
  re-enumeration (`0xFC 0x00` or `0xB6 DD FF 5A`) restarts USB descriptors
  without reloading SPI flash into CODE SRAM. On V3 S-series (`MS2130S` /
  `MS2131S`), open firmware advertises `MS_CAP2_COLD_RESET` (`0x01`) via
  `GET_INFO2` (`0xA0 0x06`) and accepts the exact 4-byte command
  `0xFC 0x5A 0xA5 0x3C` **only in recovery mode** (`recovery_mode != 0`).
  Normal capture mode, wrong magic bytes, and all V2 targets ignore it
  completely. When triggered, `chip_cold_reset()` runs strictly in Bank 0
  (`HOME`, `MS_NONBANKED`):
  1. Wait for EP0 status completion + `spin2(5)`, then permanently mask all
     interrupts (`EA = 0; IE = 0x00`) and run `dwc3_disconnect()` (never
     re-enabling `EA`).
  2. Match stock 400 ms USB pull-off + USB3 PHY reset kick (`spin2(200);
     spin2(200); XBYTE[REG_USB_REENUM_F21E] = 0x58`) so host xHCI detects a
     clean SuperSpeed disconnect without `error -71`.
  3. Quiesce XDATA/MMIO peripherals that survive `SFR_FE = 0x01` (8051 core
     reset only): stop Timer 0/1 (`TR0 = 0; TR1 = 0; REG_TIMER0_EN = 0;
     REG_TIMER0_PEND_CLR = 0`), close the paged SDRAM window
     (`REG_WIN_PAGE_HI = 0`), quiesce SDRAM video windows
     (`REG_RX_F581 &= ~0x01; REG_RX_F58B &= ~0x80`), hold capture
     (`REG_CAP_HOLD_F050 |= 0x01`), and clear `XRAM_REENUM_FLAG = 0`.
  4. Re-initialize SPI and hold CS# idle (`spi_init(); P2_2 = 1;
     delay_units(5)`) before Mask ROM `0x03` SPI read.
  5. Zero-gap atomic Mask ROM handoff: `crt_bank0_select()` (explicit Bank 0
     select via write-only `SFR 0xFF = 0`) -> `CPU_CLK_SFR = 0x00` (24 MHz
     XTAL) -> 4x `NOP()` -> `SFR_FA = 0x00` (remap `0x0000` to Mask ROM) ->
     `SFR_FE = 0x01` (back-to-back with 0 NOPs between remap and reset) ->
     `for (;;) NOP()`.
  Why zero-gap atomic Bank 0 execution is mandatory: issuing `SFR 0xFC`,
  `SFR 0xFA`, and `SFR 0xFE` as separate host HID packets or placing NOPs
  between `SFR_FA = 0` and `SFR_FE = 1` risks fetching arbitrary Mask ROM bytes
  or hitting an ISR once `SFR 0xFA = 0` remaps CODE space to Mask ROM
  underneath SRAM code. Keeping interrupts permanently masked, quiescing
  surviving XDATA/MMIO blocks, and executing `SFR_FA = 0; SFR_FE = 1`
  back-to-back inside `HOME` eliminates bank switches, ISR preemption, and
  SuperSpeed `error -71`.
- **Why V2 (`MS2130` / `MS2131`) excludes Mask ROM cold reset**: On V2 silicon,
  writing `0xFF11 = 0x00` + `0xFFFF = 0x01` triggers a genuine Mask ROM
  SPI-to-SRAM reload from a fresh cold boot (while `0xFF11 = 0x01` +
  `0xFFFF = 0x01` resets only the 8051 CPU from SRAM). However, once
  `usb_reenumerate()` (`0xFC 0x01`) has executed, `0xFF11 = 0x00` +
  `0xFFFF = 0x01` hangs deterministically (even when executed atomically inside
  firmware with `dwc3_disconnect()`, `spin2(200)`, `EA = 0`, `spi_init()`, and
  `0xFF13/FF12/FF11/FFFF`), leaving the device off USB until physically
  replugged. `MS_CAP2_COLD_RESET` and `flash --reboot` Mask ROM reload
  therefore remain strictly V3 S-series only.
- **`ms213x flash --reboot` behavior**: `ms213x flash` probes `0xA0 0x06`
  (`GET_INFO2`) to check `MS_CAP2_COLD_RESET`. Only after 100% SHA-256 readback
  verification succeeds on a V3 S-series device advertising
  `MS_CAP2_COLD_RESET` does `--reboot` send `0xFC 0x5A 0xA5 0x3C` and wait for
  normal-mode re-enumeration (`345f:2132` / `345f:2133`) with no USB replug
  needed (reporting an explicit warning and replug instructions if
  re-enumeration times out). On V2, stock firmware, or older open firmware
  without `MS_CAP2_COLD_RESET`, `--reboot` keeps soft `exit_hid_only()` and
  explicitly tells the user to unplug and replug USB to cold-boot the new
  firmware. `ms213x dump` always uses soft `exit_hid_only()` only.
- **Hardware pin-1 CS# / pin-2 SO rescue (hard-brick recovery)**: If SPI flash
  is corrupted or unbootable, shorting SPI NOR pin 1 (`CS#`) or pin 2
  (`SO` / `DO`) to GND during USB plug-in prevents valid flash header reads and
  forces Mask ROM fallback (`534d:2130` or `534d:2131` on non-S, `345f:0001` on
  S). Release the pin once enumerated and reflash with
  `--in-recovery --no-backup-check --reboot`.
- **External 3.3V SPI programmer**: Disconnect USB power first, clip onto the
  SOIC-8 SPI NOR flash, and write the backup with `flashrom`.
