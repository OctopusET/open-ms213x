// SPDX-License-Identifier: GPL-2.0-only

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use ms213xtool::chip::{
    ChipError, DryRunOptions, FlashEvent, FlashOptions, FlashPlan, WriteMode, run_dry_run,
    run_flash,
};
use ms213xtool::hid::{DeviceBackend, DeviceSelector, RealBackend};
use ms213xtool::proto::image::validate_flash_image;

use crate::{CliError, output};

#[derive(Debug, Clone)]
pub struct FlashCliArgs {
    pub image: Option<PathBuf>,
    pub dry_run: bool,
    pub verify_backup: Option<PathBuf>,
    pub expect_sha256: Option<String>,
    pub save_dump: Option<PathBuf>,
    pub read_len: Option<u32>,
    pub force_skip_backup_check: bool,
    pub allow_target_mismatch: bool,
    pub already_hid_only: bool,
    pub wait_replug: bool,
    pub exit_hid_only: bool,
    pub reboot: bool,
    pub write_mode: WriteMode,
    pub reenum_timeout: f64,
    pub yes: bool,
}

fn validate_sha256_hex(hex: &str) -> Result<String, CliError> {
    let trimmed = hex.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CliError::usage(format!(
            "invalid --expect-sha256 '{hex}' (expected 64 hexadecimal characters)"
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn prompt_confirmation(plan: &FlashPlan) -> Result<bool, ChipError> {
    eprint!(
        "Proceed to erase {} x 4 KiB sectors (0x000000..0x{:06X}) and flash {} ({} B) onto {} ({:04x}:{:04x})? [yes/N]: ",
        plan.num_sectors,
        plan.erase_end_offset,
        plan.image_label,
        plan.image_size,
        plan.device_path,
        plan.vid,
        plan.pid
    );
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| ChipError::FlashOp(format!("failed to read confirmation: {e}")))?;
    Ok(line.trim().eq_ignore_ascii_case("yes"))
}

struct StderrProgress {
    last_phase: Option<&'static str>,
    last_pct: i32,
}

impl StderrProgress {
    const fn new() -> Self {
        Self {
            last_phase: None,
            last_pct: -1,
        }
    }

    fn handle(&mut self, event: FlashEvent, quiet: bool) {
        if quiet {
            return;
        }
        match event {
            FlashEvent::Log(msg) => {
                if self.last_phase.is_some() {
                    eprintln!();
                    self.last_phase = None;
                    self.last_pct = -1;
                }
                eprintln!("{msg}");
            }
            FlashEvent::Progress { phase, done, total } => {
                if total == 0 {
                    return;
                }
                if self.last_phase != Some(phase) {
                    if self.last_phase.is_some() {
                        eprintln!();
                    }
                    self.last_phase = Some(phase);
                    self.last_pct = -1;
                }
                let pct = ((u64::from(done) * 100) / u64::from(total)).min(100) as i32;
                if pct != self.last_pct && (pct % 10 == 0 || done >= total) {
                    self.last_pct = pct;
                    eprint!("\r{phase}: {done}/{total} bytes ({pct}%)");
                    let _ = std::io::stderr().flush();
                    if done >= total {
                        eprintln!();
                        self.last_phase = None;
                        self.last_pct = -1;
                    }
                }
            }
        }
    }
}

pub fn run(selector: &DeviceSelector, args: FlashCliArgs, json: bool) -> Result<u8, CliError> {
    let is_tty = std::io::stdin().is_terminal();
    run_with_backend(
        &RealBackend,
        selector,
        args,
        json,
        is_tty,
        prompt_confirmation,
    )
}

pub(crate) fn run_with_backend<B, C>(
    backend: &B,
    selector: &DeviceSelector,
    args: FlashCliArgs,
    json: bool,
    stdin_is_tty: bool,
    mut confirm_fn: C,
) -> Result<u8, CliError>
where
    B: DeviceBackend,
    C: FnMut(&FlashPlan) -> Result<bool, ChipError>,
{
    if !args.reenum_timeout.is_finite() || args.reenum_timeout <= 0.0 {
        return Err(CliError::usage(
            "--timeout must be a positive finite number of seconds",
        ));
    }

    if args.dry_run {
        if args.image.is_some() {
            return Err(CliError::usage(
                "positional IMAGE cannot be combined with --dry-run (pass --backup <FILE> instead)",
            ));
        }
        if args.force_skip_backup_check {
            return Err(CliError::usage(
                "--no-backup-check cannot be combined with --dry-run",
            ));
        }
        if args.allow_target_mismatch {
            return Err(CliError::usage(
                "--force-target cannot be combined with --dry-run",
            ));
        }
        if args.wait_replug {
            return Err(CliError::usage(
                "--wait-replug cannot be combined with --dry-run",
            ));
        }
        if args.read_len == Some(0) {
            return Err(CliError::usage("--read-len must be >= 1"));
        }

        let expect_sha256 = match args.expect_sha256 {
            Some(ref s) => Some(validate_sha256_hex(s)?),
            None => None,
        };
        let (expect_backup_bytes, expect_backup_label) = match args.verify_backup {
            Some(ref path) => {
                let bytes = std::fs::read(path).map_err(|e| {
                    CliError::operational(format!("failed to read {}: {e}", path.display()))
                })?;
                if bytes.is_empty() {
                    return Err(CliError::operational(format!(
                        "backup file {} is empty",
                        path.display()
                    )));
                }
                (Some(bytes), Some(path.display().to_string()))
            }
            None => (None, None),
        };

        let opts = DryRunOptions {
            selector: selector.clone(),
            expect_backup_bytes,
            expect_backup_label,
            expect_sha256,
            read_len: args.read_len,
            already_hid_only: args.already_hid_only,
            exit_hid_only: args.exit_hid_only,
            reenum_timeout_secs: args.reenum_timeout,
        };

        let mut progress = StderrProgress::new();
        let report = run_dry_run(backend, &opts, &mut |ev| progress.handle(ev, json))?;

        if let Some(ref dump_path) = args.save_dump {
            std::fs::write(dump_path, &report.bytes)?;
            if !json {
                eprintln!("Saved dump to {}", dump_path.display());
            }
        }

        if json {
            output::print_json(&report)?;
        } else {
            output::print_dry_run_report(&report);
        }

        return Ok(if report.matched == Some(false) { 1 } else { 0 });
    }

    let Some(image_path) = args.image else {
        return Err(CliError::usage(
            "IMAGE path is required unless --dry-run is specified",
        ));
    };
    if args.save_dump.is_some() || args.read_len.is_some() || args.expect_sha256.is_some() {
        return Err(CliError::usage(
            "--save-dump, --read-len, and --expect-sha256 are only valid with --dry-run",
        ));
    }
    if args.verify_backup.is_none() && !args.force_skip_backup_check {
        return Err(CliError::operational(ChipError::BackupRequired.to_string()));
    }

    let image_bytes = std::fs::read(&image_path).map_err(|e| {
        CliError::operational(format!("failed to read {}: {e}", image_path.display()))
    })?;
    let _ = validate_flash_image(&image_bytes).map_err(|e| CliError::operational(e.to_string()))?;

    let (verify_backup_bytes, verify_backup_label) = match args.verify_backup {
        Some(ref path) => {
            let bytes = std::fs::read(path).map_err(|e| {
                CliError::operational(format!("failed to read {}: {e}", path.display()))
            })?;
            if bytes.is_empty() {
                return Err(CliError::operational(format!(
                    "backup file {} is empty",
                    path.display()
                )));
            }
            (Some(bytes), Some(path.display().to_string()))
        }
        None => (None, None),
    };

    if !args.yes && !stdin_is_tty {
        return Err(CliError::operational(
            "refusing destructive flash in non-interactive mode without --yes",
        ));
    }

    let opts = FlashOptions {
        selector: selector.clone(),
        image_bytes,
        image_label: image_path.display().to_string(),
        verify_backup_bytes,
        verify_backup_label,
        force_skip_backup_check: args.force_skip_backup_check,
        allow_target_mismatch: args.allow_target_mismatch,
        already_hid_only: args.already_hid_only,
        wait_replug: args.wait_replug,
        reboot: args.reboot,
        exit_hid_only: args.exit_hid_only,
        write_mode: args.write_mode,
        reenum_timeout_secs: args.reenum_timeout,
    };

    let mut progress = StderrProgress::new();
    let report = run_flash(
        backend,
        &opts,
        |plan| {
            if args.yes { Ok(true) } else { confirm_fn(plan) }
        },
        &mut |ev| progress.handle(ev, json),
    )?;

    if json {
        for w in &report.warnings {
            if w.starts_with("Warning:") || w.starts_with("WARNING:") {
                eprintln!("{w}");
            } else {
                eprintln!("warning: {w}");
            }
        }
        output::print_json(&report)?;
    } else {
        output::print_flash_report(&report);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213xtool::hid::{MockBackend, MockTransport};
    use ms213xtool::proto::chip::ChipModel;
    use ms213xtool::proto::image::{
        HEADER_LEN, MagicClass, TRAILER_LEN, compute_header_sum, sha256_hex,
    };

    fn synth_v2_image(code_len: usize, seed: u8) -> Vec<u8> {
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
        let mut hdr = [0u8; HEADER_LEN];
        hdr.copy_from_slice(&img[..HEADER_LEN]);
        let hsum = compute_header_sum(MagicClass::SpiFlash3cC3, &hdr);
        let csum = img[HEADER_LEN..HEADER_LEN + code_len]
            .iter()
            .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)));
        let tr = HEADER_LEN + code_len;
        img[tr..tr + 2].copy_from_slice(&hsum.to_be_bytes());
        img[tr + 2..tr + 4].copy_from_slice(&csum.to_be_bytes());
        img
    }

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(name: &str) -> Self {
            let base = std::env::var_os("CARGO_TARGET_DIR")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(PathBuf::from))
                })
                .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
            let dir = base
                .join("test_tmp")
                .join(format!("{name}_{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("create unit test temp dir");
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
            if let Some(parent) = self.0.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }

    #[test]
    fn cli_flash_handler_dry_run_and_live_flash_with_mock_backend() {
        let dir_guard = TempDirGuard::new("ms213x_cmd_flash_unit");
        let dir = dir_guard.path();
        let old_img = synth_v2_image(0x2000, 0x11);
        let new_img = synth_v2_image(0x2000, 0x44);
        let old_path = dir.join("old.bin");
        let new_path = dir.join("new.bin");
        let dump_path = dir.join("dry_dump.bin");
        std::fs::write(&old_path, &old_img).unwrap();
        std::fs::write(&new_path, &new_img).unwrap();

        let mut flash = vec![0xFFu8; 0x10000];
        flash[..old_img.len()].copy_from_slice(&old_img);
        let dev = MockTransport::for_model(ChipModel::Ms2131)
            .with_topology(1, 3, "1-1", "usb-0000:00:14.0-1")
            .with_flash(flash)
            .with_unshifted_report1_in_hid_only(true);
        let backend = MockBackend::new(vec![dev]);

        let rc = run_with_backend(
            &backend,
            &DeviceSelector::default(),
            FlashCliArgs {
                image: None,
                dry_run: true,
                verify_backup: Some(old_path.clone()),
                expect_sha256: Some(sha256_hex(&old_img)),
                save_dump: Some(dump_path.clone()),
                read_len: None,
                force_skip_backup_check: false,
                allow_target_mismatch: false,
                already_hid_only: false,
                wait_replug: false,
                exit_hid_only: false,
                reboot: false,
                write_mode: WriteMode::Auto,
                reenum_timeout: 5.0,
                yes: false,
            },
            true,
            false,
            |_| Ok(false),
        )
        .unwrap();
        assert_eq!(rc, 0);
        assert_eq!(std::fs::read(&dump_path).unwrap(), old_img);

        let err_tty = run_with_backend(
            &backend,
            &DeviceSelector::default(),
            FlashCliArgs {
                image: Some(new_path.clone()),
                dry_run: false,
                verify_backup: Some(old_path.clone()),
                expect_sha256: None,
                save_dump: None,
                read_len: None,
                force_skip_backup_check: false,
                allow_target_mismatch: false,
                already_hid_only: true,
                wait_replug: false,
                exit_hid_only: false,
                reboot: false,
                write_mode: WriteMode::Auto,
                reenum_timeout: 5.0,
                yes: false,
            },
            true,
            false,
            |_| Ok(true),
        )
        .unwrap_err();
        assert!(err_tty.message.contains("--yes"));

        let rc_flash = run_with_backend(
            &backend,
            &DeviceSelector::default(),
            FlashCliArgs {
                image: Some(new_path),
                dry_run: false,
                verify_backup: Some(old_path),
                expect_sha256: None,
                save_dump: None,
                read_len: None,
                force_skip_backup_check: false,
                allow_target_mismatch: false,
                already_hid_only: true,
                wait_replug: false,
                exit_hid_only: false,
                reboot: false,
                write_mode: WriteMode::Auto,
                reenum_timeout: 5.0,
                yes: true,
            },
            true,
            false,
            |_| Ok(false),
        )
        .unwrap();
        assert_eq!(rc_flash, 0);
        assert_eq!(
            &backend.device(0).lock().unwrap().flash()[..new_img.len()],
            new_img.as_slice()
        );
    }

    struct DelayedReplugBackend {
        inner: MockBackend,
        appear_after_polls: usize,
        open_errors: Vec<String>,
        discover_calls: std::sync::atomic::AtomicUsize,
        open_calls: std::sync::atomic::AtomicUsize,
    }

    impl DelayedReplugBackend {
        fn new(inner: MockBackend, appear_after_polls: usize, open_errors: Vec<String>) -> Self {
            Self {
                inner,
                appear_after_polls,
                open_errors,
                discover_calls: std::sync::atomic::AtomicUsize::new(0),
                open_calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    impl DeviceBackend for DelayedReplugBackend {
        type Transport = ms213xtool::hid::MockHandle;

        fn discover(
            &self,
            selector: &DeviceSelector,
            hid_only_only: bool,
        ) -> Result<Vec<ms213xtool::hid::DeviceInfo>, ms213xtool::hid::TransportError> {
            let call = self
                .discover_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            // Call 0 is the pre-existing HID-only snapshot before waiting.
            if call == 0 {
                return Ok(Vec::new());
            }
            if call <= self.appear_after_polls {
                return Ok(Vec::new());
            }
            self.inner.discover(selector, hid_only_only)
        }

        fn open_node(
            &self,
            node: &ms213xtool::hid::DeviceInfo,
        ) -> Result<Self::Transport, ms213xtool::hid::TransportError> {
            let call = self
                .open_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(msg) = self.open_errors.get(call) {
                return Err(ms213xtool::hid::TransportError::Hid(msg.clone()));
            }
            self.inner.open_node(node)
        }

        fn open_selector(
            &self,
            selector: &DeviceSelector,
        ) -> Result<Self::Transport, ms213xtool::hid::TransportError> {
            self.inner.open_selector(selector)
        }

        fn sleep(&self, dur: std::time::Duration) {
            self.inner.sleep(dur);
        }

        fn monotonic_secs(&self) -> f64 {
            self.inner.monotonic_secs()
        }
    }

    #[test]
    fn cli_flash_wait_replug_retries_udev_eacces_fires_immediate_0xfc_and_flashes() {
        let dir_guard = TempDirGuard::new("ms213x_cmd_flash_wait_replug");
        let dir = dir_guard.path();
        let old_img = synth_v2_image(0x2000, 0x11);
        let new_img = synth_v2_image(0x2000, 0x77);
        let new_path = dir.join("new.bin");
        std::fs::write(&new_path, &new_img).unwrap();

        let mut flash = vec![0xFFu8; 0x10000];
        flash[..old_img.len()].copy_from_slice(&old_img);
        let dev = MockTransport::for_model(ChipModel::Ms2131)
            .with_topology(4, 2, "4-2", "usb-0000:c3:00.0-2")
            .with_flash(flash)
            .with_unshifted_report1_in_hid_only(true);
        let inner = MockBackend::new(vec![dev]);
        let backend = DelayedReplugBackend::new(
            inner,
            3,
            vec![
                "failed to open /dev/hidraw7: Permission denied (EACCES)".into(),
                "failed to open /dev/hidraw7: Device or resource busy (EBUSY)".into(),
            ],
        );

        let sel = DeviceSelector {
            port: Some("4-2".into()),
            ..Default::default()
        };
        let rc = run_with_backend(
            &backend,
            &sel,
            FlashCliArgs {
                image: Some(new_path),
                dry_run: false,
                verify_backup: None,
                expect_sha256: None,
                save_dump: None,
                read_len: None,
                force_skip_backup_check: true,
                allow_target_mismatch: false,
                already_hid_only: false,
                wait_replug: true,
                exit_hid_only: false,
                reboot: false,
                write_mode: WriteMode::Auto,
                reenum_timeout: 5.0,
                yes: true,
            },
            true,
            false,
            |_| Ok(false),
        )
        .unwrap();
        assert_eq!(rc, 0);

        let dev_arc = backend.inner.device(0);
        let guard = dev_arc.lock().unwrap();
        // The VERY FIRST packet sent on the wire must be 0xFC 0x01 (zero pre-probe delay).
        let first_tx = guard.tx_log().first().expect("expected 0xFC 0x01 tx");
        assert_eq!(first_tx[1], ms213xtool::proto::wire::OP_HID_ONLY_SET);
        assert_eq!(first_tx[2], 0x01);
        assert_eq!(&guard.flash()[..new_img.len()], new_img.as_slice());
    }

    #[test]
    fn cli_flash_wait_replug_validates_image_before_waiting_and_times_out_cleanly() {
        let dir_guard = TempDirGuard::new("ms213x_cmd_flash_wait_replug_err");
        let dir = dir_guard.path();

        // Corrupt image must fail immediately with 0 discover calls (never waits for replug).
        let mut bad_img = synth_v2_image(0x2000, 0x33);
        bad_img[HEADER_LEN + 8] ^= 0xFF;
        let bad_path = dir.join("bad.bin");
        std::fs::write(&bad_path, &bad_img).unwrap();

        let empty_backend = DelayedReplugBackend::new(MockBackend::new(vec![]), 100, vec![]);
        let err_bad = run_with_backend(
            &empty_backend,
            &DeviceSelector::default(),
            FlashCliArgs {
                image: Some(bad_path),
                dry_run: false,
                verify_backup: None,
                expect_sha256: None,
                save_dump: None,
                read_len: None,
                force_skip_backup_check: true,
                allow_target_mismatch: false,
                already_hid_only: false,
                wait_replug: true,
                exit_hid_only: false,
                reboot: false,
                write_mode: WriteMode::Auto,
                reenum_timeout: 1.0,
                yes: true,
            },
            true,
            false,
            |_| Ok(false),
        )
        .unwrap_err();
        assert!(err_bad.message.contains("checksum"));
        assert_eq!(
            empty_backend
                .discover_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );

        // Valid image with no device appearing times out cleanly.
        let good_img = synth_v2_image(0x2000, 0x55);
        let good_path = dir.join("good.bin");
        std::fs::write(&good_path, &good_img).unwrap();
        let err_to = run_with_backend(
            &empty_backend,
            &DeviceSelector {
                port: Some("4-2".into()),
                ..Default::default()
            },
            FlashCliArgs {
                image: Some(good_path),
                dry_run: false,
                verify_backup: None,
                expect_sha256: None,
                save_dump: None,
                read_len: None,
                force_skip_backup_check: true,
                allow_target_mismatch: false,
                already_hid_only: false,
                wait_replug: true,
                exit_hid_only: false,
                reboot: false,
                write_mode: WriteMode::Auto,
                reenum_timeout: 0.05,
                yes: true,
            },
            true,
            false,
            |_| Ok(false),
        )
        .unwrap_err();
        assert!(
            err_to.message.contains("waiting for USB replug"),
            "unexpected timeout error: {}",
            err_to.message
        );
    }
}
