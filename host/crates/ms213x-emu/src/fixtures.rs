// SPDX-License-Identifier: GPL-2.0-only

//! Shared test fixtures: USB/UVC/UAC/HID setup builders, descriptor constants,
//! HDMI mode vectors, Annex K Q-tables, EDID builders/validators, and deterministic PRNG.

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ms213x_proto::edid::{EDID_HEADER, block_checksum_valid};

use crate::EmuError;

/// SPI NOR write/erase opcodes forbidden during read-only / normal capture runs.
pub const FORBIDDEN_SPI_OPS: [u8; 8] = [0x01, 0x02, 0x06, 0x20, 0x52, 0x60, 0xC7, 0xD8];

/// Default synthetic JEDEC ID returned by `SpiNor` (`W25Q80` / 1 MiB).
pub const JEDEC_1M: [u8; 3] = [0xEF, 0x40, 0x14];

/// Expected SS default UVC VS_PROBE block (26 bytes) for flat V2 MS2131.
pub const SS_DEFAULT_PROBE: [u8; 26] = [
    0x00, 0x00, 0x01, 0x01, 0x15, 0x16, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x48, 0x3F, 0x00, 0x00, 0x3C, 0x00, 0x00,
];

/// Recovery / HID-only configuration descriptor (27 bytes).
pub const CFG_DESC_RECOVERY: [u8; 27] = [
    0x09, 0x02, 0x1B, 0x00, 0x01, 0x01, 0x00, 0x80, 0x40, //
    0x09, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, //
    0x09, 0x21, 0x10, 0x01, 0x21, 0x01, 0x22, 0x36, 0x00, //
];

/// Non-S unnumbered 8-byte HID report descriptor (`hid_report_alt`, 23 bytes).
pub const HID_REPORT_ALT: [u8; 23] = [
    0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, //
    0x15, 0x00, 0x26, 0xFF, 0x00, 0x19, 0x01, 0x29, 0x02, //
    0x75, 0x08, 0x95, 0x08, 0xB1, 0x02, 0xC0, //
];

/// Numbered Report ID 1/2/3 HID report descriptor (`hid_report_vs`, 54 bytes).
pub const HID_REPORT_VS: [u8; 54] = [
    0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, //
    0x85, 0x01, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x08, 0x09, 0x01, 0xB1,
    0x02, //
    0x85, 0x02, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x3F, 0x09, 0x01, 0xB1,
    0x02, //
    0x85, 0x03, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x96, 0xFF, 0x0F, 0x09, 0x01, 0xB1,
    0x02, //
    0xC0,
];

/// USB 3.0 BOS descriptor (22 bytes).
pub const BOS_DESC: [u8; 22] = [
    0x05, 0x0F, 0x16, 0x00, 0x02, //
    0x07, 0x10, 0x02, 0x06, 0x00, 0x00, 0x00, //
    0x0A, 0x10, 0x03, 0x00, 0x0E, 0x00, 0x01, 0x00, 0x00, 0x00, //
];

/// Flat MS2131 SuperSpeed device descriptor (18 bytes).
pub const DEV_DESC_M1_SS: [u8; 18] = [
    0x12, 0x01, 0x20, 0x03, 0xEF, 0x02, 0x01, 0x09, //
    0x5F, 0x34, 0x31, 0x21, 0x00, 0x31, 0x01, 0x02, 0x03, 0x01, //
];

/// Flat MS2131 High-Speed device descriptor (18 bytes).
pub const DEV_DESC_M1_HS: [u8; 18] = [
    0x12, 0x01, 0x00, 0x02, 0xEF, 0x02, 0x01, 0x40, //
    0x5F, 0x34, 0x31, 0x21, 0x00, 0x21, 0x01, 0x02, 0x03, 0x01, //
];

/// Flat MS2131 device qualifier descriptor (10 bytes).
pub const DEV_QUAL_DESC_M1: [u8; 10] = [0x0A, 0x06, 0x00, 0x02, 0xEF, 0x02, 0x01, 0x40, 0x01, 0x00];

/// Flat MS2131 SuperSpeed configuration descriptor (720 bytes).
#[rustfmt::skip]
pub const CFG_DESC_M1_SS: [u8; 720] = [
    // [0..8] Configuration Descriptor (wTotalLength = 720 = 0x02D0, 504 mA)
    0x09, 0x02, 0xD0, 0x02, 0x05, 0x01, 0x00, 0x80, 0x3F,
    // [9..76] UVC IAD + IF 0 (VC)
    0x08, 0x0B, 0x00, 0x02, 0x0E, 0x03, 0x00, 0x02,
    0x09, 0x04, 0x00, 0x00, 0x00, 0x0E, 0x01, 0x00, 0x02,
    0x0D, 0x24, 0x01, 0x00, 0x01, 0x33, 0x00, 0x40, 0x59, 0x73, 0x07, 0x01, 0x01,
    0x12, 0x24, 0x02, 0x01, 0x01, 0x02, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    0x0B, 0x24, 0x05, 0x02, 0x01, 0x00, 0x00, 0x02, 0x1F, 0x00, 0x00,
    0x09, 0x24, 0x03, 0x03, 0x01, 0x01, 0x00, 0x02, 0x00,
    // [77..85] IF 1 (VS)
    0x09, 0x04, 0x01, 0x00, 0x01, 0x0E, 0x02, 0x00, 0x00,
    // [86..100] VS_INPUT_HEADER (2 formats, wTotalLength = 475 = 0x01DB)
    0x0F, 0x24, 0x01, 0x02, 0xDB, 0x01, 0x83, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    // Format 1: YUY2 (6 frames)
    0x1B, 0x24, 0x04, 0x01, 0x06,
    0x59, 0x55, 0x59, 0x32, 0x00, 0x00, 0x10, 0x00,
    0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
    0x10, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x26, 0x24, 0x05, 0x01, 0x00, 0x80, 0x07, 0x38, 0x04,
    0x00, 0x80, 0x53, 0x3B, 0x00, 0x00, 0xA7, 0x76, 0x00, 0x48, 0x3F, 0x00,
    0x15, 0x16, 0x05, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x05, 0x02, 0x00, 0x00, 0x05, 0xD0, 0x02,
    0x00, 0x00, 0x5E, 0x1A, 0x00, 0x00, 0xBC, 0x34, 0x00, 0x20, 0x1C, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x05, 0x03, 0x00, 0x80, 0x02, 0xE0, 0x01,
    0x00, 0x00, 0xCA, 0x08, 0x00, 0x00, 0x94, 0x11, 0x00, 0x60, 0x09, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x05, 0x04, 0x00, 0x40, 0x06, 0xB0, 0x04,
    0x00, 0x80, 0xEE, 0x36, 0x00, 0x00, 0xDD, 0x6D, 0x00, 0x98, 0x3A, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x05, 0x05, 0x00, 0x20, 0x03, 0x58, 0x02,
    0x00, 0xA0, 0xBB, 0x0D, 0x00, 0x40, 0x77, 0x1B, 0x00, 0xA6, 0x0E, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x1E, 0x24, 0x05, 0x06, 0x00, 0x00, 0x0A, 0xA0, 0x05,
    0x00, 0x00, 0x78, 0x69, 0x00, 0x00, 0x78, 0x69, 0x00, 0x80, 0x70, 0x00,
    0x15, 0x16, 0x05, 0x00, 0x01,
    0x15, 0x16, 0x05, 0x00,
    0x06, 0x24, 0x0D, 0x01, 0x01, 0x01,
    // Format 2: MJPEG (5 frames)
    0x0B, 0x24, 0x06, 0x02, 0x05, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x26, 0x24, 0x07, 0x01, 0x00, 0x80, 0x07, 0x38, 0x04,
    0x00, 0x80, 0x53, 0x3B, 0x00, 0x00, 0xA7, 0x76, 0x00, 0x48, 0x3F, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x02, 0x00, 0x00, 0x05, 0xD0, 0x02,
    0x00, 0x00, 0x5E, 0x1A, 0x00, 0x00, 0xBC, 0x34, 0x00, 0x20, 0x1C, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x03, 0x00, 0x80, 0x02, 0xE0, 0x01,
    0x00, 0x00, 0xCA, 0x08, 0x00, 0x00, 0x94, 0x11, 0x00, 0x60, 0x09, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x04, 0x00, 0x40, 0x06, 0xB0, 0x04,
    0x00, 0x80, 0xEE, 0x36, 0x00, 0x00, 0xDD, 0x6D, 0x00, 0x98, 0x3A, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x05, 0x00, 0x20, 0x03, 0x58, 0x02,
    0x00, 0xA0, 0xBB, 0x0D, 0x00, 0x40, 0x77, 0x1B, 0x00, 0xA6, 0x0E, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x06, 0x24, 0x0D, 0x01, 0x01, 0x01,
    // EP 0x83 Bulk IN + SS Comp
    0x07, 0x05, 0x83, 0x02, 0x00, 0x04, 0x00,
    0x06, 0x30, 0x0F, 0x00, 0x00, 0x00,
    // UAC 1.0 IF 2..3 + EP 0x82
    0x08, 0x0B, 0x02, 0x02, 0x01, 0x02, 0x00, 0x04,
    0x09, 0x04, 0x02, 0x00, 0x00, 0x01, 0x01, 0x00, 0x04,
    0x09, 0x24, 0x01, 0x00, 0x01, 0x28, 0x00, 0x01, 0x03,
    0x0C, 0x24, 0x02, 0x01, 0x02, 0x06, 0x00, 0x02, 0x03, 0x00, 0x00, 0x00,
    0x0A, 0x24, 0x06, 0x02, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00,
    0x09, 0x24, 0x03, 0x03, 0x01, 0x01, 0x00, 0x02, 0x00,
    0x09, 0x04, 0x03, 0x00, 0x00, 0x01, 0x02, 0x00, 0x04,
    0x09, 0x04, 0x03, 0x01, 0x01, 0x01, 0x02, 0x00, 0x04,
    0x07, 0x24, 0x01, 0x03, 0x00, 0x01, 0x00,
    0x0B, 0x24, 0x02, 0x01, 0x02, 0x02, 0x10, 0x01, 0x80, 0xBB, 0x00,
    0x09, 0x05, 0x82, 0x05, 0xC0, 0x00, 0x04, 0x00, 0x00,
    0x06, 0x30, 0x00, 0x00, 0xC0, 0x00,
    0x07, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00,
    // IF 4 HID + EP 0x84
    0x09, 0x04, 0x04, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00,
    0x09, 0x21, 0x10, 0x01, 0x21, 0x01, 0x22, 0x17, 0x00,
    0x07, 0x05, 0x84, 0x03, 0x40, 0x00, 0x10,
    0x06, 0x30, 0x00, 0x00, 0x40, 0x00,
];

/// Flat MS2131 High-Speed configuration descriptor (652 bytes).
#[rustfmt::skip]
pub const CFG_DESC_M1_HS: [u8; 652] = [
    // [0..8] Configuration Descriptor (wTotalLength = 652 = 0x028C, 500 mA)
    0x09, 0x02, 0x8C, 0x02, 0x05, 0x01, 0x00, 0x80, 0xFA,
    // [9..76] UVC IAD + IF 0 (VC)
    0x08, 0x0B, 0x00, 0x02, 0x0E, 0x03, 0x00, 0x02,
    0x09, 0x04, 0x00, 0x00, 0x00, 0x0E, 0x01, 0x00, 0x02,
    0x0D, 0x24, 0x01, 0x00, 0x01, 0x33, 0x00, 0x40, 0x59, 0x73, 0x07, 0x01, 0x01,
    0x12, 0x24, 0x02, 0x01, 0x01, 0x02, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    0x0B, 0x24, 0x05, 0x02, 0x01, 0x00, 0x00, 0x02, 0x1F, 0x00, 0x00,
    0x09, 0x24, 0x03, 0x03, 0x01, 0x01, 0x00, 0x02, 0x00,
    // [77..85] IF 1 (VS)
    0x09, 0x04, 0x01, 0x00, 0x01, 0x0E, 0x02, 0x00, 0x00,
    // [86..100] VS_INPUT_HEADER (2 formats, wTotalLength = 425 = 0x01A9)
    0x0F, 0x24, 0x01, 0x02, 0xA9, 0x01, 0x83, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    // Format 1: YUY2 (5 frames, BW-capped)
    0x1B, 0x24, 0x04, 0x01, 0x05,
    0x59, 0x55, 0x59, 0x32, 0x00, 0x00, 0x10, 0x00,
    0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
    0x10, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x1E, 0x24, 0x05, 0x01, 0x00, 0x80, 0x07, 0x38, 0x04,
    0x00, 0x40, 0xE3, 0x09, 0x00, 0x40, 0xE3, 0x09, 0x00, 0x48, 0x3F, 0x00,
    0x80, 0x84, 0x1E, 0x00, 0x01, 0x80, 0x84, 0x1E, 0x00,
    0x22, 0x24, 0x05, 0x02, 0x00, 0x00, 0x05, 0xD0, 0x02,
    0x00, 0x00, 0x65, 0x04, 0x00, 0x00, 0xCA, 0x08, 0x00, 0x20, 0x1C, 0x00,
    0x40, 0x42, 0x0F, 0x00, 0x02, 0x40, 0x42, 0x0F, 0x00, 0x80, 0x84, 0x1E, 0x00,
    0x26, 0x24, 0x05, 0x03, 0x00, 0x80, 0x02, 0xE0, 0x01,
    0x00, 0x00, 0xEE, 0x02, 0x00, 0x00, 0xCA, 0x08, 0x00, 0x60, 0x09, 0x00,
    0x15, 0x16, 0x05, 0x00, 0x03,
    0x15, 0x16, 0x05, 0x00, 0x80, 0x1A, 0x06, 0x00, 0x40, 0x42, 0x0F, 0x00,
    0x1E, 0x24, 0x05, 0x04, 0x00, 0x40, 0x06, 0xB0, 0x04,
    0x00, 0xC0, 0x27, 0x09, 0x00, 0xC0, 0x27, 0x09, 0x00, 0x98, 0x3A, 0x00,
    0x80, 0x84, 0x1E, 0x00, 0x01, 0x80, 0x84, 0x1E, 0x00,
    0x26, 0x24, 0x05, 0x05, 0x00, 0x20, 0x03, 0x58, 0x02,
    0x00, 0xE0, 0x93, 0x04, 0x00, 0xA0, 0xBB, 0x0D, 0x00, 0xA6, 0x0E, 0x00,
    0x15, 0x16, 0x05, 0x00, 0x03,
    0x15, 0x16, 0x05, 0x00, 0x80, 0x1A, 0x06, 0x00, 0x40, 0x42, 0x0F, 0x00,
    0x06, 0x24, 0x0D, 0x01, 0x01, 0x01,
    // Format 2: MJPEG (5 frames)
    0x0B, 0x24, 0x06, 0x02, 0x05, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x26, 0x24, 0x07, 0x01, 0x00, 0x80, 0x07, 0x38, 0x04,
    0x00, 0x80, 0x53, 0x3B, 0x00, 0x00, 0xA7, 0x76, 0x00, 0x48, 0x3F, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x02, 0x00, 0x00, 0x05, 0xD0, 0x02,
    0x00, 0x00, 0x5E, 0x1A, 0x00, 0x00, 0xBC, 0x34, 0x00, 0x20, 0x1C, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x03, 0x00, 0x80, 0x02, 0xE0, 0x01,
    0x00, 0x00, 0xCA, 0x08, 0x00, 0x00, 0x94, 0x11, 0x00, 0x60, 0x09, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x04, 0x00, 0x40, 0x06, 0xB0, 0x04,
    0x00, 0x80, 0xEE, 0x36, 0x00, 0x00, 0xDD, 0x6D, 0x00, 0x98, 0x3A, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x26, 0x24, 0x07, 0x05, 0x00, 0x20, 0x03, 0x58, 0x02,
    0x00, 0xA0, 0xBB, 0x0D, 0x00, 0x40, 0x77, 0x1B, 0x00, 0xA6, 0x0E, 0x00,
    0x0A, 0x8B, 0x02, 0x00, 0x03,
    0x0A, 0x8B, 0x02, 0x00, 0x40, 0x0D, 0x03, 0x00, 0x15, 0x16, 0x05, 0x00,
    0x06, 0x24, 0x0D, 0x01, 0x01, 0x01,
    // EP 0x83 Bulk IN (512 B)
    0x07, 0x05, 0x83, 0x02, 0x00, 0x02, 0x00,
    // UAC 1.0 IF 2..3 + EP 0x82
    0x08, 0x0B, 0x02, 0x02, 0x01, 0x02, 0x00, 0x04,
    0x09, 0x04, 0x02, 0x00, 0x00, 0x01, 0x01, 0x00, 0x04,
    0x09, 0x24, 0x01, 0x00, 0x01, 0x28, 0x00, 0x01, 0x03,
    0x0C, 0x24, 0x02, 0x01, 0x02, 0x06, 0x00, 0x02, 0x03, 0x00, 0x00, 0x00,
    0x0A, 0x24, 0x06, 0x02, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00,
    0x09, 0x24, 0x03, 0x03, 0x01, 0x01, 0x00, 0x02, 0x00,
    0x09, 0x04, 0x03, 0x00, 0x00, 0x01, 0x02, 0x00, 0x04,
    0x09, 0x04, 0x03, 0x01, 0x01, 0x01, 0x02, 0x00, 0x04,
    0x07, 0x24, 0x01, 0x03, 0x00, 0x01, 0x00,
    0x0B, 0x24, 0x02, 0x01, 0x02, 0x02, 0x10, 0x01, 0x80, 0xBB, 0x00,
    0x09, 0x05, 0x82, 0x05, 0xC0, 0x00, 0x04, 0x00, 0x00,
    0x07, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00,
    // IF 4 HID + EP 0x84
    0x09, 0x04, 0x04, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00,
    0x09, 0x21, 0x10, 0x01, 0x21, 0x01, 0x22, 0x17, 0x00,
    0x07, 0x05, 0x84, 0x03, 0x40, 0x00, 0x10,
];

/// Deterministic SplitMix64 PRNG for repeatable randomized IRQ/stress suites.
#[derive(Debug, Clone, Copy)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub const fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub const fn range_u64(&mut self, lo: u64, hi_inclusive: u64) -> u64 {
        let span = hi_inclusive - lo + 1;
        lo + (self.next_u64() % span)
    }

    pub const fn choice3(&mut self) -> u8 {
        (self.next_u64() % 3) as u8
    }
}

/// Little-endian 16-bit read from `buf` at `addr`.
#[inline]
pub fn r16(buf: &[u8], addr: usize) -> u16 {
    u16::from_le_bytes([buf[addr], buf[addr + 1]])
}

/// Big-endian 16-bit read from `buf` at `addr`.
#[inline]
pub fn r16_be(buf: &[u8], addr: usize) -> u16 {
    u16::from_be_bytes([buf[addr], buf[addr + 1]])
}

/// Little-endian 24-bit read from `buf` at `addr`.
#[inline]
pub fn r24(buf: &[u8], addr: usize) -> u32 {
    u32::from(buf[addr]) | (u32::from(buf[addr + 1]) << 8) | (u32::from(buf[addr + 2]) << 16)
}

/// Little-endian 32-bit read from `buf` at `addr`.
#[inline]
pub fn get_le32(buf: &[u8], addr: usize) -> u32 {
    u32::from_le_bytes([buf[addr], buf[addr + 1], buf[addr + 2], buf[addr + 3]])
}

/// Little-endian 32-bit write into `buf` at `addr`.
#[inline]
pub fn put_le32(buf: &mut [u8], addr: usize, val: u32) {
    buf[addr..addr + 4].copy_from_slice(&val.to_le_bytes());
}

/// Encode a UTF-16LE USB string descriptor (`[len, 0x03, utf16le...]`).
pub fn utf16_desc(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + text.len() * 2);
    out.push(0);
    out.push(0x03);
    for u in text.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out[0] = out.len() as u8;
    out
}

/// Build a standard `GET_DESCRIPTOR` SETUP packet.
pub const fn gd(dtype: u8, idx: u8, length: u16, lang: u16) -> [u8; 8] {
    [
        0x80,
        0x06,
        idx,
        dtype,
        (lang & 0xFF) as u8,
        (lang >> 8) as u8,
        (length & 0xFF) as u8,
        (length >> 8) as u8,
    ]
}

/// Build a HID `SET_REPORT` SETUP packet + OUT payload.
pub fn hid_set(wval: u16, iface: u8, payload: &[u8]) -> ([u8; 8], Vec<u8>) {
    let len = payload.len() as u16;
    let setup = [
        0x21,
        0x09,
        (wval & 0xFF) as u8,
        (wval >> 8) as u8,
        iface,
        0x00,
        (len & 0xFF) as u8,
        (len >> 8) as u8,
    ];
    (setup, payload.to_vec())
}

/// Build a HID `GET_REPORT` SETUP packet.
pub const fn hid_get(wval: u16, iface: u8, length: u16) -> [u8; 8] {
    [
        0xA1,
        0x01,
        (wval & 0xFF) as u8,
        (wval >> 8) as u8,
        iface,
        0x00,
        (length & 0xFF) as u8,
        (length >> 8) as u8,
    ]
}

/// Build a UVC class-specific `GET_*` SETUP packet.
pub const fn uvc_get(req: u8, cs: u8, entity: u8, iface: u8, length: u16, wval_lo: u8) -> [u8; 8] {
    [
        0xA1,
        req,
        wval_lo,
        cs,
        iface,
        entity,
        (length & 0xFF) as u8,
        (length >> 8) as u8,
    ]
}

/// Build a UVC class-specific `SET_CUR` SETUP packet + OUT payload.
pub fn uvc_set(cs: u8, entity: u8, iface: u8, payload: &[u8], wval_lo: u8) -> ([u8; 8], Vec<u8>) {
    let len = payload.len() as u16;
    let setup = [
        0x21,
        0x01,
        wval_lo,
        cs,
        iface,
        entity,
        (len & 0xFF) as u8,
        (len >> 8) as u8,
    ];
    (setup, payload.to_vec())
}

/// Build a UAC class-specific `GET_*` SETUP packet.
pub const fn uac_get(req: u8, cs: u8, entity: u8, iface: u8, length: u16, ch: u8) -> [u8; 8] {
    [
        0xA1,
        req,
        ch,
        cs,
        iface,
        entity,
        (length & 0xFF) as u8,
        (length >> 8) as u8,
    ]
}

/// Build a UAC class-specific `SET_CUR` SETUP packet + OUT payload.
pub fn uac_set(cs: u8, entity: u8, payload: &[u8], iface: u8, ch: u8) -> ([u8; 8], Vec<u8>) {
    let len = payload.len() as u16;
    let setup = [
        0x21,
        0x01,
        ch,
        cs,
        iface,
        entity,
        (len & 0xFF) as u8,
        (len >> 8) as u8,
    ];
    (setup, payload.to_vec())
}

/// Build a standard `SET_INTERFACE` SETUP packet.
pub const fn set_if_req(iface: u8, alt: u16) -> [u8; 8] {
    [
        0x01,
        0x0B,
        (alt & 0xFF) as u8,
        (alt >> 8) as u8,
        iface,
        0x00,
        0x00,
        0x00,
    ]
}

/// Build a standard `GET_INTERFACE` SETUP packet.
pub const fn get_if_req(iface: u8) -> [u8; 8] {
    [0x81, 0x0A, 0x00, 0x00, iface, 0x00, 0x01, 0x00]
}

/// Build a 26-byte UVC `VS_PROBE` / `VS_COMMIT` payload.
pub fn make_vs_probe(fmt: u8, frame: u8, interval: u32, hint: u16) -> [u8; 26] {
    let mut buf = [0u8; 26];
    buf[0..2].copy_from_slice(&hint.to_le_bytes());
    buf[2] = fmt;
    buf[3] = frame;
    buf[4..8].copy_from_slice(&interval.to_le_bytes());
    buf
}

/// Build a 26-byte UVC `VS_PROBE` / `VS_COMMIT` payload with `wCompQuality` at offset 14.
pub fn make_vs_probe_q(fmt: u8, frame: u8, interval: u32, quality: u16) -> [u8; 26] {
    let mut buf = make_vs_probe(fmt, frame, interval, 0);
    buf[14..16].copy_from_slice(&quality.to_le_bytes());
    buf
}

/// Parse a USB configuration descriptor into `(offset, slice)` TLV records.
pub fn parse_tlv(desc: &[u8]) -> Result<Vec<(usize, Vec<u8>)>, EmuError> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos < desc.len() {
        let len = usize::from(desc[pos]);
        if len < 2 || pos + len > desc.len() {
            return Err(EmuError::Assertion(format!(
                "malformed USB TLV at offset {pos}: bLength={len} total={}",
                desc.len()
            )));
        }
        out.push((pos, desc[pos..pos + len].to_vec()));
        pos += len;
    }
    Ok(out)
}

/// Encode a 16-byte SPI flash USB string override slot.
pub fn encode_str_slot(text: Option<&str>) -> [u8; 16] {
    let mut slot = [0xFFu8; 16];
    if let Some(s) = text {
        let bytes = s.as_bytes();
        let n = bytes.len().min(15);
        slot[0] = (n + 1) as u8;
        slot[1..1 + n].copy_from_slice(&bytes[..n]);
    }
    slot
}

/// Build the synthetic 64 KiB V2 SPI NOR flash image used by `emu_m1`..`emu_m3`.
pub fn make_synth_v2_flash(video: &str, audio: &str, serial: [u8; 8]) -> Vec<u8> {
    let mut buf = vec![0xFFu8; 0x10000];
    buf[0..2].copy_from_slice(&[0x3C, 0xC3]);
    buf[2..4].copy_from_slice(&0xC000u16.to_be_bytes());
    buf[4..6].copy_from_slice(&0xFFFFu16.to_be_bytes());
    buf[6..8].copy_from_slice(&0xFFFFu16.to_be_bytes());
    buf[8] = 0x80;
    buf[9..12].copy_from_slice(&[0, 0, 0]);
    buf[12..16].copy_from_slice(&[26, 11, 24, 0]);
    buf[16..32].copy_from_slice(&encode_str_slot(Some(video)));
    buf[32..48].copy_from_slice(&encode_str_slot(Some(audio)));
    buf[0x0FC40..0x0FC48].copy_from_slice(&serial);
    buf
}

/// Default synthetic V2 SPI NOR flash (`"Open2131"`, serial `1..=8`).
pub fn make_default_synth_v2_flash() -> Vec<u8> {
    make_synth_v2_flash("Open2131", "Open2131", [1, 2, 3, 4, 5, 6, 7, 8])
}

/// Non-blank 128 KiB flash seeded with a distinct serial (`emu_cfg` / `emu_m4`).
pub fn make_flash_with_serial(v3: bool) -> Vec<u8> {
    let mut buf = vec![0xFFu8; 0x20000];
    if v3 {
        buf[0x18040..0x18050].copy_from_slice(b"9999888877776666");
    } else {
        buf[0x0FC40..0x0FC48].copy_from_slice(&[9, 8, 7, 6, 5, 4, 3, 2]);
    }
    buf
}

/// Synthetic HDMI RX mode register vector (`src_detect`, `avi_rcv`, `(addr, val32)` list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HdmiModeSpec {
    pub src_detect: u8,
    pub avi_rcv: bool,
    pub regs: Vec<(u16, u32)>,
}

impl HdmiModeSpec {
    /// Clone this mode spec and apply `(addr, val32)` overrides.
    pub fn with_overrides(&self, avi_rcv: bool, overrides: &[(u16, u32)]) -> Self {
        let mut regs = self.regs.clone();
        for &(addr, val) in overrides {
            if let Some(slot) = regs.iter_mut().find(|(a, _)| *a == addr) {
                slot.1 = val;
            } else {
                regs.push((addr, val));
            }
        }
        Self {
            src_detect: self.src_detect,
            avi_rcv,
            regs,
        }
    }
}

/// Look up a named synthetic HDMI RX mode (`1080p60_rgb`, `720p60_dvi`, `4k30_y444`,
/// `4k60_y420`, `480p60_rgb`, `720p60_hdmi`, `1440p60_rgb`, `1366x768_hi_clk`, `4k30_y444_vsif`).
pub fn hdmi_mode(name: &str) -> Option<HdmiModeSpec> {
    let spec = match name {
        "1080p60_rgb" => HdmiModeSpec {
            src_detect: 0x01,
            avi_rcv: true,
            regs: vec![
                (0xE09C, 0x00026301),
                (0xE0BC, 0x40000300),
                (0xE148, 0x16380000),
                (0xE14C, 0x08980000),
                (0xE15C, 0x000006E8),
                (0xE160, 0x00061A80),
                (0xE168, 0x00000438),
                (0xE170, 0x00000465),
                (0xE180, 0x00001107),
                (0xE184, 0x01180780),
                (0xE188, 0x002C0058),
                (0xE18C, 0x002D0438),
                (0xE190, 0x00050004),
                (0xE194, 0x00000024),
                (0xE198, 0x01180780),
                (0xE19C, 0x002C0058),
                (0xE360, 0x00000000),
                (0xE368, 0x00000000),
                (0xE380, 0x00000000),
                (0xE3A0, 0x00000D02),
                (0xE3A4, 0x1008A800),
                (0xE824, 0x80000000),
                (0xE828, 0x80008000),
            ],
        },
        "720p60_dvi" => HdmiModeSpec {
            src_detect: 0x01,
            avi_rcv: false,
            regs: vec![
                (0xE09C, 0x00023181),
                (0xE0BC, 0x40000300),
                (0xE148, 0x21550000),
                (0xE14C, 0x06720000),
                (0xE15C, 0x00000A6A),
                (0xE160, 0x00061A80),
                (0xE168, 0x000002D0),
                (0xE170, 0x000002EE),
                (0xE180, 0x00001107),
                (0xE184, 0x01720500),
                (0xE188, 0x0028006E),
                (0xE18C, 0x001E02D0),
                (0xE190, 0x00050005),
                (0xE194, 0x00000014),
                (0xE198, 0x01720500),
                (0xE19C, 0x0028006E),
                (0xE360, 0x10000000),
                (0xE368, 0x00000000),
                (0xE380, 0x00000000),
                (0xE3A0, 0x00000000),
                (0xE3A4, 0x0400A840),
                (0xE824, 0x80000000),
                (0xE828, 0x80008000),
            ],
        },
        "4k30_y444" => HdmiModeSpec {
            src_detect: 0x01,
            avi_rcv: true,
            regs: vec![
                (0xE09C, 0x0002C602),
                (0xE0BC, 0x40000300),
                (0xE148, 0x16380000),
                (0xE14C, 0x11300000),
                (0xE15C, 0x00000DD0),
                (0xE160, 0x000C3500),
                (0xE168, 0x00000870),
                (0xE170, 0x000008CA),
                (0xE180, 0x00001107),
                (0xE184, 0x02300F00),
                (0xE188, 0x005800B0),
                (0xE18C, 0x005A0870),
                (0xE190, 0x000A0008),
                (0xE194, 0x00000048),
                (0xE198, 0x02300F00),
                (0xE19C, 0x005800B0),
                (0xE360, 0x00000000),
                (0xE368, 0x00000000),
                (0xE380, 0x00000000),
                (0xE3A0, 0x00000D02),
                (0xE3A4, 0x5F00A840),
                (0xE824, 0x80000000),
                (0xE828, 0x80008000),
            ],
        },
        "4k60_y420" => HdmiModeSpec {
            src_detect: 0x01,
            avi_rcv: true,
            regs: vec![
                (0xE09C, 0x0002C602),
                (0xE0BC, 0x40000300),
                (0xE148, 0x0B1C0000),
                (0xE14C, 0x08980000),
                (0xE15C, 0x000006E8),
                (0xE160, 0x00061A80),
                (0xE168, 0x00000870),
                (0xE170, 0x000008CA),
                (0xE180, 0x00001107),
                (0xE184, 0x01180780),
                (0xE188, 0x002C0058),
                (0xE18C, 0x005A0870),
                (0xE190, 0x000A0008),
                (0xE194, 0x00000048),
                (0xE198, 0x01180780),
                (0xE19C, 0x002C0058),
                (0xE360, 0x00000000),
                (0xE368, 0x00000000),
                (0xE380, 0x00000000),
                (0xE3A0, 0x00000D02),
                (0xE3A4, 0x6100A860),
                (0xE824, 0x80000000),
                (0xE828, 0x80008000),
            ],
        },
        "480p60_rgb" => HdmiModeSpec {
            src_detect: 0x01,
            avi_rcv: true,
            regs: vec![
                (0xE09C, 0x00021200),
                (0xE0BC, 0x40000300),
                (0xE148, 0x2FA00000),
                (0xE14C, 0x035A0000),
                (0xE15C, 0x000006E8),
                (0xE160, 0x00061A80),
                (0xE168, 0x000001E0),
                (0xE170, 0x0000020D),
                (0xE180, 0x00001107),
                (0xE184, 0x00DA0280),
                (0xE188, 0x003E0010),
                (0xE18C, 0x002D01E0),
                (0xE190, 0x00060009),
                (0xE194, 0x0000001E),
                (0xE198, 0x00DA0280),
                (0xE19C, 0x003E0010),
                (0xE360, 0x00000000),
                (0xE368, 0x00000000),
                (0xE380, 0x00000000),
                (0xE3A0, 0x00000D02),
                (0xE3A4, 0x0108A800),
                (0xE824, 0x80000000),
                (0xE828, 0x80008000),
            ],
        },
        "720p60_hdmi" => hdmi_mode("720p60_dvi")?.with_overrides(
            true,
            &[
                (0xE360, 0x00000000),
                (0xE3A0, 0x00000D02),
                (0xE3A4, 0x0408A800),
            ],
        ),
        "1440p60_rgb" => HdmiModeSpec {
            src_detect: 0x01,
            avi_rcv: true,
            regs: vec![
                (0xE09C, 0x0002A0F0),
                (0xE0BC, 0x40000300),
                (0xE148, 0x10B00000),
                (0xE14C, 0x0AA00000),
                (0xE15C, 0x000006E8),
                (0xE160, 0x00061A80),
                (0xE168, 0x000005A0),
                (0xE170, 0x000005CE),
                (0xE180, 0x00001107),
                (0xE184, 0x00A00A00),
                (0xE188, 0x00200030),
                (0xE18C, 0x002E05A0),
                (0xE190, 0x00050003),
                (0xE194, 0x00000026),
                (0xE198, 0x00A00A00),
                (0xE19C, 0x00200030),
                (0xE360, 0x00000000),
                (0xE368, 0x00000000),
                (0xE380, 0x00000000),
                (0xE3A0, 0x00000D02),
                (0xE3A4, 0x0008A800),
                (0xE824, 0x80000000),
                (0xE828, 0x80008000),
            ],
        },
        "1366x768_hi_clk" => HdmiModeSpec {
            src_detect: 0x01,
            avi_rcv: true,
            regs: vec![
                (0xE09C, 0x00027800),
                (0xE0BC, 0x40000300),
                (0xE148, 0x1F500000),
                (0xE14C, 0x07000000),
                (0xE15C, 0x000006E8),
                (0xE160, 0x00061A80),
                (0xE168, 0x00000300),
                (0xE170, 0x0000031E),
                (0xE180, 0x00001107),
                (0xE184, 0x01AA0556),
                (0xE188, 0x008F0046),
                (0xE18C, 0x001E0300),
                (0xE190, 0x00030003),
                (0xE194, 0x00000018),
                (0xE198, 0x01AA0556),
                (0xE19C, 0x008F0046),
                (0xE360, 0x00000000),
                (0xE368, 0x00000000),
                (0xE380, 0x00000000),
                (0xE3A0, 0x00000D02),
                (0xE3A4, 0x0008A800),
                (0xE824, 0x80000000),
                (0xE828, 0x80008000),
            ],
        },
        "4k30_y444_vsif" => hdmi_mode("4k30_y444")?.with_overrides(true, &[(0xE368, 0x00000120)]),
        _ => return None,
    };
    Some(spec)
}

// ITU-T T.81 Annex K reference tables (zigzag order, matches firmware/src/mjpeg.c).
#[rustfmt::skip]
const K1_ZIGZAG: [u32; 64] = [
    16, 11, 12, 14, 12, 10, 16, 14,
    13, 14, 18, 17, 16, 19, 24, 40,
    26, 24, 22, 22, 24, 49, 35, 37,
    29, 40, 58, 51, 61, 60, 57, 51,
    56, 55, 64, 72, 92, 78, 64, 68,
    87, 69, 55, 56, 80, 109, 81, 87,
    95, 98, 103, 104, 103, 62, 77, 113,
    121, 112, 100, 120, 92, 101, 103, 99,
];

#[rustfmt::skip]
const K2_ZIGZAG16: [u32; 16] = [
    17, 18, 18, 24, 21, 24, 47, 26,
    26, 47, 99, 66, 56, 66, 99, 99,
];

/// Expected 128-byte zigzag MJPEG Q-table row for quality `q` (non-S & MS2131S).
pub fn expected_qtab_row(q: u32) -> [u8; 128] {
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    let qv = |v: u32| -> u8 { ((v * scale + 50) / 100).clamp(1, 255) as u8 };
    let mut out = [0u8; 128];
    for i in 0..64 {
        out[i] = qv(K1_ZIGZAG[i]);
    }
    out[64] = 0x01;
    for i in 0..63 {
        let base = if i < 16 { K2_ZIGZAG16[i] } else { 99 };
        out[65 + i] = qv(base);
    }
    out
}

#[rustfmt::skip]
const LUMA_ROW0: [u8; 64] = [
    8,  5,  5,  6,  5,  6,  7,  7,
    7,  7,  7,  7,  9,  8,  9,  9,
    9,  9,  9,  9,  9,  9,  9,  9,
    9, 10, 10, 10, 11, 11, 11, 10,
   10, 10,  9,  9, 10, 10, 11, 11,
   11, 11, 12, 13, 12, 12, 12, 11,
   12, 13, 13, 13, 13, 13, 16, 16,
   16, 16, 19, 19, 20, 24, 24, 29,
];

#[rustfmt::skip]
const LUMA_RASTER_BASE: [u32; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61,
    12, 12, 14, 19, 26, 58, 60, 55,
    14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62,
    18, 22, 37, 56, 68, 109, 103, 77,
    24, 35, 55, 64, 81, 104, 113, 92,
    49, 64, 78, 87, 103, 121, 120, 101,
    72, 92, 95, 98, 112, 100, 103, 99,
];

#[rustfmt::skip]
const CHROMA_RASTER_BASE: [u32; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99,
    18, 21, 26, 66, 99, 99, 99, 99,
    24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
];

/// Expected 128-byte raster MJPEG Q-table row for `idx in 0..=3` (MS2130S).
pub fn expected_qtab_raster_row(idx: usize) -> [u8; 128] {
    let qscale = |vals: &[u32; 64], q: u32, dst: &mut [u8]| {
        let s = if q < 50 { 5000 / q } else { 200 - 2 * q };
        for (i, &v) in vals.iter().enumerate() {
            dst[i] = ((v * s + 50) / 100).clamp(1, 255) as u8;
        }
    };
    let mut out = [0u8; 128];
    if idx == 0 {
        out[..64].copy_from_slice(&LUMA_ROW0);
        qscale(&CHROMA_RASTER_BASE, 80, &mut out[64..128]);
    } else {
        let q = [80u32, 65, 50][idx - 1];
        qscale(&LUMA_RASTER_BASE, q, &mut out[..64]);
        qscale(&CHROMA_RASTER_BASE, q, &mut out[64..128]);
    }
    out
}

/// Finalize the 128-byte EDID block checksum in byte `[127]`.
pub fn edid_fix_checksum(mut blk: [u8; 128]) -> [u8; 128] {
    let sum: u8 = blk[..127].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    blk[127] = 0u8.wrapping_sub(sum);
    blk
}

/// Parameters for building a valid EDID 1.3 Block 0 with 1 DTD + Range Limits + Monitor Name.
#[derive(Debug, Clone, Copy)]
pub struct BaseEdidParams {
    pub ext_count: u8,
    pub dtd_clk_10khz: u16,
    pub h_act: u16,
    pub h_blk: u16,
    pub v_act: u16,
    pub v_blk: u16,
    pub h_fp: u16,
    pub h_sync: u16,
    pub v_fp: u16,
    pub v_sync: u16,
    pub max_pclk_10mhz: u8,
}

impl Default for BaseEdidParams {
    fn default() -> Self {
        Self {
            ext_count: 1,
            dtd_clk_10khz: 14850,
            h_act: 1920,
            h_blk: 280,
            v_act: 1080,
            v_blk: 45,
            h_fp: 88,
            h_sync: 44,
            v_fp: 4,
            v_sync: 5,
            max_pclk_10mhz: 30,
        }
    }
}

/// Build a valid 128-byte EDID 1.3 Block 0.
pub fn build_base_edid_block0(p: BaseEdidParams) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&EDID_HEADER);
    b[8..18].copy_from_slice(&[0x52, 0x74, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, 0x01, 0x23]);
    b[18..20].copy_from_slice(&[0x01, 0x03]);
    b[20] = 0x80;
    b[21] = 0x3C;
    b[22] = 0x22;
    b[23] = 0x78;
    b[24] = 0x0E;
    b[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
    b[35..38].copy_from_slice(&[0x21, 0x08, 0x00]);
    b[38..54].fill(0x01);

    b[54..56].copy_from_slice(&p.dtd_clk_10khz.to_le_bytes());
    b[56] = (p.h_act & 0xFF) as u8;
    b[57] = (p.h_blk & 0xFF) as u8;
    b[58] = (((p.h_act >> 4) & 0xF0) | ((p.h_blk >> 8) & 0x0F)) as u8;
    b[59] = (p.v_act & 0xFF) as u8;
    b[60] = (p.v_blk & 0xFF) as u8;
    b[61] = (((p.v_act >> 4) & 0xF0) | ((p.v_blk >> 8) & 0x0F)) as u8;
    b[62] = (p.h_fp & 0xFF) as u8;
    b[63] = (p.h_sync & 0xFF) as u8;
    b[64] = (((p.v_fp & 0x0F) << 4) | (p.v_sync & 0x0F)) as u8;
    b[65] = ((((p.h_fp >> 8) & 3) << 6)
        | (((p.h_sync >> 8) & 3) << 4)
        | (((p.v_fp >> 4) & 3) << 2)
        | ((p.v_sync >> 4) & 3)) as u8;
    b[66] = 0x58;
    b[67] = 0x54;
    b[68] = 0x21;
    b[69] = 0x00;
    b[70] = 0x00;
    b[71] = 0x1E;

    b[72..90].copy_from_slice(&[
        0x00,
        0x00,
        0x00,
        0xFD,
        0x00,
        24,
        75,
        15,
        135,
        p.max_pclk_10mhz,
        0x00,
        0x0A,
        0x20,
        0x20,
        0x20,
        0x20,
        0x20,
        0x20,
    ]);
    b[90..95].copy_from_slice(&[0x00, 0x00, 0x00, 0xFC, 0x00]);
    b[95..108].copy_from_slice(b"Test Sink\n   ");
    b[108..113].copy_from_slice(&[0x00, 0x00, 0x00, 0x10, 0x00]);
    b[126] = p.ext_count;
    edid_fix_checksum(b)
}

/// Dirty 4K60 HDMI 2.0 256 B sink EDID exercising every EDID filter rule.
pub fn build_dirty_hdmi20_edid_256() -> Vec<u8> {
    let blk0 = build_base_edid_block0(BaseEdidParams {
        ext_count: 1,
        dtd_clk_10khz: 59400,
        h_act: 3840,
        h_blk: 560,
        v_act: 2160,
        v_blk: 90,
        h_fp: 176,
        h_sync: 88,
        v_fp: 8,
        v_sync: 10,
        max_pclk_10mhz: 60,
    });
    let mut cta = [0u8; 128];
    cta[0..4].copy_from_slice(&[0x02, 0x03, 0x00, 0xF1]);
    let mut pos = 4usize;
    let blocks: &[&[u8]] = &[
        &[0x45, 97, 96, 95, 16, 4],
        &[0x29, 0x0F, 0x7F, 0x07, 0x15, 0x07, 0x50, 0x09, 0x7F, 0x07],
        &[0x83, 0x0F, 0x00, 0x00],
        &[0x67, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x00, 0x44],
        &[0x67, 0xD8, 0x5D, 0xC4, 0x01, 0x78, 0x80, 0x00],
        &[0xE2, 0x0F, 0x03],
        &[0xE2, 0x00, 0x8A],
    ];
    for blk in blocks {
        cta[pos..pos + blk.len()].copy_from_slice(blk);
        pos += blk.len();
    }
    cta[2] = pos as u8;
    cta[pos..pos + 18].copy_from_slice(&blk0[54..72]);
    let blk1 = edid_fix_checksum(cta);

    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(&blk0);
    out.extend_from_slice(&blk1);
    out
}

/// 384 B E-DDC sink: Block 0 (`ext=2`) + Block 1 (`0xF0` Block Map) + Block 2 (CTA-861 Rev 3).
pub fn build_eddc_blockmap_384() -> Vec<u8> {
    let dirty = build_dirty_hdmi20_edid_256();
    let mut b0 = [0u8; 128];
    b0.copy_from_slice(&dirty[..128]);
    b0[126] = 2;
    let blk0 = edid_fix_checksum(b0);

    let mut bmap = [0u8; 128];
    bmap[0] = 0xF0;
    bmap[1] = 0x02;
    let blk1 = edid_fix_checksum(bmap);

    let mut out = Vec::with_capacity(384);
    out.extend_from_slice(&blk0);
    out.extend_from_slice(&blk1);
    out.extend_from_slice(&dirty[128..256]);
    out
}

/// Valid 128 B DVI sink EDID (`ext=0`, 1920x1080@60).
pub fn build_dvi_edid_128() -> Vec<u8> {
    build_base_edid_block0(BaseEdidParams {
        ext_count: 0,
        dtd_clk_10khz: 14850,
        max_pclk_10mhz: 17,
        ..BaseEdidParams::default()
    })
    .to_vec()
}

/// Resolve `firmware/src/edid.c` from an optional `--fw-dir` or current working directory.
pub fn resolve_fw_dir(fw_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(d) = fw_dir {
        return Some(d.to_path_buf());
    }
    let cwd = env::current_dir().ok()?;
    [
        cwd.join("firmware"),
        cwd.clone(),
        cwd.parent()
            .map_or_else(|| cwd.clone(), |p| p.join("firmware")),
    ]
    .into_iter()
    .find(|cand| cand.join("src/edid.c").is_file())
}

/// Parse `fallback_edid[256]` directly from `firmware/src/edid.c`.
pub fn load_edid_ref(fw_dir: Option<&Path>) -> Result<Vec<u8>, EmuError> {
    let dir = resolve_fw_dir(fw_dir).ok_or_else(|| {
        EmuError::Assertion("could not locate firmware/src/edid.c (pass --fw-dir)".into())
    })?;
    let path = dir.join("src/edid.c");
    let text = fs::read_to_string(&path).map_err(|source| EmuError::IoPath {
        path: path.clone(),
        source,
    })?;

    let pos = text.find("fallback_edid").ok_or_else(|| {
        EmuError::Assertion(format!("fallback_edid not found in {}", path.display()))
    })?;
    let after = &text[pos..];
    let brace_open = after
        .find('{')
        .ok_or_else(|| EmuError::Assertion("missing '{' in fallback_edid initializer".into()))?;
    let after_open = &after[brace_open + 1..];
    let brace_close = after_open
        .find("};")
        .ok_or_else(|| EmuError::Assertion("missing '};' in fallback_edid initializer".into()))?;
    let raw_body = &after_open[..brace_close];

    // Strip C block comments (/* ... */) and line comments (// ...).
    let mut cleaned = String::with_capacity(raw_body.len());
    let bytes = raw_body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else {
            cleaned.push(bytes[i] as char);
            i += 1;
        }
    }

    // Resolve `#if MS_IS_S_SERIES && MS_UAC_6CH ... #else ... #endif` blocks
    // for the default (2ch) build, rejecting any unexpected preprocessor lines.
    let mut filtered = String::with_capacity(cleaned.len());
    let mut in_uac6ch_if = false;
    let mut in_else = false;
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('#') {
            let dir = rest.trim();
            if dir == "if MS_IS_S_SERIES && MS_UAC_6CH" && !in_uac6ch_if {
                in_uac6ch_if = true;
                in_else = false;
            } else if dir == "else" && in_uac6ch_if && !in_else {
                in_else = true;
            } else if dir == "endif" && in_uac6ch_if {
                in_uac6ch_if = false;
                in_else = false;
            } else {
                return Err(EmuError::Assertion(format!(
                    "unsupported preprocessor directive in fallback_edid: '{trimmed}'"
                )));
            }
            continue;
        }
        if !in_uac6ch_if || in_else {
            filtered.push_str(line);
            filtered.push('\n');
        }
    }
    if in_uac6ch_if {
        return Err(EmuError::Assertion(
            "unterminated #if in fallback_edid".into(),
        ));
    }

    let mut vals = Vec::with_capacity(256);
    for tok in filtered.split(',') {
        let t = tok.trim().trim_end_matches(['u', 'U', 'l', 'L']);
        if t.is_empty() {
            continue;
        }
        let val = if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            u32::from_str_radix(hex, 16)
        } else {
            t.parse::<u32>()
        }
        .map_err(|_| EmuError::Assertion(format!("bad fallback_edid token '{t}'")))?;
        if val > 0xFF {
            return Err(EmuError::Assertion(format!(
                "fallback_edid byte out of range: {val}"
            )));
        }
        vals.push(val as u8);
    }

    if vals.len() != 256 {
        return Err(EmuError::Assertion(format!(
            "invalid fallback_edid byte count: {} (expected 256)",
            vals.len()
        )));
    }
    if vals[..8] != EDID_HEADER {
        return Err(EmuError::Assertion("bad fallback_edid header".into()));
    }
    if !block_checksum_valid(&vals[..128]) || !block_checksum_valid(&vals[128..256]) {
        return Err(EmuError::Assertion(
            "fallback_edid block checksum invalid".into(),
        ));
    }
    Ok(vals)
}

/// Run external `edid-decode --check` on raw EDID bytes (stdin).
/// When `forbid_warnings` is true, also rejects any `"Warnings:"` line.
pub fn run_edid_decode_check(
    edid_bytes: &[u8],
    label: &str,
    forbid_warnings: bool,
) -> Result<String, EmuError> {
    let mut child = Command::new("edid-decode")
        .arg("--check")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            EmuError::Assertion(format!("failed to spawn edid-decode for {label}: {e}"))
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(edid_bytes)?;
    }
    let out = child.wait_with_output()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        return Err(EmuError::Assertion(format!(
            "edid-decode --check failed for {label} (rc={:?}):\n{combined}",
            out.status.code()
        )));
    }
    if !combined.contains("EDID conformity: PASS") {
        return Err(EmuError::Assertion(format!(
            "edid-decode conformity failed for {label}:\n{combined}"
        )));
    }
    if combined.contains("Failures:") {
        return Err(EmuError::Assertion(format!(
            "edid-decode reported Failures for {label}:\n{combined}"
        )));
    }
    if forbid_warnings && combined.contains("Warnings:") {
        return Err(EmuError::Assertion(format!(
            "edid-decode reported Warnings for {label}:\n{combined}"
        )));
    }
    Ok(combined)
}

/// Locate the built `ms213x` CLI binary via `$MS213X`, common target dirs, or `$PATH`.
pub fn find_ms213x(fw_dir: Option<&Path>) -> Option<PathBuf> {
    if let Ok(p) = env::var("MS213X") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let exe_name = if cfg!(windows) {
        "ms213x.exe"
    } else {
        "ms213x"
    };
    if let Some(fd) = resolve_fw_dir(fw_dir)
        && let Some(root) = fd.parent()
    {
        for rel in [
            format!("host/target/debug/{exe_name}"),
            format!("host/target/release/{exe_name}"),
            format!("build/host/{exe_name}"),
        ] {
            let cand = root.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Ok(path_env) = env::var("PATH") {
        for dir in env::split_paths(&path_env) {
            let cand = dir.join(exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Locate `s51` or `ucsim_51` in `$PATH`.
pub fn find_s51() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["s51.exe", "ucsim_51.exe"]
    } else {
        &["s51", "ucsim_51"]
    };
    if let Ok(path_env) = env::var("PATH") {
        for name in names {
            for dir in env::split_paths(&path_env) {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edid_and_qtab_builders_are_valid() {
        let dirty = build_dirty_hdmi20_edid_256();
        assert_eq!(dirty.len(), 256);
        assert!(block_checksum_valid(&dirty[..128]));
        assert!(block_checksum_valid(&dirty[128..256]));

        let eddc = build_eddc_blockmap_384();
        assert_eq!(eddc.len(), 384);
        assert!(block_checksum_valid(&eddc[..128]));
        assert!(block_checksum_valid(&eddc[128..256]));
        assert!(block_checksum_valid(&eddc[256..384]));

        let dvi = build_dvi_edid_128();
        assert_eq!(dvi.len(), 128);
        assert!(block_checksum_valid(&dvi));

        let q50 = expected_qtab_row(50);
        assert_eq!(q50[0], 16);
        assert_eq!(q50[64], 0x01);
        assert_eq!(q50[65], 17);

        let qr0 = expected_qtab_raster_row(0);
        assert_eq!(qr0[0], 8);
        assert_eq!(qr0[64], 7); // (17 * 40 + 50) / 100 = 7

        assert_eq!(CFG_DESC_M1_SS.len(), 720);
        assert_eq!(CFG_DESC_M1_HS.len(), 652);
        assert!(parse_tlv(&CFG_DESC_M1_SS).is_ok());
        assert!(parse_tlv(&CFG_DESC_M1_HS).is_ok());
    }
}
