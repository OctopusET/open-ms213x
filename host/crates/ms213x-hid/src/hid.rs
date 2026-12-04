// SPDX-License-Identifier: GPL-2.0-only

//! Cross-platform `hidapi` + `nusb` transport, Linux sysfs topology enrichment,
//! merged hidraw/usbfs discovery, descriptor-first S-part guard, and Linux `flock`.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fmt;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};

use ms213x_proto::ProtoError;
use ms213x_proto::chip::{is_hid_only_pid, is_s_series_pid, lookup_known_device};
use ms213x_proto::wire::{
    BULK_REPORT_ID, BULK_REPORT_LEN, DescriptorInfo, FEATURE_REPORT_LEN, Framing,
    OP_BULK_FLASH_ARM, OP_READ_FLASH_8, OP_READ_FLASH_BURST, PAYLOAD_LEN, ReadOnlyCmd,
    classify_report_descriptor, encode_feature_report, validate_bulk_arm_report,
    validate_flash_report, validate_xfer8_report,
};

use crate::transport::{
    DeviceBackend, DeviceInfo, DeviceSelector, Transport, TransportError, TransportKind,
};
use crate::usbfs::{
    UsbfsTransport, discover_usbfs_devices, normalize_feature_reply, probe_report_descriptor,
};

const MAX_DESC_BUF: usize = 4096;

#[cfg(target_os = "linux")]
struct FlockGuard<'a> {
    file: &'a std::fs::File,
}

#[cfg(target_os = "linux")]
impl<'a> FlockGuard<'a> {
    fn lock(file: &'a std::fs::File, path: &str) -> Result<Self, TransportError> {
        file.lock().map_err(|e| TransportError::Lock {
            path: path.to_string(),
            reason: e.to_string(),
        })?;
        Ok(Self { file })
    }
}

#[cfg(target_os = "linux")]
impl Drop for FlockGuard<'_> {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn is_vendor_hid_interface(interface_number: i32, usage_page: u16) -> bool {
    if usage_page != 0 && usage_page != 0xFF00 {
        return false;
    }
    if interface_number > 0 && interface_number != 4 {
        return false;
    }
    true
}

fn clean_opt_string(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_hid_phys_from_uevent(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == "HID_PHYS"
        {
            let val = v.trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_sysfs_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(target_os = "linux")]
fn enrich_hidraw_from_sysfs(
    dev_path: &str,
) -> (Option<u8>, Option<u8>, Option<String>, Option<String>) {
    let Some(dev_name) = Path::new(dev_path).file_name().and_then(|n| n.to_str()) else {
        return (None, None, None, None);
    };
    if !dev_name.starts_with("hidraw") {
        return (None, None, None, None);
    }
    let sys_dir = Path::new("/sys/class/hidraw").join(dev_name);
    let hid_phys = std::fs::read_to_string(sys_dir.join("device").join("uevent"))
        .ok()
        .and_then(|txt| parse_hid_phys_from_uevent(&txt));

    let Ok(mut cur) = std::fs::canonicalize(sys_dir.join("device")) else {
        return (None, None, None, hid_phys);
    };
    for _ in 0..6 {
        let bus_s = read_sysfs_text(&cur.join("busnum"));
        let dev_s = read_sysfs_text(&cur.join("devnum"));
        let vid_s = read_sysfs_text(&cur.join("idVendor"));
        if let (Some(bus_s), Some(dev_s), Some(_)) = (bus_s, dev_s, vid_s) {
            let busnum = bus_s.parse::<u8>().ok();
            let devnum = dev_s.parse::<u8>().ok();
            let usb_port = cur
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned);
            return (busnum, devnum, usb_port, hid_phys);
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent.to_path_buf();
    }
    (None, None, None, hid_phys)
}

#[cfg(not(target_os = "linux"))]
fn enrich_hidraw_from_sysfs(
    _dev_path: &str,
) -> (Option<u8>, Option<u8>, Option<String>, Option<String>) {
    (None, None, None, None)
}

fn matches_id_filter(
    vid: u16,
    pid: u16,
    known_present: bool,
    custom_vid: Option<u16>,
    custom_pid: Option<u16>,
    hid_only_only: bool,
) -> bool {
    let custom_matches =
        || custom_vid.is_none_or(|v| v == vid) && custom_pid.is_none_or(|p| p == pid);
    if hid_only_only {
        if is_hid_only_pid(vid, pid) {
            return custom_matches();
        }
        return (custom_vid.is_some() || custom_pid.is_some()) && custom_matches();
    }
    if custom_vid.is_some() || custom_pid.is_some() {
        return custom_matches();
    }
    known_present
}

/// Collect candidate MacroSilicon HID nodes from OS enumeration metadata without opening
/// any HID device node.
fn collect_candidates(
    api: &HidApi,
    custom_vid: Option<u16>,
    custom_pid: Option<u16>,
    hid_only_only: bool,
) -> Vec<DeviceInfo> {
    let mut devices = Vec::new();

    for raw in api.device_list() {
        let vid = raw.vendor_id();
        let pid = raw.product_id();
        let known = lookup_known_device(vid, pid);

        if !matches_id_filter(
            vid,
            pid,
            known.is_some(),
            custom_vid,
            custom_pid,
            hid_only_only,
        ) {
            continue;
        }

        let iface = raw.interface_number();
        let usage_page = raw.usage_page();
        if !is_vendor_hid_interface(iface, usage_page) {
            continue;
        }

        let path = raw.path().to_string_lossy().into_owned();
        let (busnum, devnum, usb_port, hid_phys) = enrich_hidraw_from_sysfs(&path);
        devices.push(DeviceInfo {
            vid,
            pid,
            model_guess: known.and_then(|k| k.model),
            family_guess: known.and_then(|k| k.family_hint),
            is_s_series_pid: is_s_series_pid(vid, pid),
            is_hid_only: is_hid_only_pid(vid, pid),
            transport_kind: TransportKind::Hidraw,
            manufacturer: clean_opt_string(raw.manufacturer_string()),
            product: clean_opt_string(raw.product_string()),
            serial: clean_opt_string(raw.serial_number()),
            interface_number: iface,
            usage_page,
            usage: raw.usage(),
            path,
            busnum,
            devnum,
            usb_port,
            hid_phys,
            descriptor_len: None,
            framing: None,
            has_bulk_report3: None,
            descriptor_error: None,
        });
    }

    devices.sort_by(|a, b| a.path.cmp(&b.path));
    devices
}

/// Merge `hidraw` and `usbfs` discovery lists, deduplicating by `(vid, pid, port_key, iface)`
/// while preferring kernel-bound `hidraw` entries over `usbfs`.
///
/// On non-Linux OSes where `hidapi` nodes have no `port_key()`, each portless `hidraw` node
/// also suppresses one matching `(vid, pid, interface_number)` `usbfs` entry so a single device
/// never appears twice, while distinct multi-board `usbfs` recovery nodes are preserved.
pub(crate) fn merge_and_dedup_devices(
    hid_nodes: Vec<DeviceInfo>,
    usb_nodes: Vec<DeviceInfo>,
) -> Vec<DeviceInfo> {
    let mut merged = Vec::with_capacity(hid_nodes.len() + usb_nodes.len());
    let mut seen: HashSet<(u16, u16, String, i32)> = HashSet::new();
    let mut portless_hid_counts: HashMap<(u16, u16, i32), usize> = HashMap::new();

    for node in hid_nodes {
        let port = node.port_key().unwrap_or(&node.path).to_string();
        let key = (node.vid, node.pid, port, node.interface_number);
        if seen.insert(key) {
            if node.port_key().is_none() {
                *portless_hid_counts
                    .entry((node.vid, node.pid, node.interface_number))
                    .or_insert(0) += 1;
            }
            merged.push(node);
        }
    }

    for node in usb_nodes {
        let port = node.port_key().unwrap_or(&node.path).to_string();
        let key = (node.vid, node.pid, port, node.interface_number);
        if !seen.insert(key) {
            continue;
        }
        if let Some(remaining) =
            portless_hid_counts.get_mut(&(node.vid, node.pid, node.interface_number))
            && *remaining > 0
        {
            *remaining -= 1;
            continue;
        }
        merged.push(node);
    }

    merged.sort_by(|a, b| a.path.cmp(&b.path));
    merged
}

pub(crate) fn filter_candidates(
    mut candidates: Vec<DeviceInfo>,
    selector: &DeviceSelector,
) -> Vec<DeviceInfo> {
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    candidates
        .into_iter()
        .enumerate()
        .filter(|(idx, dev)| selector.matches(dev, *idx))
        .map(|(_, dev)| dev)
        .collect()
}

pub(crate) fn select_single_device(
    candidates: Vec<DeviceInfo>,
    selector: &DeviceSelector,
) -> Result<DeviceInfo, TransportError> {
    let matched = filter_candidates(candidates, selector);
    if matched.is_empty() {
        return Err(TransportError::NoDevice);
    }
    if matched.len() > 1 {
        let candidates = matched
            .iter()
            .enumerate()
            .map(|(i, d)| {
                format!(
                    "  [{}] {:04x}:{:04x} {} ({}) port={} serial={} path={}",
                    i,
                    d.vid,
                    d.pid,
                    d.display_model(),
                    d.transport_kind,
                    d.usb_port.as_deref().unwrap_or("-"),
                    d.serial.as_deref().unwrap_or("-"),
                    d.path
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Err(TransportError::AmbiguousDevice {
            count: matched.len(),
            candidates,
        });
    }
    Ok(matched.into_iter().next().expect("single match"))
}

fn probe_filtered_with<FReadDesc>(
    candidates: Vec<DeviceInfo>,
    selector: &DeviceSelector,
    mut read_desc: FReadDesc,
) -> Vec<DeviceInfo>
where
    FReadDesc: FnMut(&DeviceInfo) -> Result<Vec<u8>, String>,
{
    let mut matched = filter_candidates(candidates, selector);
    for dev in &mut matched {
        match read_desc(dev) {
            Ok(desc) => {
                dev.descriptor_len = Some(desc.len());
                match classify_report_descriptor(&desc, dev.vid, dev.pid) {
                    Ok(dinfo) => {
                        dev.framing = Some(dinfo.framing);
                        dev.has_bulk_report3 = Some(dinfo.has_bulk_report3);
                    }
                    Err(e) => {
                        dev.descriptor_error = Some(e.to_string());
                    }
                }
            }
            Err(err) => {
                dev.descriptor_error = Some(err);
            }
        }
    }
    matched
}

fn open_selected_with<D, FOpen, FDesc>(
    candidates: Vec<DeviceInfo>,
    selector: &DeviceSelector,
    mut open_fn: FOpen,
    mut desc_fn: FDesc,
) -> Result<(D, DeviceInfo, DescriptorInfo), TransportError>
where
    FOpen: FnMut(&str) -> Result<D, TransportError>,
    FDesc: FnMut(&D) -> Result<Vec<u8>, TransportError>,
{
    let mut info = select_single_device(candidates, selector)?;
    let device = open_fn(&info.path)?;
    let desc = desc_fn(&device)?;
    let dinfo = classify_report_descriptor(&desc, info.vid, info.pid)?;

    info.descriptor_len = Some(dinfo.len);
    info.framing = Some(dinfo.framing);
    info.has_bulk_report3 = Some(dinfo.has_bulk_report3);
    info.descriptor_error = None;

    Ok((device, info, dinfo))
}

/// Discover attached MacroSilicon HID and unclaimed USB HID (`345f:0001` / ROM) nodes
/// without opening any device or issuing any USB control transfers.
pub fn discover_devices(
    selector: &DeviceSelector,
    hid_only_only: bool,
) -> Result<Vec<DeviceInfo>, TransportError> {
    let api = HidApi::new().map_err(|e| TransportError::Hid(e.to_string()))?;
    let hid_nodes = collect_candidates(&api, selector.vid, selector.pid, hid_only_only);
    let usb_nodes = discover_usbfs_devices(selector.vid, selector.pid, hid_only_only)?;
    let merged = merge_and_dedup_devices(hid_nodes, usb_nodes);
    Ok(filter_candidates(merged, selector))
}

/// Enumerate attached MacroSilicon HID/USB devices matching `selector` without opening
/// non-matching sibling nodes or issuing any USB control writes.
pub fn enumerate_devices_filtered(
    selector: &DeviceSelector,
) -> Result<Vec<DeviceInfo>, TransportError> {
    let api = HidApi::new().map_err(|e| TransportError::Hid(e.to_string()))?;
    let hid_nodes = collect_candidates(&api, selector.vid, selector.pid, false);
    let usb_nodes = discover_usbfs_devices(selector.vid, selector.pid, false)?;
    let merged = merge_and_dedup_devices(hid_nodes, usb_nodes);

    Ok(probe_filtered_with(merged, selector, |dev| {
        match dev.transport_kind {
            TransportKind::Hidraw => {
                let cpath = CString::new(dev.path.as_str()).map_err(|_| {
                    "open failed: device path contains interior NUL byte".to_string()
                })?;
                let handle = api
                    .open_path(&cpath)
                    .map_err(|e| format!("open failed: {e}"))?;
                let mut desc = [0u8; MAX_DESC_BUF];
                let n = handle
                    .get_report_descriptor(&mut desc)
                    .map_err(|e| format!("get_report_descriptor failed: {e}"))?;
                Ok(desc[..n].to_vec())
            }
            TransportKind::Usbfs => probe_report_descriptor(dev),
            TransportKind::Mock => Err("mock device cannot be probed via hardware backend".into()),
        }
    }))
}

/// Enumerate attached MacroSilicon HID/USB devices without issuing any USB control writes.
///
/// If `custom_vid` or `custom_pid` is provided, devices matching those IDs are included in
/// addition to the built-in 8-VID:PID table.
pub fn enumerate_devices(
    custom_vid: Option<u16>,
    custom_pid: Option<u16>,
) -> Result<Vec<DeviceInfo>, TransportError> {
    let selector = DeviceSelector {
        vid: custom_vid,
        pid: custom_pid,
        ..Default::default()
    };
    enumerate_devices_filtered(&selector)
}

/// Hardware HID transport backed by `hidapi` (`linux-native` hidraw on Linux).
pub struct HidTransport {
    device: HidDevice,
    info: DeviceInfo,
    framing: Framing,
    has_bulk_report3: bool,
    unshifted_report1: bool,
    #[cfg(target_os = "linux")]
    lock_file: Option<std::fs::File>,
}

impl fmt::Debug for HidTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HidTransport")
            .field("info", &self.info)
            .field("framing", &self.framing)
            .field("has_bulk_report3", &self.has_bulk_report3)
            .field("unshifted_report1", &self.unshifted_report1)
            .finish()
    }
}

impl HidTransport {
    /// Resolve `selector`, open ONLY the matched HID node once, inspect its report descriptor,
    /// and enforce the S-series Report ID 0 / Full Speed safety guard before returning.
    pub fn open(selector: &DeviceSelector) -> Result<Self, TransportError> {
        let api = HidApi::new().map_err(|e| TransportError::Hid(e.to_string()))?;
        let candidates = collect_candidates(&api, selector.vid, selector.pid, false);

        let (device, info, dinfo) = open_selected_with(
            candidates,
            selector,
            |path| {
                let cpath = CString::new(path).map_err(|_| {
                    TransportError::Hid("device path contains interior NUL byte".into())
                })?;
                api.open_path(&cpath)
                    .map_err(|e| TransportError::Hid(format!("failed to open {path}: {e}")))
            },
            |dev| {
                // Mandatory pre-command descriptor inspection (zero USB control writes).
                let mut desc = [0u8; MAX_DESC_BUF];
                let desc_len = dev.get_report_descriptor(&mut desc).map_err(|e| {
                    TransportError::Hid(format!("get_report_descriptor failed: {e}"))
                })?;
                Ok(desc[..desc_len].to_vec())
            },
        )?;

        Ok(Self::from_opened(device, info, dinfo))
    }

    /// Open a specific previously discovered `hidraw` node directly without re-enumerating.
    pub fn open_node(node: &DeviceInfo) -> Result<Self, TransportError> {
        let api = HidApi::new().map_err(|e| TransportError::Hid(e.to_string()))?;
        let cpath = CString::new(node.path.as_str())
            .map_err(|_| TransportError::Hid("device path contains interior NUL byte".into()))?;
        let device = api
            .open_path(&cpath)
            .map_err(|e| TransportError::Hid(format!("failed to open {}: {e}", node.path)))?;

        let mut desc = [0u8; MAX_DESC_BUF];
        let desc_len = device
            .get_report_descriptor(&mut desc)
            .map_err(|e| TransportError::Hid(format!("get_report_descriptor failed: {e}")))?;
        let dinfo = classify_report_descriptor(&desc[..desc_len], node.vid, node.pid)?;

        let mut info = node.clone();
        info.descriptor_len = Some(dinfo.len);
        info.framing = Some(dinfo.framing);
        info.has_bulk_report3 = Some(dinfo.has_bulk_report3);
        info.descriptor_error = None;

        Ok(Self::from_opened(device, info, dinfo))
    }

    fn from_opened(device: HidDevice, info: DeviceInfo, dinfo: DescriptorInfo) -> Self {
        #[cfg(target_os = "linux")]
        let lock_file = if info.path.starts_with("/dev/hidraw") {
            std::fs::OpenOptions::new().read(true).open(&info.path).ok()
        } else {
            None
        };

        Self {
            device,
            info,
            framing: dinfo.framing,
            has_bulk_report3: dinfo.has_bulk_report3,
            unshifted_report1: false,
            #[cfg(target_os = "linux")]
            lock_file,
        }
    }

    fn send_and_recv_8_unlocked(
        &self,
        report: &[u8; FEATURE_REPORT_LEN],
    ) -> Result<[u8; FEATURE_REPORT_LEN], TransportError> {
        self.device
            .send_feature_report(report)
            .map_err(|e| TransportError::Hid(format!("send_feature_report failed: {e}")))?;

        let mut rx = [0u8; FEATURE_REPORT_LEN];
        rx[0] = self.framing.report_id();
        let n = self
            .device
            .get_feature_report(&mut rx)
            .map_err(|e| TransportError::Hid(format!("get_feature_report failed: {e}")))?;
        normalize_feature_reply(self.framing, report[1], self.unshifted_report1, &rx[..n])
    }

    fn disarm_bulk_unlocked(&self) {
        if let Ok(disarm) = encode_feature_report(ReadOnlyCmd::ErasePendingGet, self.framing) {
            let _ = self.send_and_recv_8_unlocked(&disarm);
        }
    }
}

impl Transport for HidTransport {
    fn framing(&self) -> Framing {
        self.framing
    }

    fn has_bulk_report3(&self) -> bool {
        self.has_bulk_report3
    }

    fn device_info(&self) -> &DeviceInfo {
        &self.info
    }

    fn unshifted_report1(&self) -> bool {
        self.unshifted_report1
    }

    fn set_unshifted_report1(&mut self, enabled: bool) {
        self.unshifted_report1 = enabled;
    }

    fn xfer8(
        &mut self,
        report: &[u8; FEATURE_REPORT_LEN],
    ) -> Result<[u8; FEATURE_REPORT_LEN], TransportError> {
        validate_xfer8_report(report, self.info.vid, self.info.pid, self.framing)?;
        if self.unshifted_report1 && matches!(report[1], OP_READ_FLASH_8 | OP_READ_FLASH_BURST) {
            return Err(TransportError::Hid(
                "0xF5/0xF7 clobber byte 0 on unshifted Report 1 firmware; use read_flash_8_unshifted"
                    .into(),
            ));
        }

        #[cfg(target_os = "linux")]
        let _guard = match self.lock_file.as_ref() {
            Some(f) => Some(FlockGuard::lock(f, &self.info.path)?),
            None => None,
        };

        self.send_and_recv_8_unlocked(report)
    }

    fn bulk_read_flash_chunk(
        &mut self,
        arm_report: &[u8; FEATURE_REPORT_LEN],
        buf: &mut [u8; BULK_REPORT_LEN],
    ) -> Result<usize, TransportError> {
        if self.framing != Framing::NumberedReport1 || !self.has_bulk_report3 {
            return Err(TransportError::UnsupportedBulkRead);
        }
        let armed_len = usize::from(validate_bulk_arm_report(
            arm_report,
            self.info.vid,
            self.info.pid,
            self.framing,
        )?);

        #[cfg(target_os = "linux")]
        let _guard = match self.lock_file.as_ref() {
            Some(f) => Some(FlockGuard::lock(f, &self.info.path)?),
            None => None,
        };

        // Arm transfer via Report 1 SET_REPORT (NEVER follow with GET_REPORT(1)).
        self.device.send_feature_report(arm_report).map_err(|e| {
            TransportError::Hid(format!("0xE7 arm send_feature_report failed: {e}"))
        })?;

        buf.fill(0);
        buf[0] = BULK_REPORT_ID;
        match self.device.get_feature_report(buf) {
            Ok(n) if n > armed_len && buf[0] == BULK_REPORT_ID => Ok(armed_len),
            Ok(n) => {
                // Disarm hid_spi_todo with 0xFD while still holding flock before returning error.
                self.disarm_bulk_unlocked();
                if buf[0] != BULK_REPORT_ID {
                    Err(TransportError::Proto(ProtoError::ReportIdMismatch {
                        expected: BULK_REPORT_ID,
                        actual: buf[0],
                    }))
                } else {
                    Err(TransportError::ShortTransfer {
                        expected: armed_len + 1,
                        actual: n,
                    })
                }
            }
            Err(e) => {
                self.disarm_bulk_unlocked();
                Err(TransportError::Hid(format!(
                    "Report 3 get_feature_report failed: {e}"
                )))
            }
        }
    }

    fn send_flash_cmd(&mut self, report: &[u8; FEATURE_REPORT_LEN]) -> Result<(), TransportError> {
        validate_flash_report(
            report,
            self.info.vid,
            self.info.pid,
            self.framing,
            self.info.family_guess,
        )?;
        if report[1] == OP_BULK_FLASH_ARM {
            return Err(TransportError::Proto(ProtoError::BulkArmDisallowedInXfer8));
        }

        #[cfg(target_os = "linux")]
        let _guard = match self.lock_file.as_ref() {
            Some(f) => Some(FlockGuard::lock(f, &self.info.path)?),
            None => None,
        };

        self.device
            .send_feature_report(report)
            .map_err(|e| TransportError::Hid(format!("flash send_feature_report failed: {e}")))
    }

    fn bulk_write_flash_chunk(
        &mut self,
        arm_report: &[u8; FEATURE_REPORT_LEN],
        payload_report: &[u8; BULK_REPORT_LEN],
    ) -> Result<(), TransportError> {
        if self.framing != Framing::NumberedReport1 || !self.has_bulk_report3 {
            return Err(TransportError::UnsupportedBulkWrite);
        }
        validate_flash_report(
            arm_report,
            self.info.vid,
            self.info.pid,
            self.framing,
            self.info.family_guess,
        )?;
        if arm_report[1] != OP_BULK_FLASH_ARM {
            return Err(TransportError::Proto(ProtoError::ForbiddenFlashOpcode(
                arm_report[1],
            )));
        }
        if payload_report[0] != BULK_REPORT_ID {
            return Err(TransportError::Proto(ProtoError::ReportIdMismatch {
                expected: BULK_REPORT_ID,
                actual: payload_report[0],
            }));
        }

        #[cfg(target_os = "linux")]
        let _guard = match self.lock_file.as_ref() {
            Some(f) => Some(FlockGuard::lock(f, &self.info.path)?),
            None => None,
        };

        self.device.send_feature_report(arm_report).map_err(|e| {
            TransportError::Hid(format!("0xE7 write arm send_feature_report failed: {e}"))
        })?;
        if let Err(e) = self.device.send_feature_report(payload_report) {
            self.disarm_bulk_unlocked();
            return Err(TransportError::Hid(format!(
                "Report 3 write send_feature_report failed: {e}"
            )));
        }
        Ok(())
    }

    fn read_flash_8_unshifted(&mut self, offset: u32) -> Result<[u8; PAYLOAD_LEN], TransportError> {
        if self.framing != Framing::NumberedReport1 {
            return Err(TransportError::UnsupportedUnshiftedRead);
        }
        if offset > 0x00FF_FFFF {
            return Err(TransportError::Proto(ProtoError::FlashOffsetOutOfRange(
                offset,
            )));
        }
        let arm = encode_feature_report(
            ReadOnlyCmd::BulkFlashArm {
                offset,
                len: PAYLOAD_LEN as u16,
            },
            Framing::NumberedReport1,
        )?;
        let _ = validate_bulk_arm_report(&arm, self.info.vid, self.info.pid, self.framing)?;

        #[cfg(target_os = "linux")]
        let _guard = match self.lock_file.as_ref() {
            Some(f) => Some(FlockGuard::lock(f, &self.info.path)?),
            None => None,
        };

        self.device
            .send_feature_report(&arm)
            .map_err(|e| TransportError::Hid(format!("0xE7 8-byte read arm failed: {e}")))?;

        let mut rx = [0u8; FEATURE_REPORT_LEN];
        rx[0] = Framing::NumberedReport1.report_id();
        match self.device.get_feature_report(&mut rx) {
            Ok(n) if n >= FEATURE_REPORT_LEN && rx[0] == 0x01 => {
                let mut out = [0u8; PAYLOAD_LEN];
                out.copy_from_slice(&rx[1..FEATURE_REPORT_LEN]);
                Ok(out)
            }
            Ok(n) => {
                self.disarm_bulk_unlocked();
                if rx[0] != 0x01 {
                    Err(TransportError::Proto(ProtoError::ReportIdMismatch {
                        expected: 0x01,
                        actual: rx[0],
                    }))
                } else {
                    Err(TransportError::ShortTransfer {
                        expected: FEATURE_REPORT_LEN,
                        actual: n,
                    })
                }
            }
            Err(e) => {
                self.disarm_bulk_unlocked();
                Err(TransportError::Hid(format!(
                    "0xE7+Report1 get_feature_report failed: {e}"
                )))
            }
        }
    }
}

/// Unified hardware transport dispatching between OS HID (`hidapi`) and direct USB control
/// (`nusb`) for unclaimed HID-only / ROM interfaces (`345f:0001`, `534d:2130`, `534d:2131`).
#[derive(Debug)]
pub enum UnifiedTransport {
    Hid(HidTransport),
    Usb(UsbfsTransport),
}

impl UnifiedTransport {
    /// Discover merged `hidraw` + `usbfs` devices, resolve `selector` to a single target,
    /// open it, and enforce the S-series Report ID 0 guard before returning.
    pub fn open(selector: &DeviceSelector) -> Result<Self, TransportError> {
        let api = HidApi::new().map_err(|e| TransportError::Hid(e.to_string()))?;
        let hid_nodes = collect_candidates(&api, selector.vid, selector.pid, false);
        let usb_nodes = discover_usbfs_devices(selector.vid, selector.pid, false)?;
        let merged = merge_and_dedup_devices(hid_nodes, usb_nodes);
        let node = select_single_device(merged, selector)?;
        Self::open_node(&node)
    }

    /// Open a previously discovered `DeviceInfo` node via its matching backend.
    pub fn open_node(node: &DeviceInfo) -> Result<Self, TransportError> {
        match node.transport_kind {
            TransportKind::Hidraw => Ok(Self::Hid(HidTransport::open_node(node)?)),
            TransportKind::Usbfs => Ok(Self::Usb(UsbfsTransport::open_node(node)?)),
            TransportKind::Mock => Err(TransportError::Hid(
                "cannot open mock DeviceInfo through hardware UnifiedTransport".into(),
            )),
        }
    }
}

impl Transport for UnifiedTransport {
    fn framing(&self) -> Framing {
        match self {
            Self::Hid(t) => t.framing(),
            Self::Usb(t) => t.framing(),
        }
    }

    fn has_bulk_report3(&self) -> bool {
        match self {
            Self::Hid(t) => t.has_bulk_report3(),
            Self::Usb(t) => t.has_bulk_report3(),
        }
    }

    fn device_info(&self) -> &DeviceInfo {
        match self {
            Self::Hid(t) => t.device_info(),
            Self::Usb(t) => t.device_info(),
        }
    }

    fn unshifted_report1(&self) -> bool {
        match self {
            Self::Hid(t) => t.unshifted_report1(),
            Self::Usb(t) => t.unshifted_report1(),
        }
    }

    fn set_unshifted_report1(&mut self, enabled: bool) {
        match self {
            Self::Hid(t) => t.set_unshifted_report1(enabled),
            Self::Usb(t) => t.set_unshifted_report1(enabled),
        }
    }

    fn xfer8(
        &mut self,
        report: &[u8; FEATURE_REPORT_LEN],
    ) -> Result<[u8; FEATURE_REPORT_LEN], TransportError> {
        match self {
            Self::Hid(t) => t.xfer8(report),
            Self::Usb(t) => t.xfer8(report),
        }
    }

    fn bulk_read_flash_chunk(
        &mut self,
        arm_report: &[u8; FEATURE_REPORT_LEN],
        buf: &mut [u8; BULK_REPORT_LEN],
    ) -> Result<usize, TransportError> {
        match self {
            Self::Hid(t) => t.bulk_read_flash_chunk(arm_report, buf),
            Self::Usb(t) => t.bulk_read_flash_chunk(arm_report, buf),
        }
    }

    fn send_flash_cmd(&mut self, report: &[u8; FEATURE_REPORT_LEN]) -> Result<(), TransportError> {
        match self {
            Self::Hid(t) => t.send_flash_cmd(report),
            Self::Usb(t) => t.send_flash_cmd(report),
        }
    }

    fn bulk_write_flash_chunk(
        &mut self,
        arm_report: &[u8; FEATURE_REPORT_LEN],
        payload_report: &[u8; BULK_REPORT_LEN],
    ) -> Result<(), TransportError> {
        match self {
            Self::Hid(t) => t.bulk_write_flash_chunk(arm_report, payload_report),
            Self::Usb(t) => t.bulk_write_flash_chunk(arm_report, payload_report),
        }
    }

    fn read_flash_8_unshifted(&mut self, offset: u32) -> Result<[u8; PAYLOAD_LEN], TransportError> {
        match self {
            Self::Hid(t) => t.read_flash_8_unshifted(offset),
            Self::Usb(t) => t.read_flash_8_unshifted(offset),
        }
    }

    fn send_raw_device_feature(
        &mut self,
        req_type: u8,
        w_index: u16,
        report: &[u8; FEATURE_REPORT_LEN],
    ) -> Result<(), TransportError> {
        match self {
            Self::Hid(t) => t.send_raw_device_feature(req_type, w_index, report),
            Self::Usb(t) => t.send_raw_device_feature(req_type, w_index, report),
        }
    }
}

/// Real OS hardware backend combining `hidapi` (`hidraw`) and `nusb` (`usbfs`).
#[derive(Debug, Default, Clone, Copy)]
pub struct RealBackend;

impl DeviceBackend for RealBackend {
    type Transport = UnifiedTransport;

    fn discover(
        &self,
        selector: &DeviceSelector,
        hid_only_only: bool,
    ) -> Result<Vec<DeviceInfo>, TransportError> {
        discover_devices(selector, hid_only_only)
    }

    fn open_node(&self, node: &DeviceInfo) -> Result<Self::Transport, TransportError> {
        UnifiedTransport::open_node(node)
    }

    fn open_selector(&self, selector: &DeviceSelector) -> Result<Self::Transport, TransportError> {
        UnifiedTransport::open(selector)
    }

    fn sleep(&self, dur: Duration) {
        std::thread::sleep(dur);
    }

    fn monotonic_secs(&self) -> f64 {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213x_proto::chip::{ChipFamily, ChipModel};

    const HID_REPORT_ALT: [u8; 23] = [
        0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x19, 0x01, 0x29,
        0x02, 0x75, 0x08, 0x95, 0x08, 0xB1, 0x02, 0xC0,
    ];

    const HID_REPORT_VS: [u8; 54] = [
        0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, //
        0x85, 0x01, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x08, 0x09, 0x01, 0xB1, 0x02,
        0x85, 0x02, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x3F, 0x09, 0x01, 0xB1, 0x02,
        0x85, 0x03, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x96, 0xFF, 0x0F, 0x09, 0x01, 0xB1,
        0x02, 0xC0,
    ];

    fn make_candidate(pid: u16, model: ChipModel, serial: &str, path: &str) -> DeviceInfo {
        DeviceInfo {
            vid: 0x345F,
            pid,
            model_guess: Some(model),
            family_guess: Some(ChipFamily::V3),
            is_s_series_pid: true,
            is_hid_only: pid == 0x0001,
            transport_kind: TransportKind::Hidraw,
            manufacturer: Some("MACROSILICON".into()),
            product: Some(model.as_str().into()),
            serial: Some(serial.into()),
            interface_number: 4,
            usage_page: 0xFF00,
            usage: 1,
            path: path.into(),
            busnum: Some(1),
            devnum: Some(2),
            usb_port: Some("1-1".into()),
            hid_phys: Some("usb-0000:00:14.0-1/input4".into()),
            descriptor_len: None,
            framing: None,
            has_bulk_report3: None,
            descriptor_error: None,
        }
    }

    fn dual_s_candidates() -> Vec<DeviceInfo> {
        let mut a = make_candidate(0x2132, ChipModel::Ms2130s, "SER30S", "/dev/hidraw10");
        a.usb_port = Some("1-2.1".into());
        a.hid_phys = Some("usb-0000:00:14.0-2.1/input4".into());

        let mut b = make_candidate(0x2133, ChipModel::Ms2131s, "SER31S", "/dev/hidraw0");
        b.usb_port = Some("1-2.2".into());
        b.hid_phys = Some("usb-0000:00:14.0-2.2/input4".into());

        vec![a, b]
    }

    #[test]
    fn open_path_selector_isolates_from_sibling_devices() {
        let selector = DeviceSelector {
            path: Some("/dev/hidraw10".into()),
            ..Default::default()
        };
        let mut opened = Vec::new();
        let mut desc_reads = 0usize;

        let (handle, info, dinfo) = open_selected_with(
            dual_s_candidates(),
            &selector,
            |path| {
                opened.push(path.to_string());
                Ok(path.to_string())
            },
            |_| {
                desc_reads += 1;
                Ok(HID_REPORT_VS.to_vec())
            },
        )
        .unwrap();

        assert_eq!(handle, "/dev/hidraw10");
        assert_eq!(opened, vec!["/dev/hidraw10".to_string()]);
        assert_eq!(desc_reads, 1);
        assert_eq!(info.pid, 0x2132);
        assert_eq!(dinfo.framing, Framing::NumberedReport1);
        assert!(dinfo.has_bulk_report3);
    }

    #[test]
    fn open_serial_port_and_index_isolate_from_siblings() {
        let by_serial = DeviceSelector {
            serial: Some("SER31S".into()),
            ..Default::default()
        };
        let mut opened_serial = Vec::new();
        let (handle, _, _) = open_selected_with(
            dual_s_candidates(),
            &by_serial,
            |path| {
                opened_serial.push(path.to_string());
                Ok(path.to_string())
            },
            |_| Ok(HID_REPORT_VS.to_vec()),
        )
        .unwrap();
        assert_eq!(handle, "/dev/hidraw0");
        assert_eq!(opened_serial, vec!["/dev/hidraw0".to_string()]);

        let by_port = DeviceSelector {
            port: Some("1-2.1".into()),
            ..Default::default()
        };
        let (handle, _, _) = open_selected_with(
            dual_s_candidates(),
            &by_port,
            |path| Ok(path.to_string()),
            |_| Ok(HID_REPORT_VS.to_vec()),
        )
        .unwrap();
        assert_eq!(handle, "/dev/hidraw10");

        // Sorted path order puts /dev/hidraw0 at index 0 and /dev/hidraw10 at index 1.
        let by_index = DeviceSelector {
            index: Some(1),
            ..Default::default()
        };
        let mut opened_index = Vec::new();
        let (handle, _, _) = open_selected_with(
            dual_s_candidates(),
            &by_index,
            |path| {
                opened_index.push(path.to_string());
                Ok(path.to_string())
            },
            |_| Ok(HID_REPORT_VS.to_vec()),
        )
        .unwrap();
        assert_eq!(handle, "/dev/hidraw10");
        assert_eq!(opened_index, vec!["/dev/hidraw10".to_string()]);
    }

    #[test]
    fn open_ambiguous_selector_opens_zero_devices() {
        let mut opened = Vec::new();
        let err = open_selected_with(
            dual_s_candidates(),
            &DeviceSelector::default(),
            |path| {
                opened.push(path.to_string());
                Ok(path.to_string())
            },
            |_| Ok(HID_REPORT_VS.to_vec()),
        )
        .unwrap_err();

        assert!(matches!(
            err,
            TransportError::AmbiguousDevice { count: 2, .. }
        ));
        assert!(opened.is_empty());
    }

    #[test]
    fn open_path_selector_still_enforces_s_series_report0_guard() {
        let selector = DeviceSelector {
            path: Some("/dev/hidraw10".into()),
            ..Default::default()
        };
        let mut opened = Vec::new();
        let err = open_selected_with(
            dual_s_candidates(),
            &selector,
            |path| {
                opened.push(path.to_string());
                Ok(path.to_string())
            },
            |_| Ok(HID_REPORT_ALT.to_vec()),
        )
        .unwrap_err();

        assert_eq!(opened, vec!["/dev/hidraw10".to_string()]);
        assert!(matches!(
            err,
            TransportError::Proto(ProtoError::UnsupportedFullSpeedS {
                vid: 0x345F,
                pid: 0x2132
            })
        ));
    }

    #[test]
    fn enumerate_filtered_probes_only_matching_path() {
        let selector = DeviceSelector {
            path: Some("/dev/hidraw10".into()),
            ..Default::default()
        };
        let mut probed = Vec::new();
        let out = probe_filtered_with(dual_s_candidates(), &selector, |dev| {
            probed.push(dev.path.clone());
            Ok(HID_REPORT_VS.to_vec())
        });

        assert_eq!(probed, vec!["/dev/hidraw10".to_string()]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].path, "/dev/hidraw10");
        assert_eq!(out[0].framing, Some(Framing::NumberedReport1));
    }

    #[test]
    fn merge_dedups_hidraw_vs_usbfs_and_keeps_unclaimed_recovery_node() {
        let hid_node = make_candidate(0x2133, ChipModel::Ms2131s, "SER31S", "/dev/hidraw0");

        // Duplicate usbfs view of the same physical device must be dropped in favor of hidraw.
        let mut dup_usb = hid_node.clone();
        dup_usb.transport_kind = TransportKind::Usbfs;
        dup_usb.path = "/dev/bus/usb/001/002".into();

        // Separate unclaimed 345f:0001 on another port must be kept.
        let mut rec_usb =
            make_candidate(0x0001, ChipModel::Ms213xRomV3, "", "/dev/bus/usb/001/009");
        rec_usb.model_guess = None;
        rec_usb.family_guess = None;
        rec_usb.is_hid_only = true;
        rec_usb.transport_kind = TransportKind::Usbfs;
        rec_usb.interface_number = 0;
        rec_usb.usb_port = Some("1-3".into());
        rec_usb.hid_phys = Some("usb-0000:00:14.0-3/input0".into());

        let merged = merge_and_dedup_devices(vec![hid_node], vec![dup_usb, rec_usb]);
        assert_eq!(merged.len(), 2);
        assert!(
            merged
                .iter()
                .any(|d| d.path == "/dev/hidraw0" && d.transport_kind == TransportKind::Hidraw)
        );
        assert!(
            merged
                .iter()
                .any(|d| d.path == "/dev/bus/usb/001/009" && d.pid == 0x0001)
        );

        let uevent = "DRIVER=hid-generic\nHID_ID=0003:0000345F:00002133\nHID_PHYS=usb-0000:00:14.0-2.1/input4\n";
        assert_eq!(
            parse_hid_phys_from_uevent(uevent).as_deref(),
            Some("usb-0000:00:14.0-2.1/input4")
        );
    }

    #[test]
    fn merge_dedups_non_linux_portless_hidraw_and_preserves_multi_board_0001() {
        // Non-Linux normal-mode device: hidapi node has no port_key(), nusb node has bus-port.
        let mut mac_hid = make_candidate(
            0x2133,
            ChipModel::Ms2131s,
            "SER31S",
            "IOService:/AppleUSBXHCI/IOHIDDevice@1",
        );
        mac_hid.busnum = None;
        mac_hid.devnum = None;
        mac_hid.usb_port = None;
        mac_hid.hid_phys = None;

        let mut mac_usb_dup = make_candidate(0x2133, ChipModel::Ms2131s, "SER31S", "usb://14:5:4");
        mac_usb_dup.transport_kind = TransportKind::Usbfs;
        mac_usb_dup.busnum = Some(0x14);
        mac_usb_dup.devnum = Some(5);
        mac_usb_dup.usb_port = Some("14-1.2".into());
        mac_usb_dup.hid_phys = None;

        let single = merge_and_dedup_devices(vec![mac_hid.clone()], vec![mac_usb_dup.clone()]);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].transport_kind, TransportKind::Hidraw);
        assert_eq!(single[0].path, mac_hid.path);

        // Distinct multi-board 345f:0001 Usbfs recovery nodes on separate ports are both kept.
        let mut rec_a = make_candidate(0x0001, ChipModel::Ms213xRomV3, "", "usb://14:6:0");
        rec_a.model_guess = None;
        rec_a.family_guess = None;
        rec_a.is_hid_only = true;
        rec_a.transport_kind = TransportKind::Usbfs;
        rec_a.interface_number = 0;
        rec_a.busnum = Some(0x14);
        rec_a.devnum = Some(6);
        rec_a.usb_port = Some("14-1.3".into());
        rec_a.hid_phys = None;

        let mut rec_b = rec_a.clone();
        rec_b.path = "usb://14:7:0".into();
        rec_b.devnum = Some(7);
        rec_b.usb_port = Some("14-1.4".into());

        let mixed = merge_and_dedup_devices(
            vec![mac_hid.clone()],
            vec![mac_usb_dup, rec_a.clone(), rec_b.clone()],
        );
        assert_eq!(mixed.len(), 3);
        assert_eq!(
            mixed
                .iter()
                .filter(|d| d.pid == 0x2133 && d.transport_kind == TransportKind::Hidraw)
                .count(),
            1
        );
        assert_eq!(
            mixed
                .iter()
                .filter(|d| d.pid == 0x0001 && d.transport_kind == TransportKind::Usbfs)
                .count(),
            2
        );

        // Even if one 345f:0001 is claimed by portless hidapi, a second distinct 345f:0001 Usbfs
        // recovery board is still preserved.
        let mut rec_hid = rec_a.clone();
        rec_hid.transport_kind = TransportKind::Hidraw;
        rec_hid.path = "IOService:/AppleUSBXHCI/IOHIDDevice@2".into();
        rec_hid.busnum = None;
        rec_hid.devnum = None;
        rec_hid.usb_port = None;

        let dual_rec = merge_and_dedup_devices(vec![rec_hid], vec![rec_a, rec_b]);
        assert_eq!(dual_rec.len(), 2);
        assert_eq!(
            dual_rec
                .iter()
                .filter(|d| d.transport_kind == TransportKind::Hidraw)
                .count(),
            1
        );
        assert_eq!(
            dual_rec
                .iter()
                .filter(|d| d.transport_kind == TransportKind::Usbfs)
                .count(),
            1
        );
    }
}
