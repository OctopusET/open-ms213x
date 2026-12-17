// SPDX-License-Identifier: GPL-2.0-only

//! Per-device advisory `flock` lockfiles under `$XDG_RUNTIME_DIR/ms213x-locks/`
//! (fallback `$HOME/.cache/ms213x-locks/`, never `/tmp`).
//!
//! Coordinates concurrent `ms213xtool` invocations and background tools across both
//! `hidraw` and `usbfs` transports using a canonical physical-port lockfile key.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fs4::{FileExt, TryLockError};

use crate::hid::transport::{DeviceInfo, TransportError, phys_port_prefix};

pub const DEVICE_LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const DEVICE_LOCK_POLL: Duration = Duration::from_millis(10);
const LOCK_SUBDIR: &str = "ms213x-locks";

fn sanitize_lock_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(96));
    for ch in raw.chars() {
        if out.len() >= 96 {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches(|c| c == '.' || c == '_');
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Derive a stable lockfile basename (without `.lock`) keyed by physical USB port
/// when available, falling back to `hid_phys` port prefix or device node basename.
pub fn device_lock_key(info: &DeviceInfo) -> String {
    if let Some(ref port) = info.usb_port {
        let trimmed = port.trim();
        if !trimmed.is_empty() {
            return format!("port-{}", sanitize_lock_component(trimmed));
        }
    }
    if let Some(ref phys) = info.hid_phys {
        let prefix = phys_port_prefix(phys.trim());
        if !prefix.is_empty() {
            return format!("phys-{}", sanitize_lock_component(prefix));
        }
    }
    if let Some(base) = Path::new(&info.path).file_name().and_then(OsStr::to_str) {
        let trimmed = base.trim();
        if !trimmed.is_empty() {
            return format!("dev-{}", sanitize_lock_component(trimmed));
        }
    }
    format!("path-{}", sanitize_lock_component(&info.path))
}

fn resolve_lock_dir_from(
    xdg_runtime_dir: Option<&OsStr>,
    home_dir: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
) -> Result<PathBuf, TransportError> {
    if let Some(dir) = xdg_runtime_dir.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join(LOCK_SUBDIR));
    }
    if let Some(home) = home_dir.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(home).join(".cache").join(LOCK_SUBDIR));
    }
    if let Some(app_data) = local_app_data.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(app_data).join(LOCK_SUBDIR));
    }
    Err(TransportError::Lock {
        path: LOCK_SUBDIR.to_string(),
        reason: "neither XDG_RUNTIME_DIR nor HOME is set for per-device lockfile directory"
            .to_string(),
    })
}

/// Resolve the per-user lockfile directory (`$XDG_RUNTIME_DIR/ms213x-locks`,
/// fallback `$HOME/.cache/ms213x-locks`; never `/tmp`).
pub fn resolve_lock_dir() -> Result<PathBuf, TransportError> {
    let xdg = std::env::var_os("XDG_RUNTIME_DIR");
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    resolve_lock_dir_from(xdg.as_deref(), home.as_deref(), local_app_data.as_deref())
}

fn ensure_lock_dir(dir: &Path) -> Result<(), TransportError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| TransportError::Lock {
                path: dir.display().to_string(),
                reason: format!("failed to create lock directory: {e}"),
            })
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).map_err(|e| TransportError::Lock {
            path: dir.display().to_string(),
            reason: format!("failed to create lock directory: {e}"),
        })
    }
}

fn read_lock_holder_hint(file: &mut File) -> Option<String> {
    let mut text = String::new();
    let _ = file.seek(SeekFrom::Start(0));
    if file.read_to_string(&mut text).is_ok() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.chars().take(128).collect());
        }
    }
    None
}

fn write_lock_holder_info(file: &mut File, device_path: &str) {
    let _ = file.set_len(0);
    let _ = file.seek(SeekFrom::Start(0));
    let _ = writeln!(file, "pid={} device={device_path}", std::process::id());
    let _ = file.flush();
}

/// Exclusive advisory `flock` guard held for the lifetime of an open transport handle.
///
/// The lockfile is intentionally kept on disk after unlock to avoid the POSIX unlink-inode
/// race where two processes lock different inodes at the same path.
#[derive(Debug)]
pub struct DeviceLock {
    file: File,
    path: PathBuf,
}

impl DeviceLock {
    pub fn acquire(info: &DeviceInfo, timeout: Duration) -> Result<Self, TransportError> {
        let dir = resolve_lock_dir()?;
        Self::acquire_in_dir(&dir, info, timeout)
    }

    pub fn try_acquire(info: &DeviceInfo) -> Result<Self, TransportError> {
        Self::acquire(info, Duration::ZERO)
    }

    pub fn acquire_in_dir(
        dir: &Path,
        info: &DeviceInfo,
        timeout: Duration,
    ) -> Result<Self, TransportError> {
        ensure_lock_dir(dir)?;
        let key = device_lock_key(info);
        let lock_path = dir.join(format!("{key}.lock"));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| TransportError::Lock {
                path: lock_path.display().to_string(),
                reason: e.to_string(),
            })?;

        let deadline = Instant::now() + timeout;
        loop {
            match FileExt::try_lock(&file) {
                Ok(()) => {
                    write_lock_holder_info(&mut file, &info.path);
                    return Ok(Self {
                        file,
                        path: lock_path,
                    });
                }
                Err(TryLockError::WouldBlock) => {
                    let now = Instant::now();
                    if now >= deadline {
                        let holder = read_lock_holder_hint(&mut file)
                            .map(|h| format!(" ({h})"))
                            .unwrap_or_default();
                        let wait_note = if timeout.is_zero() {
                            String::new()
                        } else {
                            format!(" for >{} ms", timeout.as_millis())
                        };
                        return Err(TransportError::Lock {
                            path: lock_path.display().to_string(),
                            reason: format!(
                                "device busy: another process holds advisory flock{wait_note}{holder}; close concurrent tools using this device and retry"
                            ),
                        });
                    }
                    let rem = deadline.saturating_duration_since(now);
                    std::thread::sleep(rem.min(DEVICE_LOCK_POLL));
                }
                Err(TryLockError::Error(e)) => {
                    return Err(TransportError::Lock {
                        path: lock_path.display().to_string(),
                        reason: e.to_string(),
                    });
                }
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for DeviceLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hid::transport::TransportKind;
    use crate::proto::chip::{ChipFamily, ChipModel};

    fn sample_dev(port: Option<&str>, hid_phys: Option<&str>, path: &str) -> DeviceInfo {
        DeviceInfo {
            vid: 0x345F,
            pid: 0x2133,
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
            usage: 1,
            path: path.to_string(),
            busnum: Some(4),
            devnum: Some(2),
            usb_port: port.map(ToOwned::to_owned),
            hid_phys: hid_phys.map(ToOwned::to_owned),
            descriptor_len: None,
            framing: None,
            has_bulk_report3: None,
            descriptor_error: None,
        }
    }

    fn test_lock_dir(name: &str) -> PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
        base.join("test_tmp")
            .join(format!("ms213x_hid_lock_{name}_{}", std::process::id()))
    }

    #[test]
    fn resolves_xdg_runtime_then_home_cache_never_tmp() {
        let dir_xdg = resolve_lock_dir_from(
            Some(OsStr::new("/run/user/1000")),
            Some(OsStr::new("/home/tester")),
            None,
        )
        .unwrap();
        assert_eq!(dir_xdg, PathBuf::from("/run/user/1000/ms213x-locks"));

        let dir_home =
            resolve_lock_dir_from(Some(OsStr::new("")), Some(OsStr::new("/home/tester")), None)
                .unwrap();
        assert_eq!(dir_home, PathBuf::from("/home/tester/.cache/ms213x-locks"));

        let err = resolve_lock_dir_from(None, None, None).unwrap_err();
        assert!(matches!(err, TransportError::Lock { .. }));
        assert!(!err.to_string().contains("/tmp"));
    }

    #[test]
    fn derives_canonical_lock_key_from_port_then_phys_then_basename() {
        let dev_port = sample_dev(
            Some("4-2.1"),
            Some("usb-0000:c3:00.0-2.1/input4"),
            "/dev/hidraw7",
        );
        assert_eq!(device_lock_key(&dev_port), "port-4-2.1");

        let dev_phys = sample_dev(None, Some("usb-0000:c3:00.0-2/input0"), "/dev/hidraw7");
        assert_eq!(device_lock_key(&dev_phys), "phys-usb-0000_c3_00.0-2");

        let dev_base = sample_dev(None, None, "/dev/hidraw7");
        assert_eq!(device_lock_key(&dev_base), "dev-hidraw7");
    }

    #[test]
    fn enforces_exclusive_flock_per_port_and_releases_on_drop() {
        let dir = test_lock_dir("exclusive");
        let _ = std::fs::remove_dir_all(&dir);

        let dev_a_hid = sample_dev(
            Some("4-2"),
            Some("usb-0000:c3:00.0-2/input4"),
            "/dev/hidraw7",
        );
        let mut dev_a_usb = dev_a_hid.clone();
        dev_a_usb.transport_kind = TransportKind::Usbfs;
        dev_a_usb.path = "/dev/bus/usb/004/012".to_string();

        let dev_b = sample_dev(
            Some("4-3"),
            Some("usb-0000:c3:00.0-3/input4"),
            "/dev/hidraw8",
        );

        let guard_a = DeviceLock::acquire_in_dir(&dir, &dev_a_hid, Duration::from_millis(50))
            .expect("first lock on 4-2 must succeed");
        assert_eq!(guard_a.path(), dir.join("port-4-2.lock"));

        // Different physical port succeeds concurrently.
        let guard_b = DeviceLock::acquire_in_dir(&dir, &dev_b, Duration::from_millis(50))
            .expect("lock on unrelated port 4-3 must succeed");
        assert_eq!(guard_b.path(), dir.join("port-4-3.lock"));

        // Contending open on same physical port (even via usbfs) fails with clear busy error.
        let err = DeviceLock::acquire_in_dir(&dir, &dev_a_usb, Duration::from_millis(30))
            .expect_err("contending lock on 4-2 must fail");
        let msg = err.to_string();
        assert!(msg.contains("device busy"), "unexpected error: {msg}");
        assert!(
            msg.contains("pid="),
            "expected holder pid hint in error: {msg}"
        );

        drop(guard_a);

        // Once released, re-acquiring on 4-2 succeeds immediately.
        let guard_a2 = DeviceLock::acquire_in_dir(&dir, &dev_a_usb, Duration::from_millis(50))
            .expect("re-acquire on 4-2 after drop must succeed");
        drop(guard_a2);
        drop(guard_b);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
