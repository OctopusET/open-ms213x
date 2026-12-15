// SPDX-License-Identifier: GPL-2.0-only

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ms213x_emu::EmuError;
use ms213x_emu::fixtures::{
    BaseEdidParams, build_base_edid_block0, edid_fix_checksum, gd, hdmi_mode, load_edid_ref,
    make_default_synth_v2_flash, make_vs_probe_q, r16, run_edid_decode_check, set_if_req, uvc_set,
};
use ms213x_emu::periph::{HostStep, WaitCond};
use ms213x_emu::runner::{ProfileOptions, run_profile};
use ms213x_fwtool::map::parse_map_symbols_file;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn load_target(
    name: &str,
    banked: bool,
) -> (Vec<u8>, Vec<u8>, BTreeMap<String, u32>, PathBuf) {
    let root = repo_root();
    let build = root.join("build");
    let code_path = build.join(format!("{name}.{}", if banked { "code" } else { "raw" }));
    let map_path = build.join(format!("{name}.map"));
    let bin_path = build.join(format!("{name}.bin"));
    let code = std::fs::read(&code_path).unwrap_or_else(|e| panic!("read {code_path:?}: {e}"));
    let flash = std::fs::read(&bin_path).unwrap_or_else(|e| panic!("read {bin_path:?}: {e}"));
    let syms = parse_map_symbols_file(&map_path).unwrap_or_else(|e| panic!("map {map_path:?}: {e}"));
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
    // YUY2 (fmt 1): 1=1080p, 2=720p, 3=480p, 7=3840x2160
    // MJPEG (fmt 2): 1=1080p, 2=720p, 3=480p, 7=3840x2160
    // NV12 (fmt 3): 1=1080p, 2=720p, 3=480p, 7=3840x2160
    // BGR3 (fmt 4): 1=1080p, 2=720p, 3=480p
    let cases: [(&str, u8, u8, u32); 14] = [
        ("yuyv_4k", 1, 7, 333_333),
        ("nv12_4k", 3, 7, 333_333),
        ("mjpg_4k", 2, 7, 166_666),
        ("mjpg_1440_144", 2, 6, 69_444),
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
        assert_ne!(pm & 0x08, 0x08, "{tag}: leaked single-buf 0x08 pm=0x{pm:02X}");
        if tag == "mjpg_4k" {
            assert_eq!(pm, 0x01, "{tag}: expected dual-buf FRC 0x01, got 0x{pm:02X}");
            assert_eq!(x[0xF581] & 0x2B, 0x2B, "{tag}: F581=0x{:02X}", x[0xF581]);
            assert_eq!(x[0xF58B] & 0xA0, 0xA0, "{tag}: F58B=0x{:02X}", x[0xF58B]);
            assert_eq!(x[0xF5BF], 0x00, "{tag}: F5BF=0x{:02X}", x[0xF5BF]);
        }
        if tag == "mjpg_1440_144" {
            assert_eq!(pm, 0x44, "{tag}: expected dual-buf 0x44, got 0x{pm:02X}");
        }
        assert_eq!(sc1_out, sc2_in, "{tag}: sc1_out != sc2_in");
        assert!(sc1_out <= sc1_in, "{tag}: stage1 upscaling {sc1_in}->{sc1_out}");
        assert!(sc2_out >= sc2_in, "{tag}: stage2 downscaling {sc2_in}->{sc2_out}");
        assert!(sc2_outh >= sc2_inh, "{tag}: stage2 v-downscaling {sc2_inh}->{sc2_outh}");
        if fmt == 4 && tag != "bgr3_1080" {
            assert!(sc1_out <= 1280 && sc2_inh <= 720, "{tag}: RGB24 SDRAM overflow");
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
        assert_eq!(x_dvi[acr_val_addr], 0, "{target}: DVI ACR should be invalid");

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
        assert_eq!(resets_same, 0, "{target}: same N caused {resets_same} resets");
        assert!(resets_chg >= 1, "{target}: changed N caused {resets_chg} resets");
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
                cap.lock().unwrap().insert(tag.to_string(), m.edid_ram.to_vec());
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
        script.push(HostStep::hdmi_wait_cond(tag, cap_fn(tag, want_st), 3_000_000));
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
    println!("PROBE4 ms2131 edid_filter edge cases: ALL PASS (eddc_512, y420_ovf, zero_blocks, dtd2_reject)");
    Ok(())
}

#[test]
fn probe_4k60_mjpg_paths_aud_xnr_pending_and_cold_recommit() -> Result<(), EmuError> {
    use ms213x_emu::runner::run_profile_with_hook;

    for target in ["ms2131s", "ms2130s"] {
        let (code, flash, syms, _) = load_target(target, true);
        let sig_addr = sym(&syms, "_signal_present");
        let rx_st_addr = sym(&syms, "_rx_state");
        let vrun_addr = sym(&syms, "_video_running");
        let vs_dirty_addr = sym(&syms, "_vs_dirty");
        let aud_cfg_dirty_addr = sym(&syms, "_aud_cfg_dirty");
        let dwc_addr = sym(&syms, "_dwc");
        let ep5_flags_addr = dwc_addr + 5 * 8 + 4;
        let aud_xnr_addr = dwc_addr + 96;
        let dma_b_ofs: usize = 0x7400;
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
            step_uvc_set("c_1440p30", 2, 0, 1, &make_vs_probe_q(2, 6, 333_333, 0)),
            HostStep::hdmi_wait_cond("w_1440p30", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("mj_1440p30"),
            // 2) Hot switch to 4K60 -> 4K30 MJPG stays 0x28 and issues ENDTRANSFER
            step_uvc_set("c_4k30", 2, 0, 1, &make_vs_probe_q(2, 7, 333_333, 0)),
            HostStep::hdmi_wait_cond("w_4k30", is_restarted.clone(), 2_500_000),
            HostStep::snapshot("mj_4k30"),
            // 3) CLEAR_HALT primes EP7 with stream_live=0; subsequent cold VS_COMMIT skips ENDTRANSFER
            HostStep::control_in("clr_halt", ep83_clr_halt),
            HostStep::wait(150_000),
            HostStep::snapshot("parked"),
            step_uvc_set("c_cold_yuy2", 2, 0, 1, &make_vs_probe_q(1, 1, 166_666, 0)),
            HostStep::ep7_in(400_000),
            HostStep::hdmi_wait_cond("w_cold_yuy2", is_restarted, 2_500_000),
            HostStep::snapshot("cold_yuy2"),
            // 4) aud_xnr_pending: XferNotReady(EP5) while aud_cfg_dirty == 1 starts EP5 after s_sync_audio_alt()
            HostStep::control_in("alt1_xnr", set_if_req(3, 1)),
            HostStep::poke_xram(aud_cfg_dirty_addr as u16, 1),
            HostStep::snapshot("xnr_pre"),
            HostStep::ep5_nrdy(0x1000, 0),
            HostStep::wait(100_000),
            HostStep::snapshot("xnr_done"),
        ];

        let mut opts = ProfileOptions::v3(4);
        opts.max_insns = Some(30_000_000);
        let mut saw_xnr_pending = false;
        let res = run_profile_with_hook(&code, &flash, script, opts, |c, _| {
            if c.x[aud_xnr_addr] != 0 {
                saw_xnr_pending = true;
            }
        })?;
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
        assert_eq!(cold_end, 0, "{target}: cold VS_COMMIT issued extra EP7 ENDTRANSFER");
        assert_eq!(&m.bm[0..4], &[0x0C, 0x8C, 0x00, 0x00]);
        assert_eq!(&m.bm[dma_b_ofs..dma_b_ofs + 4], &[0x0C, 0x8C, 0x00, 0x00]);

        let xnr_pre_ic = res.snapshot("xnr_pre")?.ic;
        let xnr_done = res.snapshot("xnr_done")?;
        let ep5_starts = m
            .ep5_cmds
            .iter()
            .filter(|c| c.op == 6 && c.status == 0 && xnr_pre_ic < c.ic && c.ic <= xnr_done.ic)
            .count();
        assert!(saw_xnr_pending, "{target}: aud_xnr_pending was never set");
        assert_eq!(xnr_done.x[aud_cfg_dirty_addr], 0);
        assert_eq!(xnr_done.x[aud_xnr_addr], 0);
        assert_eq!(xnr_done.x[0xF700], 0x05);
        assert_eq!(xnr_done.x[ep5_flags_addr] & 0x04, 0x04);
        assert!(ep5_starts >= 1, "{target}: deferred EP5 STARTTRANSFER did not fire");

        println!(
            "PROBE5 {target}: 4K60->1440p30=0x44 4K60->4K30=0x28 hot_end={hot_end} cold_end={cold_end} aud_xnr_pending->EP5=OK"
        );
    }
    Ok(())
}
