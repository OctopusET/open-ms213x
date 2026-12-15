# USB DWC3, UVC/UAC, HID Protocol, Config, and SPI Flash

Sources: `firmware/src/{dwc3,uvc,usb_desc,hid,cfg,spi}.c`, `host/src/proto/{wire,cfg,image}.rs`, `host/src/chip/{flash,flash_ops,status}.rs`.

## DWC3 Endpoints and Silicon Errata

8051 accesses DWC3 MMIO (`0xC110..0xC89F`) via SFR Window A (`0xD1..0xD6`) and the private 64 KiB USB DMA RAM via SFR Window B (`0xD9..0xDE`), both 32-bit LE and `EA = 0`-bracketed. See [registers.md](registers.md#usb-controller-dma-ram-map-via-sfr-window-b-0x00000xffff) for the Window B map.

| Phys EP | USB Addr | Class / Type | TX FIFO | Max Packet (SS / HS / FS) |
|---|---|---|---|---|
| 0 / 1 | `0x00` / `0x80` | Control EP0 | 0 | 512 / 64 / 64 B |
| 4 | `0x02` | UAC 1.0 Adaptive Iso OUT (`MS_UAC_OUT=1`) | - (OUT) | 192 B (MS2131S, 48 kHz 16-bit 2ch) |
| 5 | `0x82` | UAC 1.0 Sync Iso IN | 2 | 192 B (V2 / V3 Alt 2), 576 B (V3 Alt 1/3 / 6ch), 864 B (`-Duac_6ch_24bit`) |
| 7 | `0x83` | UVC Bulk IN | 3 | 1024 B (burst 16) / 512 B / 64 B |
| 9 | `0x84` | HID Intr IN | 4 | 64 B |

DWC3 rules enforced in `dwc3.c` and `uvc.c`:
- **Mask `DCTL.ULSTCHNGREQ [8:5]`**: `dwc3_dctl_write_safe()` clears `[8:5]` before writing `DWC3_DCTL` (`0xC704`) to prevent spurious link state changes.
- **USB 2.0 PHY suspend guard**: At `speed <= HS`, `dwc3_send_ep_cmd()` clears `GUSB2PHYCFG0` (`0xC200`) `SUSPHY | ENBLSLPM` (`(1<<6) | (1<<8)`) around `DEPCMD` so `CMDACT` never hangs on a suspended UTMI clock.
- **ISOC `UPDATETRANSFER` `CMDACT`**: `dwc3_send_ep_cmd()` clears `CMDACT | CMDIOC` on `UPDATETRANSFER` only for non-isoc endpoints (`type != 1`). Isochronous EPs (`type == 1`) MUST keep `CMDACT` set.
- **EP5 isochronous audio (`0x82`)**:
  - Reject `SETSTALL` and `CLEARSTALL` on isoc EPs (`type == 1`).
  - `dwc3_audio_in_stop()` writes `REG_AUD_SBLK_CTL = 0x00` **before** `ENDTRANSFER | HIPRI_FORCERM | CMDIOC` and holds `TRANSFER_STARTED | END_TRANSFER_PENDING` until `EPCmdCmplt`. On V3, `dwc3_audio_in_enable()` defers reconfiguration via `aud_reconfig_pending` until `EPCmdCmplt` finishes teardown.
  - On `XferNotReady`, `dwc3_audio_in_start()` arms `REG_AUD_SBLK_CTL = 0x05` and retries `STARTTRANSFER` in 8-uframe shift-only steps on `BUS_EXPIRY` (`status == 2`).
- **EP7 bulk video (`0x83`)**:
  - `UVC_HDR_ACTIVE = 0x00008C0C` (`bHeaderLength=12`, `EOH | SCR | PTS`, `ERR=0`). Stock `0xCC` causes Linux `uvcvideo` to flag frame 0 with `V4L2_BUF_FLAG_ERROR`.
  - `VC_HEADER.dwClockFrequency` matches the hardware `PTS`/`SCR.stc` PLL counter (`150000000` Hz on V3 Frac PLL1, `125333333` Hz on V2 Integer PLL1/2, `24 MHz / 3 * 94 / 3 / 2`). On Linux, `uvcvideo.hwtimestamps=1` uses hardware `PTS`/`SCR` to recover pre-packet-0 SOE latency (otherwise `v4l2_buffer.timestamp` is packet-0 USB arrival time).
  - `uvc_stream_stop_ep7()` MUST execute in strict order:
    1. Issue `ENDTRANSFER | HIPRI_FORCERM` (`CMDIOC = 0`).
    2. Write `REG_ISO_PKT_SIZE16 = 0x80` to flush the streamer FIFO while `REG_ISO_CTL` is still active (`0x89`). Flushing after `REG_ISO_CTL = 0x80` is a silicon no-op that leaves FIFOs wedged full.
    3. Write `REG_ISO_CTL = 0x80` to park the streamer.
    4. Wait ~200 us via ISR-local NOP loop (`t = 800` at 48 MHz, `400` at 24 MHz, satisfying DWC3 `>= 100` us settle).
  - Unconditionally rewrite `DMA_EP7_LINK_TRB` in `uvc_stream_start()`.
  - On V3, `uvc_on_ep7_clear_halt()` calls `HOME`-resident `uvc_s_video_park_isr()` before clearing halt.
  - Never issue `CLEARSTALL` while `TRANSFER_STARTED == 1` or `ISO_CTL != 0x80`, and never on `hold_stream` resume (preserves USB 3.0 `tSeq` for clean `ERDY TP`).

## UVC and UAC Class Topology

Normal mode exposes 5 composite interfaces (IAD `EF/02/01`), or 6 when `MS_UAC_OUT=1` (`ms2131s`, `ms2131s-hud`, or `-Duac_out=true`):
- **IF 0 (VC) + IF 1 (VS, Bulk IN `0x83`)**: `IT(1) -> PU(2) -> [optional XU(4)] -> OT(3)`.
  - Formats (`bFormatIndex`): `1` YUY2 (V2: 6 frames `<= 2560x1440@30`, V3 SS: 7 frames `<= 4K30/25`), `2` MJPEG (V2: 6 `<= 2560x1440@30`, V3 SS: 8 `<= 1080p240 / 1440p144 / DCI 4K60`), `3` NV12 (V3: 7 `<= 1080p120 / 1440p60 / 4K30`), `4` RGB24 (V3: 5 `<= 1080p60`).
  - `PU(2)`: Brightness (`0x02`), Contrast (`0x03`), Hue (`0x06`), Saturation (`0x07`) on `0..100` (def 50), Sharpness (`0x08`) on `0..1`, and V2-only Backlight Compensation (`0x01`, `0..1`, `bmControls = [0x1F, 0x01]`) mapped to `cfg_live.aspect_mode`.
  - Optional `XU(4)` (`-Dxu=true`, GUID ASCII `"MS213XCFGXU00001"`): 8 single-byte controls mapped 1:1 to `MSCF` keys:

| XU `CS` | `MSCF` Key | Field | Range |
|---|---|---|---|
| `1` | `0` | `nosig_mode` | `0` colorbar, `1` hold_stream |
| `2` | `1` | `raw_bypass_mode` | `0..3` |
| `3` | `2` | `sharpness` | `0..1` |
| `4` | `3` | `mjpeg_q_default` | `0` auto, `1..4` Q0..Q3 |
| `5` | `5` | `spdif_out_mode` | `0..1` (`0` max if unsupported) |
| `6` | `6` | `edid_mode` | `0` auto DDC, `1` fallback |
| `7` | `19` | `aspect_mode` | `0` stretch, `1` aspect (V2 only) |
| `8` | `20` | `deinterlace` | `0` auto, `1` bypass |

- **IF 2 (AC) + IF 3 (AS IN, Sync Iso IN `0x82`, `bmAttributes = 0x0D`)**: `IT(1, 0x0602) -> FU(2, Master Mute) -> OT(3, 0x0101)` ([audio.md](audio.md)). With `MS_UAC_OUT=1`, **IF 4 (AS OUT, Adaptive Iso OUT `0x02`, `bmAttributes = 0x09`)** adds headphone DAC playback via `FU(5, Master Mute)`.
- **IF 4 (or IF 5 with `MS_UAC_OUT=1`) (HID, Intr IN `0x84`)**: Vendor command channel.

## HID Vendor Transport, Hazards, and Opcodes

### Framing and Stock Firmware Hazards

Every vendor command is an 8-byte payload over HID Feature `SET_REPORT` / `GET_REPORT` on EP0. Inspect HID report descriptor length first:

| Desc Len | Framing | `wValue` | Wire Len | Targets |
|---|---|---|---|---|
| 23 B | Unnumbered Report 0 | `0x0300` (accepts `0x03xx`) | 8 B (`payload[0..8]`) | V2 normal mode only |
| 54 B | Numbered Report 1 (+ Bulk 2/3) | `0x0301` (`0x0302` 64 B, `0x0303` 4096/4097 B) | 9 B (`[0x01, payload[0..8]]`) | V3 normal mode and ALL `345f:0001` recovery modes |

- **Report 0 bricks stock V3 and recovery**: Stock V3 routes `wValue != 0x0301` directly to `flash_write(0)`. Open V3 STALLs `0x0300` and malformed reports. Open V2 normal accepts `wValue_hi == 0x03`, `wLength == 8` for `libhsdaoh` compatibility (`0x0300 | opcode`), while V2 recovery strictly enforces `0x0301` / 9 B.
- **Normal-mode SPI write gate and DMA alias**: Open firmware STALLs all general HID SPI flash write/erase opcodes (`0x34`, `0xF6`, `0xF8`, `0xFB`, `0xFE`, `0xFF`, bulk OUT Reports 2/3) in normal mode (`recovery_mode == 0`). The only normal-mode flash write/erase path is `0xA0 0x0B` (`NVS_CMD`), hardcoded to the 2-sector NVS pair, deferred from `usb_isr` to the main loop (`nvs_poll()`), and guarded by JEDEC `spi_flash_size_bytes()` and `codec_i2c_busy == 0` on MS2131S. Because `DMA_HID_BULK_OUT` (`0x0000`) and `DMA_HID_BULK_IN` (`0x4000`) alias `DMA_VIDEO_A`, bulk IN Reports 2/3 are rejected while UVC video is active. While `codec_i2c_busy != 0`, SPI opcodes and `P2`/`SPIM_*`/`PIN_MUX` writes are blocked.
- **Multi-interface V3 discovery and Report 3 sizing**: Prefer `usagePage == 0xFF00` over `0`, and parse Report 3 count from the descriptor (`4095` -> 4096 B wire, or `4096` -> 4097 B on Windows).
- **Recovery (`345f:0001`) has 0 endpoints**: Linux `usbhid` creates no `/dev/hidraw*` node. `ms213xtool` uses raw USB EP0 (`nusb`), reading exact `wDescriptorLength` from the config descriptor (oversized reads leak DMA RAM on stock V2).
- **Stock V2 recovery unshifted Report 1**: Stock V2 `345f:0001` overwrites byte 0 with `0x01` without shifting. Avoid `0xF5`/`0xF7` there and use `0xE7` + Report 3 instead. Open firmware stages replies in `hid_tx[9]`.
- **Stock MS2130S SPI hang**: Boots with `PIN_MUX = 0x00`, `SPIM_CFG = 0x10`, `P3.2 = 1`, so any SPI opcode hangs EP0 until power cycle. `ms213xtool::chip` checks `0xF01F` and `SFR 0xC7` first. Open firmware initializes SPI at boot and uses bounded polls.

### HID Vendor Opcodes (`firmware/src/hid.c`)

| Op | Name | Request (`cmd_buf[0..7]`) | Behavior / Reply |
|---|---|---|---|
| `0x34` | `WRITE_FLASH_4` | `34 A2 A1 A0 D0..D3` | Program 4 B to 24-bit SPI addr (recovery only) |
| `0xA0` | `OPEN_CFG` | `A0 sub arg0 arg1 ...` | Open config, caps, live EDID, mixer, pattern generator, live OSD, NVS (`0x00..0x0B`) |
| `0xB5` | `READ_DATA` | `B5 aH aL 00 ...` | Read 4 B IDATA (`aH==0`) or XDATA (`aH!=0`) into `[3..6]`. Double-read windows (`0xF800..3F`, `0xFE00..6F`, `0xF300..F4FF`) return 1 B in `[3]`. `0xE000..EFFF` pre-reads word base |
| `0xB6` | `WRITE_ONE_BYTE` | `B6 aH aL val ...` | Write 1 B XDATA (`0xF202` -> `0xD002`). `B6 DD FF 5A` or non-zero to `XRAM_REENUM_FLAG` soft-reenumerates |
| `0xC5` | `READ_SFR_DATA` | `C5 sfr 00 ...` | Read whitelisted SFR (23 V2 / 27 V3, never `0xFF`) into `[2]` |
| `0xC6` | `WRITE_SFR_DATA` | `C6 sfr val ...` | Write whitelisted SFR (23 V2 / 26 V3, `0xFD` RO, never `0xFF`) |
| `0xE7` | `BULK_ARM` | `E7 00 A2 A1 A0 lenH lenL sel` | Arm SPI bulk Report 2 (63 B) or 3 (4095 B). `sel != 0` ignored on V3 |
| `0xF4` | `FLASH_SIZE` | `F4 00 ...` | JEDEC `0x9F` size (BE32): `[1..4]` V3 (`[0]=0xF4`), `[2..5]` V2 (`[1]=0xF4`) |
| `0xF5` | `READ_FLASH_8` | `F5 A2 A1 A0 ...` | Read 8 B from SPI into `cmd_buf[0..7]` |
| `0xF6` | `WRITE_FLASH_1` | `F6 A2 A1 A0 D0 ...` | Program 1 B to SPI (recovery only) |
| `0xF7` | `READ_FLASH_BURST` | `F7 01 A2 A1 A0` / `F7 00 ... oH oL` | Set base or read 8 B at `base + ofs` (`<= 4088`) |
| `0xF8` | `WRITE_FLASH_BRST` | `F8 01 A2 A1 A0 lH lL` / `F8 00 D0..D5` | Set base/len (`<= 4096`) or stream up to 6 B (recovery only) |
| `0xFB` | `ERASE_SECTOR` | `FB A2 A1 A0 ...` | Erase 4 KiB sector (`0x20`, fallback `0xD8`/`0x52`, recovery only) |
| `0xFC` | `HID_ONLY_SET` | `FC flag ...` | `0x00` exit recovery, `0x01` enter `345f:0001`. Recovery only: exact `FC 5A A5 3C` triggers atomic Mask ROM cold reset |
| `0xFD` | `ERASE_PENDING` | `FD 00 ...` | Clears `hid_spi_todo`, reports `erase_pending` in `[2]` |
| `0xFE` | `ERASE_CHIP` | `FE 00 ...` | Trapped into safe `spi_erase_fw_region()` (recovery only, never full chip erase) |
| `0xFF` | `ERASE_DEFER` | `FF 00 ...` | Arms deferred `spi_erase_fw_region()` in main loop (recovery only) |

Live CLI register access (`ms213xtool reg read`/`reg write`) is covered in [development.md](development.md#telemetry-and-register-peeking-status-reg).

## 48-Byte `MSCF` Config Block and `0xA0` Protocol

`struct ms_cfg_blob` (`firmware/src/cfg_blob.c`) lives in `__code` and is read via a `volatile __code` pointer in `cfg.c` so `ms213xtool image patch` changes are never constant-folded. `tools/mkimage.py` stamps `edid_code_addr` and `crc16` at build time.

| Ofs | Len | Field | Value / Description |
|---|---|---|---|
| `0x00` | 4 B | `magic` | `"MSCF"` (`4D 53 43 46`) |
| `0x04` | 1 B | `schema_ver` | `1` |
| `0x05` | 1 B | `struct_len` | `48` (`0x30`) |
| `0x06` | 1 B | `target_id` | `0x30` MS2130, `0x31` MS2131, `0x32` MS2130S, `0x33` MS2131S |
| `0x07` | 1 B | `cap_flags` | b0 `HDMI_TX`, b1 `SPDIF_OUT`, b2 `EXT_CODEC`, b3 `UVC_XU`, b4 `FLASH_SAVE` (`0x10`, all 4 chips), b5 `S_SERIES`, b6 `OSD`, b7 `ASPECT_MODE` |
| `0x08` | 3 B | `fw_ver` | `{major, minor, patch}` |
| `0x0B` | 1 B | `policy_offset` | `22` (`0x16`) |
| `0x0C` | 2 B | `edid_code_addr` | LE16 CODE address of `fallback_edid` |
| `0x0E` | 2 B | `edid_len` | LE16 `256` |
| `0x10` | 6 B | `meta_reserved` | `0x00` |
| `0x16` | 24 B | `body` | Mutable `cfg_live`: `[0]` `nosig_mode`, `[1]` `raw_bypass_mode`, `[2]` `sharpness`, `[3]` `mjpeg_q_default`, `[4]` `mjpeg_vehc_mode`, `[5]` `spdif_out_mode`, `[6]` `edid_mode`, `[7..10]` `pu_def[4]` (B/C/H/S), `[11..18]` `serial_override[8]` (ASCII digits or `0xFF`x8), `[19]` `aspect_mode`, `[20]` `deinterlace`, `[21]` `rgb_limit` (V2 only: `0` auto, `1` off, `2` on), `[22..23]` `reserved` |
| `0x2E` | 2 B | `crc16` | LE16 CRC-16/CCITT-FALSE (poly `0x1021`, init `0xFFFF`) over `[0..45]` |

### `0xA0` Subcommands (`0x00..0x0B`)

Replies echo `0xA0` in `[0]` and `sub | 0x80` in `[1]`. Subcommands `0x00..0x0A` never touch SPI flash (`cfg_live`, `mixer_state`, and status stay in RAM). `0x0B` (`NVS_CMD`) reads status (`act=0`, read-only) or arms deferred main-loop 2-sector SPI NVS save/reset (`act=1..2`).

| Sub | Name | Request `[0..3]` | Reply `[2..7]` |
|---|---|---|---|
| `0x00` | `GET_INFO` | `A0 00 ...` | `schema_ver, target_id, cap_flags, cfg_source (0=code, 1=ram, 2=fallback, 3=recovery, 4=flash_nvs), fw_major, fw_minor` |
| `0x01` | `GET_LIVE` | `A0 01 ofs ...` | `ofs, live[ofs..ofs+3], err` |
| `0x02` | `GET_DEFAULT` | `A0 02 ofs ...` | `ofs, default[ofs..ofs+3], err` |
| `0x03` | `SET_KEY` | `A0 03 key val` | `key, val_or_0, 0, 0, 0, err` (`0` OK, `1` bad key, `2` range, `3` unsupported, `4` recovery) |
| `0x04` | `RESET_RAM` | `A0 04 ...` | `0, 0, 0, 0, 0, err` (reloads `ms_cfg_default` + resets EDID override) |
| `0x05` | `EDID_CMD` | `A0 05 act hold` | `act, hold, 0, 0, 0, err` (`0` restore, `1` apply `0x2100`, `2` HPD pulse, `hold` in 10 ms ticks) |
| `0x06` | `GET_INFO2` | `A0 06 ...` | `cap2_flags, fw_patch, 0, 0, 0, err` (works in normal + recovery, `cap2_flags`: b0 `COLD_RESET` `0x01`, b1 `AUDIO_MIXER` `0x02`, b2 `UAC_OUT` `0x04`, b3 `TESTGEN` `0x08`, b4 `LIVE_OSD` `0x10`) |
| `0x07` | `MIXER_GET` | `A0 07 page ...` | `page=0`: `0, capture, monitor, balance, flags (b0 mic_mute, b1 hp_mute, b2 mic_plugged, b3 codec_inited, b4 uac_out_active), err`. `page=1`: `1, mic_gain, adc_vol, hp_vol, 0, err` (MS2131S, `err=3` elsewhere) |
| `0x08` | `MIXER_SET` | `A0 08 param val` | `param, val_or_0, 0, 0, 0, err` (`param 0..7`, or `0xFF` reset with `val=0`, sets `mixer_dirty`) |
| `0x09` | `TESTGEN` | `A0 09 act [mode flags]` | `act=0` status, `act=1` set (`mode 0..4`, `flags b0=force`), reply `mode, flags, active, cur_format, 0, err` (S-series V3, `err=3` on V2) |
| `0x0A` | `OSD_CMD` | `A0 0A act [arg0 arg1]` | `act=0` status, `act=1` begin (`len` BE16 `1..10010`), `act=2` commit (`arg0 b0=force`), `act=3` clear, reply `state_flags, rem_hi, rem_lo, 0, 0, err` (S-series V3, `err=3` on V2) |
| `0x0B` | `NVS_CMD` | `A0 0B act ...` | `act=0` status (read-only), `act=1` save, `act=2` reset, reply `state (0=idle, 1=pending, 2=busy), last_err (0=ok, 1=recovery, 2=flash_size, 3=codec_busy, 4=spi_fail, 5=bad_arg), flags (b0 has_saved, b1 flash_ok, b2 active_sec, b3 mixer_saved), active_slot (0..127 or 0xFF), seq_lo, err` |

### 2-Sector Ping-Pong SPI NVS (`firmware/src/cfg_nvs.c`, `MS_CAP_FLASH_SAVE = 0x10`)

- **Sector map and capacity guard**:
  - **V2 (`ms2130`, `ms2131`)**: Sector 0 `0x10000..0x10FFF`, Sector 1 `0x11000..0x11FFF`. Requires `spi_flash_size_bytes() >= 128 KiB` (`0x20000`).
  - **V3 (`ms2130s`, `ms2131s`)**: Sector 0 `0x1D000..0x1DFFF`, Sector 1 `0x1E000..0x1EFFF` (safely between OSD slot 0 `0x1A000..0x1C7FF` and OSD slot 1 `0x1F000..0x217FF`). Requires `spi_flash_size_bytes() >= 256 KiB` (`0x40000`).
  - Undersized flash (`0`, `< 128 KiB` V2, or `< 256 KiB` V3) skips NVS at boot (`nvs_flash_ok = 0`) and rejects `Save`/`Reset` with `last_err = 2` (`NVS_ERR_FLASH_SIZE`) and `CFG_ERR_UNSUPPORTED` (`3`), emitting 0 SPI write/erase opcodes.
- **32-byte slot format (`128` slots per 4 KiB sector)**: `[0..1]` `"NV"`, `[2]` `version=1`, `[3]` `flags` (`b0` policy, `b1` mixer valid), `[4..7]` LE32 `seq` (`1..0xFFFFFFFE`), `[8..20]` 13 policy bytes + `[21..29]` 9 MS2131S mixer bytes on V3 (or `[8..21]` 14 policy bytes including `rgb_limit` on V2), `[30..31]` LE16 CRC-16/CCITT-FALSE over `[0..29]`. `serial_override` is never stored in NVS.
- **Power-fail safe rollover and deferred execution**: Appends slots `0..127` in the active sector. On rollover, it erases the alternate sector if dirty, writes and readback-verifies `seq + 1` at alternate sector slot `0` **before** erasing the full previous sector via `spi_erase_4k_only()`. `usb_isr` only arms `nvs_pending_op`. Main-loop `nvs_poll()` executes flash operations when `recovery_mode == 0`, `spi_flash_size_bytes()` passes, and `codec_i2c_busy == 0` (on `MS_HAS_EXT_CODEC=1`, waiting up to 500 ms for I2C idle before returning `NVS_ERR_CODEC_BUSY = 3`). `usb_reenumerate()` exiting recovery reloads NVS via `nvs_boot_load()`.

Live telemetry mirror (`XRAM_TELEMETRY_BASE`, `0x1F20..0x1F3F`) is documented in [registers.md](registers.md#live-telemetry-mirror-0x1f200x1f3f).

## SPI NOR Master, Flash Containers, Safe Erase, and Recovery

### SPI Master (`SFR 0xC7..0xCA`)

Active-low CS# on `P2.2` (`P3.2 = 0` output, `REG_PIN_MUX` `0xF01F[4] = 1`, `0xF01F[7] = 0`): `SPIM_CFG` (`0xC7 |= 0xD0`), `SPIM_CMD` (`0xC8`, b7 `SPIM_DONE`, `0xC0` arm), `SPIM_DATA` (`0xC9`), `SPIM_CTRL` (`0xCA &= ~0xC0` single-byte). `spi_write_cur()` splits on 256 B pages (`0x06` WREN, `0x02` PP, poll `0x05` WIP). `spi_erase_sector_cur()` tries 4 KiB `0x20` (writing witness `0x55` if byte 0 is already `0xFF`), falling back to 64 KiB `0xD8` or 32 KiB `0x52`. `spi_erase_4k_only()` (used by NVS) executes strictly `0x20` with full-sector `0xFF` verification and zero `0xD8`/`0x52` fallback or `0x55` witness byte.

### V2, V3a, and V3b Flash Container Layouts and Checksums

48-byte (`0x30`) header mirrored by Mask ROM to XDATA `0x1FD0..0x1FFF`:

| Offset | Len | Field | Notes |
|---|---|---|---|
| `0x00..0x01` | 2 B | `magic` | `0x3C 0xC3` |
| `0x02..0x03` | 2 B | `code_len` | BE16 (`<= 0xFC00` V2, `0x8000` V3 signaling 3 x 32 KiB = `0x18000` banked) |
| `0x04..0x07` | 4 B | `vid`, `pid` | BE16 overrides (`0xFFFF` = firmware default) |
| `0x08` | 1 B | `flags` | b7 (`0x80`) = external SPI flash |
| `0x0C..0x0F` | 4 B | `build_stamp` | Excluded from `hsum16` |
| `0x10..0x1F` | 16 B | `video_slot` | Length-prefixed ASCII video name (`0xFF` unused) |
| `0x20..0x2F` | 16 B | `audio_slot` | Length-prefixed ASCII audio name (`0xFF` unused) |

Checksums: `hsum16` is the BE16 wrapping byte sum over `hdr[0x02..0x0B]` + `hdr[0x10..0x2F]`, and `csum16` is the BE16 wrapping sum over code bytes.

| Layout | Targets | Flash Map | Trailer | Serial Offset |
|---|---|---|---|---|
| **V2 Flat** | MS2130/31 | `0x00000..0x0002F` hdr, `0x00030..+len-1` flat code (`<= 63 KiB`), 4 B trailer | `0x30 + code_len` | `0x00FC40` (8 B) |
| **V3a Banked** | MS2130S/31S | `0x00000..0x0002F` hdr, `0x00030..0x1802F` 96 KiB (`HOME` + `BANK0` with `0xFFD0..0xFFFF` mirroring `HOME 0x7FD0..0x7FFF` + `BANK1`), 4 B trailer (98,356 B) | `0x18030..0x18033` | `0x018040` (16 B open FW / 8 B factory) |
| **V3b + OSD** | MS2130S/31S (`-Dosd`) | V3a + `0xFF` pad (`0x18034..0x19FFF`) + OSD slot 0 (`0x1A000..0x1C719`, 260x77 4 bpp, 10,010 B, unchecksummed) + pad to `0x1C800` (116,736 B) | `0x18030..0x18033` | `0x018040` |

USB `iSerial` (`str3`) resolution priority:
1. `MSCF` `serial_override` (8 ASCII digits).
2. Explicit flash serial (`0x00FC40` 8 B on V2, `0x018040` 16 ASCII digits on V3).
3. JEDEC `0x4B` 128-bit SPI UID fallback (`8x 0xFF` mode-bit reset, then `0x4B 0x00 0x00 0x00 0xFF` + 16 B -> 32 uppercase hex chars, rejecting all-`0x00` and all-`0xFF`, enabled on all 4 chips via `MS_ENABLE_SPI_UID=1`, with `MS_UAC_6CH` incrementing the last hex nibble `+1`/`+2` mod 16).
4. Fixed `"20210623"` fallback (`"32601202"` on HS).

### Safe Erase (`0xFE`) and Recovery Paths

- **Sector-only erase**: `ms213xtool flash write` erases only needed 4 KiB sectors via `0xFB`, preserving serials, V2/V3 NVS (`0x10000..0x11FFF` / `0x1D000..0x1EFFF`), and `>= 0x019000`. Open firmware also traps `0xFE`/`0xFF` in `spi_erase_fw_region()`: saves serial, erases only `0x0000..0xFFFF` (V2, 16 sectors) or `0x00000..0x18FFF` (V3, 25 sectors), restores serial, and leaves V2/V3 NVS and `>= 0x019000` (OSD slots) intact.
- **Software recovery (`345f:0001`)**: `0xFC 0x01` soft-reenumerates as `345f:0001`:
  ```sh
  ms213xtool flash write --in-recovery --no-backup-check --reboot <img.bin>
  ```
- **S-series atomic Mask ROM cold reset (`0xFC 0x5A 0xA5 0x3C`)**: Advertised by `GET_INFO2` (`MS_CAP2_COLD_RESET = 0x01`), accepted **only in V3 recovery mode** (`recovery_mode != 0`). `chip_cold_reset()` runs in `HOME` (`MS_NONBANKED`):
  1. Wait EP0 status + `spin2(5)`, permanently mask interrupts (`EA = 0`, `IE = 0x00`), call `dwc3_disconnect()`.
  2. 400 ms USB pull-off (`spin2(200)` twice) + `XBYTE[0xF21E] = 0x58` so host xHCI sees a clean SS disconnect without `error -71`.
  3. Quiesce peripherals surviving `SFR_FE = 0x01`: stop Timer 0/1 (`TR0 = 0`, `TR1 = 0`, `0xF051 = 0`, `0xF054 = 0`), close SDRAM window (`0xF058 = 0`), disable SDRAM video windows (`0xF581 &= ~0x01`, `0xF58B &= ~0x80`), hold capture (`0xF050 |= 0x01`), clear `XRAM_REENUM_FLAG = 0`.
  4. Run `spi_init()`, set `P2_2 = 1`, and wait `delay_units(5)` before Mask ROM `0x03` read.
  5. Zero-gap Bank 0 handoff: `crt_bank0_select()` (`SFR 0xFF = 0`) -> `CPU_CLK_SFR = 0x00` (24 MHz) -> 4x `NOP()` -> `SFR_FA = 0x00` (Mask ROM remap) -> `SFR_FE = 0x01` (**0 NOPs between `SFR_FA` and `SFR_FE`**) -> infinite `NOP()` loop. Separate HID packets or NOPs between `SFR_FA` and `SFR_FE` risk fetching Mask ROM bytes or ISR vectors under SRAM code.
- **Non-S V2 atomic Mask ROM cold reset (`0xFC 0x5A 0xA5 0x3C`)**: Also advertises `MS_CAP2_COLD_RESET` in V2 recovery mode. `chip_cold_reset()` disconnects DWC3, holds `REG_USB_RST_CTL` (`0xF00B[1:0] = 0`) across `0xFFFF = 0x01`, clears `GUSB3PIPECTL0`/`GUSB2PHYCFG0` `SUSPHY` before `DCTL.CSFTRST`, drains 4 bytes from `SPIM_DATA` RX FIFO, and executes `0xFF13 = 0`, `0xFF12 = 0`, `0xFF11 = 0`, `0xFFFF = 1` (~1.0 s Mask ROM reload, no replug).
- **`ms213xtool flash write --reboot`**: Sends `0xFC 0x5A 0xA5 0x3C` only after 100% SHA-256 readback passes when `MS_CAP2_COLD_RESET` is advertised (both V2 and V3, ~1.0-1.2 s Mask ROM reload, no replug). Otherwise runs soft `exit_hid_only()` and prompts for USB replug. `ms213xtool flash dump` always uses soft `exit_hid_only()`.
- **Hard-brick rescue**: Short SPI NOR pin 1 (`CS#`) or pin 2 (`SO`) to GND while plugging USB in to force Mask ROM (`534d:2130/2131` V2, `345f:0001` V3), release once enumerated, and flash with `--in-recovery --no-backup-check --reboot`. Alternatively, disconnect USB power completely and flash the SOIC-8 chip with a 3.3 V external SPI programmer (`flashrom`).
