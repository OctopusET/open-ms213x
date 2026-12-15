// SPDX-License-Identifier: GPL-2.0-only

use std::thread;
use std::time::Duration;

use serde::Serialize;

use ms213xtool::chip::{ChipError, ChipInfo, Device, LiveStatus, TelemetrySnapshot};
use ms213xtool::hid::{DeviceSelector, Transport, UnifiedTransport};
use ms213xtool::proto::cfg::MscfSource;
use ms213xtool::proto::chip::ChipFamily;

use crate::{CliError, output};

pub const WATCH_DEFAULT_MS: u64 = 100;
pub const WATCH_MIN_MS: u64 = 20;
pub const WATCH_MAX_MS: u64 = 60_000;
pub const WATCH_WARN_OPEN_MS: u64 = 50;
pub const WATCH_WARN_STOCK_MS: u64 = 200;

#[derive(Debug, Clone, Serialize)]
pub struct StatusReport {
    pub mode: &'static str,
    pub info: ChipInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<TelemetrySnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub fn is_recovery_mode(info: &ChipInfo) -> bool {
    info.usb.is_hid_only
        || info
            .open_cfg
            .as_ref()
            .is_some_and(|c| c.cfg_source == MscfSource::Recovery)
}

pub fn watch_interval_error_message() -> String {
    format!(
        "--watch interval must be between {WATCH_MIN_MS} and {WATCH_MAX_MS} ms (default: {WATCH_DEFAULT_MS} ms)"
    )
}

pub fn validate_watch_interval(watch_ms: Option<u64>) -> Result<(), CliError> {
    let Some(ms) = watch_ms else {
        return Ok(());
    };
    if !(WATCH_MIN_MS..=WATCH_MAX_MS).contains(&ms) {
        return Err(CliError::usage(watch_interval_error_message()));
    }
    Ok(())
}

pub fn watch_interval_warning(watch_ms: Option<u64>, is_stock_fw: bool) -> Option<String> {
    let ms = watch_ms?;
    if is_stock_fw && ms < WATCH_WARN_STOCK_MS {
        Some(format!(
            "--watch {ms} ms on stock firmware uses heavy 0xB5 register polling that stalls the 8051 and can drop capture frames, recommend >= {WATCH_WARN_STOCK_MS} ms"
        ))
    } else if !is_stock_fw && ms < WATCH_WARN_OPEN_MS {
        Some(format!(
            "--watch {ms} ms on open firmware creates high USB HID polling load, recommend >= {WATCH_WARN_OPEN_MS} ms (default: {WATCH_DEFAULT_MS} ms)"
        ))
    } else {
        None
    }
}

fn check_full_capture_guard(video_running: bool, force: bool) -> Result<bool, CliError> {
    if !video_running {
        return Ok(false);
    }
    if force {
        return Ok(true);
    }
    Err(CliError::usage(
        "refusing 'status --full' while video capture is active (heavy MMIO register reads can saturate the 8051 and drop frames, especially on V2): stop capture, use default 'ms213xtool status', or pass --force to override",
    ))
}

fn format_status_json<T: Serialize>(value: &T, watch: bool) -> Result<String, CliError> {
    if watch {
        serde_json::to_string(value)
    } else {
        serde_json::to_string_pretty(value)
    }
    .map_err(|e| CliError::operational(format!("JSON serialization failed: {e}")))
}

pub fn collect_status_once<T: Transport>(
    dev: &mut Device<T>,
    full: bool,
    force: bool,
    allow_stock_full: bool,
) -> Result<StatusReport, CliError> {
    let info = dev.info().clone();

    if is_recovery_mode(&info) {
        return Ok(StatusReport {
            mode: "recovery",
            info,
            telemetry: None,
            live: None,
            note: Some(
                "device is in 345f:0001 recovery mode, live HDMI/UVC/UAC telemetry is unavailable"
                    .into(),
            ),
        });
    }

    let is_open = info.open_cfg.is_some();
    let mode = if is_open { "open" } else { "stock" };

    if full {
        match dev.read_telemetry_fast() {
            Ok(tm) => {
                if check_full_capture_guard(tm.video_running, force)? {
                    eprintln!(
                        "warning: running 'status --full' while video capture is active (--force), heavy MMIO register reads may drop frames on V2"
                    );
                }
            }
            Err(ChipError::Unsupported(_)) => {}
            Err(e) => return Err(e.into()),
        }
        return match dev.read_status() {
            Ok(live) => Ok(StatusReport {
                mode,
                info,
                telemetry: None,
                live: Some(live),
                note: None,
            }),
            Err(ChipError::Unsupported(msg)) => Ok(StatusReport {
                mode,
                info,
                telemetry: None,
                live: None,
                note: Some(msg.to_string()),
            }),
            Err(e) => Err(e.into()),
        };
    }

    if is_open {
        return match dev.read_telemetry_snapshot() {
            Ok(snap) => Ok(StatusReport {
                mode: "open",
                info,
                telemetry: Some(snap),
                live: None,
                note: None,
            }),
            Err(ChipError::Unsupported(_)) => {
                if allow_stock_full {
                    match dev.read_status() {
                        Ok(live) => Ok(StatusReport {
                            mode: "open",
                            info,
                            telemetry: None,
                            live: Some(live),
                            note: None,
                        }),
                        Err(ChipError::Unsupported(msg)) => Ok(StatusReport {
                            mode: "open",
                            info,
                            telemetry: None,
                            live: None,
                            note: Some(msg.to_string()),
                        }),
                        Err(e) => Err(e.into()),
                    }
                } else {
                    Ok(StatusReport {
                        mode: "open",
                        info,
                        telemetry: None,
                        live: None,
                        note: Some(
                            "open-firmware 0x1F20 telemetry mirror is not present, pass --full for raw hardware registers"
                                .into(),
                        ),
                    })
                }
            }
            Err(e) => Err(e.into()),
        };
    }

    if allow_stock_full {
        return match dev.read_status() {
            Ok(live) => Ok(StatusReport {
                mode: "stock",
                info,
                telemetry: None,
                live: Some(live),
                note: None,
            }),
            Err(ChipError::Unsupported(msg)) => Ok(StatusReport {
                mode: "stock",
                info,
                telemetry: None,
                live: None,
                note: Some(msg.to_string()),
            }),
            Err(e) => Err(e.into()),
        };
    }

    let note = if info.family == ChipFamily::V1 {
        "live telemetry is only supported on V2/V3 MS213x devices"
    } else {
        "stock firmware (no open-firmware telemetry mirror, pass --full for raw hardware registers)"
    };
    Ok(StatusReport {
        mode: "stock",
        info,
        telemetry: None,
        live: None,
        note: Some(note.into()),
    })
}

fn print_human_status(rep: &StatusReport, include_info: bool) {
    if include_info {
        output::print_chip_info(&rep.info);
    }
    if let Some(ref snap) = rep.telemetry {
        if include_info {
            println!();
        }
        output::print_telemetry_snapshot(snap);
    } else if let Some(ref live) = rep.live {
        if include_info {
            println!();
        }
        output::print_live_status(live);
    } else if let Some(ref note) = rep.note {
        println!("Mode:         {} ({note})", rep.mode);
    }
}

pub fn run(
    selector: &DeviceSelector,
    watch_ms: Option<u64>,
    full: bool,
    force: bool,
    json: bool,
) -> Result<(), CliError> {
    validate_watch_interval(watch_ms)?;

    let transport = UnifiedTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;

    let recovery = is_recovery_mode(dev.info());
    let is_stock_fw = dev.info().open_cfg.is_none();

    if !recovery && let Some(msg) = watch_interval_warning(watch_ms, is_stock_fw) {
        eprintln!("warning: {msg}");
    }

    let mut first = true;
    loop {
        let rep = collect_status_once(&mut dev, full, force, watch_ms.is_some())?;
        let has_live = rep.telemetry.is_some() || rep.live.is_some();

        if json {
            let formatted = format_status_json(&rep, watch_ms.is_some())?;
            println!("{formatted}");
        } else {
            print_human_status(&rep, first);
        }

        let Some(ms) = watch_ms else {
            break;
        };
        if !has_live {
            break;
        }
        if !json {
            println!("---");
        }
        first = false;
        thread::sleep(Duration::from_millis(ms));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213xtool::hid::{MockOpenCfg, MockTransport};
    use ms213xtool::proto::cfg::{CAP_HDMI_TX, CAP_S_SERIES, MscfBody, TARGET_MS2131S};
    use ms213xtool::proto::chip::ChipModel;
    use ms213xtool::proto::regs::{
        TELEMETRY_MAGIC, TELEMETRY_VER, XRAM_TELEMETRY_BASE, XRAM_TELEMETRY_LEN,
        decode_telemetry_mirror,
    };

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
    fn status_watch_interval_bounds_and_warnings() {
        assert!(validate_watch_interval(None).is_ok());
        assert!(validate_watch_interval(Some(20)).is_ok());
        assert!(validate_watch_interval(Some(100)).is_ok());
        assert!(validate_watch_interval(Some(60_000)).is_ok());

        for bad in [0, 1, 19, 60_001, 120_000] {
            let err = validate_watch_interval(Some(bad)).unwrap_err();
            assert_eq!(err.code, 2);
            assert_eq!(
                err.message,
                "--watch interval must be between 20 and 60000 ms (default: 100 ms)"
            );
        }

        assert!(watch_interval_warning(None, false).is_none());
        let open_warn = watch_interval_warning(Some(49), false).expect("open warn");
        assert!(open_warn.contains("open firmware"));
        assert!(open_warn.contains("HID polling"));
        assert!(watch_interval_warning(Some(50), false).is_none());
        assert!(watch_interval_warning(Some(100), false).is_none());

        assert!(watch_interval_warning(None, true).is_none());
        let stock_warn = watch_interval_warning(Some(100), true).expect("stock warn");
        assert!(stock_warn.contains("stock firmware"));
        assert!(stock_warn.contains("0xB5"));
        assert!(stock_warn.contains("200 ms"));
        assert!(watch_interval_warning(Some(199), true).is_some());
        assert!(watch_interval_warning(Some(200), true).is_none());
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
        let parsed_single: ms213xtool::chip::TelemetryMirror =
            serde_json::from_str(&single).unwrap();
        assert_eq!(parsed_single, tm);

        let watch = format_status_json(&tm, true).unwrap();
        assert!(!watch.contains('\n'));
        let parsed_watch: ms213xtool::chip::TelemetryMirror = serde_json::from_str(&watch).unwrap();
        assert_eq!(parsed_watch, tm);
    }

    #[test]
    fn status_works_cleanly_on_open_stock_and_recovery_modes() {
        // 1. Open firmware with telemetry mirror
        let cfg = MockOpenCfg::new(
            TARGET_MS2131S,
            CAP_HDMI_TX | CAP_S_SERIES,
            0,
            6,
            &MscfBody::default(),
        );
        let mut tm_buf = [0u8; XRAM_TELEMETRY_LEN];
        tm_buf[0..2].copy_from_slice(&TELEMETRY_MAGIC);
        tm_buf[2] = TELEMETRY_VER;
        tm_buf[3] = 5;
        tm_buf[4] = 0x03;
        tm_buf[5] = 4;
        let open_tr = MockTransport::for_model(ChipModel::Ms2131s)
            .with_open_cfg(cfg)
            .with_xdata_slice(XRAM_TELEMETRY_BASE, &tm_buf);
        let mut open_dev = Device::probe(open_tr).unwrap();
        let open_rep = collect_status_once(&mut open_dev, false, false, false).unwrap();
        assert_eq!(open_rep.mode, "open");
        assert_eq!(open_rep.info.model, ChipModel::Ms2131s);
        assert!(open_rep.telemetry.is_some());
        assert!(open_rep.live.is_none());
        assert!(open_rep.note.is_none());
        let open_json: serde_json::Value =
            serde_json::from_str(&format_status_json(&open_rep, false).unwrap()).unwrap();
        assert_eq!(open_json["mode"], "open");
        assert_eq!(open_json["info"]["model"], "ms2131s");
        assert_eq!(open_json["telemetry"]["signal_present"], true);

        // Open firmware with --full
        let open_full = collect_status_once(&mut open_dev, true, false, false).unwrap();
        assert_eq!(open_full.mode, "open");
        assert!(open_full.live.is_some());
        assert!(open_full.telemetry.is_none());

        // 2. Stock firmware (V3): static info cleanly without failing or heavy MMIO reads
        let mut stock_dev = Device::probe(MockTransport::for_model(ChipModel::Ms2131s)).unwrap();
        let stock_rep = collect_status_once(&mut stock_dev, false, false, false).unwrap();
        assert_eq!(stock_rep.mode, "stock");
        assert_eq!(stock_rep.info.model, ChipModel::Ms2131s);
        assert!(stock_rep.telemetry.is_none());
        assert!(stock_rep.live.is_none());
        assert!(stock_rep.note.is_some());
        let stock_json: serde_json::Value =
            serde_json::from_str(&format_status_json(&stock_rep, false).unwrap()).unwrap();
        assert_eq!(stock_json["mode"], "stock");
        assert_eq!(stock_json["info"]["model"], "ms2131s");

        // Stock firmware with --full reads live status registers
        let stock_full = collect_status_once(&mut stock_dev, true, false, false).unwrap();
        assert_eq!(stock_full.mode, "stock");
        assert!(stock_full.live.is_some());

        // 3. Recovery mode (345f:0001, both open and stock): returns static info cleanly with exit 0 and valid JSON
        use ms213xtool::proto::wire::Framing;
        let rec_cfg = MockOpenCfg::new(
            TARGET_MS2131S,
            CAP_HDMI_TX | CAP_S_SERIES,
            0,
            6,
            &MscfBody::default(),
        )
        .with_recovery(true);
        let rec_tr = MockTransport::new(0x345F, 0x0001, ChipFamily::V3, Framing::NumberedReport1)
            .with_open_cfg(rec_cfg);
        let mut rec_dev = Device::probe(rec_tr).unwrap();
        let rec_rep = collect_status_once(&mut rec_dev, false, false, false).unwrap();
        assert_eq!(rec_rep.mode, "recovery");
        assert!(rec_rep.telemetry.is_none());
        assert!(rec_rep.live.is_none());
        assert!(rec_rep.note.as_deref().unwrap().contains("345f:0001"));
        let rec_json: serde_json::Value =
            serde_json::from_str(&format_status_json(&rec_rep, false).unwrap()).unwrap();
        assert_eq!(rec_json["mode"], "recovery");
        assert_eq!(rec_json["info"]["usb"]["pid"], 0x0001);

        // Recovery mode even with --full degrades cleanly instead of failing
        let rec_full = collect_status_once(&mut rec_dev, true, false, false).unwrap();
        assert_eq!(rec_full.mode, "recovery");
        assert!(rec_full.live.is_none());

        // Stock recovery (345f:0001, no open_cfg)
        let stock_rec_tr =
            MockTransport::new(0x345F, 0x0001, ChipFamily::V3, Framing::NumberedReport1);
        let mut stock_rec_dev = Device::probe(stock_rec_tr).unwrap();
        let stock_rec_rep = collect_status_once(&mut stock_rec_dev, false, false, false).unwrap();
        assert_eq!(stock_rec_rep.mode, "recovery");
        assert_eq!(stock_rec_rep.info.usb.pid, 0x0001);

        // V1 (MS2109) stock: degrades cleanly with exit 0 even with --full
        let mut v1_dev = Device::probe(MockTransport::for_model(ChipModel::Ms2109)).unwrap();
        let v1_rep = collect_status_once(&mut v1_dev, false, false, false).unwrap();
        assert_eq!(v1_rep.mode, "stock");
        assert_eq!(v1_rep.info.family, ChipFamily::V1);
        let v1_full = collect_status_once(&mut v1_dev, true, false, false).unwrap();
        assert_eq!(v1_full.mode, "stock");
        assert!(v1_full.live.is_none());
    }
}
