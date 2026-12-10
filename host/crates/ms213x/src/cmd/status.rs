// SPDX-License-Identifier: GPL-2.0-only

use std::thread;
use std::time::Duration;

use ms213x_chip::{ChipError, Device};
use ms213x_hid::{DeviceSelector, HidTransport};

use crate::{CliError, output};

const MIN_WATCH_MS: u64 = 100;
const MIN_FULL_WATCH_MS: u64 = 200;

fn validate_watch_interval(watch_ms: Option<u64>, full: bool) -> Result<(), CliError> {
    let Some(ms) = watch_ms else {
        return Ok(());
    };
    let min_ms = if full {
        MIN_FULL_WATCH_MS
    } else {
        MIN_WATCH_MS
    };
    if ms < min_ms {
        return Err(CliError::usage(if full {
            format!(
                "--watch interval with --full (or stock firmware) must be at least {min_ms} ms (got {ms} ms) to avoid starving the 8051 main loop"
            )
        } else {
            format!(
                "--watch interval must be at least {min_ms} ms (got {ms} ms) to avoid starving the 8051 main loop"
            )
        }));
    }
    Ok(())
}

fn check_full_capture_guard(video_running: bool, force: bool) -> Result<bool, CliError> {
    if !video_running {
        return Ok(false);
    }
    if force {
        return Ok(true);
    }
    Err(CliError::usage(
        "refusing 'status --full' while video capture is active (heavy MMIO register reads can saturate the 8051 and drop frames, especially on V2); stop capture, use default 'ms213x status', or pass --force to override",
    ))
}

fn format_status_json<T: serde::Serialize>(value: &T, watch: bool) -> Result<String, CliError> {
    if watch {
        serde_json::to_string(value)
    } else {
        serde_json::to_string_pretty(value)
    }
    .map_err(|e| CliError::operational(format!("JSON serialization failed: {e}")))
}

fn run_full_loop(
    dev: &mut Device<HidTransport>,
    watch_ms: Option<u64>,
    json: bool,
) -> Result<(), CliError> {
    loop {
        let status = dev.read_status()?;
        if json {
            let formatted = format_status_json(&status, watch_ms.is_some())?;
            println!("{formatted}");
        } else {
            output::print_live_status(&status);
        }

        let Some(ms) = watch_ms else {
            break;
        };
        if !json {
            println!("---");
        }
        thread::sleep(Duration::from_millis(ms));
    }
    Ok(())
}

pub fn run(
    selector: &DeviceSelector,
    watch_ms: Option<u64>,
    full: bool,
    force: bool,
    json: bool,
) -> Result<(), CliError> {
    validate_watch_interval(watch_ms, full)?;

    let transport = HidTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;

    if full {
        match dev.read_telemetry_fast() {
            Ok(tm) => {
                if check_full_capture_guard(tm.video_running, force)? {
                    eprintln!(
                        "warning: running 'status --full' while video capture is active (--force); heavy MMIO register reads may drop frames on V2"
                    );
                }
            }
            Err(ChipError::Unsupported(_)) => {}
            Err(e) => return Err(e.into()),
        }
        return run_full_loop(&mut dev, watch_ms, json);
    }

    match dev.read_telemetry_fast() {
        Ok(mut tm) => loop {
            if json {
                let formatted = format_status_json(&tm, watch_ms.is_some())?;
                println!("{formatted}");
            } else {
                output::print_telemetry_fast(&tm);
            }

            let Some(ms) = watch_ms else {
                break;
            };
            if !json {
                println!("---");
            }
            thread::sleep(Duration::from_millis(ms));
            tm = dev.read_telemetry_fast()?;
        },
        Err(ChipError::Unsupported(_)) => {
            validate_watch_interval(watch_ms, true)?;
            if watch_ms.is_some() {
                eprintln!(
                    "note: open-firmware 0x1F20 telemetry mirror not present; falling back to full register polling (min {MIN_FULL_WATCH_MS} ms)"
                );
            }
            return run_full_loop(&mut dev, watch_ms, json);
        }
        Err(e) => return Err(e.into()),
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_json_pretty_prints_once_and_ndjson_for_watch() {
        let sample = serde_json::json!({"family": "v3", "model": "ms2131s"});

        let single = format_status_json(&sample, false).unwrap();
        assert!(
            single.contains('\n'),
            "non-watch --json should be pretty-printed"
        );

        let watch = format_status_json(&sample, true).unwrap();
        assert!(
            !watch.contains('\n'),
            "--watch --json must remain single-line NDJSON"
        );
    }

    #[test]
    fn status_watch_interval_bounds_for_default_and_full() {
        assert!(validate_watch_interval(None, false).is_ok());
        assert!(validate_watch_interval(None, true).is_ok());
        assert!(validate_watch_interval(Some(100), false).is_ok());
        assert!(validate_watch_interval(Some(200), true).is_ok());

        let def_err = validate_watch_interval(Some(50), false).unwrap_err();
        assert_eq!(def_err.code, 2);
        assert!(def_err.message.contains("100 ms"));

        let full_err = validate_watch_interval(Some(100), true).unwrap_err();
        assert_eq!(full_err.code, 2);
        assert!(full_err.message.contains("200 ms"));
    }

    #[test]
    fn status_full_guard_blocks_active_capture_unless_forced() {
        assert!(!check_full_capture_guard(false, false).unwrap());
        assert!(!check_full_capture_guard(false, true).unwrap());
        assert!(check_full_capture_guard(true, true).unwrap());

        let blocked = check_full_capture_guard(true, false).unwrap_err();
        assert_eq!(blocked.code, 2);
        assert!(blocked.message.contains("--full"));
        assert!(blocked.message.contains("--force"));
    }

    #[test]
    fn status_telemetry_json_pretty_once_and_ndjson_on_watch() {
        use ms213x_proto::regs::{
            TELEMETRY_MAGIC, TELEMETRY_VER, XRAM_TELEMETRY_LEN, decode_telemetry_mirror,
        };

        let mut buf = [0u8; XRAM_TELEMETRY_LEN];
        buf[0..2].copy_from_slice(&TELEMETRY_MAGIC);
        buf[2] = TELEMETRY_VER;
        buf[3] = 11;
        buf[4] = 0x0B;
        buf[5] = 4;
        buf[0x1C..0x20].copy_from_slice(&999u32.to_le_bytes());
        let tm = decode_telemetry_mirror(&buf).unwrap();

        let single = format_status_json(&tm, false).unwrap();
        assert!(single.contains('\n'));
        let parsed_single: ms213x_chip::TelemetryMirror = serde_json::from_str(&single).unwrap();
        assert_eq!(parsed_single, tm);

        let watch = format_status_json(&tm, true).unwrap();
        assert!(!watch.contains('\n'));
        let parsed_watch: ms213x_chip::TelemetryMirror = serde_json::from_str(&watch).unwrap();
        assert_eq!(parsed_watch, tm);
    }
}
