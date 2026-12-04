// SPDX-License-Identifier: GPL-2.0-only

//! Out-of-tree SDCC 4.6.0 compile/link driver, `lib/huge` discovery, and artifact staging.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::SystemTime;

use clap::Args;
use ms213x_proto::image::PackOptions;
use serde::Serialize;

use crate::FwtoolError;
use crate::mkimage::{pack_v2_file, pack_v3_file};
use crate::osd::render_osd_4bpp;

const ISR_SRCS: &[&str] = &[
    "irq.c",
    "sfr_win.c",
    "spi.c",
    "dwc3.c",
    "usb.c",
    "usb_desc.c",
    "cfg_blob.c",
    "cfg.c",
    "hid.c",
    "uvc.c",
    "uac.c",
];
const HOME_SRCS: &[&str] = &["main.c", "board.c"];
const BANK0_SRCS: &[&str] = &["video.c", "scaler.c", "mjpeg.c"];
const BANK1_BASE_SRCS: &[&str] = &["hdmi_rx.c", "edid.c", "audio.c"];

/// CLI arguments for `ms213x-fwtool sdcc-build`.
#[derive(Debug, Clone, Args)]
pub struct SdccBuildArgs {
    #[arg(long)]
    pub find_lib_huge: bool,
    #[arg(long, default_value = "sdcc")]
    pub sdcc: String,
    #[arg(long, default_value = "sdas8051")]
    pub sdas: String,
    #[arg(long, default_value = "sdld")]
    pub sdld: String,
    #[arg(long, default_value = "sdobjcopy")]
    pub sdobjcopy: String,
    #[arg(long, default_value = "")]
    pub sdcc_lib_huge: String,
    #[arg(long)]
    pub fw_dir: Option<PathBuf>,
    #[arg(long)]
    pub work_dir: Option<PathBuf>,
    #[arg(long)]
    pub output: Option<PathBuf>,
    #[arg(long, default_value = "")]
    pub variant: String,
    #[arg(long, default_value_t = 1)]
    pub jobs: usize,

    #[arg(long, default_value_t = 0)]
    pub banked: u8,
    #[arg(long, default_value_t = 0)]
    pub s_series: u8,
    #[arg(long, default_value_t = 0)]
    pub hdmi_tx: u8,
    #[arg(long, default_value = "0x2131U")]
    pub default_pid: String,
    #[arg(long, default_value = "24U")]
    pub cpu_mhz: String,
    #[arg(long, default_value_t = 1)]
    pub qtab_zigzag: u8,
    #[arg(long, default_value_t = 0)]
    pub nosig: u8,
    #[arg(long, default_value_t = 0)]
    pub raw_bypass: u8,
    #[arg(long, default_value_t = 0)]
    pub sharpness: u8,
    #[arg(long, default_value_t = 0)]
    pub mjpeg_q: u8,
    #[arg(long, default_value_t = 0)]
    pub mjpeg_stock_vehc: u8,
    #[arg(long, default_value_t = 0)]
    pub spdif_out: u8,
    #[arg(long, default_value_t = 0)]
    pub spdif_default: u8,
    #[arg(long, default_value_t = 0)]
    pub edid_mode: u8,
    #[arg(long, default_value_t = 0)]
    pub has_ext_codec: u8,
    #[arg(long, default_value_t = 0)]
    pub uvc_xu: u8,
    #[arg(long, default_value_t = 0)]
    pub osd: u8,
    #[arg(long, default_value_t = 50)]
    pub pu_brightness: u8,
    #[arg(long, default_value_t = 50)]
    pub pu_contrast: u8,
    #[arg(long, default_value_t = 50)]
    pub pu_hue: u8,
    #[arg(long, default_value_t = 50)]
    pub pu_saturation: u8,
}

/// CLI arguments for `ms213x-fwtool stage`.
#[derive(Debug, Clone, Args)]
pub struct StageArgs {
    /// Destination directory for staged `.bin` artifacts.
    pub artifacts_dir: PathBuf,
    /// Stamp file path to write after staging.
    #[arg(long)]
    pub stamp: PathBuf,
    /// Built `.bin` files to stage.
    pub bins: Vec<PathBuf>,
}

/// Locate a binary in `PATH` or return it directly if it already contains a path separator.
pub(crate) fn find_in_path(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.components().count() > 1 {
        return p.is_file().then(|| p.to_path_buf());
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
        #[cfg(windows)]
        {
            let cand_exe = dir.join(format!("{name}.exe"));
            if cand_exe.is_file() {
                return Some(cand_exe);
            }
        }
    }
    None
}

/// Locate SDCC's `lib/huge` directory containing `mcs51.lib`.
pub fn find_lib_huge(sdcc_bin: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(output) = Command::new(sdcc_bin)
        .args(["--model-huge", "--print-search-dirs"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        && output.status.success()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut in_libdir = false;
        for raw in stdout.lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if line.ends_with(':') {
                in_libdir = line == "libdir:";
                continue;
            }
            if in_libdir {
                candidates.push(PathBuf::from(line));
            }
        }
    }

    if let Some(resolved) = find_in_path(sdcc_bin).and_then(|p| fs::canonicalize(p).ok())
        && let Some(prefix) = resolved.parent().and_then(|p| p.parent())
    {
        candidates.push(prefix.join("share/sdcc/lib/huge"));
    }
    candidates.push(PathBuf::from("/usr/share/sdcc/lib/huge"));
    candidates.push(PathBuf::from("/usr/local/share/sdcc/lib/huge"));

    for cand in candidates {
        if cand.join("mcs51.lib").is_file() {
            return Some(fs::canonicalize(&cand).unwrap_or(cand));
        }
    }
    None
}

fn atomic_copy_file(src: &Path, dst: &Path) -> Result<(), FwtoolError> {
    if let Some(parent) = dst.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| FwtoolError::IoPath {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("artifact");
    let tmp = dst.with_file_name(format!(".{name}.tmp.{}", std::process::id()));
    fs::copy(src, &tmp).map_err(|source| FwtoolError::IoPath {
        path: tmp.clone(),
        source,
    })?;
    if let Err(err) = fs::rename(&tmp, dst) {
        // Cross-platform fallback (e.g. Windows where rename fails if destination exists).
        let _ = fs::remove_file(dst);
        if let Err(err2) = fs::rename(&tmp, dst) {
            let _ = fs::remove_file(&tmp);
            return Err(FwtoolError::IoPath {
                path: dst.to_path_buf(),
                source: if err2.kind() == err.kind() { err2 } else { err },
            });
        }
    }
    Ok(())
}

fn run_cmd(program: &str, args: &[String], cwd: &Path) -> Result<(), FwtoolError> {
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|source| FwtoolError::IoPath {
            path: PathBuf::from(program),
            source,
        })?;

    if !output.status.success() {
        let mut stderr = std::io::stderr().lock();
        if !output.stdout.is_empty() {
            let _ = stderr.write_all(&output.stdout);
        }
        if !output.stderr.is_empty() {
            let _ = stderr.write_all(&output.stderr);
        }
        let code = output.status.code().unwrap_or(1);
        let joined = std::iter::once(program.to_string())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        return Err(FwtoolError::Command { code, cmd: joined });
    }
    if !output.stderr.is_empty() {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(&output.stderr);
    }
    Ok(())
}

fn file_mtime(path: &Path) -> Result<SystemTime, FwtoolError> {
    let meta = fs::metadata(path).map_err(|source| FwtoolError::IoPath {
        path: path.to_path_buf(),
        source,
    })?;
    meta.modified().map_err(|source| FwtoolError::IoPath {
        path: path.to_path_buf(),
        source,
    })
}

fn stem_of(name: &str) -> &str {
    Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
}

#[derive(Serialize)]
struct FlagsSig<'a> {
    bank1_srcs: &'a [&'static str],
    cflags: &'a [String],
    sdcc: &'a str,
    sdcc_lib_huge: &'a str,
}

fn build_variant(args: &SdccBuildArgs) -> Result<(), FwtoolError> {
    let Some(fw_dir_raw) = args.fw_dir.as_deref() else {
        return Err(FwtoolError::Check(
            "--fw-dir, --work-dir, --output, and --variant are required".into(),
        ));
    };
    let Some(work_dir_raw) = args.work_dir.as_deref() else {
        return Err(FwtoolError::Check(
            "--fw-dir, --work-dir, --output, and --variant are required".into(),
        ));
    };
    let Some(output_raw) = args.output.as_deref() else {
        return Err(FwtoolError::Check(
            "--fw-dir, --work-dir, --output, and --variant are required".into(),
        ));
    };
    if args.variant.is_empty() {
        return Err(FwtoolError::Check(
            "--fw-dir, --work-dir, --output, and --variant are required".into(),
        ));
    }

    let fw_dir = fs::canonicalize(fw_dir_raw).map_err(|source| FwtoolError::IoPath {
        path: fw_dir_raw.to_path_buf(),
        source,
    })?;
    fs::create_dir_all(work_dir_raw).map_err(|source| FwtoolError::IoPath {
        path: work_dir_raw.to_path_buf(),
        source,
    })?;
    let work_dir = fs::canonicalize(work_dir_raw).map_err(|source| FwtoolError::IoPath {
        path: work_dir_raw.to_path_buf(),
        source,
    })?;
    let output_bin = if output_raw.is_absolute() {
        output_raw.to_path_buf()
    } else {
        env::current_dir()?.join(output_raw)
    };

    let banked = args.banked != 0;
    let sdcc_lib_huge = if !args.sdcc_lib_huge.is_empty() {
        args.sdcc_lib_huge.clone()
    } else if banked {
        find_lib_huge(&args.sdcc)
            .ok_or_else(|| {
                FwtoolError::Check("--sdcc-lib-huge is required for banked builds".into())
            })?
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };

    let mut bank1_srcs: Vec<&'static str> = BANK1_BASE_SRCS.to_vec();
    if args.hdmi_tx != 0 {
        bank1_srcs.push("hdmi_tx.c");
        bank1_srcs.push("edid_filter.c");
    }
    if args.osd != 0 {
        bank1_srcs.push("osd.c");
    }

    let inc_dir = fw_dir.join("include");
    let common_defs: Vec<String> = vec![
        format!("-DMS_IS_S_SERIES={}", args.s_series),
        format!("-DMS_BANKED={}", args.banked),
        format!("-DMS_HAS_HDMI_TX={}", args.hdmi_tx),
        format!("-DMS_DEFAULT_PID={}", args.default_pid),
        format!("-DMS_CPU_MHZ={}", args.cpu_mhz),
        format!("-DMS_MJPEG_QTAB_ZIGZAG={}", args.qtab_zigzag),
        format!("-DMS_HAS_EXT_CODEC={}", args.has_ext_codec),
        format!("-DMS_ENABLE_SPDIF_I2S_OUT={}", args.spdif_out),
        format!("-DMS_ENABLE_UVC_XU={}", args.uvc_xu),
        format!("-DMS_ENABLE_OSD={}", args.osd),
        format!("-DMS_MJPEG_STOCK_VEHC={}", args.mjpeg_stock_vehc),
        format!("-DMS_NOSIG_MODE_DEFAULT={}", args.nosig),
        format!("-DMS_RAW_BYPASS_DEFAULT={}", args.raw_bypass),
        format!("-DMS_SHARPNESS_DEFAULT={}", args.sharpness),
        format!("-DMS_MJPEG_Q_DEFAULT={}", args.mjpeg_q),
        format!("-DMS_EDID_MODE_DEFAULT={}", args.edid_mode),
        format!("-DMS_SPDIF_OUT_DEFAULT={}", args.spdif_default),
        format!("-DMS_PU_DEF_BRIGHTNESS={}", args.pu_brightness),
        format!("-DMS_PU_DEF_CONTRAST={}", args.pu_contrast),
        format!("-DMS_PU_DEF_HUE={}", args.pu_hue),
        format!("-DMS_PU_DEF_SATURATION={}", args.pu_saturation),
        format!("-I{}", inc_dir.display()),
    ];

    let model_flag = if banked {
        "--model-huge"
    } else {
        "--model-large"
    };
    let mut base_cflags: Vec<String> = vec![
        "-mmcs51".into(),
        model_flag.into(),
        "--opt-code-size".into(),
        "--norestartseqatomics".into(),
        "--Werror".into(),
    ];
    base_cflags.extend(common_defs);

    // Deterministic sorted-key JSON signature matching sdcc_build.py.
    let flags_sig = serde_json::to_string(&FlagsSig {
        bank1_srcs: &bank1_srcs,
        cflags: &base_cflags,
        sdcc: &args.sdcc,
        sdcc_lib_huge: &sdcc_lib_huge,
    })?;
    let flags_stamp = work_dir.join(".build_flags.json");
    let force_rebuild = match fs::read_to_string(&flags_stamp) {
        Ok(existing) => existing != flags_sig,
        Err(_) => true,
    };
    if force_rebuild {
        let stale_exts = ["asm", "rel", "lst", "rst", "sym"];
        for entry in fs::read_dir(&work_dir).map_err(|source| FwtoolError::IoPath {
            path: work_dir.clone(),
            source,
        })? {
            let entry = entry?;
            let path = entry.path();
            if let Some(ext) = path.extension().and_then(|e| e.to_str())
                && stale_exts.contains(&ext)
            {
                let _ = fs::remove_file(&path);
            }
        }
        fs::write(&flags_stamp, &flags_sig).map_err(|source| FwtoolError::IoPath {
            path: flags_stamp.clone(),
            source,
        })?;
    }

    let mut hdr_mtime = file_mtime(&flags_stamp)?;
    for entry in fs::read_dir(&inc_dir).map_err(|source| FwtoolError::IoPath {
        path: inc_dir.clone(),
        source,
    })? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("h") {
            let mt = file_mtime(&path)?;
            if mt > hdr_mtime {
                hdr_mtime = mt;
            }
        }
    }

    let crt_name = if banked {
        "crt_ms213xs.asm"
    } else {
        "crt_ms213x.asm"
    };
    let crt_src = fw_dir.join("crt").join(crt_name);
    let crt_rel_name = format!("{}.rel", stem_of(crt_name));
    let crt_rel = work_dir.join(&crt_rel_name);

    let mut compile_jobs: Vec<(String, Vec<String>)> = Vec::new();
    let need_crt =
        force_rebuild || !crt_rel.is_file() || file_mtime(&crt_rel)? < file_mtime(&crt_src)?;
    if need_crt {
        compile_jobs.push((
            args.sdas.clone(),
            vec![
                "-plosgffw".into(),
                crt_rel_name.clone(),
                crt_src.to_string_lossy().into_owned(),
            ],
        ));
    }

    let mut queue_c = |name: &str, extra: &[&str]| -> Result<(), FwtoolError> {
        let src = fw_dir.join("src").join(name);
        let stem = stem_of(name);
        let rel = work_dir.join(format!("{stem}.rel"));
        let asm = work_dir.join(format!("{stem}.asm"));
        let src_mt = file_mtime(&src)?;
        let dep_mtime = if src_mt > hdr_mtime {
            src_mt
        } else {
            hdr_mtime
        };
        let need =
            force_rebuild || !rel.is_file() || !asm.is_file() || file_mtime(&rel)? < dep_mtime;
        if need {
            let mut cargs = base_cflags.clone();
            cargs.extend(extra.iter().map(|s| (*s).to_string()));
            cargs.push("-c".into());
            cargs.push("-o".into());
            cargs.push(format!("{stem}.rel"));
            cargs.push(src.to_string_lossy().into_owned());
            compile_jobs.push((args.sdcc.clone(), cargs));
        }
        Ok(())
    };

    for &s in HOME_SRCS {
        queue_c(s, &[])?;
    }
    for &s in ISR_SRCS {
        queue_c(s, &["--nooverlay"])?;
    }
    let bank0_extra: &[&str] = if banked {
        &["--codeseg", "BANK0", "--constseg", "CONST"]
    } else {
        &[]
    };
    for &s in BANK0_SRCS {
        queue_c(s, bank0_extra)?;
    }
    let bank1_extra: &[&str] = if banked {
        &["--codeseg", "BANK1", "--constseg", "CONST"]
    } else {
        &[]
    };
    for &s in &bank1_srcs {
        queue_c(s, bank1_extra)?;
    }

    if !compile_jobs.is_empty() {
        let workers = args.jobs.max(1).min(compile_jobs.len());
        if workers == 1 {
            for (prog, cargs) in &compile_jobs {
                run_cmd(prog, cargs, &work_dir)?;
            }
        } else {
            let queue = Mutex::new(VecDeque::from(compile_jobs));
            let first_err: Mutex<Option<FwtoolError>> = Mutex::new(None);
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| {
                        loop {
                            if first_err.lock().unwrap().is_some() {
                                break;
                            }
                            let next_job = queue.lock().unwrap().pop_front();
                            let Some((prog, cargs)) = next_job else {
                                break;
                            };
                            if let Err(err) = run_cmd(&prog, &cargs, &work_dir) {
                                let mut slot = first_err.lock().unwrap();
                                if slot.is_none() {
                                    *slot = Some(err);
                                }
                                break;
                            }
                        }
                    });
                }
            });
            if let Some(err) = first_err.into_inner().unwrap() {
                return Err(err);
            }
        }
    }

    let vname = &args.variant;
    let ihx_path = work_dir.join(format!("{vname}.ihx"));
    let map_path = work_dir.join(format!("{vname}.map"));
    let bin_path = work_dir.join(format!("{vname}.bin"));

    let home_rels: Vec<String> = HOME_SRCS
        .iter()
        .map(|s| format!("{}.rel", stem_of(s)))
        .collect();
    let isr_rels: Vec<String> = ISR_SRCS
        .iter()
        .map(|s| format!("{}.rel", stem_of(s)))
        .collect();
    let bank0_rels: Vec<String> = BANK0_SRCS
        .iter()
        .map(|s| format!("{}.rel", stem_of(s)))
        .collect();
    let bank1_rels: Vec<String> = bank1_srcs
        .iter()
        .map(|s| format!("{}.rel", stem_of(s)))
        .collect();

    if !banked {
        let mut ld_args: Vec<String> = vec![
            "-mmcs51".into(),
            "--model-large".into(),
            "--iram-size".into(),
            "256".into(),
            "--xram-loc".into(),
            "0x0000".into(),
            "--xram-size".into(),
            "0x1F00".into(),
            "--code-loc".into(),
            "0x0000".into(),
            "--code-size".into(),
            "0xFC00".into(),
            "--norestartseqatomics".into(),
            "--Werror".into(),
            "-o".into(),
            format!("{vname}.ihx"),
            crt_rel_name,
        ];
        // Link crt_ms213x.rel first so DPTR-only startup overrides mcs51.lib.
        ld_args.extend(home_rels);
        ld_args.extend(bank0_rels);
        ld_args.extend(bank1_rels);
        ld_args.extend(isr_rels);
        run_cmd(&args.sdcc, &ld_args, &work_dir)?;

        let unstamped = work_dir.join(format!("{vname}.unstamped.raw"));
        let raw_path = work_dir.join(format!("{vname}.raw"));
        let obj_args: Vec<String> = vec![
            "-I".into(),
            "ihex".into(),
            "-O".into(),
            "binary".into(),
            "--gap-fill".into(),
            "0xFF".into(),
            ihx_path.to_string_lossy().into_owned(),
            unstamped.to_string_lossy().into_owned(),
        ];
        run_cmd(&args.sdobjcopy, &obj_args, &work_dir)?;

        let _ = pack_v2_file(
            &unstamped,
            &bin_path,
            Some(&map_path),
            Some(&raw_path),
            &PackOptions::default(),
        )?;
    } else {
        if sdcc_lib_huge.is_empty() {
            return Err(FwtoolError::Check(
                "--sdcc-lib-huge is required for banked builds".into(),
            ));
        }
        // main.rel MUST precede crt_ms213xs.rel so __interrupt_vect stays at C:0x0000..0x001D.
        let mut link_objs: Vec<String> = vec!["main.rel".into(), crt_rel_name, "board.rel".into()];
        link_objs.extend(isr_rels);
        link_objs.extend(bank0_rels);
        link_objs.extend(bank1_rels);

        let mut lk_lines: Vec<String> = vec![
            "-muwx".into(),
            format!("-i {vname}.ihx"),
            "-I 0x0100".into(),
            "-X 0x1f00".into(),
            "-b HOME  = 0x0000".into(),
            "-b BANK0 = 0x08000".into(),
            "-b BANK1 = 0x18000".into(),
            "-b XSEG  = 0x0000".into(),
            "-b PSEG  = 0x0000".into(),
            "-b ISEG  = 0x0000".into(),
            "-b BSEG  = 0x0000".into(),
            format!("-k {sdcc_lib_huge}"),
            "-l mcs51".into(),
            "-l libsdcc".into(),
            "-l libint".into(),
            "-l liblong".into(),
            "-l libfloat".into(),
        ];
        lk_lines.extend(link_objs);
        lk_lines.push(String::new());
        lk_lines.push("-e".into());
        lk_lines.push(String::new());

        let lk_path = work_dir.join("link.lk");
        fs::write(&lk_path, lk_lines.join("\n")).map_err(|source| FwtoolError::IoPath {
            path: lk_path.clone(),
            source,
        })?;
        // Do not pass -C / --code-size to sdld on banked images.
        run_cmd(&args.sdld, &["-f".into(), "link.lk".into()], &work_dir)?;

        let code_path = work_dir.join(format!("{vname}.code"));
        let osd_bytes = if args.osd != 0 {
            let logo = render_osd_4bpp();
            let osd_logo = work_dir.join("osd_logo.bin");
            fs::write(&osd_logo, &logo).map_err(|source| FwtoolError::IoPath {
                path: osd_logo,
                source,
            })?;
            Some(logo)
        } else {
            None
        };
        let _ = pack_v3_file(
            &ihx_path,
            &bin_path,
            Some(&map_path),
            Some(&code_path),
            osd_bytes.as_deref(),
            &PackOptions::default(),
        )?;
    }

    atomic_copy_file(&bin_path, &output_bin)?;
    Ok(())
}

/// Execute `sdcc-build` subcommand.
pub fn run_sdcc_build(args: SdccBuildArgs) -> Result<(), FwtoolError> {
    if args.find_lib_huge {
        let Some(found) = find_lib_huge(&args.sdcc) else {
            return Err(FwtoolError::Check(format!(
                "could not locate SDCC lib/huge for '{}'",
                args.sdcc
            )));
        };
        println!("{}", found.display());
        return Ok(());
    }
    build_variant(&args)
}

/// Execute `stage` subcommand.
pub fn run_stage(args: StageArgs) -> Result<(), FwtoolError> {
    fs::create_dir_all(&args.artifacts_dir).map_err(|source| FwtoolError::IoPath {
        path: args.artifacts_dir.clone(),
        source,
    })?;

    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let mut srcs_by_name: BTreeMap<String, PathBuf> = BTreeMap::new();
    for src in &args.bins {
        let name = src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| FwtoolError::Check(format!("invalid artifact path: {}", src.display())))?
            .to_string();
        wanted.insert(name.clone());
        srcs_by_name.insert(name, src.clone());
    }

    for entry in fs::read_dir(&args.artifacts_dir).map_err(|source| FwtoolError::IoPath {
        path: args.artifacts_dir.clone(),
        source,
    })? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("bin")
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
            && !wanted.contains(name)
        {
            let _ = fs::remove_file(&path);
        }
    }

    let mut staged: Vec<String> = Vec::with_capacity(srcs_by_name.len());
    for (name, src) in &srcs_by_name {
        let dst = args.artifacts_dir.join(name);
        atomic_copy_file(src, &dst)?;
        staged.push(name.clone());
    }

    if let Some(parent) = args.stamp.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| FwtoolError::IoPath {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut stamp_text = staged.join("\n");
    if !staged.is_empty() {
        stamp_text.push('\n');
    }
    fs::write(&args.stamp, stamp_text).map_err(|source| FwtoolError::IoPath {
        path: args.stamp.clone(),
        source,
    })?;
    Ok(())
}
