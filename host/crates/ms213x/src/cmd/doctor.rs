// SPDX-License-Identifier: GPL-2.0-only

//! One-shot strictly read-only hardware and host environment diagnostic (`ms213x doctor`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use ms213x_chip::{ChipError, Device, EdidReadResult};
use ms213x_hid::{
    DeviceInfo, DeviceSelector, Transport, UnifiedTransport, enumerate_devices_filtered,
};

use crate::{CliError, output};

const UDEV_HINT: &str = "install udev/71-macrosilicon-ms213x.rules, run 'sudo udevadm control --reload-rules && sudo udevadm trigger', and re-plug the device";

/// Severity of an individual diagnostic check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
}

impl CheckStatus {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Ok => "[OK]",
            Self::Warn => "[WARN]",
            Self::Fail => "[FAIL]",
        }
    }

    pub const fn combine(self, other: Self) -> Self {
        match (self, other) {
            (Self::Fail, _) | (_, Self::Fail) => Self::Fail,
            (Self::Warn, _) | (_, Self::Warn) => Self::Warn,
            (Self::Ok, Self::Ok) => Self::Ok,
        }
    }
}

/// One diagnostic check result line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorCheck {
    pub name: String,
    pub status: CheckStatus,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl DoctorCheck {
    pub fn ok(name: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Ok,
            summary: summary.into(),
            detail: None,
        }
    }

    pub fn warn(
        name: impl Into<String>,
        summary: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Warn,
            summary: summary.into(),
            detail,
        }
    }

    pub fn fail(
        name: impl Into<String>,
        summary: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Fail,
            summary: summary.into(),
            detail,
        }
    }
}

/// Read-only Linux sysfs USB metadata for one attached device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SysfsUsbDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usb_port: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_mbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alsa_devices: Vec<String>,
}

/// Diagnostic report for a single matched MacroSilicon device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceDoctorReport {
    pub path: String,
    pub vid_pid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usb_port: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usb_speed_mbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alsa_devices: Vec<String>,
    pub checks: Vec<DoctorCheck>,
}

/// Top-level diagnostic report emitted by `ms213x doctor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub overall: CheckStatus,
    pub device_count: usize,
    pub ok_count: usize,
    pub warn_count: usize,
    pub fail_count: usize,
    pub devices: Vec<DeviceDoctorReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub global_checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    pub fn from_parts(devices: Vec<DeviceDoctorReport>, global_checks: Vec<DoctorCheck>) -> Self {
        let mut overall = CheckStatus::Ok;
        let mut ok_count = 0usize;
        let mut warn_count = 0usize;
        let mut fail_count = 0usize;

        for chk in global_checks
            .iter()
            .chain(devices.iter().flat_map(|d| d.checks.iter()))
        {
            overall = overall.combine(chk.status);
            match chk.status {
                CheckStatus::Ok => ok_count += 1,
                CheckStatus::Warn => warn_count += 1,
                CheckStatus::Fail => fail_count += 1,
            }
        }

        Self {
            overall,
            device_count: devices.len(),
            ok_count,
            warn_count,
            fail_count,
            devices,
            global_checks,
        }
    }
}

/// Classify a USB link speed reported by sysfs (in Mbps).
pub fn evaluate_usb_speed(speed_mbps: Option<u32>) -> Option<DoctorCheck> {
    let mbps = speed_mbps?;
    if mbps >= 5000 {
        Some(DoctorCheck::ok(
            "usb_speed",
            format!("{mbps} Mbps (USB 3.x SuperSpeed)"),
        ))
    } else if mbps >= 480 {
        Some(DoctorCheck::warn(
            "usb_speed",
            format!("{mbps} Mbps (USB 2.0 High-Speed fallback)"),
            Some(
                "connect via a USB 3.0+ SuperSpeed cable and port for full 1080p60 uncompressed YUY2/NV12 bandwidth"
                    .to_string(),
            ),
        ))
    } else {
        Some(DoctorCheck::fail(
            "usb_speed",
            format!("{mbps} Mbps (USB 1.1 Full-Speed)"),
            Some(
                "USB 1.1 link speed cannot sustain UVC video capture and is rejected on S-series devices"
                    .to_string(),
            ),
        ))
    }
}

/// Classify a transport open or descriptor error into a `permissions` check with udev guidance.
pub fn evaluate_access_error(path: &str, err_msg: &str) -> DoctorCheck {
    let lower = err_msg.to_ascii_lowercase();
    let is_perm = lower.contains("permission denied")
        || lower.contains("eacces")
        || lower.contains("eperm")
        || lower.contains("access denied");
    if is_perm {
        DoctorCheck::fail(
            "permissions",
            format!("permission denied accessing {path}"),
            Some(UDEV_HINT.to_string()),
        )
    } else {
        DoctorCheck::fail(
            "permissions",
            format!("unable to open {path}: {err_msg}"),
            Some(UDEV_HINT.to_string()),
        )
    }
}

/// Evaluate mapped Linux V4L2 and ALSA capture nodes for one device.
pub fn evaluate_media_nodes(
    is_hid_only: bool,
    sysfs: Option<&SysfsUsbDetails>,
) -> Option<DoctorCheck> {
    let sysfs = sysfs?;
    if is_hid_only {
        return Some(DoctorCheck::ok(
            "media_nodes",
            "HID-only recovery mode (no V4L2/ALSA capture interfaces expected)",
        ));
    }

    let v4l2_str = if sysfs.video_nodes.is_empty() {
        "none".to_string()
    } else {
        sysfs.video_nodes.join(", ")
    };
    let alsa_str = if sysfs.alsa_devices.is_empty() {
        "none".to_string()
    } else {
        sysfs.alsa_devices.join(", ")
    };

    if !sysfs.video_nodes.is_empty() && !sysfs.alsa_devices.is_empty() {
        Some(DoctorCheck::ok(
            "media_nodes",
            format!("V4L2=[{v4l2_str}] ALSA=[{alsa_str}]"),
        ))
    } else if !sysfs.video_nodes.is_empty() || !sysfs.alsa_devices.is_empty() {
        Some(DoctorCheck::warn(
            "media_nodes",
            format!("V4L2=[{v4l2_str}] ALSA=[{alsa_str}]"),
            Some(
                "expected both V4L2 video and ALSA audio capture nodes for normal UVC/UAC mode"
                    .to_string(),
            ),
        ))
    } else {
        Some(DoctorCheck::warn(
            "media_nodes",
            "no mapped V4L2 /dev/video* or ALSA capture nodes found in sysfs",
            Some("verify uvcvideo and snd-usb-audio kernel drivers are loaded".to_string()),
        ))
    }
}

fn natural_video_key(path: &str) -> (u32, &str) {
    let num = path
        .rsplit('/')
        .next()
        .and_then(|name| name.strip_prefix("video"))
        .and_then(|digits| digits.parse::<u32>().ok())
        .unwrap_or(u32::MAX);
    (num, path)
}

fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn find_usb_dev_dir(
    sysfs_usb_devices: &Path,
    usb_port: Option<&str>,
    busnum: Option<u8>,
    devnum: Option<u8>,
) -> Option<(String, PathBuf)> {
    if let Some(port) = usb_port
        && !port.is_empty()
    {
        let candidate = sysfs_usb_devices.join(port);
        if candidate.is_dir() {
            return Some((port.to_string(), candidate));
        }
    }

    let (want_bus, want_dev) = (busnum?, devnum?);
    let entries = std::fs::read_dir(sysfs_usb_devices).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(':') {
            continue;
        }
        let b = read_trimmed(&path.join("busnum")).and_then(|s| s.parse::<u8>().ok());
        let d = read_trimmed(&path.join("devnum")).and_then(|s| s.parse::<u8>().ok());
        if b == Some(want_bus) && d == Some(want_dev) {
            return Some((name, path));
        }
    }
    None
}

/// Strictly read-only sysfs walk under `<sysfs_usb_devices>` (usually `/sys/bus/usb/devices`).
pub fn read_sysfs_usb_details_from(
    sysfs_usb_devices: &Path,
    usb_port: Option<&str>,
    busnum: Option<u8>,
    devnum: Option<u8>,
) -> Option<SysfsUsbDetails> {
    let (resolved_port, dev_dir) = find_usb_dev_dir(sysfs_usb_devices, usb_port, busnum, devnum)?;

    let speed_mbps = read_trimmed(&dev_dir.join("speed"))
        .and_then(|s| s.parse::<f64>().ok())
        .map(|v| v.round() as u32);

    let mut video_nodes = Vec::new();
    let mut alsa_devices = Vec::new();
    let iface_prefix = format!("{resolved_port}:");

    if let Ok(entries) = std::fs::read_dir(&dev_dir) {
        for entry in entries.flatten() {
            let iface_name = entry.file_name().to_string_lossy().into_owned();
            if !iface_name.starts_with(&iface_prefix) {
                continue;
            }
            let iface_dir = entry.path();

            let v4l_dir = iface_dir.join("video4linux");
            if let Ok(v_entries) = std::fs::read_dir(&v4l_dir) {
                for ventry in v_entries.flatten() {
                    let vname = ventry.file_name().to_string_lossy().into_owned();
                    if vname.starts_with("video") {
                        video_nodes.push(format!("/dev/{vname}"));
                    }
                }
            }

            let sound_dir = iface_dir.join("sound");
            if let Ok(s_entries) = std::fs::read_dir(&sound_dir) {
                for sentry in s_entries.flatten() {
                    let sname = sentry.file_name().to_string_lossy().into_owned();
                    let Some(card_str) = sname.strip_prefix("card") else {
                        continue;
                    };
                    let Ok(card_num) = card_str.parse::<u32>() else {
                        continue;
                    };
                    let card_dir = sentry.path();
                    let mut found_capture = false;
                    if let Ok(c_entries) = std::fs::read_dir(&card_dir) {
                        for centry in c_entries.flatten() {
                            let cname = centry.file_name().to_string_lossy().into_owned();
                            let prefix = format!("pcmC{card_num}D");
                            if let Some(rest) = cname.strip_prefix(&prefix)
                                && let Some(dev_str) = rest.strip_suffix('c')
                                && let Ok(dev_num) = dev_str.parse::<u32>()
                            {
                                alsa_devices.push(format!("hw:{card_num},{dev_num}"));
                                found_capture = true;
                            }
                        }
                    }
                    if !found_capture {
                        alsa_devices.push(format!("hw:{card_num},0"));
                    }
                }
            }
        }
    }

    video_nodes.sort_by(|a, b| natural_video_key(a).cmp(&natural_video_key(b)));
    video_nodes.dedup();
    alsa_devices.sort();
    alsa_devices.dedup();

    Some(SysfsUsbDetails {
        usb_port: Some(resolved_port),
        speed_mbps,
        video_nodes,
        alsa_devices,
    })
}

#[cfg(target_os = "linux")]
fn read_sysfs_usb_details(info: &DeviceInfo) -> Option<SysfsUsbDetails> {
    read_sysfs_usb_details_from(
        Path::new("/sys/bus/usb/devices"),
        info.usb_port.as_deref(),
        info.busnum,
        info.devnum,
    )
}

#[cfg(not(target_os = "linux"))]
fn read_sysfs_usb_details(_info: &DeviceInfo) -> Option<SysfsUsbDetails> {
    None
}

/// Run all strictly read-only checks against an already-probed `Device<T>`.
pub fn diagnose_probed_device<T: Transport>(
    dev: &mut Device<T>,
    sysfs: Option<&SysfsUsbDetails>,
) -> DeviceDoctorReport {
    let info = dev.info().clone();
    let vid_pid = format!("{:04x}:{:04x}", info.usb.vid, info.usb.pid);
    let usb_port = info
        .usb
        .usb_port
        .clone()
        .or_else(|| sysfs.and_then(|s| s.usb_port.clone()));
    let usb_speed_mbps = sysfs.and_then(|s| s.speed_mbps);

    let mut checks = Vec::new();

    if let Some(speed_chk) = evaluate_usb_speed(usb_speed_mbps) {
        checks.push(speed_chk);
    }

    checks.push(DoctorCheck::ok(
        "permissions",
        format!("{} accessible ({})", info.usb.path, info.usb.transport_kind),
    ));

    let id_summary = format!(
        "{} (family {}, silicon {}, VID:PID {vid_pid} {})",
        info.model,
        info.family,
        info.chip_id.primary_hex(),
        if info.pid_agrees {
            "agrees"
        } else {
            "mismatch"
        }
    );
    if info.pid_agrees {
        checks.push(DoctorCheck::ok("silicon_id", id_summary));
    } else {
        checks.push(DoctorCheck::warn(
            "silicon_id",
            id_summary,
            Some("USB VID:PID does not match probed silicon family/model".to_string()),
        ));
    }

    let (firmware_kind, firmware_version) = if let Some(ref cfg) = info.open_cfg {
        let ver = match info.open_cfg2 {
            Some(cfg2) => format!("{}.{}.{}", cfg.fw_major, cfg.fw_minor, cfg2.fw_patch),
            None => format!("{}.{}", cfg.fw_major, cfg.fw_minor),
        };
        let cold_reset = info.supports_cold_reset();
        let caps2_str = match info.open_cfg2 {
            Some(cfg2) => format!(", caps2=[{}]", cfg2.caps2),
            None => String::new(),
        };
        checks.push(DoctorCheck::ok(
            "firmware",
            format!(
                "open firmware v{ver} (target={}, source={}, caps=[{}]{caps2_str}, cold_reset={cold_reset})",
                cfg.target, cfg.cfg_source, cfg.caps
            ),
        ));
        (Some("open".to_string()), Some(ver))
    } else {
        let build = info
            .info_block
            .as_ref()
            .and_then(|ib| ib.fw_build_date.as_deref())
            .unwrap_or("unknown");
        checks.push(DoctorCheck::warn(
            "firmware",
            format!("stock firmware (build={build})"),
            Some(
                "open-firmware features (0xA0 config, runtime EDID, fast 0x1F20 telemetry, cold_reset) are unavailable on stock firmware"
                    .to_string(),
            ),
        ));
        (Some("stock".to_string()), Some(build.to_string()))
    };

    // SPI / mirrored header sanity check.
    match info.info_block.as_ref() {
        Some(ib) => match ib.mirrored_header.as_ref() {
            Some(hdr) if hdr.magic == [0x3C, 0xC3] || hdr.magic == [0xA5, 0x5A] => {
                checks.push(DoctorCheck::ok(
                    "spi_header",
                    format!(
                        "mirrored header valid (magic={:02X} {:02X}, code_len=0x{:04X}, stamp={})",
                        hdr.magic[0], hdr.magic[1], hdr.code_len_field, hdr.build_stamp
                    ),
                ));
            }
            Some(hdr) => {
                checks.push(DoctorCheck::warn(
                    "spi_header",
                    format!(
                        "unexpected mirrored header magic {:02X} {:02X}",
                        hdr.magic[0], hdr.magic[1]
                    ),
                    None,
                ));
            }
            None => {
                checks.push(DoctorCheck::warn(
                    "spi_header",
                    format!(
                        "info block present (mark=0x{:02X}) without mirrored SPI header",
                        ib.fwdate_mark
                    ),
                    None,
                ));
            }
        },
        None => {
            checks.push(DoctorCheck::warn(
                "spi_header",
                "SPI/info block metadata unavailable",
                None,
            ));
        }
    }

    // Fast telemetry mirror (preferred on open firmware; zero heavy MMIO reads).
    let fast_tm = match dev.read_telemetry_fast() {
        Ok(tm) => Some(tm),
        Err(ChipError::Unsupported(_)) => None,
        Err(_) => None,
    };

    // EDID sanity check.
    let runtime_override_str = match fast_tm {
        Some(tm) => tm.edid_override.to_string(),
        None => "n/a".to_string(),
    };
    match dev.read_edid() {
        Ok(EdidReadResult::Found {
            source, summary, ..
        }) => {
            let pref = summary.preferred_timing.map_or_else(
                || "none".to_string(),
                |d| {
                    format!(
                        "{}x{}{}{:.2}Hz",
                        d.h_active,
                        d.v_active,
                        if d.interlaced { "i@" } else { "p@" },
                        d.refresh_hz
                    )
                },
            );
            if summary.checksums_valid {
                checks.push(DoctorCheck::ok(
                    "edid",
                    format!(
                        "source={source}, runtime_override={runtime_override_str}, mfg={}, preferred={pref}, checksums=OK",
                        summary.manufacturer
                    ),
                ));
            } else {
                checks.push(DoctorCheck::fail(
                    "edid",
                    format!(
                        "source={source}, runtime_override={runtime_override_str}, checksums=BAD"
                    ),
                    Some("active EDID failed block checksum verification".to_string()),
                ));
            }
        }
        Ok(EdidReadResult::Unavailable { reason, .. }) => {
            checks.push(DoctorCheck::warn(
                "edid",
                format!("EDID unavailable ({reason})"),
                None,
            ));
        }
        Err(e) => {
            checks.push(DoctorCheck::warn(
                "edid",
                format!("EDID probe skipped ({e})"),
                None,
            ));
        }
    }

    // HDMI RX lock state check.
    if info.usb.is_hid_only {
        checks.push(DoctorCheck::ok(
            "hdmi_rx",
            "skipped in HID-only recovery mode",
        ));
    } else if let Some(tm) = fast_tm {
        if tm.signal_present {
            let mode = if tm.hdmi_flag { "HDMI" } else { "DVI" };
            checks.push(DoctorCheck::ok(
                "hdmi_rx",
                format!(
                    "locked {}x{}{} @ {:.2} Hz (mode={mode}, VIC={}, out={}x{}@{})",
                    tm.in_hactive,
                    tm.in_vactive,
                    if tm.interlaced { "i" } else { "p" },
                    f64::from(tm.in_vfreq_x100) / 100.0,
                    tm.vic,
                    tm.out_hactive,
                    tm.out_vactive,
                    tm.stream_fps
                ),
            ));
        } else {
            checks.push(DoctorCheck::warn(
                "hdmi_rx",
                format!("no HDMI signal locked (rx_state={})", tm.rx_state),
                Some("connect an active HDMI source to verify video lock".to_string()),
            ));
        }
    } else {
        match dev.read_status() {
            Ok(st) => {
                if st.hdmi_rx.timing_locked {
                    let mode = if st.hdmi_rx.dvi_mode { "DVI" } else { "HDMI" };
                    let timing_desc = st.hdmi_rx.timing.map_or_else(
                        || "locked".to_string(),
                        |t| {
                            format!(
                                "locked {}x{}{} @ {:.2} Hz",
                                t.h_active,
                                t.v_active,
                                if t.interlaced { "i" } else { "p" },
                                t.v_freq_mhz as f64 / 1000.0
                            )
                        },
                    );
                    checks.push(DoctorCheck::ok(
                        "hdmi_rx",
                        format!("{timing_desc} (mode={mode})"),
                    ));
                } else {
                    let cable = st
                        .hdmi_rx
                        .source_detected
                        .map_or("unknown", |b| if b { "connected" } else { "none" });
                    checks.push(DoctorCheck::warn(
                        "hdmi_rx",
                        format!("no HDMI signal locked (cable={cable})"),
                        Some("connect an active HDMI source to verify video lock".to_string()),
                    ));
                }
            }
            Err(e) => {
                checks.push(DoctorCheck::warn(
                    "hdmi_rx",
                    format!("HDMI RX status unavailable ({e})"),
                    None,
                ));
            }
        }
    }

    if let Some(media_chk) = evaluate_media_nodes(info.usb.is_hid_only, sysfs) {
        checks.push(media_chk);
    }

    DeviceDoctorReport {
        path: info.usb.path,
        vid_pid,
        usb_port,
        usb_speed_mbps,
        model: Some(info.model.as_str().to_string()),
        firmware_kind,
        firmware_version,
        video_nodes: sysfs.map(|s| s.video_nodes.clone()).unwrap_or_default(),
        alsa_devices: sysfs.map(|s| s.alsa_devices.clone()).unwrap_or_default(),
        checks,
    }
}

/// Build a diagnostic report entry for a device whose HID/USB transport failed to open or probe.
pub fn diagnose_inaccessible_device(
    info: &DeviceInfo,
    sysfs: Option<&SysfsUsbDetails>,
    err_msg: &str,
) -> DeviceDoctorReport {
    let vid_pid = format!("{:04x}:{:04x}", info.vid, info.pid);
    let usb_port = info
        .usb_port
        .clone()
        .or_else(|| sysfs.and_then(|s| s.usb_port.clone()));
    let usb_speed_mbps = sysfs.and_then(|s| s.speed_mbps);

    let mut checks = Vec::new();
    if let Some(speed_chk) = evaluate_usb_speed(usb_speed_mbps) {
        checks.push(speed_chk);
    }
    checks.push(evaluate_access_error(&info.path, err_msg));
    if let Some(media_chk) = evaluate_media_nodes(info.is_hid_only, sysfs) {
        checks.push(media_chk);
    }

    DeviceDoctorReport {
        path: info.path.clone(),
        vid_pid,
        usb_port,
        usb_speed_mbps,
        model: info.model_guess.map(|m| m.as_str().to_string()),
        firmware_kind: None,
        firmware_version: None,
        video_nodes: sysfs.map(|s| s.video_nodes.clone()).unwrap_or_default(),
        alsa_devices: sysfs.map(|s| s.alsa_devices.clone()).unwrap_or_default(),
        checks,
    }
}

pub fn format_doctor_report(report: &DoctorReport) -> String {
    let mut out = String::new();
    for chk in &report.global_checks {
        let _ = writeln!(
            out,
            "{:<6} {:<12} {}",
            chk.status.tag(),
            chk.name,
            chk.summary
        );
        if let Some(ref detail) = chk.detail {
            let _ = writeln!(out, "       hint: {detail}");
        }
    }
    for (idx, dev) in report.devices.iter().enumerate() {
        let port = dev.usb_port.as_deref().unwrap_or("-");
        let _ = writeln!(
            out,
            "Device [{idx}]: {} (port {port}, path {})",
            dev.vid_pid, dev.path
        );
        for chk in &dev.checks {
            let _ = writeln!(
                out,
                "  {:<6} {:<12} {}",
                chk.status.tag(),
                chk.name,
                chk.summary
            );
            if let Some(ref detail) = chk.detail {
                let _ = writeln!(out, "         hint: {detail}");
            }
        }
    }
    let _ = writeln!(
        out,
        "Summary: {} device(s), {} OK, {} WARN, {} FAIL",
        report.device_count, report.ok_count, report.warn_count, report.fail_count
    );
    out
}

pub fn run(selector: &DeviceSelector, json: bool) -> Result<u8, CliError> {
    let devices = enumerate_devices_filtered(selector)?;

    let report = if devices.is_empty() {
        DoctorReport::from_parts(
            Vec::new(),
            vec![DoctorCheck::fail(
                "devices",
                "no matching MacroSilicon MS213x HID/USB device found",
                Some(format!("verify USB cable/port connection and {UDEV_HINT}")),
            )],
        )
    } else {
        let mut dev_reports = Vec::with_capacity(devices.len());
        for info in &devices {
            let sysfs = read_sysfs_usb_details(info);
            let single_sel = DeviceSelector {
                path: Some(info.path.clone()),
                ..Default::default()
            };
            let rep = match UnifiedTransport::open(&single_sel) {
                Ok(transport) => match Device::probe(transport) {
                    Ok(mut dev) => diagnose_probed_device(&mut dev, sysfs.as_ref()),
                    Err(e) => diagnose_inaccessible_device(info, sysfs.as_ref(), &e.to_string()),
                },
                Err(e) => diagnose_inaccessible_device(info, sysfs.as_ref(), &e.to_string()),
            };
            dev_reports.push(rep);
        }
        DoctorReport::from_parts(dev_reports, Vec::new())
    };

    if json {
        output::print_json(&report)?;
    } else {
        print!("{}", format_doctor_report(&report));
    }

    if report.device_count == 0 {
        Ok(3)
    } else if report.overall == CheckStatus::Fail {
        Ok(1)
    } else {
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213x_hid::{MockOpenCfg, MockTransport, TransportKind};
    use ms213x_proto::cfg::{MscfBody, TARGET_MS2131S};
    use ms213x_proto::chip::{ChipFamily, ChipModel};
    use ms213x_proto::edid_presets::EDID_1080P60_2CH;
    use ms213x_proto::regs::{
        TELEMETRY_MAGIC, TELEMETRY_VER, XRAM_TELEMETRY_BASE, XRAM_TELEMETRY_LEN,
    };

    #[test]
    fn evaluate_usb_speed_classifies_ss_hs_and_fs() {
        assert!(evaluate_usb_speed(None).is_none());

        let ss = evaluate_usb_speed(Some(5000)).unwrap();
        assert_eq!(ss.status, CheckStatus::Ok);
        assert!(ss.summary.contains("5000 Mbps"));

        let hs = evaluate_usb_speed(Some(480)).unwrap();
        assert_eq!(hs.status, CheckStatus::Warn);
        assert!(hs.summary.contains("480 Mbps"));
        assert!(hs.detail.as_deref().unwrap().contains("USB 3.0"));

        let fs = evaluate_usb_speed(Some(12)).unwrap();
        assert_eq!(fs.status, CheckStatus::Fail);
        assert!(fs.summary.contains("12 Mbps"));
    }

    #[test]
    fn evaluate_access_error_provides_udev_guidance_for_permission_denied() {
        let perm = evaluate_access_error("/dev/hidraw3", "Permission denied (os error 13)");
        assert_eq!(perm.status, CheckStatus::Fail);
        assert!(perm.summary.contains("permission denied"));
        assert!(perm.summary.contains("/dev/hidraw3"));
        assert!(
            perm.detail
                .as_deref()
                .unwrap()
                .contains("71-macrosilicon-ms213x.rules")
        );
    }

    #[test]
    fn diagnose_open_firmware_device_reports_ok_and_json_roundtrip() {
        let cfg = MockOpenCfg::new(TARGET_MS2131S, 0x21, 0, 5, &MscfBody::default());

        let mut tm_buf = [0u8; XRAM_TELEMETRY_LEN];
        tm_buf[0..2].copy_from_slice(&TELEMETRY_MAGIC);
        tm_buf[2] = TELEMETRY_VER;
        tm_buf[3] = 7; // seq
        tm_buf[4] = 0x03; // signal_present + hdmi_flag
        tm_buf[5] = 4; // locked
        tm_buf[6..8].copy_from_slice(&1920u16.to_le_bytes());
        tm_buf[8..10].copy_from_slice(&1080u16.to_le_bytes());
        tm_buf[10..12].copy_from_slice(&6000u16.to_le_bytes());
        tm_buf[0x10] = 16; // VIC 16
        tm_buf[0x12..0x14].copy_from_slice(&1920u16.to_le_bytes());
        tm_buf[0x14..0x16].copy_from_slice(&1080u16.to_le_bytes());
        tm_buf[0x16] = 60;

        let transport = MockTransport::for_model(ChipModel::Ms2131s)
            .with_open_cfg(cfg)
            .with_xdata_slice(XRAM_TELEMETRY_BASE, &tm_buf)
            .with_xdata_slice(0x2000, &EDID_1080P60_2CH);

        let mut dev = Device::probe(transport).unwrap();
        let sysfs = SysfsUsbDetails {
            usb_port: Some("8-1.3".to_string()),
            speed_mbps: Some(5000),
            video_nodes: vec!["/dev/video0".to_string(), "/dev/video1".to_string()],
            alsa_devices: vec!["hw:3,0".to_string()],
        };

        let dev_rep = diagnose_probed_device(&mut dev, Some(&sysfs));
        assert_eq!(dev_rep.model.as_deref(), Some("MS2131S"));
        assert_eq!(dev_rep.firmware_kind.as_deref(), Some("open"));
        assert_eq!(dev_rep.firmware_version.as_deref(), Some("0.5"));
        assert_eq!(dev_rep.usb_speed_mbps, Some(5000));
        assert_eq!(dev_rep.video_nodes, vec!["/dev/video0", "/dev/video1"]);
        assert_eq!(dev_rep.alsa_devices, vec!["hw:3,0"]);

        let fw_chk = dev_rep
            .checks
            .iter()
            .find(|c| c.name == "firmware")
            .unwrap();
        assert_eq!(fw_chk.status, CheckStatus::Ok);
        assert!(fw_chk.summary.contains("open firmware v0.5"));
        assert!(fw_chk.summary.contains("cold_reset="));

        let edid_chk = dev_rep.checks.iter().find(|c| c.name == "edid").unwrap();
        assert_eq!(edid_chk.status, CheckStatus::Ok);
        assert!(edid_chk.summary.contains("runtime_override=false"));
        assert!(edid_chk.summary.contains("checksums=OK"));

        let rx_chk = dev_rep.checks.iter().find(|c| c.name == "hdmi_rx").unwrap();
        assert_eq!(rx_chk.status, CheckStatus::Ok);
        assert!(rx_chk.summary.contains("1920x1080p @ 60.00 Hz"));

        let report = DoctorReport::from_parts(vec![dev_rep], Vec::new());
        assert_eq!(report.device_count, 1);
        assert_eq!(report.fail_count, 0);

        let formatted = format_doctor_report(&report);
        assert!(formatted.contains("[OK]"));
        assert!(formatted.contains("usb_speed"));
        assert!(formatted.contains("media_nodes"));
        assert!(formatted.contains("Summary: 1 device(s)"));

        let json_str = serde_json::to_string(&report).unwrap();
        let roundtrip: DoctorReport = serde_json::from_str(&json_str).unwrap();
        assert_eq!(roundtrip, report);
    }

    #[test]
    fn diagnose_stock_device_warns_on_stock_firmware_and_hs_speed() {
        let mut dev = Device::probe(MockTransport::for_model(ChipModel::Ms2131s)).unwrap();
        let sysfs = SysfsUsbDetails {
            usb_port: Some("1-2.1".to_string()),
            speed_mbps: Some(480),
            video_nodes: vec!["/dev/video2".to_string()],
            alsa_devices: Vec::new(),
        };

        let dev_rep = diagnose_probed_device(&mut dev, Some(&sysfs));
        assert_eq!(dev_rep.firmware_kind.as_deref(), Some("stock"));

        let speed_chk = dev_rep
            .checks
            .iter()
            .find(|c| c.name == "usb_speed")
            .unwrap();
        assert_eq!(speed_chk.status, CheckStatus::Warn);

        let fw_chk = dev_rep
            .checks
            .iter()
            .find(|c| c.name == "firmware")
            .unwrap();
        assert_eq!(fw_chk.status, CheckStatus::Warn);
        assert!(fw_chk.summary.contains("stock firmware"));

        let media_chk = dev_rep
            .checks
            .iter()
            .find(|c| c.name == "media_nodes")
            .unwrap();
        assert_eq!(media_chk.status, CheckStatus::Warn);

        let report = DoctorReport::from_parts(vec![dev_rep], Vec::new());
        assert_eq!(report.overall, CheckStatus::Warn);
        assert_eq!(report.fail_count, 0);
        assert!(report.warn_count >= 3);
    }

    #[test]
    fn diagnose_inaccessible_device_and_synthetic_sysfs_walk() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("ms213x_doctor_sysfs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dev_dir = base.join("8-1.3");
        std::fs::create_dir_all(dev_dir.join("8-1.3:1.0/video4linux/video10")).unwrap();
        std::fs::create_dir_all(dev_dir.join("8-1.3:1.0/video4linux/video2")).unwrap();
        std::fs::create_dir_all(dev_dir.join("8-1.3:1.2/sound/card4/pcmC4D0c")).unwrap();
        std::fs::write(dev_dir.join("speed"), "5000\n").unwrap();
        std::fs::write(dev_dir.join("busnum"), "8\n").unwrap();
        std::fs::write(dev_dir.join("devnum"), "5\n").unwrap();

        let sysfs = read_sysfs_usb_details_from(&base, Some("8-1.3"), Some(8), Some(5))
            .expect("sysfs details");
        assert_eq!(sysfs.speed_mbps, Some(5000));
        assert_eq!(sysfs.video_nodes, vec!["/dev/video2", "/dev/video10"]);
        assert_eq!(sysfs.alsa_devices, vec!["hw:4,0"]);

        // Also works via (busnum, devnum) fallback when usb_port is None.
        let by_bus =
            read_sysfs_usb_details_from(&base, None, Some(8), Some(5)).expect("sysfs by bus/dev");
        assert_eq!(by_bus.usb_port.as_deref(), Some("8-1.3"));
        assert_eq!(by_bus.speed_mbps, Some(5000));

        let fake_info = DeviceInfo {
            vid: 0x345F,
            pid: 0x2131,
            model_guess: Some(ChipModel::Ms2131s),
            family_guess: Some(ChipFamily::V3),
            is_s_series_pid: true,
            is_hid_only: false,
            transport_kind: TransportKind::Hidraw,
            manufacturer: None,
            product: None,
            serial: None,
            interface_number: 4,
            usage_page: 0xFF00,
            usage: 0x0001,
            path: "/dev/hidraw9".to_string(),
            busnum: Some(8),
            devnum: Some(5),
            usb_port: Some("8-1.3".to_string()),
            hid_phys: None,
            descriptor_len: None,
            framing: None,
            has_bulk_report3: None,
            descriptor_error: None,
        };
        let rep = diagnose_inaccessible_device(&fake_info, Some(&sysfs), "Permission denied");
        let overall = DoctorReport::from_parts(vec![rep], Vec::new());
        assert_eq!(overall.overall, CheckStatus::Fail);
        assert_eq!(overall.fail_count, 1);

        let _ = std::fs::remove_dir_all(&base);
    }
}
