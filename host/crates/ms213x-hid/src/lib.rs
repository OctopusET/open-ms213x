// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

//! Cross-platform HID (`hidapi`) and pure-Rust USB control (`nusb`) transport,
//! descriptor safety guard, 8-VID:PID enumeration, and offline mock replay.

pub mod hid;
pub mod lock;
pub mod mock;
pub mod transport;
pub mod usbfs;

pub use hid::{
    HidTransport, RealBackend, UnifiedTransport, discover_devices, enumerate_devices,
    enumerate_devices_filtered,
};
pub use lock::{DEVICE_LOCK_TIMEOUT, DeviceLock, device_lock_key, resolve_lock_dir};
pub use mock::{MockBackend, MockHandle, MockOpenCfg, MockTransport};
pub use transport::{
    DeviceBackend, DeviceInfo, DeviceSelector, Transport, TransportError, TransportKind,
    phys_port_prefix,
};
pub use usbfs::{UsbfsTransport, discover_usbfs_devices};
