// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::Command;

use ms213x_proto::cfg::{
    CAP_HDMI_TX, CAP_OSD, CAP_S_SERIES, CAP_SPDIF_OUT, CAP_UVC_XU, MSCF_BLOB_LEN, MSCF_EDID_LEN,
    MSCF_POLICY_OFFSET, MSCF_SCHEMA_VER, MscfBlob, MscfBody, MscfCaps, MscfTarget, TARGET_MS2131,
    TARGET_MS2131S, V3_BANK0_MIRROR_DST, V3_COMMON_MIRROR_SRC, V3_MIRROR_LEN,
};
use ms213x_proto::edid::EDID_HEADER;
use ms213x_proto::image::{
    ContainerKind, HEADER_LEN, MagicClass, OSD_LOGO_HEIGHT, OSD_LOGO_RAW_LEN, OSD_LOGO_WIDTH,
    OSD_SLOT0_OFFSET, OSD_SLOT0_PADDED_END, TRAILER_LEN, V3_BANKED_CODE_LEN, V3_TRAILER_END,
    compute_header_sum, parse_image, sha256_hex, validate_flash_image,
};

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_ms213x")
}

fn tmp_dir(subdir: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ms213x_cli_osd_tests")
        .join(subdir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    dir
}

fn sum16(bytes: &[u8]) -> u16 {
    let total: u32 = bytes.iter().map(|&b| u32::from(b)).sum();
    (total & 0xFFFF) as u16
}

fn make_edid_256(mfg_b0: u8, mfg_b1: u8, product_code: u16) -> Vec<u8> {
    let mut edid = vec![0u8; 256];
    edid[0..8].copy_from_slice(&EDID_HEADER);
    edid[8] = mfg_b0;
    edid[9] = mfg_b1;
    edid[10..12].copy_from_slice(&product_code.to_le_bytes());
    edid[18] = 1;
    edid[19] = 3;
    edid[126] = 1;
    let sum0: u8 = edid[0..127].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    edid[127] = 0u8.wrapping_sub(sum0);

    edid[128] = 0x02;
    edid[129] = 0x03;
    edid[130] = 0x04;
    edid[131] = 0x40;
    edid[0xD8] = product_code as u8;
    let sum1: u8 = edid[128..255].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    edid[255] = 0u8.wrapping_sub(sum1);
    edid
}

fn make_mscf_bytes(target_id: u8, cap_flags: u8, edid_code_addr: u16) -> [u8; MSCF_BLOB_LEN] {
    let blob = MscfBlob {
        schema_ver: MSCF_SCHEMA_VER,
        struct_len: MSCF_BLOB_LEN as u8,
        target_id,
        target: MscfTarget::from_raw(target_id),
        caps: MscfCaps::from_bits(cap_flags),
        fw_ver: [0, 4, 0],
        policy_offset: MSCF_POLICY_OFFSET,
        edid_code_addr,
        edid_len: MSCF_EDID_LEN,
        meta_reserved: [0; 6],
        body: MscfBody::default(),
        stored_crc16: 0,
        computed_crc16: 0,
        crc_ok: true,
        code_offset: None,
    };
    blob.to_bytes().unwrap()
}

fn seal_3c_c3(img: &mut [u8], code_len: usize) {
    let mut hdr = [0u8; HEADER_LEN];
    hdr.copy_from_slice(&img[..HEADER_LEN]);
    let hsum = compute_header_sum(MagicClass::SpiFlash3cC3, &hdr);
    let csum = sum16(&img[HEADER_LEN..HEADER_LEN + code_len]);
    let tr = HEADER_LEN + code_len;
    img[tr..tr + 2].copy_from_slice(&hsum.to_be_bytes());
    img[tr + 2..tr + 4].copy_from_slice(&csum.to_be_bytes());
}

fn build_v2_image(edid: &[u8]) -> Vec<u8> {
    let code_len = 0x1000usize;
    let mut img = vec![0xFFu8; HEADER_LEN + code_len + TRAILER_LEN];
    img[0..16].copy_from_slice(&[
        0x3C, 0xC3, 0x10, 0x00, 0x34, 0x5F, 0x21, 0x31, 0x80, 0x00, 0x00, 0x00, 26, 12, 5, 0,
    ]);
    let mscf = make_mscf_bytes(TARGET_MS2131, CAP_HDMI_TX | CAP_SPDIF_OUT, 0x0400);
    img[HEADER_LEN + 0x0200..HEADER_LEN + 0x0200 + MSCF_BLOB_LEN].copy_from_slice(&mscf);
    img[HEADER_LEN + 0x0400..HEADER_LEN + 0x0400 + edid.len()].copy_from_slice(edid);
    seal_3c_c3(&mut img, code_len);
    img
}

fn build_v3_image(total_len: usize, with_mscf: bool, with_osd_seed: bool, edid: &[u8]) -> Vec<u8> {
    let mut img = vec![0xFFu8; total_len];
    img[0..16].copy_from_slice(&[
        0x3C, 0xC3, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00, 26, 12, 5, 0,
    ]);
    if with_mscf {
        let caps = CAP_HDMI_TX | CAP_SPDIF_OUT | CAP_UVC_XU | CAP_S_SERIES | CAP_OSD;
        let mscf = make_mscf_bytes(TARGET_MS2131S, caps, 0x7F00);
        img[HEADER_LEN + 0x0200..HEADER_LEN + 0x0200 + MSCF_BLOB_LEN].copy_from_slice(&mscf);
        img[HEADER_LEN + 0x7F00..HEADER_LEN + 0x7F00 + edid.len()].copy_from_slice(edid);
    }

    let mut mirror = [0u8; V3_MIRROR_LEN];
    mirror.copy_from_slice(
        &img[HEADER_LEN + V3_COMMON_MIRROR_SRC..HEADER_LEN + V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN],
    );
    img[HEADER_LEN + V3_BANK0_MIRROR_DST..HEADER_LEN + V3_BANK0_MIRROR_DST + V3_MIRROR_LEN]
        .copy_from_slice(&mirror);

    if with_osd_seed {
        let slot0 = &mut img[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_LOGO_RAW_LEN];
        slot0.fill(0x00);
        slot0[..1_000].fill(0x5A);
    }

    seal_3c_c3(&mut img, V3_BANKED_CODE_LEN);
    img
}

fn write_png(
    path: &Path,
    size: (u32, u32),
    color_type: png::ColorType,
    bit_depth: png::BitDepth,
    palette_trns: Option<(&[u8], Option<&[u8]>)>,
    data: &[u8],
) {
    let file = File::create(path).expect("create PNG file");
    let mut encoder = png::Encoder::new(BufWriter::new(file), size.0, size.1);
    encoder.set_color(color_type);
    encoder.set_depth(bit_depth);
    if let Some((pal, trns)) = palette_trns {
        encoder.set_palette(pal);
        if let Some(alpha) = trns {
            encoder.set_trns(alpha);
        }
    }
    let mut writer = encoder.write_header().expect("write PNG header");
    writer.write_image_data(data).expect("write PNG data");
}

#[test]
fn cli_patch_fw_osd_png_formats_contain_stretch_dither_and_raw() {
    let dir = tmp_dir("png_formats_and_raw");
    let edid = make_edid_256(0x21, 0x57, 0x7001);
    let orig_v3b = build_v3_image(OSD_SLOT0_PADDED_END, true, true, &edid);
    let in_path = dir.join("v3b_open.bin");
    std::fs::write(&in_path, &orig_v3b).unwrap();

    // 1. RGBA8 260x77 with known nibble pattern + alpha-over-black.
    let rgba_path = dir.join("rgba.png");
    let mut rgba_pixels = vec![0u8; OSD_LOGO_WIDTH * OSD_LOGO_HEIGHT * 4];
    // (0,0) = opaque white (0xF), (1,0) = transparent white (0x0) -> byte 0 = 0xF0.
    rgba_pixels[0..4].copy_from_slice(&[255, 255, 255, 255]);
    rgba_pixels[4..8].copy_from_slice(&[255, 255, 255, 0]);
    // (2,0) = 50% alpha white (0x8), (3,0) = opaque green (luma 182 -> 0xB) -> byte 1 = 0x8B.
    rgba_pixels[8..12].copy_from_slice(&[255, 255, 255, 128]);
    rgba_pixels[12..16].copy_from_slice(&[0, 255, 0, 255]);
    write_png(
        &rgba_path,
        (OSD_LOGO_WIDTH as u32, OSD_LOGO_HEIGHT as u32),
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
        &rgba_pixels,
    );

    let out_rgba = dir.join("out_rgba.bin");
    let res = Command::new(bin_path())
        .arg("--json")
        .arg("patch-fw")
        .arg(&in_path)
        .arg("-o")
        .arg(&out_rgba)
        .arg("--splash")
        .arg(&rgba_path)
        .output()
        .expect("run patch-fw --osd-png rgba");
    assert!(
        res.status.success(),
        "rgba patch failed: stderr={}",
        String::from_utf8_lossy(&res.stderr)
    );
    let json_val: serde_json::Value = serde_json::from_slice(&res.stdout).unwrap();
    assert_eq!(json_val["osd_patched"], true);
    assert_eq!(json_val["osd_file_offset"], OSD_SLOT0_OFFSET);
    assert_eq!(json_val["container_kind"], "v3b_banked_osd");

    let patched_rgba = std::fs::read(&out_rgba).unwrap();
    assert_eq!(patched_rgba.len(), OSD_SLOT0_PADDED_END);
    assert_eq!(
        &patched_rgba[..OSD_SLOT0_OFFSET],
        &orig_v3b[..OSD_SLOT0_OFFSET]
    );
    assert_eq!(patched_rgba[OSD_SLOT0_OFFSET], 0xF0);
    assert_eq!(patched_rgba[OSD_SLOT0_OFFSET + 1], 0x8B);
    assert!(
        patched_rgba[OSD_SLOT0_OFFSET + 2..OSD_SLOT0_OFFSET + OSD_LOGO_RAW_LEN]
            .iter()
            .all(|&b| b == 0)
    );
    validate_flash_image(&patched_rgba).unwrap();

    // 2. Grayscale 8-bit 77x77 square (mid-gray 128): test contain vs stretch and --osd-dither.
    let gray_path = dir.join("gray_sq.png");
    let gray_pixels = vec![128u8; 77 * 77];
    write_png(
        &gray_path,
        (77, 77),
        png::ColorType::Grayscale,
        png::BitDepth::Eight,
        None,
        &gray_pixels,
    );

    let out_gray_contain = dir.join("out_gray_contain.bin");
    let res_gc = Command::new(bin_path())
        .arg("patch-fw")
        .arg(&in_path)
        .arg("-o")
        .arg(&out_gray_contain)
        .arg("--splash")
        .arg(&gray_path)
        .output()
        .unwrap();
    assert!(res_gc.status.success());
    let human_out = String::from_utf8(res_gc.stdout).unwrap();
    assert!(human_out.contains("OSD Patched:  10010 B at file offset 0x1A000"));
    let gc_bytes = std::fs::read(&out_gray_contain).unwrap();
    let gc_slot = &gc_bytes[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_LOGO_RAW_LEN];
    // Pillarbox left margin (bytes 0..45 of row 0) is black, pixel 91 is level 8 -> byte 45 = 0x08.
    assert!(gc_slot[0..45].iter().all(|&b| b == 0));
    assert_eq!(gc_slot[45], 0x08);
    assert_eq!(gc_slot[46], 0x88);

    let out_gray_stretch_dither = dir.join("out_gray_stretch_dither.bin");
    let res_gsd = Command::new(bin_path())
        .arg("patch-fw")
        .arg(&in_path)
        .arg("-o")
        .arg(&out_gray_stretch_dither)
        .arg("--splash")
        .arg(&gray_path)
        .args(["--splash-fit", "stretch", "--splash-dither"])
        .output()
        .unwrap();
    assert!(res_gsd.status.success());
    let gsd_bytes = std::fs::read(&out_gray_stretch_dither).unwrap();
    let gsd_slot = &gsd_bytes[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_LOGO_RAW_LEN];
    // Stretched + dithered mid-gray 128 fills all 260x77 with a mix of nibbles 7 and 8 (no black margins).
    assert!(gsd_slot.iter().any(|&b| (b >> 4) == 7 || (b & 0x0F) == 7));
    assert!(gsd_slot.iter().any(|&b| (b >> 4) == 8 || (b & 0x0F) == 8));
    assert!(gsd_slot.iter().all(|&b| {
        let hi = b >> 4;
        let lo = b & 0x0F;
        (6..=9).contains(&hi) && (6..=9).contains(&lo)
    }));

    // 3. Indexed palette PNG (4-bit with tRNS alpha: index 0 = transparent red, index 1 = opaque white).
    let indexed_path = dir.join("indexed.png");
    let palette = [255u8, 0, 0, 255, 255, 255];
    let trns = [0u8, 255];
    // 4x2 indexed 4-bit image: row 0 = [1, 0, 1, 0] -> bytes [0x10, 0x10], row 1 = [1, 0, 1, 0].
    let idx_data = [0x10u8, 0x10, 0x10, 0x10];
    write_png(
        &indexed_path,
        (4, 2),
        png::ColorType::Indexed,
        png::BitDepth::Four,
        Some((&palette, Some(&trns))),
        &idx_data,
    );
    let out_indexed = dir.join("out_indexed.bin");
    let res_idx = Command::new(bin_path())
        .arg("patch-fw")
        .arg(&in_path)
        .arg("-o")
        .arg(&out_indexed)
        .arg("--splash")
        .arg(&indexed_path)
        .args(["--splash-fit", "stretch"])
        .output()
        .unwrap();
    assert!(
        res_idx.status.success(),
        "indexed PNG failed: stderr={}",
        String::from_utf8_lossy(&res_idx.stderr)
    );
    let idx_bytes = std::fs::read(&out_indexed).unwrap();
    let idx_slot = &idx_bytes[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_LOGO_RAW_LEN];
    // Leftmost pixel (index 1 = opaque white) must be bright (0xF); index 0 (transparent) is dark.
    assert_eq!(idx_slot[0] >> 4, 0xF);
    assert!(idx_slot.iter().any(|&b| (b & 0x0F) == 0 || (b >> 4) == 0));

    // 4. --osd-raw writes exact 10,010 bytes verbatim into slot 0.
    let raw_path = dir.join("custom.raw");
    let mut raw_blob = [0u8; OSD_LOGO_RAW_LEN];
    for (i, b) in raw_blob.iter_mut().enumerate() {
        *b = ((i * 13 + 5) & 0xFF) as u8;
    }
    std::fs::write(&raw_path, raw_blob).unwrap();
    let out_raw = dir.join("out_raw.bin");
    let res_raw = Command::new(bin_path())
        .arg("--json")
        .arg("patch-fw")
        .arg(&in_path)
        .arg("-o")
        .arg(&out_raw)
        .arg("--splash-raw")
        .arg(&raw_path)
        .output()
        .unwrap();
    assert!(res_raw.status.success());
    let raw_json: serde_json::Value = serde_json::from_slice(&res_raw.stdout).unwrap();
    assert_eq!(raw_json["osd_patched"], true);
    assert_eq!(raw_json["osd_sha256"], sha256_hex(&raw_blob));
    let out_raw_bytes = std::fs::read(&out_raw).unwrap();
    assert_eq!(
        &out_raw_bytes[OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_LOGO_RAW_LEN],
        &raw_blob
    );
    let rep = parse_image(&out_raw_bytes).unwrap();
    assert_eq!(rep.osd_slots[0].sha256, sha256_hex(&raw_blob));
}

#[test]
fn cli_patch_fw_standalone_osd_without_mscf_and_combined_mscf_edid_osd() {
    let dir = tmp_dir("standalone_and_combined");
    let orig_edid = make_edid_256(0x21, 0x57, 0x8001);
    let new_edid = make_edid_256(0x38, 0xA3, 0x8002);
    let edid_path = dir.join("new_edid.bin");
    std::fs::write(&edid_path, &new_edid).unwrap();

    // 16-bit GrayscaleAlpha PNG (verifies STRIP_16 + GrayscaleAlpha handling).
    let ga16_path = dir.join("ga16.png");
    let mut ga16 = Vec::with_capacity(260 * 77 * 4);
    for y in 0..77u16 {
        for x in 0..260u16 {
            let luma16: u16 = if (x + y) % 2 == 0 { 0xFFFF } else { 0x0000 };
            ga16.extend_from_slice(&luma16.to_be_bytes());
            ga16.extend_from_slice(&0xFFFFu16.to_be_bytes());
        }
    }
    write_png(
        &ga16_path,
        (260, 77),
        png::ColorType::GrayscaleAlpha,
        png::BitDepth::Sixteen,
        None,
        &ga16,
    );

    // 1. Standalone OSD-only patch on stock V3b image WITHOUT any MSCF block!
    let stock_v3b = build_v3_image(OSD_SLOT0_PADDED_END, false, true, &orig_edid);
    let stock_in = dir.join("stock_v3b.bin");
    let stock_out = dir.join("stock_v3b_osd.bin");
    std::fs::write(&stock_in, &stock_v3b).unwrap();

    let res_stock = Command::new(bin_path())
        .arg("--json")
        .arg("patch-fw")
        .arg(&stock_in)
        .arg("-o")
        .arg(&stock_out)
        .arg("--splash")
        .arg(&ga16_path)
        .output()
        .unwrap();
    assert!(
        res_stock.status.success(),
        "standalone stock V3b OSD patch failed: stderr={}",
        String::from_utf8_lossy(&res_stock.stderr)
    );
    let stock_json: serde_json::Value = serde_json::from_slice(&res_stock.stdout).unwrap();
    assert_eq!(stock_json["osd_patched"], true);
    assert!(stock_json["mscf"].is_null());

    let stock_patched = std::fs::read(&stock_out).unwrap();
    assert_eq!(
        &stock_patched[..OSD_SLOT0_OFFSET],
        &stock_v3b[..OSD_SLOT0_OFFSET]
    );
    // Row 0 checkerboard: even=0xF, odd=0x0 -> 0xF0; Row 1: even=0x0, odd=0xF -> 0x0F.
    assert_eq!(stock_patched[OSD_SLOT0_OFFSET], 0xF0);
    assert_eq!(stock_patched[OSD_SLOT0_OFFSET + 130], 0x0F);

    // 2. Combined MSCF + header + EDID + OSD patch on open-firmware V3b.
    let open_v3b = build_v3_image(OSD_SLOT0_PADDED_END, true, true, &orig_edid);
    let open_in = dir.join("open_v3b.bin");
    let open_out = dir.join("open_v3b_combined.bin");
    std::fs::write(&open_in, &open_v3b).unwrap();

    let res_comb = Command::new(bin_path())
        .arg("--json")
        .arg("patch-fw")
        .arg(&open_in)
        .arg("-o")
        .arg(&open_out)
        .args(["--nosig", "hold_stream", "--video", "CustomOSD"])
        .arg("--edid")
        .arg(&edid_path)
        .arg("--splash")
        .arg(&ga16_path)
        .output()
        .unwrap();
    assert!(
        res_comb.status.success(),
        "combined MSCF+EDID+OSD patch failed: stderr={}",
        String::from_utf8_lossy(&res_comb.stderr)
    );
    let comb_json: serde_json::Value = serde_json::from_slice(&res_comb.stdout).unwrap();
    assert_eq!(comb_json["container_kind"], "v3b_banked_osd");
    assert_eq!(comb_json["v3_mirror_synced"], true);
    assert_eq!(comb_json["edid_patched"], true);
    assert_eq!(comb_json["osd_patched"], true);
    assert_eq!(comb_json["mscf"]["body"]["nosig_mode"], "hold_stream");

    let comb_bytes = std::fs::read(&open_out).unwrap();
    let rep = parse_image(&comb_bytes).unwrap();
    assert_eq!(rep.container_kind, ContainerKind::V3bBankedOsd);
    assert!(rep.header_checksum_ok && rep.code_checksum_ok);
    assert_eq!(rep.v3_mirror_ok, Some(true));
    assert_eq!(rep.header.video_slot.value.as_deref(), Some("CustomOSD"));
    assert_eq!(
        rep.mscf.as_ref().unwrap().body.nosig_mode,
        ms213x_proto::cfg::NosigMode::HoldStream
    );
    assert_eq!(comb_bytes[OSD_SLOT0_OFFSET], 0xF0);
    assert_eq!(comb_bytes[OSD_SLOT0_OFFSET + 130], 0x0F);

    // Inspect roundtrip must pass cleanly (exit code 0).
    let inspect = Command::new(bin_path())
        .arg("inspect")
        .arg(&open_out)
        .output()
        .unwrap();
    assert!(inspect.status.success());
}

#[test]
fn cli_patch_fw_osd_rejects_v2_v3a_conflicts_and_bad_inputs() {
    let dir = tmp_dir("osd_rejections");
    let edid = make_edid_256(0x21, 0x57, 0x9001);

    let v2_path = dir.join("v2.bin");
    let v3a_exact_path = dir.join("v3a_exact.bin");
    let v3a_dump_path = dir.join("v3a_256k.bin");
    std::fs::write(&v2_path, build_v2_image(&edid)).unwrap();
    std::fs::write(
        &v3a_exact_path,
        build_v3_image(V3_TRAILER_END, true, false, &edid),
    )
    .unwrap();
    std::fs::write(&v3a_dump_path, build_v3_image(0x40000, true, false, &edid)).unwrap();

    let png_path = dir.join("small.png");
    write_png(
        &png_path,
        (2, 2),
        png::ColorType::Rgb,
        png::BitDepth::Eight,
        None,
        &[255u8; 2 * 2 * 3],
    );
    let raw_ok_path = dir.join("ok.raw");
    std::fs::write(&raw_ok_path, [0xA5u8; OSD_LOGO_RAW_LEN]).unwrap();
    let raw_bad_path = dir.join("short.raw");
    std::fs::write(&raw_bad_path, [0xA5u8; 100]).unwrap();
    let corrupt_png_path = dir.join("corrupt.png");
    std::fs::write(&corrupt_png_path, b"not a valid png file").unwrap();

    // 1. V2, V3a exact, and V3a blank-OSD dump are cleanly rejected without creating output.
    for (label, in_fw) in [
        ("v2", &v2_path),
        ("v3a_exact", &v3a_exact_path),
        ("v3a_dump", &v3a_dump_path),
    ] {
        let bad_out = dir.join(format!("should_not_exist_{label}.bin"));
        let _ = std::fs::remove_file(&bad_out);
        let res = Command::new(bin_path())
            .arg("patch-fw")
            .arg(in_fw)
            .arg("-o")
            .arg(&bad_out)
            .arg("--splash")
            .arg(&png_path)
            .output()
            .unwrap();
        assert_eq!(
            res.status.code(),
            Some(1),
            "{label} should fail with exit code 1, stderr={}",
            String::from_utf8_lossy(&res.stderr)
        );
        assert!(
            !bad_out.exists(),
            "{label} must not create output on rejection"
        );
        let stderr = String::from_utf8_lossy(&res.stderr);
        assert!(
            stderr.contains("V3b"),
            "{label} error should mention V3b requirement: {stderr}"
        );
    }

    // 2. --osd-png + --osd-raw conflict rejected by clap (exit code 2).
    let conflict_out = dir.join("conflict.bin");
    let res_conflict = Command::new(bin_path())
        .arg("patch-fw")
        .arg(&v3a_exact_path)
        .arg("-o")
        .arg(&conflict_out)
        .arg("--splash")
        .arg(&png_path)
        .arg("--splash-raw")
        .arg(&raw_ok_path)
        .output()
        .unwrap();
    assert_eq!(res_conflict.status.code(), Some(2));
    assert!(!conflict_out.exists());

    // 3. Wrong-size --osd-raw and corrupt --osd-png rejected cleanly (exit code 1).
    let v3b_path = dir.join("v3b_ok.bin");
    std::fs::write(
        &v3b_path,
        build_v3_image(OSD_SLOT0_PADDED_END, true, true, &edid),
    )
    .unwrap();

    let bad_raw_out = dir.join("bad_raw.bin");
    let res_bad_raw = Command::new(bin_path())
        .arg("patch-fw")
        .arg(&v3b_path)
        .arg("-o")
        .arg(&bad_raw_out)
        .arg("--splash-raw")
        .arg(&raw_bad_path)
        .output()
        .unwrap();
    assert_eq!(res_bad_raw.status.code(), Some(1));
    assert!(!bad_raw_out.exists());

    let bad_png_out = dir.join("bad_png.bin");
    let res_bad_png = Command::new(bin_path())
        .arg("patch-fw")
        .arg(&v3b_path)
        .arg("-o")
        .arg(&bad_png_out)
        .arg("--splash")
        .arg(&corrupt_png_path)
        .output()
        .unwrap();
    assert_eq!(res_bad_png.status.code(), Some(1));
    assert!(!bad_png_out.exists());
}
