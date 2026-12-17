// SPDX-License-Identifier: GPL-2.0-only

use std::io::Write;
use std::path::Path;

use ms213xtool::chip::{Device, DumpScope, FlashEvent, dump_firmware_with_hid_only};
use ms213xtool::hid::{DeviceSelector, RealBackend, UnifiedTransport};

use crate::{CliError, output};

const PROGRESS_STEP_PCT: u32 = 5;

struct ProgressTracker {
    step: u32,
    next_pct: u32,
    finished: bool,
}

impl ProgressTracker {
    const fn new(step: u32) -> Self {
        Self {
            step,
            next_pct: step,
            finished: false,
        }
    }

    fn update(&mut self, done: u32, total: u32) -> Option<u32> {
        if total == 0 || self.finished {
            return None;
        }
        if done >= total {
            self.finished = true;
            return Some(100);
        }
        let pct = ((u64::from(done) * 100) / u64::from(total)).min(100) as u32;
        if pct >= self.next_pct {
            self.next_pct = (pct / self.step + 1).saturating_mul(self.step);
            return Some(pct);
        }
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    selector: &DeviceSelector,
    out_path: &Path,
    offset: Option<u32>,
    len: Option<u32>,
    image_only: bool,
    enter_hid_only: bool,
    exit_hid_only: bool,
    reenum_timeout: f64,
    json: bool,
) -> Result<u8, CliError> {
    if image_only && len.is_some() {
        return Err(CliError::usage(
            "--image-only cannot be combined with an explicit --len",
        ));
    }
    if image_only && offset.is_some_and(|o| o != 0) {
        return Err(CliError::usage(
            "--image-only cannot be combined with a non-zero --offset",
        ));
    }
    if len == Some(0) {
        return Err(CliError::usage("--len must be greater than 0"));
    }
    if exit_hid_only && !enter_hid_only {
        return Err(CliError::usage("--stay-in-recovery requires --recovery"));
    }
    if !reenum_timeout.is_finite() || reenum_timeout <= 0.0 {
        return Err(CliError::usage(
            "--timeout must be a positive finite number of seconds",
        ));
    }

    let scope = if image_only {
        DumpScope::ImageOnly
    } else {
        DumpScope::FullFlash
    };

    let mut tracker = ProgressTracker::new(PROGRESS_STEP_PCT);
    let mut last_phase: Option<&'static str> = None;
    let dump = if enter_hid_only {
        dump_firmware_with_hid_only(
            &RealBackend,
            selector,
            scope,
            offset,
            len,
            false,
            exit_hid_only,
            reenum_timeout,
            &mut |event| match event {
                FlashEvent::Log(msg) => {
                    if !json {
                        eprintln!("{msg}");
                    }
                }
                FlashEvent::Progress { phase, done, total } => {
                    if last_phase != Some(phase) {
                        tracker = ProgressTracker::new(PROGRESS_STEP_PCT);
                        last_phase = Some(phase);
                    }
                    if let Some(pct) = tracker.update(done, total) {
                        let label = if phase == "Reading" {
                            "reading SPI flash"
                        } else {
                            "verifying SPI flash backup"
                        };
                        eprint!("\r{label}: {done}/{total} bytes ({pct}%)");
                        let _ = std::io::stderr().flush();
                        if done >= total {
                            eprintln!();
                        }
                    }
                }
            },
        )?
    } else {
        // Default path: strictly zero-write!
        let transport = UnifiedTransport::open(selector)?;
        let mut dev = Device::probe(transport)?;
        dev.dump_firmware(scope, offset, len, |done, total| {
            if let Some(pct) = tracker.update(done, total) {
                eprint!("\rreading SPI flash: {done}/{total} bytes ({pct}%)");
                let _ = std::io::stderr().flush();
                if done >= total {
                    eprintln!();
                }
            }
        })?
    };

    std::fs::write(out_path, &dump.bytes)?;

    if json {
        output::print_json(&dump)?;
    } else {
        output::print_dump_summary(&out_path.display().to_string(), &dump);
    }

    let checksum_failed = dump
        .image
        .as_ref()
        .is_some_and(|img| !img.header_checksum_ok || !img.code_checksum_ok);
    Ok(if checksum_failed { 1 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_tracker_hits_every_5pct_milestone_on_4095b_chunks() {
        let total = 98_356u32;
        let mut tracker = ProgressTracker::new(5);
        let mut reported = Vec::new();
        let mut done = 0u32;
        while done < total {
            done = (done + 4095).min(total);
            if let Some(pct) = tracker.update(done, total) {
                reported.push(pct);
            }
        }

        assert_eq!(reported.first().copied(), Some(8));
        assert_eq!(reported.last().copied(), Some(100));
        for step in (5u32..=95).step_by(5) {
            assert!(
                reported.iter().any(|&p| p >= step && p < step + 5),
                "expected report in {step}..{} bucket, got {reported:?}",
                step + 5
            );
        }
        assert!(reported.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn progress_tracker_handles_exact_1pct_single_chunk_and_zero() {
        let mut exact = ProgressTracker::new(5);
        let mut pcts = Vec::new();
        for i in 1..=100 {
            if let Some(p) = exact.update(i, 100) {
                pcts.push(p);
            }
        }
        assert_eq!(pcts, (5..=100).step_by(5).collect::<Vec<_>>());
        assert_eq!(exact.update(100, 100), None);

        let mut single = ProgressTracker::new(5);
        assert_eq!(single.update(4095, 4095), Some(100));
        assert_eq!(single.update(4095, 4095), None);

        let mut empty = ProgressTracker::new(5);
        assert_eq!(empty.update(0, 0), None);
    }
}
