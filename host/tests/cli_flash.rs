// SPDX-License-Identifier: GPL-2.0-only

#![cfg(feature = "cli")]
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::{Command, Stdio};

use ms213xtool::proto::cfg::{
    CAP_S_SERIES, MSCF_BLOB_LEN, MSCF_EDID_LEN, MSCF_MAGIC, MSCF_POLICY_OFFSET, MSCF_SCHEMA_VER,
    MscfBody, TARGET_MS2131, V3_BANK0_MIRROR_DST, V3_COMMON_MIRROR_SRC, V3_MIRROR_LEN,
    crc16_ccitt_false,
};
use ms213xtool::proto::image::{
    HEADER_LEN, MagicClass, TRAILER_LEN, V3_BANKED_CODE_LEN, V3_TRAILER_END, compute_header_sum,
};

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_ms213xtool")
}

fn tmp_dir(subdir: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ms213x_cli_flash_tests")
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

fn make_v2_image(code_len: usize, seed: u8) -> Vec<u8> {
    let mut img = vec![0xFFu8; HEADER_LEN + code_len + TRAILER_LEN];
    img[0..12].copy_from_slice(&[
        0x3C,
        0xC3,
        (code_len >> 8) as u8,
        code_len as u8,
        0xFF,
        0xFF,
        0xFF,
        0xFF,
        0x80,
        0x00,
        0x00,
        0x00,
    ]);
    for i in 0..code_len {
        img[HEADER_LEN + i] = seed.wrapping_add(i as u8);
    }
    seal_3cc3(&mut img, code_len);
    img
}

fn make_v3_image(break_mirror: bool, bad_mscf_family: bool) -> Vec<u8> {
    let mut img = vec![0xFFu8; V3_TRAILER_END];
    img[0..12].copy_from_slice(&[
        0x3C, 0xC3, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00,
    ]);
    for i in 0..V3_BANKED_CODE_LEN {
        img[HEADER_LEN + i] = (i & 0xFF) as u8;
    }
    if bad_mscf_family {
        // Put non-S V2 target_id (0x31) into a V3 banked container.
        let mut blob = [0u8; MSCF_BLOB_LEN];
        blob[0..4].copy_from_slice(&MSCF_MAGIC);
        blob[4] = MSCF_SCHEMA_VER;
        blob[5] = MSCF_BLOB_LEN as u8;
        blob[6] = TARGET_MS2131;
        blob[7] = CAP_S_SERIES;
        blob[8] = 1;
        blob[9] = 0;
        blob[11] = MSCF_POLICY_OFFSET;
        blob[12..14].copy_from_slice(&0x0200u16.to_le_bytes());
        blob[14..16].copy_from_slice(&MSCF_EDID_LEN.to_le_bytes());
        blob[22..46].copy_from_slice(&MscfBody::default().to_bytes().unwrap());
        let crc = crc16_ccitt_false(&blob[..46]);
        blob[46..48].copy_from_slice(&crc.to_le_bytes());
        img[HEADER_LEN + 0x0100..HEADER_LEN + 0x0100 + MSCF_BLOB_LEN].copy_from_slice(&blob);
    }
    let mut mirror = [0u8; V3_MIRROR_LEN];
    mirror.copy_from_slice(
        &img[HEADER_LEN + V3_COMMON_MIRROR_SRC..HEADER_LEN + V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN],
    );
    if break_mirror {
        mirror[0] ^= 0xAA;
    }
    img[HEADER_LEN + V3_BANK0_MIRROR_DST..HEADER_LEN + V3_BANK0_MIRROR_DST + V3_MIRROR_LEN]
        .copy_from_slice(&mirror);
    seal_3cc3(&mut img, V3_BANKED_CODE_LEN);
    img
}

#[test]
fn cli_flash_and_dump_help_and_usage_validation() {
    let flash_help = Command::new(bin_path())
        .args(["flash", "write", "--help"])
        .output()
        .unwrap();
    assert!(flash_help.status.success());
    let help_txt = String::from_utf8(flash_help.stdout).unwrap();
    for flag in [
        "--dry-run",
        "--backup",
        "--no-backup-check",
        "--force-target",
        "--in-recovery",
        "--wait-replug",
        "--reboot",
        "--write-mode",
        "--timeout",
        "--yes",
        "--port",
    ] {
        assert!(help_txt.contains(flag), "flash write --help missing {flag}");
    }
    for removed in ["--expect-sha256", "--save-dump", "--read-len"] {
        assert!(
            !help_txt.contains(removed),
            "flash write --help must not contain removed flag {removed}"
        );
    }

    let dump_help = Command::new(bin_path())
        .args(["flash", "dump", "--help"])
        .output()
        .unwrap();
    assert!(dump_help.status.success());
    let dump_txt = String::from_utf8(dump_help.stdout).unwrap();
    assert!(dump_txt.contains("--recovery"));
    assert!(dump_txt.contains("--stay-in-recovery"));

    let no_img = Command::new(bin_path())
        .args(["flash", "write"])
        .output()
        .unwrap();
    assert_eq!(no_img.status.code(), Some(2));

    let dry_img = Command::new(bin_path())
        .args(["flash", "write", "--dry-run", "fw.bin"])
        .output()
        .unwrap();
    assert_eq!(dry_img.status.code(), Some(2));

    let bad_dump = Command::new(bin_path())
        .args(["flash", "dump", "out.bin", "--stay-in-recovery"])
        .output()
        .unwrap();
    assert_eq!(bad_dump.status.code(), Some(2));

    let bad_patch = Command::new(bin_path())
        .args(["image", "patch", "--port", "1-2", "in.bin", "out.bin"])
        .output()
        .unwrap();
    assert_eq!(bad_patch.status.code(), Some(2));

    let conflict_replug_rec = Command::new(bin_path())
        .args(["flash", "write", "--wait-replug", "--in-recovery", "fw.bin"])
        .output()
        .unwrap();
    assert_eq!(conflict_replug_rec.status.code(), Some(2));

    let conflict_replug_dry = Command::new(bin_path())
        .args(["flash", "write", "--wait-replug", "--dry-run"])
        .output()
        .unwrap();
    assert_eq!(conflict_replug_dry.status.code(), Some(2));
}

#[test]
fn cli_flash_offline_image_backup_and_non_tty_guards() {
    let dir = tmp_dir("offline_guards");
    let valid_v2 = make_v2_image(0x2000, 0x22);
    let valid_path = dir.join("valid_v2.bin");
    std::fs::write(&valid_path, &valid_v2).unwrap();

    let no_backup = Command::new(bin_path())
        .args(["flash", "write", "--yes"])
        .arg(&valid_path)
        .output()
        .unwrap();
    assert_eq!(no_backup.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&no_backup.stderr).contains("--backup"));

    let mut bad_csum = valid_v2.clone();
    bad_csum[HEADER_LEN + 0x10] ^= 0xFF;
    let bad_csum_path = dir.join("bad_csum.bin");
    std::fs::write(&bad_csum_path, &bad_csum).unwrap();
    let out_csum = Command::new(bin_path())
        .args(["flash", "write", "--no-backup-check", "--yes"])
        .arg(&bad_csum_path)
        .output()
        .unwrap();
    assert_eq!(out_csum.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out_csum.stderr).contains("checksum"));

    let bad_mirror = make_v3_image(true, false);
    let bad_mirror_path = dir.join("bad_mirror.bin");
    std::fs::write(&bad_mirror_path, &bad_mirror).unwrap();
    let out_mirror = Command::new(bin_path())
        .args(["flash", "write", "--no-backup-check", "--yes"])
        .arg(&bad_mirror_path)
        .output()
        .unwrap();
    assert_eq!(out_mirror.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out_mirror.stderr).contains("mirror"));

    let bad_mscf = make_v3_image(false, true);
    let bad_mscf_path = dir.join("bad_mscf.bin");
    std::fs::write(&bad_mscf_path, &bad_mscf).unwrap();
    let out_mscf = Command::new(bin_path())
        .args(["flash", "write", "--no-backup-check", "--yes"])
        .arg(&bad_mscf_path)
        .output()
        .unwrap();
    assert_eq!(out_mscf.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out_mscf.stderr).contains("MSCF"));

    let no_yes = Command::new(bin_path())
        .args(["flash", "write", "--backup"])
        .arg(&valid_path)
        .arg(&valid_path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(no_yes.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&no_yes.stderr).contains("--yes"));
}

#[test]
fn cli_inspect_json_includes_v3_mirror_ok() {
    let dir = tmp_dir("v3_mirror_json");
    let good_v3 = make_v3_image(false, false);
    let good_path = dir.join("good_v3.bin");
    std::fs::write(&good_path, &good_v3).unwrap();

    let out = Command::new(bin_path())
        .args(["--json", "image", "inspect"])
        .arg(&good_path)
        .output()
        .unwrap();
    assert!(out.status.success());
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["v3_mirror_ok"], true);
}

#[test]
fn cli_dump_patch_reg_pattern_and_mixer_edge_validation() {
    for bad_args in [
        &["flash", "dump", "out.bin", "--image-only", "--offset", "16"][..],
        &["flash", "dump", "out.bin", "--len", "0"][..],
        &["flash", "dump", "out.bin", "--timeout", "0"][..],
        &[
            "image",
            "patch",
            "in.bin",
            "out.bin",
            "-s",
            "raw_bypass_mode=4",
        ][..],
        &[
            "image",
            "patch",
            "in.bin",
            "out.bin",
            "--video",
            "01234567890123456789012345678901",
        ][..],
        &[
            "image",
            "patch",
            "in.bin",
            "out.bin",
            "--serial",
            "01234567890123456",
        ][..],
        &[
            "image",
            "patch",
            "in.bin",
            "out.bin",
            "-s",
            "pu_def=50,50,50",
        ][..],
        &[
            "image",
            "patch",
            "in.bin",
            "out.bin",
            "-s",
            "pu_def=50,50,101,50",
        ][..],
        &[
            "image",
            "patch",
            "in.bin",
            "out.bin",
            "--edid",
            "e.bin",
            "--edid-preset",
            "1080p60-2ch",
        ][..],
        &[
            "image",
            "patch",
            "in.bin",
            "out.bin",
            "--splash",
            "s.png",
            "--splash-raw",
            "s.raw",
        ][..],
        &["reg", "read", "xdata", "0x8000", "0"][..],
        &["reg", "read", "idata", "0x0100"][..],
        &["reg", "read", "sfr", "0x7F"][..],
        &["reg", "read", "sfr", "0xFF"][..],
        &["reg", "read", "sfr", "0x81", "2"][..],
        &["reg", "write", "xdata", "0x0050", "0x11"][..],
        &["reg", "write", "sfr", "0x007F", "0x11"][..],
        &["reg", "write", "sfr", "0x00FF", "0x11"][..],
        &["reg", "write", "sfr", "0x0100", "0x11"][..],
        &["reg", "write", "xdata", "0xF01F", "0x01", "--mask", "0"][..],
        &["pattern", "invalid-pattern"][..],
        &["mixer", "set", "master_db", "999"][..],
    ] {
        let out = Command::new(bin_path()).args(bad_args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit code 2 for {:?}, stderr={}",
            bad_args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Same-file overwrite guard on image patch without --force must exit 2 before reading.
    let same = Command::new(bin_path())
        .args(["image", "patch", "same.bin", "same.bin"])
        .output()
        .unwrap();
    assert_eq!(same.status.code(), Some(2));
}
