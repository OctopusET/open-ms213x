// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::Command;

use ms213x_proto::image::{
    FLASH_SERIAL_LEN, FLASH_SERIAL_OFFSET_V2, HEADER_LEN, MagicClass, OSD_BYTE_LEN,
    OSD_SLOT0_OFFSET, OSD_SLOT0_PADDED_END, TRAILER_LEN, V3_BANKED_CODE_LEN, V3_TRAILER_END,
    compute_header_sum,
};

// Clean open EDID 1.3 + CTA-861 Rev 3 block (PnP ID "OMS", "MS2131 Open", 1920x1080p60).
const OPEN_OMS_EDID: [u8; 256] = [
    0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x3D, 0xB3, 0x31, 0x21, 0x00, 0x00, 0x00, 0x00,
    0x2F, 0x24, 0x01, 0x03, 0x80, 0x40, 0x24, 0x78, 0x0E, 0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26,
    0x0F, 0x50, 0x54, 0x21, 0x08, 0x00, 0x81, 0x80, 0xA9, 0x40, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40, 0x58, 0x2C,
    0x45, 0x00, 0x80, 0x68, 0x21, 0x00, 0x00, 0x1E, 0x00, 0x00, 0x00, 0xFD, 0x00, 0x18, 0x78, 0x0F,
    0x87, 0x1E, 0x00, 0x0A, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x00, 0x00, 0x00, 0xFC, 0x00, 0x4D,
    0x53, 0x32, 0x31, 0x33, 0x31, 0x20, 0x4F, 0x70, 0x65, 0x6E, 0x0A, 0x20, 0x00, 0x00, 0x00, 0x10,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x7B,
    0x02, 0x03, 0x37, 0xF1, 0x53, 0x10, 0x1F, 0x22, 0x20, 0x3F, 0x40, 0x04, 0x13, 0x3E, 0x2F, 0x29,
    0x02, 0x11, 0x01, 0x5F, 0x5E, 0x5D, 0x64, 0x62, 0x23, 0x09, 0x07, 0x07, 0x83, 0x01, 0x00, 0x00,
    0x6E, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x00, 0x3C, 0x20, 0x00, 0x80, 0x01, 0x02, 0x03, 0x04, 0xE2,
    0x00, 0xCA, 0xE4, 0x0E, 0x61, 0x60, 0x66, 0x56, 0x5E, 0x00, 0xA0, 0xA0, 0xA0, 0x29, 0x50, 0x30,
    0x20, 0x35, 0x00, 0x80, 0x68, 0x21, 0x00, 0x00, 0x1A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x44,
];

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_ms213x")
}

fn tmp_dir(subdir: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ms213x_cli_inspect_tests")
        .join(subdir);
    std::fs::create_dir_all(&dir).expect("create test output dir");
    dir
}

fn seal_3cc3(img: &mut [u8], code_len: usize) {
    let mut hdr = [0u8; HEADER_LEN];
    hdr.copy_from_slice(&img[..HEADER_LEN]);
    let hsum = compute_header_sum(MagicClass::SpiFlash3cC3, &hdr);
    let csum = img[HEADER_LEN..HEADER_LEN + code_len]
        .iter()
        .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)));
    let tr = HEADER_LEN + code_len;
    img[tr..tr + 2].copy_from_slice(&hsum.to_be_bytes());
    img[tr + 2..tr + 4].copy_from_slice(&csum.to_be_bytes());
}

fn make_v3_image(total_len: usize, with_osd_slot0: bool) -> Vec<u8> {
    let mut img = vec![0xFFu8; total_len];
    img[0..16].copy_from_slice(&[
        0x3C, 0xC3, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x14, 0x1A, 0x05,
        0x15,
    ]);
    img[HEADER_LEN + 0x0400..HEADER_LEN + 0x0400 + OPEN_OMS_EDID.len()]
        .copy_from_slice(&OPEN_OMS_EDID);
    let date = b"Dec 02 2026\0";
    img[HEADER_LEN + 0x0800..HEADER_LEN + 0x0800 + date.len()].copy_from_slice(date);
    if with_osd_slot0 {
        let slot0 = &mut img[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_BYTE_LEN];
        slot0.fill(0x00);
        slot0[..2_048].fill(0xA5);
    }
    seal_3cc3(&mut img, V3_BANKED_CODE_LEN);
    img
}

#[test]
fn cli_inspect_v3_and_v3b_human_and_json() {
    let dir = tmp_dir("v3_and_v3b");
    let cases = [
        (
            "ms2131s_synth.bin",
            make_v3_image(0x40000, false),
            "v3_banked",
            0usize,
        ),
        (
            "ms2130s_synth.bin",
            make_v3_image(V3_TRAILER_END, false),
            "v3_banked",
            0usize,
        ),
        (
            "ms2131s_osd_synth.bin",
            make_v3_image(OSD_SLOT0_PADDED_END, true),
            "v3b_banked_osd",
            1usize,
        ),
    ];

    for (name, bytes, expected_kind, expected_osd_count) in cases {
        let path = dir.join(name);
        std::fs::write(&path, &bytes).expect("write synthetic image");

        let human = Command::new(bin_path())
            .arg("inspect")
            .arg(&path)
            .output()
            .expect("run ms213x inspect");
        assert!(
            human.status.success(),
            "inspect failed on {name}: stderr={}",
            String::from_utf8_lossy(&human.stderr)
        );
        let stdout = String::from_utf8(human.stdout).unwrap();
        assert!(stdout.contains("Header Sum:") && stdout.contains("[OK]"));
        assert!(stdout.contains("Code Sum:") && stdout.contains("[OK]"));

        let json_out = Command::new(bin_path())
            .arg("--json")
            .arg("inspect")
            .arg(&path)
            .output()
            .expect("run ms213x --json inspect");
        assert!(json_out.status.success());
        let val: serde_json::Value =
            serde_json::from_slice(&json_out.stdout).expect("valid JSON output");
        assert_eq!(val["container_kind"], expected_kind);
        assert_eq!(val["header_checksum_ok"], true);
        assert_eq!(val["code_checksum_ok"], true);
        assert_eq!(
            val["osd_slots"].as_array().unwrap().len(),
            expected_osd_count
        );
        assert_eq!(val["edids"][0]["summary"]["manufacturer"], "OMS");
    }
}

#[test]
fn cli_inspect_corrupt_image_returns_exit_code_1_with_json() {
    let dir = tmp_dir("corrupt_v2");
    let path = dir.join("corrupt_v2.bin");
    let code_len = 0x4000usize;
    let mut img = vec![0xFFu8; HEADER_LEN + code_len + TRAILER_LEN];
    img[0..16].copy_from_slice(&[
        0x3C, 0xC3, 0x40, 0x00, 0x34, 0x5F, 0x21, 0x30, 0x80, 0x00, 0x00, 0x00, 0x14, 0x1A, 0x05,
        0x15,
    ]);
    seal_3cc3(&mut img, code_len);
    img[HEADER_LEN + 0x20] ^= 0x01;
    std::fs::write(&path, &img).expect("write corrupt synthetic image");

    let out = Command::new(bin_path())
        .arg("--json")
        .arg("inspect")
        .arg(&path)
        .output()
        .expect("run ms213x inspect on corrupt image");
    assert_eq!(out.status.code(), Some(1));
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(val["header_checksum_ok"], true);
    assert_eq!(val["code_checksum_ok"], false);
}

#[test]
fn cli_inspect_v2_full_dump_displays_usb2_reversed_serial_and_clean_json() {
    let dir = tmp_dir("v2_full_dump");
    let path = dir.join("v2_full_64k.bin");
    let code_len = 0xC000usize;
    let mut img = vec![0xFFu8; 0x10000];
    img[0..16].copy_from_slice(&[
        0x3C, 0xC3, 0xC0, 0x00, 0x34, 0x5F, 0x21, 0x31, 0x80, 0x00, 0x00, 0x00, 0x14, 0x1A, 0x05,
        0x15,
    ]);
    img[0x10] = 9;
    img[0x11..0x19].copy_from_slice(b"Open2131");
    img[0x20] = 9;
    img[0x21..0x29].copy_from_slice(b"Open2131");
    seal_3cc3(&mut img, code_len);
    img[FLASH_SERIAL_OFFSET_V2..FLASH_SERIAL_OFFSET_V2 + FLASH_SERIAL_LEN]
        .copy_from_slice(&[2, 4, 6, 8, 1, 3, 5, 7]);
    std::fs::write(&path, &img).expect("write synthetic V2 full dump");

    let human = Command::new(bin_path())
        .arg("inspect")
        .arg(&path)
        .output()
        .expect("run ms213x inspect on V2 full dump");
    assert!(
        human.status.success(),
        "inspect failed: stderr={}",
        String::from_utf8_lossy(&human.stderr)
    );
    let stdout = String::from_utf8(human.stdout).unwrap();
    assert!(stdout.contains("Flash Serial: 24681357 (USB2: 75318642) (offset 0x0FC40)"));

    let json_out = Command::new(bin_path())
        .arg("--json")
        .arg("inspect")
        .arg(&path)
        .output()
        .expect("run ms213x --json inspect on V2 full dump");
    assert!(json_out.status.success());
    let val: serde_json::Value =
        serde_json::from_slice(&json_out.stdout).expect("valid JSON output");
    assert_eq!(val["container_kind"], "v2_flat");
    assert_eq!(val["flash_serial"]["offset"], 0x0FC40);
    assert_eq!(val["flash_serial"]["serial"], "24681357");
    assert_eq!(val["flash_serial"].as_object().unwrap().len(), 2);
}

#[test]
fn cli_status_watch_rejects_below_100ms() {
    let out = Command::new(bin_path())
        .args(["status", "--watch", "50"])
        .output()
        .expect("run ms213x status --watch 50");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("100 ms"));
}

#[test]
fn cli_status_full_watch_rejects_below_200ms_and_force_requires_full() {
    let out = Command::new(bin_path())
        .args(["status", "--full", "--watch", "100"])
        .output()
        .expect("run ms213x status --full --watch 100");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("200 ms"));

    let bad_force = Command::new(bin_path())
        .args(["status", "--force"])
        .output()
        .expect("run ms213x status --force");
    assert_eq!(bad_force.status.code(), Some(2));
}
