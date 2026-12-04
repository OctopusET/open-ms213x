// SPDX-License-Identifier: GPL-2.0-only

//! V1/V2/V3/V3b firmware container parser, checksum verifier, build-stamp decoder,
//! C51 `__DATE__` scanner, EDID scanner, per-unit flash serial extractor, and z6 OSD inspector.
//!
//! Safety invariant: this module NEVER extracts, prints, or exports HDCP private keys.

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ProtoError;
use crate::cfg::{
    MscfBlob, TARGET_MS2130, TARGET_MS2130S, TARGET_MS2131, TARGET_MS2131S, V3_BANK0_MIRROR_DST,
    V3_COMMON_MIRROR_SRC, V3_MIRROR_LEN, find_mscf_in_code, inspect_mscf_in_code,
};
use crate::chip::ChipFamily;
use crate::edid::{EdidSummary, scan_edids};

pub const HEADER_LEN: usize = 0x30;
pub const TRAILER_LEN: usize = 4;
pub const V2_MAX_CODE_LEN: usize = 0xFC00;
pub const V3_BANKED_CODE_LEN: usize = 0x18000;
pub const V3_TRAILER_END: usize = HEADER_LEN + V3_BANKED_CODE_LEN + TRAILER_LEN;
pub const MAX_SPI_FLASH_LEN: usize = 0x100_0000;

// V3b OSD bitmap slots (260x77, 4bpp grayscale/alpha = 130 B/row * 77 rows = 10010 B)
pub const OSD_SLOT0_OFFSET: usize = 0x1A000;
pub const OSD_SLOT1_OFFSET: usize = 0x1F000;
pub const OSD_WIDTH: u16 = 260;
pub const OSD_HEIGHT: u16 = 77;
pub const OSD_BYTE_LEN: usize = 10_010;
pub const OSD_SLOT0_PADDED_END: usize = 0x1C800;
pub const OSD_SLOT1_PADDED_END: usize = 0x21800;

// Per-unit 8-digit decimal serial addresses in full SPI flash dumps
pub const FLASH_SERIAL_OFFSET_V2: usize = 0x0FC40;
pub const FLASH_SERIAL_OFFSET_V3: usize = 0x18040;
pub const FLASH_SERIAL_LEN: usize = 8;

/// Container storage magic class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MagicClass {
    /// `3C C3`: MS2130 / MS2131 / MS2130S / MS2131S / MS9132 SPI flash.
    SpiFlash3cC3,
    /// `C3 3C`: MS9120 SPI flash.
    SpiFlashC33c,
    /// `A5 5A`, `5A A5`, `96 69`, `69 96`, `08 16`, `32 64`: MS2109 / MS2106 EEPROM.
    EepromV1,
}

impl MagicClass {
    pub fn classify(magic: [u8; 2]) -> Option<Self> {
        match magic {
            [0x3C, 0xC3] => Some(Self::SpiFlash3cC3),
            [0xC3, 0x3C] => Some(Self::SpiFlashC33c),
            [0xA5, 0x5A]
            | [0x5A, 0xA5]
            | [0x96, 0x69]
            | [0x69, 0x96]
            | [0x08, 0x16]
            | [0x32, 0x64] => Some(Self::EepromV1),
            _ => None,
        }
    }

    pub const fn is_spi_flash(self) -> bool {
        matches!(self, Self::SpiFlash3cC3 | Self::SpiFlashC33c)
    }
}

/// High-level firmware container classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerKind {
    V1Eeprom,
    V2Flat,
    V3Banked,
    V3bBankedOsd,
    Ms9120Flash,
}

impl ContainerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V1Eeprom => "V1 (EEPROM)",
            Self::V2Flat => "V2 (flat SPI flash)",
            Self::V3Banked => "V3 (banked SPI flash)",
            Self::V3bBankedOsd => "V3b (banked SPI flash + OSD)",
            Self::Ms9120Flash => "MS9120 (SPI flash)",
        }
    }
}

impl fmt::Display for ContainerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Decoded 4-byte build stamp at header offsets `0x0C..0x0F`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "encoding", rename_all = "snake_case")]
pub enum BuildStamp {
    Unset,
    BinaryCentury {
        year: u16,
        month: u8,
        day: u8,
    },
    BcdCentury {
        year: u16,
        month: u8,
        day: u8,
    },
    BinaryShort {
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
    },
    OpaqueVersion {
        bytes: [u8; 4],
    },
}

impl fmt::Display for BuildStamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Unset => f.write_str("unset"),
            Self::BinaryCentury { year, month, day } | Self::BcdCentury { year, month, day } => {
                write!(f, "{year:04}-{month:02}-{day:02}")
            }
            Self::BinaryShort {
                year,
                month,
                day,
                hour,
            } => write!(f, "{year:04}-{month:02}-{day:02} {hour:02}:00"),
            Self::OpaqueVersion { bytes } => {
                write!(
                    f,
                    "{:02X} {:02X} {:02X} {:02X}",
                    bytes[0], bytes[1], bytes[2], bytes[3]
                )
            }
        }
    }
}

/// Length-prefixed 16-byte ASCII USB descriptor override slot (`0x10..0x1F` or `0x20..0x2F`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StringSlot {
    pub value: Option<String>,
    pub length_byte: u8,
    pub residue: Vec<u8>,
}

/// Parsed 48-byte firmware container header (used for both files and XDATA `0x1FD0` mirrors).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderInfo {
    pub magic: [u8; 2],
    pub magic_class: MagicClass,
    pub code_len_field: u16,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub flags: u8,
    pub external_spi_flash: bool,
    pub reserved: [u8; 3],
    pub v1_hook_byte: Option<u8>,
    pub build_stamp: BuildStamp,
    pub raw_stamp: [u8; 4],
    pub video_slot: StringSlot,
    pub audio_slot: StringSlot,
}

/// Decoded EDID summary along with its byte offset in the image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageEdidMatch {
    pub offset: usize,
    pub summary: EdidSummary,
}

/// Per-unit 8-digit decimal serial found in a full SPI flash dump.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashSerial {
    pub offset: usize,
    pub serial: String,
}

/// Inspection summary for a V3b 10 KiB 4bpp OSD splash slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OsdSlotInfo {
    pub slot: u8,
    pub offset: usize,
    pub byte_len: usize,
    pub width: u16,
    pub height: u16,
    pub present: bool,
    pub non_blank_pixels: usize,
    pub total_pixels: usize,
    pub coverage_pct: f32,
    pub sha256: String,
    pub preceding_pad_clean: bool,
}

/// Complete offline firmware container inspection report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageReport {
    pub file_size: usize,
    pub container_kind: ContainerKind,
    pub header: HeaderInfo,
    pub code_offset: usize,
    pub code_len: usize,
    pub trailer_offset: usize,
    pub stored_header_sum: u16,
    pub computed_header_sum: u16,
    pub header_checksum_ok: bool,
    pub stored_code_sum: u16,
    pub computed_code_sum: u16,
    pub code_checksum_ok: bool,
    pub v3_mirror_ok: Option<bool>,
    pub full_sha256: String,
    pub code_sha256: String,
    pub compile_date: Option<String>,
    pub compile_date_offset: Option<usize>,
    pub edids: Vec<ImageEdidMatch>,
    pub flash_serial: Option<FlashSerial>,
    pub osd_slots: Vec<OsdSlotInfo>,
    pub mscf: Option<MscfBlob>,
}

/// Compute 16-bit wrapping byte sum (`sum(bytes) & 0xFFFF`).
pub fn sum16(bytes: &[u8]) -> u16 {
    let total: u32 = bytes.iter().map(|&b| u32::from(b)).sum();
    (total & 0xFFFF) as u16
}

/// Compute lowercase hexadecimal SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        use fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn bcd_byte(b: u8) -> Option<u8> {
    let hi = b >> 4;
    let lo = b & 0x0F;
    if hi <= 9 && lo <= 9 {
        Some(hi * 10 + lo)
    } else {
        None
    }
}

fn parse_build_stamp(magic_class: MagicClass, raw: [u8; 4]) -> BuildStamp {
    if !magic_class.is_spi_flash() {
        return BuildStamp::OpaqueVersion { bytes: raw };
    }
    if raw == [0xFF, 0xFF, 0xFF, 0xFF] {
        return BuildStamp::Unset;
    }
    if raw[0] == 0x14 {
        return BuildStamp::BinaryCentury {
            year: 2000 + u16::from(raw[1]),
            month: raw[2],
            day: raw[3],
        };
    }
    if raw[0] == 0x20
        && let (Some(yy), Some(mm), Some(dd)) =
            (bcd_byte(raw[1]), bcd_byte(raw[2]), bcd_byte(raw[3]))
    {
        return BuildStamp::BcdCentury {
            year: 2000 + u16::from(yy),
            month: mm,
            day: dd,
        };
    }
    BuildStamp::BinaryShort {
        year: 2000 + u16::from(raw[0]),
        month: raw[1],
        day: raw[2],
        hour: raw[3],
    }
}

fn parse_string_slot(slot: &[u8; 16]) -> StringSlot {
    let length_byte = slot[0];
    if length_byte == 0xFF {
        let residue = slot[1..].iter().copied().filter(|&b| b != 0xFF).collect();
        return StringSlot {
            value: None,
            length_byte,
            residue,
        };
    }
    // Length byte counts itself and is clamped to the 16-byte slot.
    let end = usize::from(length_byte).clamp(1, 16);
    let value: String = slot[1..end]
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect();
    let residue: Vec<u8> = slot[end..].iter().copied().filter(|&b| b != 0xFF).collect();

    StringSlot {
        value: Some(value),
        length_byte,
        residue,
    }
}

/// Parse a standalone 48-byte container header (file `0x00..0x30` or XDATA mirror `0x1FD0..0x1FFF`).
pub fn parse_header(hdr: &[u8; HEADER_LEN]) -> Result<HeaderInfo, ProtoError> {
    let magic = [hdr[0], hdr[1]];
    let magic_class =
        MagicClass::classify(magic).ok_or(ProtoError::UnknownContainerMagic(magic[0], magic[1]))?;
    let code_len_field = u16::from_be_bytes([hdr[2], hdr[3]]);

    let (vid_raw, pid_raw, flags, reserved, v1_hook_byte) = if magic_class.is_spi_flash() {
        (
            u16::from_be_bytes([hdr[4], hdr[5]]),
            u16::from_be_bytes([hdr[6], hdr[7]]),
            hdr[8],
            [hdr[9], hdr[10], hdr[11]],
            None,
        )
    } else {
        // V1 EEPROM layout: byte 0x04 = hook enable, 0x06..0x07 = VID, 0x08..0x09 = PID.
        (
            u16::from_be_bytes([hdr[6], hdr[7]]),
            u16::from_be_bytes([hdr[8], hdr[9]]),
            0,
            [hdr[5], hdr[10], hdr[11]],
            Some(hdr[4]),
        )
    };

    let vid = (vid_raw != 0xFFFF).then_some(vid_raw);
    let pid = (pid_raw != 0xFFFF).then_some(pid_raw);
    let raw_stamp = [hdr[0x0C], hdr[0x0D], hdr[0x0E], hdr[0x0F]];
    let build_stamp = parse_build_stamp(magic_class, raw_stamp);

    let mut video_bytes = [0u8; 16];
    video_bytes.copy_from_slice(&hdr[0x10..0x20]);
    let mut audio_bytes = [0u8; 16];
    audio_bytes.copy_from_slice(&hdr[0x20..0x30]);

    Ok(HeaderInfo {
        magic,
        magic_class,
        code_len_field,
        vid,
        pid,
        flags,
        external_spi_flash: magic_class.is_spi_flash() && (flags & 0x80) != 0,
        reserved,
        v1_hook_byte,
        build_stamp,
        raw_stamp,
        video_slot: parse_string_slot(&video_bytes),
        audio_slot: parse_string_slot(&audio_bytes),
    })
}

/// Compute the 16-bit container header checksum (`hdr[0x02..0x30]`, excluding stamp `0x0C..0x0F`
/// on SPI flash containers and including it on V1 EEPROM containers).
pub fn compute_header_sum(magic_class: MagicClass, hdr: &[u8; HEADER_LEN]) -> u16 {
    if magic_class.is_spi_flash() {
        sum16(&hdr[0x02..0x0C]).wrapping_add(sum16(&hdr[0x10..0x30]))
    } else {
        sum16(&hdr[0x02..0x30])
    }
}

/// Resolve `code_len` from header field without trusting file size alone:
/// - For `3C C3` with `field == 0x8000`, evaluate banked `0x18000` before `0x8000`.
/// 1. First candidate where BOTH stored header checksum and code checksum match.
/// 2. Else first candidate where stored code checksum matches.
/// 3. Else first candidate satisfying exact-size law `0x30 + cand + 4 == data.len()`
///    (preserves bad-checksum reporting on corrupt images and blank-trailer ISP loaders).
/// 4. Else first candidate fitting within `data.len()`.
fn resolve_code_len(
    magic_class: MagicClass,
    field: u16,
    computed_header_sum: u16,
    data: &[u8],
) -> Result<usize, ProtoError> {
    let f = usize::from(field);
    let candidates: &[usize] = if magic_class.is_spi_flash() {
        if field == 0x8000 {
            &[f + 0x10000, f]
        } else {
            &[f, f + 0x10000]
        }
    } else {
        &[f]
    };

    for &cand in candidates {
        let end = HEADER_LEN + cand;
        if end + TRAILER_LEN <= data.len() {
            let stored_hdr = u16::from_be_bytes([data[end], data[end + 1]]);
            let stored_code = u16::from_be_bytes([data[end + 2], data[end + 3]]);
            if stored_hdr == computed_header_sum && sum16(&data[HEADER_LEN..end]) == stored_code {
                return Ok(cand);
            }
        }
    }

    for &cand in candidates {
        let end = HEADER_LEN + cand;
        if end + TRAILER_LEN <= data.len() {
            let stored_code = u16::from_be_bytes([data[end + 2], data[end + 3]]);
            if sum16(&data[HEADER_LEN..end]) == stored_code {
                return Ok(cand);
            }
        }
    }

    for &cand in candidates {
        let end = HEADER_LEN + cand;
        if end + TRAILER_LEN == data.len() {
            return Ok(cand);
        }
    }

    for &cand in candidates {
        let end = HEADER_LEN + cand;
        if end + TRAILER_LEN <= data.len() {
            return Ok(cand);
        }
    }

    Err(ProtoError::InvalidContainerLayout {
        field,
        file_size: data.len(),
    })
}

/// Scan `code` for a NUL-terminated C51 `__DATE__` literal (`Mmm DD YYYY\0`).
pub fn scan_compile_date(code: &[u8]) -> Option<(usize, String)> {
    const MONTHS: &[&[u8; 3]] = &[
        b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov",
        b"Dec",
    ];
    if code.len() < 12 {
        return None;
    }
    for i in 0..=code.len() - 12 {
        let w = &code[i..i + 12];
        if w[3] != b' ' || w[6] != b' ' || w[11] != 0 {
            continue;
        }
        if !MONTHS.iter().any(|m| m.as_slice() == &w[0..3]) {
            continue;
        }
        if !(w[4] == b' ' || w[4].is_ascii_digit()) || !w[5].is_ascii_digit() {
            continue;
        }
        if !(w[7] == b'1' || w[7] == b'2')
            || !w[8].is_ascii_digit()
            || !w[9].is_ascii_digit()
            || !w[10].is_ascii_digit()
        {
            continue;
        }
        if let Ok(s) = std::str::from_utf8(&w[0..11]) {
            return Some((i, s.to_string()));
        }
    }
    None
}

fn scan_flash_serial(data: &[u8], is_v3: bool) -> Option<FlashSerial> {
    let offset = if is_v3 {
        FLASH_SERIAL_OFFSET_V3
    } else {
        FLASH_SERIAL_OFFSET_V2
    };
    let slice = data.get(offset..offset + FLASH_SERIAL_LEN)?;
    if slice.iter().all(|&b| b <= 9) {
        let serial: String = slice.iter().map(|&b| (b'0' + b) as char).collect();
        Some(FlashSerial { offset, serial })
    } else {
        None
    }
}

fn inspect_osd_slot(data: &[u8], slot: u8, offset: usize, pad_start: usize) -> Option<OsdSlotInfo> {
    let slice = data.get(offset..offset + OSD_BYTE_LEN)?;
    let present = slice.iter().any(|&b| b != 0xFF);
    if !present {
        return None;
    }

    let mut non_blank = 0usize;
    for &byte in slice {
        if (byte >> 4) != 0 {
            non_blank += 1;
        }
        if (byte & 0x0F) != 0 {
            non_blank += 1;
        }
    }
    let total_pixels = usize::from(OSD_WIDTH) * usize::from(OSD_HEIGHT);
    let coverage_pct = (non_blank as f32) * 100.0 / (total_pixels as f32);
    let preceding_pad_clean = data
        .get(pad_start..offset)
        .is_some_and(|pad| pad.iter().all(|&b| b == 0xFF));

    Some(OsdSlotInfo {
        slot,
        offset,
        byte_len: OSD_BYTE_LEN,
        width: OSD_WIDTH,
        height: OSD_HEIGHT,
        present: true,
        non_blank_pixels: non_blank,
        total_pixels,
        coverage_pct,
        sha256: sha256_hex(slice),
        preceding_pad_clean,
    })
}

/// Parse and verify a MacroSilicon firmware image or raw SPI flash dump.
pub fn parse_image(data: &[u8]) -> Result<ImageReport, ProtoError> {
    if data.len() < HEADER_LEN + TRAILER_LEN {
        return Err(ProtoError::ImageTooShort {
            needed: HEADER_LEN + TRAILER_LEN,
            actual: data.len(),
        });
    }

    let mut hdr_bytes = [0u8; HEADER_LEN];
    hdr_bytes.copy_from_slice(&data[0..HEADER_LEN]);
    let header = parse_header(&hdr_bytes)?;
    let computed_header_sum = compute_header_sum(header.magic_class, &hdr_bytes);
    let code_len = resolve_code_len(
        header.magic_class,
        header.code_len_field,
        computed_header_sum,
        data,
    )?;
    let trailer_offset = HEADER_LEN + code_len;

    let code = &data[HEADER_LEN..trailer_offset];
    let stored_header_sum = u16::from_be_bytes([data[trailer_offset], data[trailer_offset + 1]]);
    let stored_code_sum = u16::from_be_bytes([data[trailer_offset + 2], data[trailer_offset + 3]]);
    let computed_code_sum = sum16(code);

    let is_banked_v3 =
        header.magic_class == MagicClass::SpiFlash3cC3 && code_len == V3_BANKED_CODE_LEN;

    let mut osd_slots = Vec::new();
    if is_banked_v3 {
        if let Some(s0) = inspect_osd_slot(data, 0, OSD_SLOT0_OFFSET, V3_TRAILER_END) {
            osd_slots.push(s0);
        }
        if let Some(s1) =
            inspect_osd_slot(data, 1, OSD_SLOT1_OFFSET, OSD_SLOT0_OFFSET + OSD_BYTE_LEN)
        {
            osd_slots.push(s1);
        }
    }

    let container_kind = match header.magic_class {
        MagicClass::EepromV1 => ContainerKind::V1Eeprom,
        MagicClass::SpiFlashC33c => ContainerKind::Ms9120Flash,
        MagicClass::SpiFlash3cC3 => {
            if is_banked_v3 {
                if osd_slots.is_empty() {
                    ContainerKind::V3Banked
                } else {
                    ContainerKind::V3bBankedOsd
                }
            } else {
                ContainerKind::V2Flat
            }
        }
    };

    let (compile_date_offset, compile_date) = match scan_compile_date(code) {
        Some((off, s)) => (Some(HEADER_LEN + off), Some(s)),
        None => (None, None),
    };

    let edids = scan_edids(code)
        .into_iter()
        .map(|m| ImageEdidMatch {
            offset: HEADER_LEN + m.offset,
            summary: m.summary,
        })
        .collect();

    let flash_serial = if header.magic_class == MagicClass::SpiFlash3cC3 {
        scan_flash_serial(data, is_banked_v3)
    } else {
        None
    };

    let mscf = inspect_mscf_in_code(code);
    let v3_mirror_ok = if is_banked_v3 {
        Some(
            code[V3_COMMON_MIRROR_SRC..V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN]
                == code[V3_BANK0_MIRROR_DST..V3_BANK0_MIRROR_DST + V3_MIRROR_LEN],
        )
    } else {
        None
    };

    Ok(ImageReport {
        file_size: data.len(),
        container_kind,
        header,
        code_offset: HEADER_LEN,
        code_len,
        trailer_offset,
        stored_header_sum,
        computed_header_sum,
        header_checksum_ok: stored_header_sum == computed_header_sum,
        stored_code_sum,
        computed_code_sum,
        code_checksum_ok: stored_code_sum == computed_code_sum,
        v3_mirror_ok,
        full_sha256: sha256_hex(data),
        code_sha256: sha256_hex(code),
        compile_date,
        compile_date_offset,
        edids,
        flash_serial,
        osd_slots,
        mscf,
    })
}

/// Strict pre-flash validation summary for a `3C C3` SPI NOR firmware container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashImageInfo {
    pub size: usize,
    pub family: ChipFamily,
    pub container_kind: ContainerKind,
    pub code_len_field: u16,
    pub code_len: usize,
    pub trailer_offset: usize,
    pub header_sum: u16,
    pub code_sum: u16,
    pub vid_override: Option<u16>,
    pub pid_override: Option<u16>,
    pub sha256: String,
    pub has_osd: bool,
    pub mscf: Option<MscfBlob>,
}

/// Strictly validate a `3C C3` V2/V3/V3b SPI NOR firmware image prior to any USB flashing.
///
/// Enforces:
/// - `HEADER_LEN + TRAILER_LEN <= data.len() <= MAX_SPI_FLASH_LEN` (16 MiB).
/// - `3C C3` SPI flash magic.
/// - V3 (`code_len_field == 0x8000` -> `0x18000` banked code) or V2 (`1..=0xFC00` flat code).
/// - Exact `hsum16` (bytes `0x02..0x0C` + `0x10..0x30`, including `0x0B`, skipping `0x0C..0x0F`)
///   and `csum16` trailer checksums.
/// - On V3 banked images: `B0:FFD0..FFFF == C:7FD0..7FFF` mirror.
/// - If an `MSCF` open-firmware config block is embedded: uniqueness, CRC-16/CCITT-FALSE,
///   `caps.s_series == is_v3`, and `target_id` family consistency (`0x30`/`0x31` V2, `0x32`/`0x33` V3).
pub fn validate_flash_image(data: &[u8]) -> Result<FlashImageInfo, ProtoError> {
    if data.len() < HEADER_LEN + TRAILER_LEN {
        return Err(ProtoError::ImageTooShort {
            needed: HEADER_LEN + TRAILER_LEN,
            actual: data.len(),
        });
    }
    if data.len() > MAX_SPI_FLASH_LEN {
        return Err(ProtoError::ImageTooLarge {
            max: MAX_SPI_FLASH_LEN,
            actual: data.len(),
        });
    }
    if data[0] != 0x3C || data[1] != 0xC3 {
        return Err(ProtoError::UnknownContainerMagic(data[0], data[1]));
    }

    let mut hdr_bytes = [0u8; HEADER_LEN];
    hdr_bytes.copy_from_slice(&data[0..HEADER_LEN]);
    let header = parse_header(&hdr_bytes)?;
    let is_v3 = header.code_len_field == 0x8000;

    let (family, code_len) = if is_v3 {
        (ChipFamily::V3, V3_BANKED_CODE_LEN)
    } else {
        if header.code_len_field == 0 || usize::from(header.code_len_field) > V2_MAX_CODE_LEN {
            return Err(ProtoError::InvalidV2CodeLen(header.code_len_field));
        }
        (ChipFamily::V2, usize::from(header.code_len_field))
    };

    let trailer_offset = HEADER_LEN + code_len;
    let min_len = trailer_offset + TRAILER_LEN;
    if data.len() < min_len {
        return Err(ProtoError::ImageTooShort {
            needed: min_len,
            actual: data.len(),
        });
    }

    let computed_header_sum = compute_header_sum(MagicClass::SpiFlash3cC3, &hdr_bytes);
    let stored_header_sum = u16::from_be_bytes([data[trailer_offset], data[trailer_offset + 1]]);
    let stored_code_sum = u16::from_be_bytes([data[trailer_offset + 2], data[trailer_offset + 3]]);
    let code = &data[HEADER_LEN..trailer_offset];
    let computed_code_sum = sum16(code);

    let header_ok = stored_header_sum == computed_header_sum;
    let code_ok = stored_code_sum == computed_code_sum;
    if !header_ok || !code_ok {
        return Err(ProtoError::CorruptInputImage { header_ok, code_ok });
    }

    let mut has_osd = false;
    let container_kind = if is_v3 {
        let mirror_src = &code[V3_COMMON_MIRROR_SRC..V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN];
        let mirror_dst = &code[V3_BANK0_MIRROR_DST..V3_BANK0_MIRROR_DST + V3_MIRROR_LEN];
        if mirror_src != mirror_dst {
            return Err(ProtoError::V3MirrorMismatch);
        }
        let osd_slot_present = inspect_osd_slot(data, 0, OSD_SLOT0_OFFSET, V3_TRAILER_END)
            .is_some()
            || inspect_osd_slot(data, 1, OSD_SLOT1_OFFSET, OSD_SLOT0_OFFSET + OSD_BYTE_LEN)
                .is_some();
        has_osd =
            osd_slot_present || matches!(data.len(), OSD_SLOT0_PADDED_END | OSD_SLOT1_PADDED_END);
        if has_osd {
            ContainerKind::V3bBankedOsd
        } else {
            ContainerKind::V3Banked
        }
    } else {
        ContainerKind::V2Flat
    };

    let mscf = match find_mscf_in_code(code)? {
        Some((_, blob)) => {
            if blob.caps.s_series != is_v3 {
                return Err(ProtoError::MscfFamilyMismatch(format!(
                    "cap_flags 0x{:02X} disagrees with {} container",
                    blob.caps.raw, family
                )));
            }
            match (blob.target_id, is_v3) {
                (TARGET_MS2130 | TARGET_MS2131, true) => {
                    return Err(ProtoError::MscfFamilyMismatch(format!(
                        "target_id 0x{:02X} is non-S (V2) but container is V3 banked",
                        blob.target_id
                    )));
                }
                (TARGET_MS2130S | TARGET_MS2131S, false) => {
                    return Err(ProtoError::MscfFamilyMismatch(format!(
                        "target_id 0x{:02X} is S-series (V3) but container is V2 flat",
                        blob.target_id
                    )));
                }
                _ => {}
            }
            Some(blob)
        }
        None => None,
    };

    Ok(FlashImageInfo {
        size: data.len(),
        family,
        container_kind,
        code_len_field: header.code_len_field,
        code_len,
        trailer_offset,
        header_sum: stored_header_sum,
        code_sum: stored_code_sum,
        vid_override: header.vid,
        pid_override: header.pid,
        sha256: sha256_hex(data),
        has_osd,
        mscf,
    })
}

/// Extract raw EDID blocks from the code region of a parsed image.
pub fn extract_image_edids(data: &[u8]) -> Result<Vec<(usize, Vec<u8>)>, ProtoError> {
    let report = parse_image(data)?;
    let code = &data[report.code_offset..report.trailer_offset];
    Ok(scan_edids(code)
        .into_iter()
        .map(|m| (report.code_offset + m.offset, m.raw))
        .collect())
}

/// Header options for packing a `3C C3` V2 flat or V3/V3b banked SPI NOR container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackOptions<'a> {
    pub vid: u16,
    pub pid: u16,
    pub flags: u8,
    pub reserved: [u8; 3],
    pub stamp: [u8; 4],
    pub video_str: Option<&'a str>,
    pub audio_str: Option<&'a str>,
}

impl Default for PackOptions<'_> {
    fn default() -> Self {
        Self {
            vid: 0xFFFF,
            pid: 0xFFFF,
            flags: 0x80,
            reserved: [0x00, 0x00, 0x00],
            stamp: [26, 11, 24, 0],
            video_str: None,
            audio_str: None,
        }
    }
}

/// Summary returned by [`roundtrip_verify`] when unpack + repack matches byte-for-byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundtripReport {
    pub kind: ContainerKind,
    pub file_size: usize,
    pub len_field: u16,
    pub hsum: u16,
    pub csum: u16,
    pub is_v3: bool,
}

fn encode_pack_string_slot(text: Option<&str>) -> Result<[u8; 16], ProtoError> {
    let mut slot = [0xFFu8; 16];
    let Some(s) = text else {
        return Ok(slot);
    };
    if !s.is_ascii() {
        return Err(ProtoError::InvalidFlashImage(format!(
            "string slot {s:?} must be 7-bit ASCII"
        )));
    }
    let raw = s.as_bytes();
    if raw.is_empty() || raw.len() > 15 {
        return Err(ProtoError::InvalidFlashImage(
            "string slot must be 1..15 ASCII characters".into(),
        ));
    }
    slot[0] = (raw.len() + 1) as u8;
    slot[1..1 + raw.len()].copy_from_slice(raw);
    Ok(slot)
}

fn decode_pack_string_slot(slot: &[u8; 16]) -> Result<Option<String>, ProtoError> {
    if *slot == [0xFFu8; 16] {
        return Ok(None);
    }
    let n = usize::from(slot[0]);
    if !(2..=16).contains(&n) {
        return Err(ProtoError::InvalidFlashImage(format!(
            "invalid string slot length byte 0x{:02X}",
            slot[0]
        )));
    }
    if slot[n..].iter().any(|&b| b != 0xFF) {
        return Err(ProtoError::InvalidFlashImage(
            "non-0xFF padding bytes in string slot".into(),
        ));
    }
    let bytes = &slot[1..n];
    if !bytes.is_ascii() {
        return Err(ProtoError::InvalidFlashImage(
            "non-ASCII byte in string slot".into(),
        ));
    }
    let s = std::str::from_utf8(bytes)
        .map_err(|_| ProtoError::InvalidFlashImage("non-ASCII byte in string slot".into()))?;
    Ok(Some(s.to_string()))
}

fn build_spi_header(
    len_field: u16,
    opts: &PackOptions<'_>,
) -> Result<[u8; HEADER_LEN], ProtoError> {
    let mut hdr = [0u8; HEADER_LEN];
    hdr[0] = 0x3C;
    hdr[1] = 0xC3;
    hdr[2..4].copy_from_slice(&len_field.to_be_bytes());
    hdr[4..6].copy_from_slice(&opts.vid.to_be_bytes());
    hdr[6..8].copy_from_slice(&opts.pid.to_be_bytes());
    hdr[8] = opts.flags;
    hdr[9..12].copy_from_slice(&opts.reserved);
    hdr[12..16].copy_from_slice(&opts.stamp);
    hdr[16..32].copy_from_slice(&encode_pack_string_slot(opts.video_str)?);
    hdr[32..48].copy_from_slice(&encode_pack_string_slot(opts.audio_str)?);
    Ok(hdr)
}

fn fmt_banked_addr(offset: usize) -> String {
    if offset < 0x8000 {
        format!("C:{offset:04X}")
    } else if offset < 0x10000 {
        format!("B0:{offset:04X}")
    } else {
        format!("B1:{:04X}", 0x8000 + (offset - 0x10000))
    }
}

/// Pack a flat V2 `3C C3` SPI NOR firmware container (`1..=0xFC00` bytes, excluding `0x8000`).
pub fn pack_v2(code: &[u8], opts: &PackOptions<'_>) -> Result<Vec<u8>, ProtoError> {
    let code_len = code.len();
    if code_len == 0 || code_len > V2_MAX_CODE_LEN {
        return Err(ProtoError::InvalidV2CodeLen(
            u16::try_from(code_len).unwrap_or(0xFFFF),
        ));
    }
    if code_len == 0x8000 {
        return Err(ProtoError::InvalidFlashImage(
            "code_len == 0x8000 is reserved for banked V3 containers".into(),
        ));
    }

    let hdr = build_spi_header(code_len as u16, opts)?;
    let hsum = compute_header_sum(MagicClass::SpiFlash3cC3, &hdr);
    let csum = sum16(code);

    let mut out = Vec::with_capacity(HEADER_LEN + code_len + TRAILER_LEN);
    out.extend_from_slice(&hdr);
    out.extend_from_slice(code);
    out.extend_from_slice(&hsum.to_be_bytes());
    out.extend_from_slice(&csum.to_be_bytes());
    Ok(out)
}

/// Pack a banked V3 (98,356 B) or V3b + OSD (116,736 B) `3C C3` SPI NOR firmware container.
///
/// Mirrors `C:7FD0..7FFF` into `B0:FFD0..FFFF` (requiring `B0:FFD0..FFFF` to be `0xFF` in `code`).
pub fn pack_v3(
    code: &[u8],
    opts: &PackOptions<'_>,
    osd: Option<&[u8]>,
) -> Result<Vec<u8>, ProtoError> {
    if code.len() != V3_BANKED_CODE_LEN {
        return Err(ProtoError::InvalidFlashImage(format!(
            "expected {V3_BANKED_CODE_LEN} B code, got {}",
            code.len()
        )));
    }
    let mirror_dst_slice = &code[V3_BANK0_MIRROR_DST..V3_BANK0_MIRROR_DST + V3_MIRROR_LEN];
    if mirror_dst_slice.iter().any(|&b| b != 0xFF) {
        return Err(ProtoError::InvalidFlashImage(
            "B0:FFD0..FFFF must be 0xFF before mirror copy".into(),
        ));
    }

    let mut img_code = code.to_vec();
    let mut mirror = [0u8; V3_MIRROR_LEN];
    mirror.copy_from_slice(&code[V3_COMMON_MIRROR_SRC..V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN]);
    img_code[V3_BANK0_MIRROR_DST..V3_BANK0_MIRROR_DST + V3_MIRROR_LEN].copy_from_slice(&mirror);

    let hdr = build_spi_header(0x8000, opts)?;
    let hsum = compute_header_sum(MagicClass::SpiFlash3cC3, &hdr);
    let csum = sum16(&img_code);

    let total_cap = if osd.is_some() {
        OSD_SLOT0_PADDED_END
    } else {
        V3_TRAILER_END
    };
    let mut out = Vec::with_capacity(total_cap);
    out.extend_from_slice(&hdr);
    out.extend_from_slice(&img_code);
    out.extend_from_slice(&hsum.to_be_bytes());
    out.extend_from_slice(&csum.to_be_bytes());

    if let Some(osd_bytes) = osd {
        if osd_bytes.len() != OSD_BYTE_LEN {
            return Err(ProtoError::InvalidFlashImage(format!(
                "expected {OSD_BYTE_LEN} B OSD bitmap, got {}",
                osd_bytes.len()
            )));
        }
        out.resize(OSD_SLOT0_OFFSET, 0xFF);
        out.extend_from_slice(osd_bytes);
        out.resize(OSD_SLOT0_PADDED_END, 0xFF);
    }

    Ok(out)
}

/// Unpack a V2/V3/V3b `3C C3` container, repack from scratch, and verify byte equality.
pub fn roundtrip_verify(data: &[u8]) -> Result<RoundtripReport, ProtoError> {
    if data.len() < HEADER_LEN + TRAILER_LEN {
        return Err(ProtoError::ImageTooShort {
            needed: HEADER_LEN + TRAILER_LEN,
            actual: data.len(),
        });
    }
    if data[0] != 0x3C || data[1] != 0xC3 {
        return Err(ProtoError::UnknownContainerMagic(data[0], data[1]));
    }

    let len_field = u16::from_be_bytes([data[2], data[3]]);
    let is_v3 = len_field == 0x8000;
    let code_len = if is_v3 {
        V3_BANKED_CODE_LEN
    } else {
        usize::from(len_field)
    };
    if !is_v3 && (code_len == 0 || code_len > V2_MAX_CODE_LEN) {
        return Err(ProtoError::InvalidV2CodeLen(len_field));
    }

    let min_len = HEADER_LEN + code_len + TRAILER_LEN;
    if data.len() < min_len {
        return Err(ProtoError::ImageTooShort {
            needed: min_len,
            actual: data.len(),
        });
    }

    let vid = u16::from_be_bytes([data[4], data[5]]);
    let pid = u16::from_be_bytes([data[6], data[7]]);
    let flags = data[8];
    let reserved = [data[9], data[10], data[11]];
    let stamp = [data[12], data[13], data[14], data[15]];

    let mut video_slot = [0u8; 16];
    video_slot.copy_from_slice(&data[0x10..0x20]);
    let mut audio_slot = [0u8; 16];
    audio_slot.copy_from_slice(&data[0x20..0x30]);
    let video_str = decode_pack_string_slot(&video_slot)?;
    let audio_str = decode_pack_string_slot(&audio_slot)?;

    let opts = PackOptions {
        vid,
        pid,
        flags,
        reserved,
        stamp,
        video_str: video_str.as_deref(),
        audio_str: audio_str.as_deref(),
    };

    let (kind, repacked) = if is_v3 {
        let mut code = data[HEADER_LEN..HEADER_LEN + code_len].to_vec();
        code[V3_BANK0_MIRROR_DST..V3_BANK0_MIRROR_DST + V3_MIRROR_LEN].fill(0xFF);
        let (kind, osd) = if data.len() == min_len {
            (ContainerKind::V3Banked, None)
        } else if data.len() == OSD_SLOT0_PADDED_END {
            (
                ContainerKind::V3bBankedOsd,
                Some(&data[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_BYTE_LEN]),
            )
        } else {
            return Err(ProtoError::InvalidFlashImage(format!(
                "unexpected V3 file size {} B (expected {} B or {} B)",
                data.len(),
                min_len,
                OSD_SLOT0_PADDED_END
            )));
        };
        (kind, pack_v3(&code, &opts, osd)?)
    } else {
        if data.len() != min_len {
            return Err(ProtoError::InvalidFlashImage(format!(
                "unexpected V2 file size {} B (expected {} B)",
                data.len(),
                min_len
            )));
        }
        let code = &data[HEADER_LEN..HEADER_LEN + code_len];
        (ContainerKind::V2Flat, pack_v2(code, &opts)?)
    };

    if repacked == data {
        let tr = HEADER_LEN + code_len;
        let hsum = u16::from_be_bytes([repacked[tr], repacked[tr + 1]]);
        let csum = u16::from_be_bytes([repacked[tr + 2], repacked[tr + 3]]);
        return Ok(RoundtripReport {
            kind,
            file_size: data.len(),
            len_field,
            hsum,
            csum,
            is_v3,
        });
    }

    let max_len = data.len().max(repacked.len());
    let mut diff_count = 0usize;
    let mut first_diff = 0usize;
    for i in 0..max_len {
        let a = data.get(i);
        let b = repacked.get(i);
        if a != b {
            if diff_count == 0 {
                first_diff = i;
            }
            diff_count += 1;
        }
    }
    let at = if first_diff < HEADER_LEN {
        "header".to_string()
    } else if first_diff < HEADER_LEN + code_len {
        if is_v3 {
            fmt_banked_addr(first_diff - HEADER_LEN)
        } else {
            format!("0x{:04X}", first_diff - HEADER_LEN)
        }
    } else if first_diff < HEADER_LEN + code_len + TRAILER_LEN {
        "trailer".to_string()
    } else {
        "post-trailer/OSD pad".to_string()
    };
    Err(ProtoError::InvalidFlashImage(format!(
        "{kind}, {} bytes, roundtrip DIFFERS in {diff_count} bytes, first at file 0x{first_diff:X} ({at})",
        data.len()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edid::OPEN_OMS_EDID;

    fn write_string_slot(hdr: &mut [u8], offset: usize, text: &str) {
        let bytes = text.as_bytes();
        assert!(bytes.len() <= 15);
        hdr[offset] = (bytes.len() + 1) as u8;
        hdr[offset + 1..offset + 1 + bytes.len()].copy_from_slice(bytes);
    }

    fn seal_container(img: &mut [u8], magic_class: MagicClass, code_len: usize) -> (u16, u16) {
        let mut hdr = [0u8; HEADER_LEN];
        hdr.copy_from_slice(&img[..HEADER_LEN]);
        let hsum = compute_header_sum(magic_class, &hdr);
        let csum = sum16(&img[HEADER_LEN..HEADER_LEN + code_len]);
        let tr = HEADER_LEN + code_len;
        img[tr..tr + 2].copy_from_slice(&hsum.to_be_bytes());
        img[tr + 2..tr + 4].copy_from_slice(&csum.to_be_bytes());
        (hsum, csum)
    }

    fn make_synthetic_v3_image(
        total_len: usize,
        osd_slot_count: usize,
        stamp: [u8; 4],
    ) -> (Vec<u8>, u16, u16) {
        let mut img = vec![0xFFu8; total_len];
        img[0..12].copy_from_slice(&[
            0x3C, 0xC3, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00,
        ]);
        img[0x0C..0x10].copy_from_slice(&stamp);
        img[HEADER_LEN + 0x0400..HEADER_LEN + 0x0400 + OPEN_OMS_EDID.len()]
            .copy_from_slice(&OPEN_OMS_EDID);
        let date = b"Dec 02 2026\0";
        img[HEADER_LEN + 0x0800..HEADER_LEN + 0x0800 + date.len()].copy_from_slice(date);

        if osd_slot_count >= 1 {
            let slot0 = &mut img[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_BYTE_LEN];
            slot0.fill(0x00);
            slot0[..2_048].fill(0xA5);
        }
        if osd_slot_count >= 2 {
            let slot1 = &mut img[OSD_SLOT1_OFFSET..OSD_SLOT1_OFFSET + OSD_BYTE_LEN];
            slot1.fill(0x00);
            slot1[..1_024].fill(0x3C);
        }

        let (hsum, csum) = seal_container(&mut img, MagicClass::SpiFlash3cC3, V3_BANKED_CODE_LEN);
        (img, hsum, csum)
    }

    #[test]
    fn parse_synthetic_v3_and_v3b_images() {
        let cases = [
            (
                "v3a_banked_256k",
                make_synthetic_v3_image(0x40000, 0, [0x14, 0x1A, 0x05, 0x15]),
                ContainerKind::V3Banked,
                0usize,
            ),
            (
                "v3a_banked_exact",
                make_synthetic_v3_image(V3_TRAILER_END, 0, [0x14, 0x19, 0x08, 0x1A]),
                ContainerKind::V3Banked,
                0usize,
            ),
            (
                "v3b_single_osd_slot",
                make_synthetic_v3_image(OSD_SLOT0_PADDED_END, 1, [0x14, 0x1A, 0x05, 0x15]),
                ContainerKind::V3bBankedOsd,
                1usize,
            ),
        ];

        for (label, (data, hsum, csum), kind, expected_osd) in cases {
            let report = parse_image(&data).unwrap();
            assert_eq!(report.container_kind, kind, "{label}");
            assert_eq!(report.code_len, V3_BANKED_CODE_LEN, "{label}");
            assert_eq!(report.stored_header_sum, hsum, "{label}");
            assert_eq!(report.stored_code_sum, csum, "{label}");
            assert!(report.header_checksum_ok, "{label}");
            assert!(report.code_checksum_ok, "{label}");
            assert_eq!(report.osd_slots.len(), expected_osd, "{label}");
            assert_eq!(report.edids.len(), 1, "{label}");
            assert_eq!(report.edids[0].summary.manufacturer, "OMS", "{label}");
            assert_eq!(
                report.compile_date.as_deref(),
                Some("Dec 02 2026"),
                "{label}"
            );
            if let Some(slot0) = report.osd_slots.first() {
                assert_eq!(slot0.offset, OSD_SLOT0_OFFSET);
                assert_eq!(slot0.width, 260);
                assert_eq!(slot0.height, 77);
                assert!(slot0.preceding_pad_clean);
                assert!(slot0.non_blank_pixels > 0);
            }
        }
    }

    #[test]
    fn parse_synthetic_v1_v2_full_dump_serial_and_corrupt_checksum() {
        // 1. V1 EEPROM image (5A A5 magic, 8 KiB code, hook byte 0x01, VID:PID 534d:2109).
        let v1_code_len = 0x2000usize;
        let mut v1 = vec![0xFFu8; HEADER_LEN + v1_code_len + TRAILER_LEN];
        v1[0..12].copy_from_slice(&[
            0x5A, 0xA5, 0x20, 0x00, 0x01, 0x00, 0x53, 0x4D, 0x21, 0x09, 0x00, 0x00,
        ]);
        v1[0x0C..0x10].copy_from_slice(&[0x01, 0x02, 0x03, 0x04]);
        v1[HEADER_LEN..HEADER_LEN + 64].fill(0x22);
        let (v1_hsum, v1_csum) = seal_container(&mut v1, MagicClass::EepromV1, v1_code_len);
        let r_v1 = parse_image(&v1).unwrap();
        assert_eq!(r_v1.container_kind, ContainerKind::V1Eeprom);
        assert!(r_v1.header_checksum_ok);
        assert!(r_v1.code_checksum_ok);
        assert_eq!(r_v1.stored_header_sum, v1_hsum);
        assert_eq!(r_v1.stored_code_sum, v1_csum);
        assert_eq!(r_v1.header.v1_hook_byte, Some(0x01));
        assert_eq!(r_v1.header.vid, Some(0x534D));
        assert_eq!(r_v1.header.pid, Some(0x2109));

        // 2. Full 64 KiB V2 SPI flash dump with Open2131 string slots, compile date, and 0xFC40 serial.
        let v2_code_len = 0xC000usize;
        let mut full_v2 = vec![0xFFu8; 0x10000];
        full_v2[0..12].copy_from_slice(&[
            0x3C, 0xC3, 0xC0, 0x00, 0x34, 0x5F, 0x21, 0x31, 0x80, 0x00, 0x00, 0x00,
        ]);
        full_v2[0x0C..0x10].copy_from_slice(&[0x14, 0x1A, 0x05, 0x15]);
        write_string_slot(&mut full_v2, 0x10, "Open2131");
        write_string_slot(&mut full_v2, 0x20, "Open2131");
        let date = b"Dec 02 2026\0";
        full_v2[HEADER_LEN + 0x0100..HEADER_LEN + 0x0100 + date.len()].copy_from_slice(date);
        full_v2[HEADER_LEN + 0x0400..HEADER_LEN + 0x0400 + OPEN_OMS_EDID.len()]
            .copy_from_slice(&OPEN_OMS_EDID);
        let _ = seal_container(&mut full_v2, MagicClass::SpiFlash3cC3, v2_code_len);
        full_v2[FLASH_SERIAL_OFFSET_V2..FLASH_SERIAL_OFFSET_V2 + FLASH_SERIAL_LEN]
            .copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);

        let r_v2 = parse_image(&full_v2).unwrap();
        assert_eq!(r_v2.container_kind, ContainerKind::V2Flat);
        assert!(r_v2.header_checksum_ok);
        assert!(r_v2.code_checksum_ok);
        assert_eq!(r_v2.header.video_slot.value.as_deref(), Some("Open2131"));
        assert_eq!(r_v2.header.audio_slot.value.as_deref(), Some("Open2131"));
        assert_eq!(r_v2.compile_date.as_deref(), Some("Dec 02 2026"));
        let ser = r_v2.flash_serial.expect("per-unit serial at 0xFC40");
        assert_eq!(ser.offset, FLASH_SERIAL_OFFSET_V2);
        assert_eq!(ser.serial, "12345678");

        // 3. Corrupt V2 image: exact size, valid header checksum, corrupted code byte.
        let mut corrupt = vec![0xFFu8; HEADER_LEN + 0x4000 + TRAILER_LEN];
        corrupt[0..12].copy_from_slice(&[
            0x3C, 0xC3, 0x40, 0x00, 0x34, 0x5F, 0x21, 0x30, 0x80, 0x00, 0x00, 0x00,
        ]);
        corrupt[0x0C..0x10].copy_from_slice(&[0x14, 0x17, 0x04, 0x16]); // 2023-04-22
        let _ = seal_container(&mut corrupt, MagicClass::SpiFlash3cC3, 0x4000);
        corrupt[HEADER_LEN + 0x10] ^= 0x01;
        let r_corrupt = parse_image(&corrupt).unwrap();
        assert_eq!(r_corrupt.container_kind, ContainerKind::V2Flat);
        assert!(r_corrupt.header_checksum_ok);
        assert!(!r_corrupt.code_checksum_ok);
        assert_eq!(r_corrupt.header.build_stamp.to_string(), "2023-04-22");

        // 4. V3b image with both OSD Slot 0 (0x1A000) and Slot 1 (0x1F000).
        let (two_osd, _, _) =
            make_synthetic_v3_image(OSD_SLOT1_PADDED_END, 2, [0x14, 0x19, 0x0C, 0x13]);
        let r_osd2 = parse_image(&two_osd).unwrap();
        assert_eq!(r_osd2.container_kind, ContainerKind::V3bBankedOsd);
        assert!(r_osd2.header_checksum_ok && r_osd2.code_checksum_ok);
        assert_eq!(r_osd2.osd_slots.len(), 2);
        assert_eq!(r_osd2.osd_slots[0].offset, OSD_SLOT0_OFFSET);
        assert_eq!(r_osd2.osd_slots[1].offset, OSD_SLOT1_OFFSET);
        assert!(r_osd2.osd_slots[0].preceding_pad_clean);
        assert!(r_osd2.osd_slots[1].preceding_pad_clean);
    }

    #[test]
    fn parse_string_slot_with_residue() {
        let mut slot = [0xFFu8; 16];
        slot[0] = 0x08;
        slot[1..8].copy_from_slice(b"OpenCap");
        slot[8] = 0x69;
        slot[9] = 0x6F;
        let parsed = parse_string_slot(&slot);
        assert_eq!(parsed.value.as_deref(), Some("OpenCap"));
        assert_eq!(parsed.residue, vec![0x69, 0x6F]);
    }

    #[test]
    fn resolve_code_len_prefers_v3_even_with_coincidental_8030_code_sum() {
        let mut img = vec![0xFFu8; V3_TRAILER_END];
        img[0..16].copy_from_slice(&[
            0x3C, 0xC3, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x14, 0x1A,
            0x05, 0x15,
        ]);
        // Craft Bank 0 bytes at 0x8032..0x8034 to match sum16(common) by coincidence.
        let common_sum = sum16(&img[HEADER_LEN..HEADER_LEN + 0x8000]);
        img[HEADER_LEN + 0x8000] = 0x12; // unrelated LCALL opcode (does not match header sum)
        img[HEADER_LEN + 0x8001] = 0x34;
        img[HEADER_LEN + 0x8002..HEADER_LEN + 0x8004].copy_from_slice(&common_sum.to_be_bytes());

        let mut hdr = [0u8; HEADER_LEN];
        hdr.copy_from_slice(&img[..HEADER_LEN]);
        let hsum = compute_header_sum(MagicClass::SpiFlash3cC3, &hdr);
        let csum = sum16(&img[HEADER_LEN..HEADER_LEN + V3_BANKED_CODE_LEN]);
        img[HEADER_LEN + V3_BANKED_CODE_LEN..HEADER_LEN + V3_BANKED_CODE_LEN + 2]
            .copy_from_slice(&hsum.to_be_bytes());
        img[HEADER_LEN + V3_BANKED_CODE_LEN + 2..HEADER_LEN + V3_BANKED_CODE_LEN + 4]
            .copy_from_slice(&csum.to_be_bytes());

        let report = parse_image(&img).unwrap();
        assert_eq!(report.container_kind, ContainerKind::V3Banked);
        assert_eq!(report.code_len, V3_BANKED_CODE_LEN);
        assert!(report.header_checksum_ok);
        assert!(report.code_checksum_ok);
        assert_eq!(report.v3_mirror_ok, Some(true));
    }

    fn build_mscf_bytes(target_id: u8, cap_flags: u8, bad_crc: bool) -> [u8; 48] {
        use crate::cfg::{
            MSCF_BLOB_LEN, MSCF_EDID_LEN, MSCF_MAGIC, MSCF_POLICY_OFFSET, MSCF_SCHEMA_VER,
            MscfBody, crc16_ccitt_false,
        };
        let mut blob = [0u8; MSCF_BLOB_LEN];
        blob[0..4].copy_from_slice(&MSCF_MAGIC);
        blob[4] = MSCF_SCHEMA_VER;
        blob[5] = MSCF_BLOB_LEN as u8;
        blob[6] = target_id;
        blob[7] = cap_flags;
        blob[8] = 1;
        blob[9] = 0;
        blob[11] = MSCF_POLICY_OFFSET;
        blob[12..14].copy_from_slice(&0x0200u16.to_le_bytes());
        blob[14..16].copy_from_slice(&MSCF_EDID_LEN.to_le_bytes());
        let body = MscfBody::default().to_bytes().unwrap();
        blob[22..46].copy_from_slice(&body);
        let mut crc = crc16_ccitt_false(&blob[..46]);
        if bad_crc {
            crc ^= 0x0001;
        }
        blob[46..48].copy_from_slice(&crc.to_le_bytes());
        blob
    }

    #[test]
    fn validate_flash_image_accepts_v2_v3a_v3b_and_checks_hsum_0x0b() {
        // V2 valid with MSCF (MS2131).
        let v2_code_len = 0x4200usize;
        let mut v2 = vec![0xFFu8; HEADER_LEN + v2_code_len + TRAILER_LEN];
        v2[0..12].copy_from_slice(&[
            0x3C, 0xC3, 0x42, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00,
        ]);
        v2[0x0C..0x10].copy_from_slice(&[0x1A, 0x0C, 0x02, 0x00]);
        let mscf_v2 = build_mscf_bytes(TARGET_MS2131, 0x01, false);
        v2[HEADER_LEN + 0x0100..HEADER_LEN + 0x0100 + 48].copy_from_slice(&mscf_v2);
        let _ = seal_container(&mut v2, MagicClass::SpiFlash3cC3, v2_code_len);

        let info = validate_flash_image(&v2).unwrap();
        assert_eq!(info.family, ChipFamily::V2);
        assert_eq!(info.container_kind, ContainerKind::V2Flat);
        assert!(!info.has_osd);
        assert_eq!(info.mscf.as_ref().unwrap().target_id, TARGET_MS2131);

        // Changing stamp byte 0x0C must NOT invalidate hsum, while changing byte 0x0B MUST.
        let mut stamp_mut = v2.clone();
        stamp_mut[0x0C] ^= 0x01;
        validate_flash_image(&stamp_mut).unwrap();

        let mut b0b_mut = v2.clone();
        b0b_mut[0x0B] ^= 0x01;
        assert_eq!(
            validate_flash_image(&b0b_mut),
            Err(ProtoError::CorruptInputImage {
                header_ok: false,
                code_ok: true
            })
        );

        // V3a and V3b (116,736 B and 137,216 B) valid.
        let (v3a, _, _) = make_synthetic_v3_image(V3_TRAILER_END, 0, [0x14, 0x1A, 0x05, 0x15]);
        let info_v3a = validate_flash_image(&v3a).unwrap();
        assert_eq!(info_v3a.family, ChipFamily::V3);
        assert_eq!(info_v3a.container_kind, ContainerKind::V3Banked);
        assert!(!info_v3a.has_osd);

        let (v3b_1, _, _) =
            make_synthetic_v3_image(OSD_SLOT0_PADDED_END, 1, [0x14, 0x1A, 0x05, 0x15]);
        assert_eq!(v3b_1.len(), 116_736);
        let info_v3b_1 = validate_flash_image(&v3b_1).unwrap();
        assert_eq!(info_v3b_1.container_kind, ContainerKind::V3bBankedOsd);
        assert!(info_v3b_1.has_osd);

        let (v3b_2, _, _) =
            make_synthetic_v3_image(OSD_SLOT1_PADDED_END, 2, [0x14, 0x1A, 0x05, 0x15]);
        assert_eq!(v3b_2.len(), 137_216);
        let info_v3b_2 = validate_flash_image(&v3b_2).unwrap();
        assert_eq!(info_v3b_2.container_kind, ContainerKind::V3bBankedOsd);
        assert!(info_v3b_2.has_osd);
    }

    #[test]
    fn validate_flash_image_rejects_corrupt_mirror_bounds_and_mscf_mismatch() {
        // Bad magic (V1 EEPROM is not flashable as 3C C3).
        let mut bad_magic = vec![0xFFu8; HEADER_LEN + 0x1000 + TRAILER_LEN];
        bad_magic[0..2].copy_from_slice(&[0x5A, 0xA5]);
        assert_eq!(
            validate_flash_image(&bad_magic),
            Err(ProtoError::UnknownContainerMagic(0x5A, 0xA5))
        );

        // V2 code_len == 0 and > 0xFC00 rejected.
        for bad_len in [0x0000u16, 0xFC01u16] {
            let mut img = vec![0xFFu8; HEADER_LEN + 0x100 + TRAILER_LEN];
            img[0..2].copy_from_slice(&[0x3C, 0xC3]);
            img[2..4].copy_from_slice(&bad_len.to_be_bytes());
            assert_eq!(
                validate_flash_image(&img),
                Err(ProtoError::InvalidV2CodeLen(bad_len))
            );
        }

        // Broken V3 mirror (B0:FFD0..FFFF != C:7FD0..7FFF) rejected even with valid checksums.
        let (mut bad_mirror, _, _) =
            make_synthetic_v3_image(V3_TRAILER_END, 0, [0x14, 0x1A, 0x05, 0x15]);
        bad_mirror[HEADER_LEN + V3_BANK0_MIRROR_DST] ^= 0x55;
        let _ = seal_container(
            &mut bad_mirror,
            MagicClass::SpiFlash3cC3,
            V3_BANKED_CODE_LEN,
        );
        assert_eq!(parse_image(&bad_mirror).unwrap().v3_mirror_ok, Some(false));
        assert_eq!(
            validate_flash_image(&bad_mirror),
            Err(ProtoError::V3MirrorMismatch)
        );

        // Bad MSCF CRC rejected.
        let mut bad_crc = vec![0xFFu8; HEADER_LEN + 0x2000 + TRAILER_LEN];
        bad_crc[0..12].copy_from_slice(&[
            0x3C, 0xC3, 0x20, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00,
        ]);
        bad_crc[HEADER_LEN + 0x0100..HEADER_LEN + 0x0100 + 48].copy_from_slice(&build_mscf_bytes(
            TARGET_MS2131,
            0x01,
            true,
        ));
        let _ = seal_container(&mut bad_crc, MagicClass::SpiFlash3cC3, 0x2000);
        assert!(matches!(
            validate_flash_image(&bad_crc),
            Err(ProtoError::MscfBadCrc { .. })
        ));

        // MSCF S-series cap_flags mismatch on V2 container rejected.
        let mut bad_cap = vec![0xFFu8; HEADER_LEN + 0x2000 + TRAILER_LEN];
        bad_cap[0..12].copy_from_slice(&[
            0x3C, 0xC3, 0x20, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00,
        ]);
        bad_cap[HEADER_LEN + 0x0100..HEADER_LEN + 0x0100 + 48].copy_from_slice(&build_mscf_bytes(
            TARGET_MS2131,
            0x21,
            false,
        ));
        let _ = seal_container(&mut bad_cap, MagicClass::SpiFlash3cC3, 0x2000);
        assert!(matches!(
            validate_flash_image(&bad_cap),
            Err(ProtoError::MscfFamilyMismatch(_))
        ));

        // MSCF V2 target_id in V3 banked container rejected.
        let (mut bad_target, _, _) =
            make_synthetic_v3_image(V3_TRAILER_END, 0, [0x14, 0x1A, 0x05, 0x15]);
        bad_target[HEADER_LEN + 0x0100..HEADER_LEN + 0x0100 + 48]
            .copy_from_slice(&build_mscf_bytes(TARGET_MS2131, 0x21, false));
        let _ = seal_container(
            &mut bad_target,
            MagicClass::SpiFlash3cC3,
            V3_BANKED_CODE_LEN,
        );
        assert!(matches!(
            validate_flash_image(&bad_target),
            Err(ProtoError::MscfFamilyMismatch(_))
        ));
    }

    #[test]
    fn pack_v2_pack_v3_and_roundtrip_verify_match_layout() {
        // V2 flat pack + roundtrip
        let code_v2 = vec![0xA5u8; 0x1234];
        let opts = PackOptions {
            vid: 0x345F,
            pid: 0x2131,
            video_str: Some("Open2131"),
            audio_str: Some("OpenAudio"),
            ..PackOptions::default()
        };
        let packed_v2 = pack_v2(&code_v2, &opts).unwrap();
        assert_eq!(packed_v2.len(), HEADER_LEN + 0x1234 + TRAILER_LEN);
        assert_eq!(&packed_v2[0..2], &[0x3C, 0xC3]);
        assert_eq!(
            &packed_v2[0x0C..0x10],
            &[26u8, 11, 24, 0],
            "default build stamp must match [26, 11, 24, 0]"
        );
        let rt_v2 = roundtrip_verify(&packed_v2).unwrap();
        assert_eq!(rt_v2.kind, ContainerKind::V2Flat);
        assert_eq!(rt_v2.len_field, 0x1234);
        assert!(!rt_v2.is_v3);
        let rep_v2 = parse_image(&packed_v2).unwrap();
        assert!(rep_v2.header_checksum_ok && rep_v2.code_checksum_ok);
        assert_eq!(rep_v2.header.vid, Some(0x345F));
        assert_eq!(rep_v2.header.pid, Some(0x2131));
        assert_eq!(rep_v2.header.video_slot.value.as_deref(), Some("Open2131"));
        assert_eq!(rep_v2.header.audio_slot.value.as_deref(), Some("OpenAudio"));

        // Corrupting trailer must fail roundtrip_verify.
        let mut corrupt_v2 = packed_v2.clone();
        *corrupt_v2.last_mut().unwrap() ^= 0x01;
        assert!(roundtrip_verify(&corrupt_v2).is_err());

        // V2 rejects 0x8000 (reserved for V3) and 0 / > 0xFC00.
        assert!(pack_v2(&vec![0xFFu8; 0x8000], &PackOptions::default()).is_err());
        assert!(pack_v2(&[], &PackOptions::default()).is_err());

        // V3a banked pack + mirror + roundtrip.
        let mut code_v3 = vec![0xFFu8; V3_BANKED_CODE_LEN];
        code_v3[0..16].fill(0x11);
        for (i, b) in code_v3[V3_COMMON_MIRROR_SRC..V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN]
            .iter_mut()
            .enumerate()
        {
            *b = i as u8;
        }
        code_v3[0x10000..0x10010].fill(0x22);
        let packed_v3a = pack_v3(&code_v3, &PackOptions::default(), None).unwrap();
        assert_eq!(packed_v3a.len(), V3_TRAILER_END);
        assert_eq!(
            &packed_v3a[HEADER_LEN + V3_BANK0_MIRROR_DST
                ..HEADER_LEN + V3_BANK0_MIRROR_DST + V3_MIRROR_LEN],
            &code_v3[V3_COMMON_MIRROR_SRC..V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN]
        );
        let rt_v3a = roundtrip_verify(&packed_v3a).unwrap();
        assert_eq!(rt_v3a.kind, ContainerKind::V3Banked);
        assert_eq!(rt_v3a.len_field, 0x8000);
        assert!(rt_v3a.is_v3);

        // V3 rejects non-0xFF bytes already in B0:FFD0..FFFF before mirror copy.
        let mut bad_b0 = code_v3.clone();
        bad_b0[V3_BANK0_MIRROR_DST] = 0x00;
        assert!(pack_v3(&bad_b0, &PackOptions::default(), None).is_err());

        // V3b + 10,010 B OSD pack + roundtrip.
        let osd = vec![0x5Au8; OSD_BYTE_LEN];
        let packed_v3b = pack_v3(&code_v3, &PackOptions::default(), Some(&osd)).unwrap();
        assert_eq!(packed_v3b.len(), OSD_SLOT0_PADDED_END);
        assert!(
            packed_v3b[V3_TRAILER_END..OSD_SLOT0_OFFSET]
                .iter()
                .all(|&b| b == 0xFF)
        );
        assert_eq!(
            &packed_v3b[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_BYTE_LEN],
            osd.as_slice()
        );
        assert!(
            packed_v3b[OSD_SLOT0_OFFSET + OSD_BYTE_LEN..OSD_SLOT0_PADDED_END]
                .iter()
                .all(|&b| b == 0xFF)
        );
        let rt_v3b = roundtrip_verify(&packed_v3b).unwrap();
        assert_eq!(rt_v3b.kind, ContainerKind::V3bBankedOsd);
        assert!(rt_v3b.is_v3);
        let rep_v3b = parse_image(&packed_v3b).unwrap();
        assert_eq!(rep_v3b.container_kind, ContainerKind::V3bBankedOsd);
        assert!(rep_v3b.header_checksum_ok && rep_v3b.code_checksum_ok);
    }
}
