// SPDX-License-Identifier: GPL-2.0-only

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use libre213x_tests::EmuError;
use libre213x_tests::fixtures::{
    BaseEdidParams, build_base_edid_block0, edid_fix_checksum, gd, get_le32, hdmi_mode, hid_set,
    load_edid_ref, make_default_synth_v2_flash, make_vs_probe_q, r16, r24, run_edid_decode_check,
    set_if_req, uvc_set,
};
use libre213x_tests::fwtool::map::parse_map_symbols_file;
use libre213x_tests::periph::{HostStep, WaitCond};
use libre213x_tests::runner::{ProfileOptions, run_profile};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn load_target(name: &str, banked: bool) -> (Vec<u8>, Vec<u8>, BTreeMap<String, u32>, PathBuf) {
    let root = repo_root();
    let build = root.join("build");
    let code_path = build.join(format!("{name}.{}", if banked { "code" } else { "raw" }));
    let map_path = build.join(format!("{name}.map"));
    let bin_path = build.join(format!("{name}.bin"));
    let code = std::fs::read(&code_path).unwrap_or_else(|e| panic!("read {code_path:?}: {e}"));
    let flash = std::fs::read(&bin_path).unwrap_or_else(|e| panic!("read {bin_path:?}: {e}"));
    let syms =
        parse_map_symbols_file(&map_path).unwrap_or_else(|e| panic!("map {map_path:?}: {e}"));
    (code, flash, syms, root)
}

fn sym(syms: &BTreeMap<String, u32>, name: &str) -> usize {
    *syms
        .get(name)
        .unwrap_or_else(|| panic!("missing symbol {name}")) as usize
}

fn step_uvc_set(name: &str, cs: u8, entity: u8, iface: u8, payload: &[u8]) -> HostStep {
    let (setup, data) = uvc_set(cs, entity, iface, payload, 0);
    HostStep::control_out(name, setup, data)
}

#[test]
fn probe_fast_until_differential_and_audio_v3_servo() -> Result<(), EmuError> {
    for (target, tick_x4) in [("ms2131s", 481_282u32), ("ms2130s", 483_332u32)] {
        let (code, flash, syms, _) = load_target(target, true);
        let has_uac_out = syms.contains_key("_alt_aud_out");

        // 1) Nominal ACLK triplets remain locked across Alt 2 (48 kHz), Alt 1 (96 kHz), and Alt 0 restore
        for ppm in [-300i32, 300i32] {
            let mut opts = ProfileOptions::v3(4);
            opts.cfg.soffn_drift_ppm = Some(ppm);
            opts.cfg.soffn_tick_24m_x4 = Some(tick_x4);
            opts.max_insns = Some(8_000_000);

            let script = vec![
                HostStep::control_in("dev", gd(1, 0, 18, 0)),
                HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
                HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
                HostStep::control_in("alt2_48k", set_if_req(3, 2)),
                HostStep::wait(500_000),
                HostStep::snapshot("a48_nom"),
                HostStep::control_in("alt0_mid", set_if_req(3, 0)),
                HostStep::control_in("alt1_96k", set_if_req(3, 1)),
                HostStep::wait(500_000),
                HostStep::snapshot("a96_nom"),
                HostStep::control_in("alt0_end", set_if_req(3, 0)),
                HostStep::wait(100_000),
                HostStep::snapshot("a_idle"),
            ];

            let res = run_profile(&code, &flash, script, opts)?;
            let x48 = &res.snapshot("a48_nom")?.x[..];
            let x96 = &res.snapshot("a96_nom")?.x[..];
            let xidl = &res.snapshot("a_idle")?.x[..];
            assert_eq!(&x48[0xF025..0xF028], &[0x40, 0x71, 0x02]);
            assert_eq!(&x48[0xF084..0xF087], &[0x40, 0x71, 0x02]);
            assert_eq!(&x96[0xF025..0xF028], &[0x80, 0x71, 0x02]);
            assert_eq!(&x96[0xF084..0xF087], &[0x80, 0x71, 0x02]);
            // When alt_aud_out == 0, Alt 0 disables capture without resetting rate.
            assert_eq!(&xidl[0xF025..0xF028], &[0x80, 0x71, 0x02]);
            assert_eq!(&xidl[0xF084..0xF087], &[0x80, 0x71, 0x02]);

            println!(
                "PROBE1 {target} ppm={ppm}: 48k={:02X?} 96k={:02X?} idle={:02X?}",
                &x48[0xF025..0xF028],
                &x96[0xF025..0xF028],
                &xidl[0xF025..0xF028]
            );
        }

        // 2) Differential fast_until probe: fast_until active vs forced fast_until=0 (OsdAudit)
        let diff_script = |disable_fast_until: bool| {
            let mut s = vec![
                HostStep::control_in("dev", gd(1, 0, 18, 0)),
                HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
                HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            ];
            if disable_fast_until {
                s.push(HostStep::osd_audit(true));
            }
            s.extend([
                HostStep::control_in("alt2_48k", set_if_req(3, 2)),
                HostStep::wait(1_500_000),
                HostStep::snapshot("t1"),
                HostStep::hdmi_mode("1080p60_rgb", false),
                HostStep::wait(1_000_000),
                HostStep::snapshot("t2"),
                HostStep::hdmi_glitch("720p60_hdmi", false),
                HostStep::wait(1_000_000),
                HostStep::snapshot("t3"),
            ]);
            s
        };
        let mut opts_fast = ProfileOptions::v3(4);
        opts_fast.cfg.soffn_drift_ppm = Some(-300);
        opts_fast.cfg.soffn_tick_24m_x4 = Some(tick_x4);
        opts_fast.max_insns = Some(8_000_000);
        let opts_slow = opts_fast.clone();
        let res_fast = run_profile(&code, &flash, diff_script(false), opts_fast)?;
        let res_slow = run_profile(&code, &flash, diff_script(true), opts_slow)?;
        for tag in ["t1", "t2", "t3"] {
            let xf = &res_fast.snapshot(tag)?.x[..];
            let xs = &res_slow.snapshot(tag)?.x[..];
            assert_eq!(
                &xf[0xF025..0xF028],
                &xs[0xF025..0xF028],
                "{target} fast_until differential mismatch at {tag}"
            );
            assert_eq!(
                &xf[0xF084..0xF087],
                &xs[0xF084..0xF087],
                "{target} fast_until differential F084 mismatch at {tag}"
            );
        }
        println!("PROBE1 {target} fast_until differential: EXACT MATCH");

        // 3) UAC OUT active while UAC IN is alt 0 (alt_aud_out != 0 && alt_aud == 0)
        if has_uac_out {
            for ppm in [-300i32, 300i32] {
                let mut opts_out = ProfileOptions::v3(4);
                opts_out.cfg.soffn_drift_ppm = Some(ppm);
                opts_out.cfg.soffn_tick_24m_x4 = Some(tick_x4);
                opts_out.max_insns = Some(12_000_000);

                let script_out = vec![
                    HostStep::control_in("dev", gd(1, 0, 18, 0)),
                    HostStep::control_in(
                        "set_addr",
                        [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00],
                    ),
                    HostStep::control_in(
                        "set_cfg1",
                        [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
                    ),
                    // Turn on UAC OUT (IF 4, alt 1) while UAC IN (IF 3) remains alt 0.
                    HostStep::control_in("out_alt1", set_if_req(4, 1)),
                    HostStep::wait(100_000),
                    HostStep::snapshot("out_nom"),
                    // Switch UAC IN to 96 kHz while UAC OUT is active, then back to alt 0.
                    HostStep::control_in("in_96k", set_if_req(3, 1)),
                    HostStep::wait(100_000),
                    HostStep::snapshot("both_96k"),
                    HostStep::control_in("in_alt0", set_if_req(3, 0)),
                    HostStep::wait(100_000),
                    HostStep::snapshot("back_out_only"),
                    HostStep::control_in("out_alt0", set_if_req(4, 0)),
                    HostStep::wait(100_000),
                    HostStep::snapshot("all_off"),
                ];
                let res_out = run_profile(&code, &flash, script_out, opts_out)?;
                let x_on = &res_out.snapshot("out_nom")?.x[..];
                let x_96 = &res_out.snapshot("both_96k")?.x[..];
                let x_back = &res_out.snapshot("back_out_only")?.x[..];
                let x_off = &res_out.snapshot("all_off")?.x[..];
                assert_eq!(&x_on[0xF025..0xF028], &[0x40, 0x71, 0x02]);
                assert_eq!(&x_on[0xF084..0xF087], &[0x40, 0x71, 0x02]);
                assert_eq!(&x_96[0xF025..0xF028], &[0x80, 0x71, 0x02]);
                assert_eq!(&x_96[0xF084..0xF087], &[0x80, 0x71, 0x02]);
                assert_eq!(&x_back[0xF025..0xF028], &[0x40, 0x71, 0x02]);
                assert_eq!(&x_back[0xF084..0xF087], &[0x40, 0x71, 0x02]);
                assert_eq!(&x_off[0xF025..0xF028], &[0x40, 0x71, 0x02]);
                assert_eq!(&x_off[0xF084..0xF087], &[0x40, 0x71, 0x02]);
                println!(
                    "PROBE1 {target} alt_aud_out!=0&&alt_aud==0 ppm={ppm}: out={:02X?} back={:02X?}",
                    &x_on[0xF025..0xF028],
                    &x_back[0xF025..0xF028]
                );
            }
        }
    }
    Ok(())
}

#[test]
fn probe_1080p120_resolution_format_matrix() -> Result<(), EmuError> {
    let (code, flash, syms, _) = load_target("ms2131s", true);
    let sig_addr = sym(&syms, "_signal_present");
    let rx_st_addr = sym(&syms, "_rx_state");
    let vrun_addr = sym(&syms, "_video_running");
    let vs_dirty_addr = sym(&syms, "_vs_dirty");
    let is_locked = WaitCond::new(move |c, _| {
        c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4 && (c.x[0xFCB9] & 1) == 0
    });
    let is_restarted = WaitCond::new(move |c, _| {
        c.x[vrun_addr] == 1 && c.x[vs_dirty_addr] == 0 && (c.x[0xFCB9] & 1) == 0
    });

    let mode_1080p120 = hdmi_mode("1080p60_rgb")
        .unwrap()
        .with_overrides(true, &[(0xE09C, 0x0002_C602), (0xE148, 0x0B1C_0000)]);

    // Format IDs: 1=YUY2, 2=MJPEG, 3=NV12, 4=RGB24(BGR3)
    // SS frame indices:
    // YUY2 (fmt 1): 1=1080p, 2=720p, 3=480p, 6=360p, 8=3840x2160
    // MJPEG (fmt 2): 1=1080p, 2=720p, 3=480p, 6=360p, 7=2560x1440, 8=3840x2160
    // NV12 (fmt 3): 1=1080p, 2=720p, 3=480p, 6=360p, 8=3840x2160
    // BGR3 (fmt 4): 1=1080p, 2=720p, 3=480p, 6=360p
    let cases: [(&str, u8, u8, u32); 14] = [
        ("yuyv_4k", 1, 8, 333_333),
        ("nv12_4k", 3, 8, 333_333),
        ("mjpg_4k", 2, 8, 166_666),
        ("mjpg_1440_144", 2, 7, 69_444),
        ("yuyv_720", 1, 2, 166_666),
        ("nv12_720", 3, 2, 166_666),
        ("mjpg_720", 2, 2, 166_666),
        ("bgr3_720", 4, 2, 166_666),
        ("yuyv_480", 1, 3, 166_666),
        ("nv12_480", 3, 3, 166_666),
        ("mjpg_480", 2, 3, 166_666),
        ("bgr3_480", 4, 3, 166_666),
        ("bgr3_1080", 4, 1, 166_666),
        ("nv12_1080_120", 3, 1, 83_333),
    ];

    let mut script = vec![
        HostStep::control_in("dev", gd(1, 0, 18, 0)),
        HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
        HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
        HostStep::ep7_in(400_000),
        HostStep::hdmi_raw_mode("m_1080p120", mode_1080p120),
        HostStep::hdmi_wait_cond("lock", is_locked, 3_000_000),
    ];
    for &(tag, fmt, frm, iv) in &cases {
        script.push(step_uvc_set(
            &format!("c_{tag}"),
            2,
            0,
            1,
            &make_vs_probe_q(fmt, frm, iv, 0),
        ));
        script.push(HostStep::hdmi_wait_cond(
            format!("w_{tag}"),
            is_restarted.clone(),
            3_000_000,
        ));
        script.push(HostStep::snapshot(tag));
    }

    let mut opts = ProfileOptions::v3(4);
    opts.max_insns = Some(60_000_000);
    let res = run_profile(&code, &flash, script, opts)?;
    let m = &res.model;
    assert_eq!(m.dwc3_sblk_flush_violations, 0);
    assert!(m.sdram_win_bad_writes.is_empty());
    assert!(m.sdram_win_f008_violations.is_empty());
    assert!(m.sdram_win_cap_violations.is_empty());

    for &(tag, fmt, _, _) in &cases {
        let x = &res.snapshot(tag)?.x[..];
        let pm = x[0x1F00];
        let f007 = x[0xF007];
        let f06c = x[0xF06C];
        let sc1_in = r16(x, 0xF610);
        let sc1_out = r16(x, 0xF614);
        let sc2_in = r16(x, 0xF622);
        let sc2_out = r16(x, 0xF624);
        let sc2_inh = r16(x, 0xF626);
        let sc2_outh = r16(x, 0xF628);
        // Never select single-buffer 0x02 or 0x08 under 1080p120 -> 30/60 Hz FRC.
        // 1080p120 -> 4K60 MJPG uses dual-buffer SDRAM FRC (0x01 / 0xF581..0xF58B),
        // while 1080p120 -> 1440p144 MJPG keeps 0x44 dual-buffer direct MJPEG.
        assert_ne!(pm & 0x02, 0x02, "{tag}: leaked single-buf pm=0x{pm:02X}");
        assert_ne!(
            pm & 0x08,
            0x08,
            "{tag}: leaked single-buf 0x08 pm=0x{pm:02X}"
        );
        if tag == "mjpg_4k" {
            assert_eq!(
                pm, 0x01,
                "{tag}: expected dual-buf FRC 0x01, got 0x{pm:02X}"
            );
            assert_eq!(x[0xF581] & 0x2B, 0x2B, "{tag}: F581=0x{:02X}", x[0xF581]);
            assert_eq!(x[0xF58B] & 0xA0, 0xA0, "{tag}: F58B=0x{:02X}", x[0xF58B]);
            assert_eq!(x[0xF5BF], 0x00, "{tag}: F5BF=0x{:02X}", x[0xF5BF]);
        }
        if tag == "mjpg_1440_144" {
            assert_eq!(pm, 0x44, "{tag}: expected dual-buf 0x44, got 0x{pm:02X}");
        }
        assert_eq!(sc1_out, sc2_in, "{tag}: sc1_out != sc2_in");
        assert!(
            sc1_out <= sc1_in,
            "{tag}: stage1 upscaling {sc1_in}->{sc1_out}"
        );
        assert!(
            sc2_out >= sc2_in,
            "{tag}: stage2 downscaling {sc2_in}->{sc2_out}"
        );
        assert!(
            sc2_outh >= sc2_inh,
            "{tag}: stage2 v-downscaling {sc2_inh}->{sc2_outh}"
        );
        if fmt == 4 && tag != "bgr3_1080" {
            assert!(
                sc1_out <= 1280 && sc2_inh <= 720,
                "{tag}: RGB24 SDRAM overflow"
            );
        }
        println!(
            "PROBE2 {tag}: pm=0x{pm:02X} F007=0x{f007:02X} F06C=0x{f06c:02X} sc1={sc1_in}->{sc1_out} sc2={sc2_in}x{sc2_inh}->{sc2_out}x{sc2_outh} F5BF=0x{:02X} F04C=0x{:02X}",
            x[0xF5BF], x[0xF04C]
        );
    }
    Ok(())
}

#[test]
fn probe_rx_irq_pkt_n_chg_and_acr_valid() -> Result<(), EmuError> {
    for (target, banked) in [("ms2131s", true), ("ms2131", false), ("ms2130", false)] {
        let (code, flash, syms, _) = load_target(target, banked);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let acr_val_addr = sym(&syms, "_aud_acr_valid");
        let acr_n_addr = sym(&syms, "_aud_acr_n");
        let is_locked = WaitCond::new(move |c, _| c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4);
        let is_unplugged = WaitCond::new(move |c, _| c.x[sig_addr] == 0 && c.x[rx_st_addr] == 0);

        let mut opts = if banked {
            ProfileOptions::v3(4)
        } else {
            ProfileOptions::v2(4)
        };
        opts.max_insns = Some(20_000_000);

        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            // 1) DVI mode with aud_acr_valid == 0 -> HDMI mode with valid ACR
            HostStep::hdmi_acr(0x00, 0x00, 0, 0, 0),
            HostStep::hdmi_mode("720p60_dvi", false),
            HostStep::hdmi_wait_cond("lock_dvi", is_locked.clone(), 3_000_000),
            HostStep::snapshot("dvi_invalid_acr"),
            HostStep::hdmi_unplug(),
            HostStep::hdmi_wait_cond("u_dvi", is_unplugged.clone(), 1_500_000),
            // 2) HDMI lock with N=6144
            HostStep::hdmi_acr(0x80, 0x01, 148_500, 6144, 0),
            HostStep::hdmi_mode("1080p60_rgb", false),
            HostStep::hdmi_wait_cond("lock_hdmi", is_locked, 3_000_000),
            HostStep::wait(120_000),
            HostStep::snapshot("pre_same_n"),
            // 3) Unchanged N (6144 -> 6144) with N_CHG IRQ -> 0 resets
            HostStep::hdmi_acr(0x80, 0x01, 148_500, 6144, 1 << 23),
            HostStep::wait(120_000),
            HostStep::snapshot("post_same_n"),
            // 4) Actual N change (6144 -> 12288 for 96 kHz) with N_CHG IRQ -> >= 1 reset
            HostStep::hdmi_acr(0x80, 0x01, 148_500, 12288, 1 << 23),
            HostStep::wait(120_000),
            HostStep::snapshot("post_chg_n"),
        ];

        let res = run_profile(&code, &flash, script, opts)?;
        let m = &res.model;
        let x_dvi = &res.snapshot("dvi_invalid_acr")?.x[..];
        assert_eq!(
            x_dvi[acr_val_addr], 0,
            "{target}: DVI ACR should be invalid"
        );

        let x_same = &res.snapshot("post_same_n")?.x[..];
        let x_chg = &res.snapshot("post_chg_n")?.x[..];
        let n_same = u32::from_le_bytes(x_same[acr_n_addr..acr_n_addr + 4].try_into().unwrap());
        let n_chg = u32::from_le_bytes(x_chg[acr_n_addr..acr_n_addr + 4].try_into().unwrap());
        assert_eq!(n_same, 6144);
        assert_eq!(n_chg, 12288);

        let ic_pre = res.snapshot("pre_same_n")?.ic;
        let ic_same = res.snapshot("post_same_n")?.ic;
        let ic_chg = res.snapshot("post_chg_n")?.ic;
        let resets_same = m
            .aud_fifo_reset_ics
            .iter()
            .filter(|&&ic| ic > ic_pre && ic <= ic_same)
            .count();
        let resets_chg = m
            .aud_fifo_reset_ics
            .iter()
            .filter(|&&ic| ic > ic_same && ic <= ic_chg)
            .count();
        assert_eq!(
            resets_same, 0,
            "{target}: same N caused {resets_same} resets"
        );
        assert!(
            resets_chg >= 1,
            "{target}: changed N caused {resets_chg} resets"
        );
        println!(
            "PROBE3 {target}: dvi_acr_val={} resets_same={} resets_chg={} n_chg={n_chg}",
            x_dvi[acr_val_addr], resets_same, resets_chg
        );
    }
    Ok(())
}

#[test]
fn probe_edid_filter_edge_cases_ms2131() -> Result<(), EmuError> {
    let (code, _, syms, root) = load_target("ms2131", false);
    let flash = make_default_synth_v2_flash();
    let edid_ref = load_edid_ref(Some(&root))?;
    let fsm_addr = sym(&syms, "_edid_fsm_state");

    let mk_256 = |cta: [u8; 128]| -> Vec<u8> {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(&build_base_edid_block0(BaseEdidParams::default()));
        out.extend_from_slice(&edid_fix_checksum(cta));
        out
    };

    // Case A: 4-block E-DDC where Block 1 = Block Map (0xF0), Block 2 = DisplayID (0x70), Block 3 = CTA (0x02 0x03)
    let mut b0_ext3 = build_base_edid_block0(BaseEdidParams::default());
    b0_ext3[126] = 3;
    let b0_ext3 = edid_fix_checksum(b0_ext3);
    let mut blk1_map = [0u8; 128];
    blk1_map[0] = 0xF0;
    blk1_map[1] = 0x70;
    blk1_map[2] = 0x02;
    let blk1_map = edid_fix_checksum(blk1_map);
    let mut blk2_did = [0u8; 128];
    blk2_did[0] = 0x70;
    let blk2_did = edid_fix_checksum(blk2_did);
    let mut blk3_cta = [0u8; 128];
    blk3_cta[0..4].copy_from_slice(&[0x02, 0x03, 0x10, 0xF0]);
    blk3_cta[4..8].copy_from_slice(&[0x43, 0x90, 0x1F, 0x04]); // VDB: 16n, 31, 4
    blk3_cta[8..12].copy_from_slice(&[0x23, 0x09, 0x07, 0x07]); // ADB
    blk3_cta[12..16].copy_from_slice(&[0x83, 0x01, 0x00, 0x00]); // SPK
    let blk3_cta = edid_fix_checksum(blk3_cta);
    let mut eddc_512 = Vec::with_capacity(512);
    eddc_512.extend_from_slice(&b0_ext3);
    eddc_512.extend_from_slice(&blk1_map);
    eddc_512.extend_from_slice(&blk2_did);
    eddc_512.extend_from_slice(&blk3_cta);

    // Case B: Y420VDB overflow (>6 Y420 VICs across VDB 4K VICs + explicit Y420VDB tag 0x0E)
    let mut cta_y420 = [0u8; 128];
    cta_y420[0..4].copy_from_slice(&[0x02, 0x03, 27, 0xF0]);
    // VDB with 6 4K 50/60 VICs: 96, 97, 101, 102, 106, 107 -> remapped + 6 Y420 added
    cta_y420[4..11].copy_from_slice(&[0x46, 96, 97, 101, 102, 106, 107]);
    // Explicit Y420VDB (ext tag 0x0E) with 8 more VICs -> must cap cleanly at 6 without overflow
    cta_y420[11..21].copy_from_slice(&[0xE9, 0x0E, 93, 94, 95, 98, 99, 100, 103, 104]);
    // HDMI 1.4 VSDB
    cta_y420[21..27].copy_from_slice(&[0x65, 0x03, 0x0C, 0x00, 0x10, 0x00]);
    let edid_y420_ovf = mk_256(cta_y420);

    // Case C: 0-length blocks for tags 0,1,2,3,4,7 (and check tag 5/6 separately)
    let mut cta_zero = [0u8; 128];
    cta_zero[0..4].copy_from_slice(&[0x02, 0x03, 10, 0xF0]);
    cta_zero[4..10].copy_from_slice(&[0x00, 0x20, 0x40, 0x60, 0x80, 0xE0]);
    let edid_zero_blocks = mk_256(cta_zero);

    // Case C2: 0-length tag 5 (VESA DTCDB) and tag 6 (VFDB)
    let mut cta_zero_56 = [0u8; 128];
    cta_zero_56[0..4].copy_from_slice(&[0x02, 0x03, 6, 0xF0]);
    cta_zero_56[4..6].copy_from_slice(&[0xA0, 0xC0]);
    let edid_zero_56 = mk_256(cta_zero_56);

    // Case D: Corrupted DTD offsets (dtd_start=2, 128) -> reject to fallback
    let mut cta_dtd2 = [0u8; 128];
    cta_dtd2[0..4].copy_from_slice(&[0x02, 0x03, 2, 0xF0]);
    let edid_dtd2 = mk_256(cta_dtd2);

    let captured: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::new(Mutex::new(BTreeMap::new()));
    let cap_fn = |tag: &'static str, want_state: u8| {
        let cap = Arc::clone(&captured);
        WaitCond::new(move |c, m| {
            if c.x[fsm_addr] == want_state {
                cap.lock()
                    .unwrap()
                    .insert(tag.to_string(), m.edid_ram.to_vec());
                true
            } else {
                false
            }
        })
    };

    let mut script = vec![
        HostStep::control_in("dev", gd(1, 0, 18, 0)),
        HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
        HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
    ];
    for (tag, edid, want_st) in [
        ("eddc_512", eddc_512, 3u8),
        ("y420_ovf", edid_y420_ovf, 3u8),
        ("zero_blocks", edid_zero_blocks, 3u8),
        ("zero_56", edid_zero_56, 3u8),
        ("dtd2_reject", edid_dtd2, 0u8),
    ] {
        script.push(HostStep::sink_hpd(true, Some(edid)));
        script.push(HostStep::hdmi_wait_cond(
            tag,
            cap_fn(tag, want_st),
            3_000_000,
        ));
        script.push(HostStep::sink_hpd(false, None));
        script.push(HostStep::hdmi_wait_cond(
            format!("unplug_{tag}"),
            WaitCond::new(move |c, _| c.x[fsm_addr] == 0),
            2_500_000,
        ));
    }

    let mut opts = ProfileOptions::v2(4);
    opts.max_insns = Some(30_000_000);
    let _res = run_profile(&code, &flash, script, opts)?;

    let caps = captured.lock().unwrap();
    for tag in ["eddc_512", "y420_ovf", "zero_blocks", "zero_56"] {
        let ed = &caps[tag];
        let _ = run_edid_decode_check(ed, tag, false)?;
        assert_eq!(ed[0..8], [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        assert_eq!(ed[126], 1);
        assert!(ed[130] <= 127);
    }
    assert_eq!(caps["dtd2_reject"], edid_ref);
    println!(
        "PROBE4 ms2131 edid_filter edge cases: ALL PASS (eddc_512, y420_ovf, zero_blocks, dtd2_reject)"
    );
    Ok(())
}

#[test]
fn probe_4k60_mjpg_paths_aud_xnr_pending_and_cold_recommit() -> Result<(), EmuError> {
    for target in ["ms2131s", "ms2130s"] {
        let (code, flash, syms, _) = load_target(target, true);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let vrun_addr = sym(&syms, "_video_running");
        let vs_dirty_addr = sym(&syms, "_vs_dirty");
        let aud_cfg_dirty_addr = sym(&syms, "_aud_cfg_dirty");
        let apply_sym = *syms
            .get("_audio_s_apply_alt")
            .unwrap_or_else(|| panic!("missing _audio_s_apply_alt"));
        let apply_bank = (apply_sym >> 16) as u8;
        let apply_pc = (apply_sym & 0xFFFF) as u16;
        let dwc_addr = sym(&syms, "_dwc");
        let ep5_flags_addr = dwc_addr + 5 * 8 + 4;
        let dev_asleep_addr = dwc_addr + 89;
        let aud_xnr_addr = dwc_addr + 96;
        let dma_b_ofs: u16 = 0x7400;
        let ep83_clr_halt: [u8; 8] = [0x02, 0x01, 0x00, 0x00, 0x83, 0x00, 0x00, 0x00];

        let is_locked = WaitCond::new(move |c, _| c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4);
        let is_restarted = WaitCond::new(move |c, _| {
            c.x[vrun_addr] == 1 && c.x[vs_dirty_addr] == 0 && (c.x[0xFCB9] & 1) == 0
        });

        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::ep7_in(400_000),
            HostStep::hdmi_mode("4k60_y420", false),
            HostStep::hdmi_wait_cond("lock_4k", is_locked, 3_000_000),
            // 1) 4K60 -> 2560x1440@30 MJPG must use dual-buffer 0x44 (not 0x48)
            step_uvc_set("c_1440p30", 2, 0, 1, &make_vs_probe_q(2, 7, 333_333, 0)),
            HostStep::hdmi_wait_cond("w_1440p30", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("mj_1440p30"),
            // 2) Hot switch to 4K60 -> 4K30 MJPG with XferInProgress(EP7) arriving while vs_dirty == 1:
            //    uvc_stream_arm() must defer both NOIOC TRB kick and 0xF720 = 0x89 until
            //    stream_state_sync() finishes video_restart_begin() (vs_dirty == 0, video_running == 1).
            HostStep::arm_event_trigger(
                "ep7_xip_vs_dirty",
                WaitCond::new(move |c, m| {
                    c.x[vs_dirty_addr] == 1
                        && m.ep7_xfer_active
                        && (get_le32(&*m.bm, 0xF93C) & 0x0801) == 0x0801
                }),
                vec![(7 << 1) | (2 << 6)],
                3_000_000,
            ),
            step_uvc_set("c_4k30", 2, 0, 1, &make_vs_probe_q(2, 8, 333_333, 0)),
            HostStep::hdmi_wait_cond("w_4k30", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("mj_4k30"),
            // 3) CLEAR_HALT primes EP7 with stream_live=0; subsequent cold VS_COMMIT skips ENDTRANSFER
            //    and refreshes DMA_VIDEO_A/B in Window B.
            HostStep::control_in("clr_halt", ep83_clr_halt),
            HostStep::wait(150_000),
            HostStep::snapshot("parked"),
            step_uvc_set("c_cold_yuy2", 2, 0, 1, &make_vs_probe_q(1, 1, 166_666, 0)),
            HostStep::ep7_in(400_000),
            HostStep::hdmi_wait_cond("w_cold_yuy2", is_restarted, 2_500_000),
            HostStep::snapshot("cold_yuy2"),
            // 4) aud_xnr_pending: inject EP5 XferNotReady mid-audio_s_apply_alt() while aud_cfg_dirty == 1
            HostStep::snapshot("xnr_pre"),
            HostStep::arm_event_trigger(
                "ep5_nrdy_in_apply",
                WaitCond::new(move |c, _| {
                    c.bank == apply_bank
                        && c.pc == apply_pc
                        && c.x[aud_cfg_dirty_addr] == 1
                        && c.x[aud_xnr_addr] == 0
                }),
                vec![(5 << 1) | (3 << 6) | (0x1000 << 16)],
                3_000_000,
            ),
            HostStep::control_in("alt1_xnr", set_if_req(3, 1)),
            HostStep::wait(100_000),
            HostStep::snapshot("xnr_done"),
        ];

        let mut opts = ProfileOptions::v3(4);
        opts.cfg.track_xdata_writes = true;
        opts.cfg.watch_xram_addrs = vec![
            vs_dirty_addr as u16,
            aud_cfg_dirty_addr as u16,
            aud_xnr_addr as u16,
        ];
        opts.max_insns = Some(30_000_000);
        let res = run_profile(&code, &flash, script, opts)?;
        let m = &res.model;

        let x14 = &res.snapshot("mj_1440p30")?.x[..];
        let x4k = &res.snapshot("mj_4k30")?.x[..];
        assert_eq!(x14[0x1F00], 0x44, "{target}: 4K60->1440p30 MJPG pm");
        assert_eq!(x4k[0x1F00], 0x28, "{target}: 4K60->4K30 MJPG pm");

        let ic_14 = res.snapshot("mj_1440p30")?.ic;
        let ic_4k = res.snapshot("mj_4k30")?.ic;
        let ic_pk = res.snapshot("parked")?.ic;
        let ic_cold = res.snapshot("cold_yuy2")?.ic;
        let hot_end = m
            .ep7_cmds
            .iter()
            .filter(|c| c.op == 8 && ic_14 < c.ic && c.ic <= ic_4k)
            .count();
        let cold_end = m
            .ep7_cmds
            .iter()
            .filter(|c| c.op == 8 && ic_pk < c.ic && c.ic <= ic_cold)
            .count();
        assert!(hot_end >= 1, "{target}: hot switch missed EP7 ENDTRANSFER");
        assert_eq!(
            cold_end, 0,
            "{target}: cold VS_COMMIT issued extra EP7 ENDTRANSFER"
        );
        let w_dma_a = m.wlog.iter().any(|&(ic, _, kind, ad, val)| {
            ic_pk < ic && ic <= ic_cold && kind == 'B' && ad == 0x0000 && val == 0x0000_8C0C
        });
        let w_dma_b = m.wlog.iter().any(|&(ic, _, kind, ad, val)| {
            ic_pk < ic && ic <= ic_cold && kind == 'B' && ad == dma_b_ofs && val == 0x0000_8C0C
        });
        assert!(
            w_dma_a && w_dma_b,
            "{target}: cold VS_COMMIT missed Window B refresh dma_a={w_dma_a} dma_b={w_dma_b}"
        );

        let xip_trig_ic = m
            .event_trigger_hits
            .iter()
            .find(|(lbl, _)| lbl == "ep7_xip_vs_dirty")
            .map(|&(_, ic)| ic)
            .unwrap_or_else(|| panic!("{target}: missing ep7_xip_vs_dirty trigger"));
        let ic_vs0 = m
            .xram_watch_log
            .iter()
            .find(|&&(ic, a, v)| ic > xip_trig_ic && usize::from(a) == vs_dirty_addr && v == 0)
            .map(|&(ic, _, _)| ic)
            .unwrap_or_else(|| panic!("{target}: vs_dirty did not clear after ep7_xip_vs_dirty"));
        let early_trb_arm = m.wlog.iter().any(|&(ic, _, kind, ad, val)| {
            xip_trig_ic < ic && ic <= ic_vs0 && kind == 'B' && ad == 0xF92C && val == 0x0000_0011
        });
        let early_f720_89 = m
            .xdata_writes
            .iter()
            .any(|&(ic, a, v)| xip_trig_ic < ic && ic <= ic_vs0 && a == 0xF720 && v == 0x89);
        let post_trb0_ic = m
            .wlog
            .iter()
            .find(|&&(ic, _, kind, ad, val)| {
                ic_vs0 < ic && ic <= ic_4k && kind == 'B' && ad == 0xF92C && val == 0x0000_0011
            })
            .map(|&(ic, _, _, _, _)| ic);
        let post_trb1_ok = m.wlog.iter().any(|&(ic, _, kind, ad, val)| {
            ic_vs0 < ic && ic <= ic_4k && kind == 'B' && ad == 0xF93C && val == 0x0000_0011
        });
        let post_f720_ic = m
            .xdata_writes
            .iter()
            .find(|&&(ic, a, v)| ic_vs0 < ic && ic <= ic_4k && a == 0xF720 && v == 0x89)
            .map(|&(ic, _, _)| ic);
        assert!(
            !early_trb_arm,
            "{target}: uvc_stream_arm kicked EP7 NOIOC TRBs while 0xF720 was parked"
        );
        assert!(
            !early_f720_89,
            "{target}: uvc_stream_arm wrote 0xF720=0x89 while vs_dirty=1"
        );
        let post_trb0_ic = post_trb0_ic.unwrap_or_else(|| {
            panic!("{target}: stream_state_sync missed EP7 TRB0 NOIOC arm after vs_dirty=0")
        });
        assert!(
            post_trb1_ok,
            "{target}: stream_state_sync missed EP7 TRB1 NOIOC arm after vs_dirty=0"
        );
        let post_f720_ic = post_f720_ic
            .unwrap_or_else(|| panic!("{target}: 0xF720=0x89 missing after vs_dirty=0"));
        assert!(
            post_trb0_ic < post_f720_ic && (post_f720_ic - post_trb0_ic) < 500,
            "{target}: EP7 TRB arm (ic={post_trb0_ic}) and 0xF720=0x89 (ic={post_f720_ic}) were not paired atomically"
        );
        let cold_trb0_ic = m
            .wlog
            .iter()
            .find(|&&(ic, _, kind, ad, val)| {
                ic_pk < ic && ic <= ic_cold && kind == 'B' && ad == 0xF92C && val == 0x0000_0011
            })
            .map(|&(ic, _, _, _, _)| ic);
        let cold_f720_ic = m
            .xdata_writes
            .iter()
            .find(|&&(ic, a, v)| ic_pk < ic && ic <= ic_cold && a == 0xF720 && v == 0x89)
            .map(|&(ic, _, _)| ic);
        assert!(
            matches!((cold_trb0_ic, cold_f720_ic), (Some(t), Some(f)) if t < f && (f - t) < 500),
            "{target}: cold start EP7 TRB arm ({cold_trb0_ic:?}) and 0xF720=0x89 ({cold_f720_ic:?}) were not paired atomically"
        );

        let xnr_pre = res.snapshot("xnr_pre")?;
        let xnr_done = res.snapshot("xnr_done")?;
        assert_eq!(xnr_pre.x[aud_xnr_addr], 0);
        let nrdy_trig_ic = m
            .event_trigger_hits
            .iter()
            .find(|(lbl, _)| lbl == "ep5_nrdy_in_apply")
            .map(|&(_, ic)| ic)
            .unwrap_or_else(|| panic!("{target}: missing ep5_nrdy_in_apply trigger"));
        assert!(xnr_pre.ic < nrdy_trig_ic && nrdy_trig_ic <= xnr_done.ic);
        let ic_dirty1 = m
            .xram_watch_log
            .iter()
            .find(|&&(ic, a, v)| ic > xnr_pre.ic && usize::from(a) == aud_cfg_dirty_addr && v == 1)
            .map(|&(ic, _, _)| ic)
            .unwrap_or_else(|| panic!("{target}: aud_cfg_dirty=1 missing"));
        let ic_xnr1 = m
            .xram_watch_log
            .iter()
            .find(|&&(ic, a, v)| ic > ic_dirty1 && usize::from(a) == aud_xnr_addr && v == 1)
            .map(|&(ic, _, _)| ic)
            .unwrap_or_else(|| {
                panic!("{target}: aud_xnr_pending=1 never set while aud_cfg_dirty=1")
            });
        let ic_dirty0 = m
            .xram_watch_log
            .iter()
            .find(|&&(ic, a, v)| ic > ic_dirty1 && usize::from(a) == aud_cfg_dirty_addr && v == 0)
            .map(|&(ic, _, _)| ic)
            .unwrap_or_else(|| panic!("{target}: aud_cfg_dirty=0 missing"));
        assert!(
            ic_xnr1 < ic_dirty0,
            "{target}: aud_xnr_pending set after aud_cfg_dirty cleared"
        );
        let early_ep5 = m
            .ep5_cmds
            .iter()
            .filter(|c| c.op == 6 && xnr_pre.ic < c.ic && c.ic <= ic_dirty0)
            .count();
        let post_ep5 = m
            .ep5_cmds
            .iter()
            .filter(|c| c.op == 6 && c.status == 0 && ic_dirty0 < c.ic && c.ic <= xnr_done.ic)
            .count();
        assert_eq!(
            early_ep5, 0,
            "{target}: EP5 STARTTRANSFER fired while aud_cfg_dirty=1"
        );
        assert!(
            post_ep5 >= 1,
            "{target}: deferred EP5 STARTTRANSFER did not fire"
        );
        assert_eq!(xnr_done.x[aud_cfg_dirty_addr], 0);
        assert_eq!(xnr_done.x[aud_xnr_addr], 0);
        assert_eq!(xnr_done.x[0xF700], 0x05);
        assert_eq!(xnr_done.x[ep5_flags_addr] & 0x04, 0x04);

        // 5) DWC3_DEVT_EOPF mid-audio_s_apply_alt() while aud_xnr_pending == 1 suppresses EP5
        let script_eopf = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::snapshot("eopf_pre"),
            HostStep::arm_event_trigger(
                "eopf_in_apply",
                WaitCond::new(move |c, _| {
                    c.bank == apply_bank && c.pc == apply_pc && c.x[aud_cfg_dirty_addr] == 1
                }),
                vec![(5 << 1) | (3 << 6) | (0x1000 << 16), (6 << 8) | 0x01],
                3_000_000,
            ),
            HostStep::control_in("alt1_eopf", set_if_req(3, 1)),
            HostStep::wait(100_000),
            HostStep::snapshot("eopf_done"),
        ];
        let mut opts_eopf = ProfileOptions::v3(4);
        opts_eopf.cfg.track_xdata_writes = true;
        opts_eopf.cfg.watch_xram_addrs = vec![aud_xnr_addr as u16, dev_asleep_addr as u16];
        opts_eopf.max_insns = Some(8_000_000);
        let res_eopf = run_profile(&code, &flash, script_eopf, opts_eopf)?;
        let me = &res_eopf.model;
        let eopf_pre = res_eopf.snapshot("eopf_pre")?;
        let eopf_done = res_eopf.snapshot("eopf_done")?;
        assert!(
            me.event_trigger_hits
                .iter()
                .any(|(l, _)| l == "eopf_in_apply")
        );
        let xnr_set = me
            .xram_watch_log
            .iter()
            .find(|&&(ic, a, v)| ic > eopf_pre.ic && usize::from(a) == aud_xnr_addr && v == 1)
            .map(|&(ic, _, _)| ic)
            .unwrap_or_else(|| panic!("{target}: EOPF probe never saw aud_xnr_pending=1"));
        let xnr_clr = me
            .xram_watch_log
            .iter()
            .any(|&(ic, a, v)| ic > xnr_set && usize::from(a) == aud_xnr_addr && v == 0);
        let asleep_set = me
            .xram_watch_log
            .iter()
            .any(|&(ic, a, v)| ic > eopf_pre.ic && usize::from(a) == dev_asleep_addr && v == 1);
        assert!(
            xnr_clr && asleep_set,
            "{target}: EOPF did not set dev_asleep & clear aud_xnr_pending"
        );
        assert!(
            !me.xdata_writes
                .iter()
                .any(|&(ic, a, v)| ic > eopf_pre.ic && a == 0xF700 && v == 0x05),
            "{target}: EP5 SBLK enabled while dev_asleep=1"
        );
        assert!(me.ep5_cmds.iter().all(|c| c.op != 6));
        assert_eq!(eopf_done.x[aud_xnr_addr], 0);
        assert_eq!(eopf_done.x[dev_asleep_addr], 1);
        assert_eq!(eopf_done.x[0xF700], 0x00);
        assert_eq!(eopf_done.x[ep5_flags_addr] & 0x04, 0);

        println!(
            "PROBE5 {target}: 4K60->1440p30=0x44 4K60->4K30=0x28 hot_end={hot_end} cold_end={cold_end} xip_vs_dirty=OK aud_xnr_pending=OK eopf_guard=OK"
        );
    }
    Ok(())
}

#[test]
fn probe_hdmi_tx_drm_forwarding_ms2131_and_ms2131s() -> Result<(), EmuError> {
    fn build_drm_raw(pb: &[u8; 26]) -> [u8; 32] {
        let mut raw = [0u8; 32];
        raw[0] = 0x01; // version
        raw[1] = 0x1A; // len = 26
        let mut sum: u8 = 0x87u8.wrapping_add(0x01).wrapping_add(0x1A);
        for &b in pb {
            sum = sum.wrapping_add(b);
        }
        raw[4] = 0u8.wrapping_sub(sum);
        raw[5..31].copy_from_slice(pb);
        raw
    }

    let mut pq_pb = [0u8; 26];
    pq_pb[0] = 0x02; // EOTF = SMPTE ST2084 PQ/HDR10
    pq_pb[1] = 0x00; // Static Metadata Type 1
    pq_pb[22] = 0xE8; // MaxCLL = 1000 cd/m2 (LE16 0x03E8)
    pq_pb[23] = 0x03;
    pq_pb[24] = 0x90; // MaxFALL = 400 cd/m2 (LE16 0x0190)
    pq_pb[25] = 0x01;
    let pq_raw = build_drm_raw(&pq_pb);

    let mut hlg_pb = [0u8; 26];
    hlg_pb[0] = 0x03; // EOTF = HLG
    let hlg_raw = build_drm_raw(&hlg_pb);

    for (target, banked) in [("ms2131s", true), ("ms2131", false)] {
        let (code, flash, syms, _) = load_target(target, banked);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let tx_act_addr = sym(&syms, "_tx_active");
        let hdr_val_addr = sym(&syms, "_rx_hdr_valid");
        let is_tx_locked = WaitCond::new(move |c, _| {
            c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4 && c.x[tx_act_addr] == 1
        });
        let hdr_on = WaitCond::new(move |c, _| c.x[hdr_val_addr] == 1 && (c.x[0xFB0E] & 0x04) != 0);
        let hdr_off =
            WaitCond::new(move |c, _| c.x[hdr_val_addr] == 0 && (c.x[0xFB0E] & 0x04) == 0);

        let mut opts = if banked {
            ProfileOptions::v3(4)
        } else {
            ProfileOptions::v2(4)
        };
        opts.max_insns = Some(25_000_000);

        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::sink_hpd(true, None),
            HostStep::hdmi_mode("1080p60_rgb", false),
            HostStep::hdmi_wait_cond("locked", is_tx_locked, 4_000_000),
            HostStep::snapshot("sdr_init"),
            // 1) Inject PQ/HDR10 DRM InfoFrame -> TX must emit 0x87 and set 0xFB0E[2]
            HostStep::hdmi_drm(pq_raw, 1 << 30),
            HostStep::hdmi_wait_cond("pq_on", hdr_on, 2_000_000),
            HostStep::snapshot("pq_active"),
            // 2) Live update to HLG DRM InfoFrame -> TX must re-emit updated 0x87
            HostStep::hdmi_drm(hlg_raw, 1 << 30),
            HostStep::wait(200_000),
            HostStep::snapshot("hlg_active"),
            // 3) No further DRM frames -> 500 ms expiry must clear rx_hdr_valid and 0xFB0E[2]
            HostStep::hdmi_wait_cond("hdr_expired", hdr_off, 10_000_000),
            HostStep::snapshot("sdr_expired"),
        ];

        let res = run_profile(&code, &flash, script, opts)?;
        let m = &res.model;

        let x_sdr = &res.snapshot("sdr_init")?.x[..];
        assert_eq!(x_sdr[0xFB0E] & 0x64, 0x60, "{target}: SDR FB0E mismatch");

        let x_pq = &res.snapshot("pq_active")?.x[..];
        assert_eq!(x_pq[0xFB0E] & 0x64, 0x64, "{target}: PQ FB0E[2] not set");

        let x_hlg = &res.snapshot("hlg_active")?.x[..];
        assert_eq!(x_hlg[0xFB0E] & 0x64, 0x64, "{target}: HLG FB0E[2] not set");

        let x_exp = &res.snapshot("sdr_expired")?.x[..];
        assert_eq!(
            x_exp[0xFB0E] & 0x64,
            0x60,
            "{target}: expired FB0E[2] not cleared"
        );

        let drm_ifs: Vec<_> = m
            .tx_infoframes
            .iter()
            .filter(|(t, _, _, _)| *t == 0x87)
            .collect();
        assert_eq!(
            drm_ifs.len(),
            2,
            "{target}: expected 2 TX DRM packets (PQ + HLG), got {}",
            drm_ifs.len()
        );
        assert_eq!(drm_ifs[0].1, 0x01);
        assert_eq!(drm_ifs[0].2, 0x1A);
        assert_eq!(
            &drm_ifs[0].3[1..27],
            &pq_pb[..],
            "{target}: PQ DRM payload mismatch"
        );
        assert_eq!(drm_ifs[1].1, 0x01);
        assert_eq!(drm_ifs[1].2, 0x1A);
        assert_eq!(
            &drm_ifs[1].3[1..27],
            &hlg_pb[..],
            "{target}: HLG DRM payload mismatch"
        );

        println!(
            "PROBE6 {target}: DRM TX forwarding PQ(0xFB0E=0x{:02X}) -> HLG -> 500ms expire(0xFB0E=0x{:02X}) OK",
            x_pq[0xFB0E], x_exp[0xFB0E]
        );
    }
    Ok(())
}

fn decode_s_pll3_hz(x: &[u8]) -> f64 {
    let nint = f64::from(x[0xD1C8]);
    let frac = f64::from(
        u32::from(x[0xD1C9]) | (u32::from(x[0xD1CA]) << 8) | (u32::from(x[0xD1CB]) << 16),
    );
    let sel = x[0xD1C5] & 0x07;
    let div = match sel {
        0 => 2.0,
        1 => 4.0,
        2 => 8.0,
        _ => 16.0,
    };
    24_000_000.0 * (nint + frac / 1_048_576.0) / div
}

#[test]
fn probe_critfix_resolution_clamps_and_360p_otg() -> Result<(), EmuError> {
    // 1) V3 (ms2131s): native 1080p RGB24 (30/60), native 1440p YUY2/NV12, native 1600x1200 UXGA,
    //    and 640x360 NV12 OTG margin (ve + 4 <= otg_vt).
    {
        let (code, flash, syms, _) = load_target("ms2131s", true);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let vrun_addr = sym(&syms, "_video_running");
        let vs_dirty_addr = sym(&syms, "_vs_dirty");
        let is_locked = WaitCond::new(move |c, _| c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4);
        let is_unplugged = WaitCond::new(move |c, _| c.x[sig_addr] == 0 && c.x[rx_st_addr] == 0);
        let is_restarted = WaitCond::new(move |c, _| {
            c.x[vrun_addr] == 1 && c.x[vs_dirty_addr] == 0 && (c.x[0xFCB9] & 1) == 0
        });

        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::ep7_in(500_000),
            // 1080p60 -> 1080p30 RGB24 (buffered 0x02, must not clamp to 720p)
            HostStep::hdmi_mode("1080p60_rgb", false),
            HostStep::hdmi_wait_cond("lock_1080", is_locked.clone(), 3_000_000),
            step_uvc_set("c_rgb_1080p30", 2, 0, 1, &make_vs_probe_q(4, 1, 333_333, 0)),
            HostStep::hdmi_wait_cond("w_rgb_1080p30", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("v3_rgb_1080p30"),
            // 1080p60 -> 640x360 NV12 (must satisfy ve + 4 <= otg_vt)
            step_uvc_set("c_nv12_360", 2, 0, 1, &make_vs_probe_q(3, 6, 166_666, 0)),
            HostStep::hdmi_wait_cond("w_nv12_360", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("v3_nv12_360"),
            // 4k60_y420 -> 1080p60 RGB24 (buffered 0x02, native 1920x1080)
            HostStep::hdmi_unplug(),
            HostStep::hdmi_wait_cond("u1", is_unplugged.clone(), 1_500_000),
            HostStep::hdmi_mode("4k60_y420", false),
            HostStep::hdmi_wait_cond("lock_4k", is_locked.clone(), 3_000_000),
            step_uvc_set("c_rgb_1080p60", 2, 0, 1, &make_vs_probe_q(4, 1, 166_666, 0)),
            HostStep::hdmi_wait_cond("w_rgb_1080p60", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("v3_rgb_1080p60"),
            // 1440p60_rgb -> 1440p50 YUY2 & 1440p60 NV12 (zero hidden downscale)
            HostStep::hdmi_unplug(),
            HostStep::hdmi_wait_cond("u2", is_unplugged.clone(), 1_500_000),
            HostStep::hdmi_mode("1440p60_rgb", false),
            HostStep::hdmi_wait_cond("lock_1440", is_locked.clone(), 3_000_000),
            step_uvc_set(
                "c_yuy2_1440p50",
                2,
                0,
                1,
                &make_vs_probe_q(1, 7, 200_000, 0),
            ),
            HostStep::hdmi_wait_cond("w_yuy2_1440p50", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("v3_yuy2_1440p50"),
            step_uvc_set(
                "c_nv12_1440p60",
                2,
                0,
                1,
                &make_vs_probe_q(3, 7, 166_666, 0),
            ),
            HostStep::hdmi_wait_cond("w_nv12_1440p60", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("v3_nv12_1440p60"),
            // 1600x1200p60_rgb -> 1600x1200p60 YUY2 (native UXGA, no 1080 clamp)
            HostStep::hdmi_unplug(),
            HostStep::hdmi_wait_cond("u3", is_unplugged, 1_500_000),
            HostStep::hdmi_mode("1600x1200p60_rgb", false),
            HostStep::hdmi_wait_cond("lock_uxga", is_locked, 3_000_000),
            step_uvc_set("c_uxga_v3", 2, 0, 1, &make_vs_probe_q(1, 4, 166_666, 0)),
            HostStep::hdmi_wait_cond("w_uxga_v3", is_restarted, 2_500_000),
            HostStep::snapshot("v3_uxga"),
        ];
        let mut opts = ProfileOptions::v3(4);
        opts.max_insns = Some(35_000_000);
        let res = run_profile(&code, &flash, script, opts)?;

        for tag in ["v3_rgb_1080p30", "v3_rgb_1080p60"] {
            let x = &res.snapshot(tag)?.x[..];
            assert_eq!(x[0x1F00], 0x02, "{tag}: expected 0x02 buffered RGB24");
            assert_eq!(r16(x, 0xF614), 1920, "{tag}: sc1_out_w");
            assert_eq!(r16(x, 0xF616), 1080, "{tag}: sc1_out_h");
            assert_eq!(r16(x, 0xF597), 1440, "{tag}: stride");
            assert_eq!(x[0xF5BE], 0xB4, "{tag}: F5BE");
            assert_eq!(r24(x, 0xF584), 0x17BAFF, "{tag}: sw_e1_ov");
        }

        let x360 = &res.snapshot("v3_nv12_360")?.x[..];
        let otg_vt = r16(x360, 0xF63A);
        let ve = r16(x360, 0xF646);
        assert!(
            ve + 4 <= otg_vt,
            "v3_nv12_360 OTG overflow: ve={ve} otg_vt={otg_vt}"
        );

        let xy1440 = &res.snapshot("v3_yuy2_1440p50")?.x[..];
        assert_eq!(xy1440[0x1F00], 0x02, "v3_yuy2_1440p50 path");
        assert_eq!(r16(xy1440, 0xF614), 2560, "v3_yuy2_1440p50 native w");
        assert_eq!(r16(xy1440, 0xF616), 1440, "v3_yuy2_1440p50 native h");
        assert_eq!(xy1440[0xF632], 0x82, "v3_yuy2_1440p50 sc2 h bypass");
        assert_eq!(xy1440[0xF633], 0x82, "v3_yuy2_1440p50 sc2 v bypass");

        let xnv1440 = &res.snapshot("v3_nv12_1440p60")?.x[..];
        assert_eq!(xnv1440[0x1F00], 0x10, "v3_nv12_1440p60 path");
        assert_eq!(r16(xnv1440, 0xF614), 1280, "v3_nv12_1440p60 half w");
        assert_eq!(r16(xnv1440, 0xF616), 1440, "v3_nv12_1440p60 native h");

        let xux = &res.snapshot("v3_uxga")?.x[..];
        assert_eq!(r16(xux, 0xF614), 1600, "v3_uxga native w");
        assert_eq!(r16(xux, 0xF616), 1200, "v3_uxga native h");
    }

    // 2) V2 (ms2131): native 1600x1200 UXGA with dynamic pitch (1600 >> 1 = 800).
    {
        let (code, flash, syms, _) = load_target("ms2131", false);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let vrun_addr = sym(&syms, "_video_running");
        let vs_dirty_addr = sym(&syms, "_vs_dirty");
        let is_locked = WaitCond::new(move |c, _| c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4);
        let is_restarted =
            WaitCond::new(move |c, _| c.x[vrun_addr] == 1 && c.x[vs_dirty_addr] == 0);

        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::ep7_in(500_000),
            HostStep::hdmi_mode("1600x1200p60_rgb", false),
            HostStep::hdmi_wait_cond("lock_uxga_v2", is_locked, 3_000_000),
            step_uvc_set("c_uxga_v2", 2, 0, 1, &make_vs_probe_q(1, 4, 166_666, 0)),
            HostStep::hdmi_wait_cond("w_uxga_v2", is_restarted, 2_500_000),
            HostStep::snapshot("v2_uxga"),
        ];
        let mut opts = ProfileOptions::v2(4);
        opts.max_insns = Some(15_000_000);
        let res = run_profile(&code, &flash, script, opts)?;
        let x = &res.snapshot("v2_uxga")?.x[..];
        assert_eq!(r16(x, 0xF606), 1600, "v2_uxga REG_OUT_WIDTH");
        assert_eq!(r16(x, 0xF60E), 1200, "v2_uxga REG_OUT_HEIGHT");
        assert_eq!(r16(x, 0xF597), 800, "v2_uxga dynamic pitch 1600>>1");
    }
    Ok(())
}

#[test]
fn probe_critfix_5994hz_timing_and_s_uvc_stop_tx_preserve() -> Result<(), EmuError> {
    let (code, flash, syms, _) = load_target("ms2131s", true);
    let sig_addr = sym(&syms, "_signal_present");
    let rx_st_addr = sym(&syms, "_rx_state");
    let tx_act_addr = sym(&syms, "_tx_active");
    let vrun_addr = sym(&syms, "_video_running");
    let vs_dirty_addr = sym(&syms, "_vs_dirty");
    let is_locked_tx = WaitCond::new(move |c, _| {
        c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4 && c.x[tx_act_addr] == 1
    });
    let is_restarted = WaitCond::new(move |c, _| {
        c.x[vrun_addr] == 1 && c.x[vs_dirty_addr] == 0 && (c.x[0xFCB9] & 1) == 0
    });
    let is_stopped = WaitCond::new(move |c, _| c.x[vrun_addr] == 0);

    let script = vec![
        HostStep::control_in("dev", gd(1, 0, 18, 0)),
        HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
        HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
        HostStep::sink_hpd(true, None),
        HostStep::ep7_in(500_000),
        HostStep::hdmi_mode("1080p5994_rgb", false),
        HostStep::hdmi_wait_cond("lock_5994", is_locked_tx, 3_500_000),
        // 59.94 Hz input -> 60.00 Hz YUY2: must use dual-buffer 0x01 (not single-buffer 0x02)
        step_uvc_set("c_yuy2_60", 2, 0, 1, &make_vs_probe_q(1, 1, 166_666, 0)),
        HostStep::hdmi_wait_cond("w_yuy2_60", is_restarted.clone(), 2_500_000),
        HostStep::snapshot("yuy2_5994_to_60"),
        // 59.94 Hz input -> 1440p60 MJPEG (0x40 scaled path): PLL3 must match 59.94 Hz within 200 ppm
        step_uvc_set(
            "c_mjpg_1440p60",
            2,
            0,
            1,
            &make_vs_probe_q(2, 7, 166_666, 0),
        ),
        HostStep::hdmi_wait_cond("w_mjpg_1440p60", is_restarted, 2_500_000),
        HostStep::snapshot("mjpg_5994_0x40"),
        // Stop UVC stream: REG_USB_RST_CTL[5] (0x20) and tx_active must remain set!
        HostStep::control_in("vs_stop", [0x02, 0x01, 0x00, 0x00, 0x83, 0x00, 0x00, 0x00]),
        HostStep::hdmi_wait_cond("w_stopped", is_stopped, 1_500_000),
        HostStep::snapshot("after_uvc_stop"),
    ];
    let mut opts = ProfileOptions::v3(4);
    opts.max_insns = Some(25_000_000);
    let res = run_profile(&code, &flash, script, opts)?;

    let xy = &res.snapshot("yuy2_5994_to_60")?.x[..];
    assert_eq!(
        xy[0x1F00], 0x01,
        "59.94 Hz -> 60 Hz YUY2 must select dual-buffer 0x01, got 0x{:02X}",
        xy[0x1F00]
    );

    let xm = &res.snapshot("mjpg_5994_0x40")?.x[..];
    assert_ne!(
        xm[0x1F00] & 0x40,
        0,
        "1080p120 MJPEG expected 0x40 path, got 0x{:02X}",
        xm[0x1F00]
    );
    let otg_ht = f64::from(r16(xm, 0xF638));
    let otg_vt = f64::from(r16(xm, 0xF63A));
    let want_hz = otg_ht * otg_vt * 59.94;
    let got_hz = decode_s_pll3_hz(xm);
    let ppm = ((got_hz - want_hz).abs() / want_hz) * 1_000_000.0;
    assert!(
        ppm < 200.0,
        "0x40 MJPEG 59.94 Hz PLL3 error {ppm:.1} ppm >= 200 ppm (got={got_hz:.0}, want={want_hz:.0})"
    );

    let xstop = &res.snapshot("after_uvc_stop")?.x[..];
    assert_eq!(xstop[tx_act_addr], 1, "tx_active cleared on UVC stop");
    assert_eq!(
        xstop[0xF00B] & 0x20,
        0x20,
        "REG_USB_RST_CTL[5] cleared on UVC stop (0xF00B=0x{:02X})",
        xstop[0xF00B]
    );
    Ok(())
}

#[test]
fn probe_critfix_tx_vic_audio_mute_hdcp_aksv_and_spi_fallback() -> Result<(), EmuError> {
    // 1) HDMI TX AVI forwards VIC 93 (4K24) and VIC 64 (1080p100) intact on both V2 and V3.
    let hdmi_sink_edid = load_edid_ref(Some(&repo_root().join("firmware")))?;
    for (target, banked) in [("ms2131", false), ("ms2131s", true)] {
        let (code, flash, syms, _) = load_target(target, banked);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let tx_act_addr = sym(&syms, "_tx_active");
        let is_locked_tx = WaitCond::new(move |c, _| {
            c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4 && c.x[tx_act_addr] == 1
        });
        for vic in [93u8, 64u8] {
            let avi_word = (u32::from(vic) << 24) | 0x0008_A800u32;
            let vic_updated = WaitCond::new(move |_, m| {
                m.tx_last_if
                    .get(&0x82)
                    .is_some_and(|(_, _, pb)| pb.len() > 4 && pb[4] == vic)
            });
            let script = vec![
                HostStep::control_in("dev", gd(1, 0, 18, 0)),
                HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
                HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
                HostStep::sink_hpd(true, Some(hdmi_sink_edid.clone())),
                HostStep::hdmi_mode("1080p60_rgb", false),
                HostStep::hdmi_wait_cond("locked", is_locked_tx.clone(), 3_500_000),
                HostStep::poke_xram_slice(0xE3A4, avi_word.to_le_bytes().to_vec()),
                HostStep::poke_xram_slice(0xEF80, 0x0100_0000u32.to_le_bytes().to_vec()),
                HostStep::hdmi_wait_cond("vic_tx", vic_updated, 2_000_000),
                HostStep::snapshot("after_vic"),
            ];
            let mut opts = if banked {
                ProfileOptions::v3(4)
            } else {
                ProfileOptions::v2(4)
            };
            opts.max_insns = Some(12_000_000);
            let res = run_profile(&code, &flash, script, opts)?;
            let avi_pb = &res.model.tx_last_if[&0x82].2[1..];
            assert_eq!(
                avi_pb[3], vic,
                "{target}: AVI VIC {vic} corrupted to {}",
                avi_pb[3]
            );
        }
    }

    // 2) ms2131s: MS_UAC_OUT does not defeat UAC capture mute, and Non-PCM/HBR mutes UAC.
    {
        let (code, flash, syms, _) = load_target("ms2131s", true);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let avm_addr = sym(&syms, "_av_muted");
        let non_pcm_addr = sym(&syms, "_aud_non_pcm");
        let is_unmuted = WaitCond::new(move |c, _| {
            c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4 && c.x[avm_addr] == 0
        });
        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::hdmi_mode("1080p60_rgb", false),
            HostStep::hdmi_wait_cond("locked_unmuted", is_unmuted, 4_000_000),
            HostStep::control_in("in_alt2", set_if_req(3, 2)),
            HostStep::control_in("out_alt1", set_if_req(4, 1)),
            HostStep::wait(300_000),
            HostStep::snapshot("both_unmuted"),
            // Mute UAC capture FU (entity 2, IF 2) while UAC OUT playback stays active
            HostStep::control_out(
                "cap_mute_on",
                [0x21, 0x01, 0x00, 0x01, 0x02, 0x02, 0x01, 0x00],
                vec![1],
            ),
            HostStep::wait(300_000),
            HostStep::snapshot("cap_muted_out_active"),
            // Unmute capture, then inject HBR packet bit (RX_PKT_AUD_STS = 0x20)
            HostStep::control_out(
                "cap_mute_off",
                [0x21, 0x01, 0x00, 0x01, 0x02, 0x02, 0x01, 0x00],
                vec![0],
            ),
            HostStep::wait(250_000),
            HostStep::poke_xram_slice(0xE364, 0x0000_00A0u32.to_le_bytes().to_vec()),
            HostStep::wait(300_000),
            HostStep::snapshot("hbr_muted"),
            // Clear HBR, inject AIF0 CT=2 (AC-3, 0x21)
            HostStep::poke_xram_slice(0xE364, 0x0000_0080u32.to_le_bytes().to_vec()),
            HostStep::poke_xram_slice(0xE3C8, 0x0000_0021u32.to_le_bytes().to_vec()),
            HostStep::wait(300_000),
            HostStep::snapshot("aif_nonpcm_muted"),
            // Restore PCM (CT=1, 0x11)
            HostStep::poke_xram_slice(0xE3C8, 0x0000_0011u32.to_le_bytes().to_vec()),
            HostStep::wait(300_000),
            HostStep::snapshot("pcm_restored"),
        ];
        let mut opts = ProfileOptions::v3(4);
        opts.max_insns = Some(20_000_000);
        let res = run_profile(&code, &flash, script, opts)?;

        let x_both = &res.snapshot("both_unmuted")?.x[..];
        assert_eq!(x_both[0xF0B0] & 0x04, 0x00, "capture should be unmuted");
        assert_eq!(x_both[0xD09D], 0x00, "playback should be unmuted");

        let x_cm = &res.snapshot("cap_muted_out_active")?.x[..];
        assert_eq!(
            x_cm[0xF0B0] & 0x04,
            0x04,
            "MS_UAC_OUT defeated UAC capture mute!"
        );
        assert_eq!(x_cm[0xD09D], 0x00, "playback should remain unmuted");

        let x_hbr = &res.snapshot("hbr_muted")?.x[..];
        assert_eq!(x_hbr[non_pcm_addr], 1, "HBR not detected");
        assert_eq!(x_hbr[0xF0B0] & 0x04, 0x04, "HBR did not mute UAC");

        let x_aif = &res.snapshot("aif_nonpcm_muted")?.x[..];
        assert_eq!(x_aif[non_pcm_addr], 1, "AIF0 CT>1 not detected");
        assert_eq!(x_aif[0xF0B0] & 0x04, 0x04, "AIF0 CT>1 did not mute UAC");

        let x_pcm = &res.snapshot("pcm_restored")?.x[..];
        assert_eq!(
            x_pcm[non_pcm_addr], 0,
            "PCM restore did not clear aud_non_pcm"
        );
        assert_eq!(x_pcm[0xF0B0] & 0x04, 0x00, "PCM restore did not unmute UAC");
    }

    // 3) ms2131s-hud: transient RX_IRQ_LINK_AKSV probe without RX_HDCP_STS[9] decays cleanly.
    {
        let (code, flash, syms, _) = load_target("ms2131s-hud", true);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let hdcp_addr = sym(&syms, "_rx_hdcp_status");
        let hud_act_addr = sym(&syms, "_hud_active");
        let is_locked = WaitCond::new(move |c, _| c.x[sig_addr] == 1 && c.x[rx_st_addr] == 4);
        let aksv_seen = WaitCond::new(move |c, _| (c.x[hdcp_addr] & 0x01) != 0);
        let aksv_cleared = WaitCond::new(move |c, _| c.x[hdcp_addr] == 0 && c.x[hud_act_addr] == 0);
        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::hdmi_mode("1080p60_rgb", false),
            HostStep::hdmi_wait_cond("locked", is_locked, 3_500_000),
            // Inject AKSV IRQ bit 25 with RX_HDCP_STS[9] == 0 (probe failed, clear video)
            HostStep::poke_xram_slice(0xE0FC, 0u32.to_le_bytes().to_vec()),
            HostStep::poke_xram_slice(0xEFE0, (1u32 << 25).to_le_bytes().to_vec()),
            HostStep::hdmi_wait_cond("aksv_seen", aksv_seen, 1_500_000),
            HostStep::hdmi_wait_cond("aksv_decayed", aksv_cleared, 10_000_000),
            HostStep::snapshot("after_aksv_decay"),
        ];
        let mut opts = ProfileOptions::v3(4);
        opts.max_insns = Some(20_000_000);
        let res = run_profile(&code, &flash, script, opts)?;
        let x = &res.snapshot("after_aksv_decay")?.x[..];
        assert_eq!(x[hdcp_addr], 0, "rx_hdcp_status stayed wedged");
        assert_eq!(x[hud_act_addr], 0, "HUD stayed wedged after AKSV decay");
    }

    // 4) ms2131s: spi_erase_sector_cur refuses 64K fallback over OSD/NVS (0x018000) and
    //    preserves spi_alo.
    {
        let (code, mut flash, syms, _) = load_target("ms2131s", true);
        if flash.len() < 0x02_0000 {
            flash.resize(0x02_0000, 0xFF);
        }
        // Mark OSD slot 0 sentinel at 0x01A000..0x01A010 so any accidental 64K wipe is caught.
        let osd_sentinel = [0x5Au8; 16];
        flash[0x01_A000..0x01_A010].copy_from_slice(&osd_sentinel);
        let spi_alo_addr = sym(&syms, "_spi_alo");
        let (fc_s, fc_d) = hid_set(0x0301, 5, &[1, 0xFC, 0x01, 0, 0, 0, 0, 0, 0]);
        let (fb_s, fb_d) = hid_set(0x0301, 0, &[1, 0xFB, 0x01, 0x80, 0x00, 0, 0, 0, 0]);
        let script = vec![
            HostStep::control_in("dev", gd(1, 0, 18, 0)),
            HostStep::control_in("set_addr", [0x00, 0x05, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_in("set_cfg1", [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]),
            HostStep::control_out("fc_enter", fc_s, fc_d),
            HostStep::wait_reenum(2),
            HostStep::control_in("dev_r", gd(1, 0, 18, 0)),
            HostStep::control_in(
                "set_addr_r",
                [0x00, 0x05, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00],
            ),
            HostStep::control_in(
                "set_cfg_r",
                [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
            ),
            HostStep::disable_erase(vec![0x20]),
            HostStep::control_out("fb_osd_nvs", fb_s, fb_d),
            HostStep::wait(100_000),
            HostStep::snapshot("after_fb"),
        ];
        let mut opts = ProfileOptions::v3(4);
        opts.cfg.writable_flash = true;
        opts.cfg.reenum_flag_addr = Some(0x3F02);
        opts.x3f02_canary = false;
        opts.check_forbidden_spi = false;
        opts.check_pin_mux = false;
        opts.max_insns = Some(30_000_000);
        let res = run_profile(&code, &flash, script, opts)?;
        let x = &res.snapshot("after_fb")?.x[..];
        assert_eq!(
            r16(x, spi_alo_addr),
            0x8000,
            "spi_erase_sector_cur clobbered spi_alo (got 0x{:04X})",
            r16(x, spi_alo_addr)
        );
        assert_eq!(
            &res.model.flash[0x01_A000..0x01_A010],
            &osd_sentinel,
            "spi_erase_sector_cur wiped OSD/NVS via 64K fallback!"
        );
        assert!(
            !res.model
                .spi_ops
                .iter()
                .any(|&(op, _)| op == 0x52 || op == 0xD8),
            "unexpected 32K/64K erase emitted for protected 0x018000 sector"
        );
    }

    Ok(())
}
