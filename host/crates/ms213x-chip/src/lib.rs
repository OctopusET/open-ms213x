// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

//! High-level device API for MacroSilicon MS213x capture chips: strictly zero-write
//! diagnostics by default, volatile RAM `0xA0` config on verified open firmware, and
//! type-isolated guarded SPI NOR flashing (`flash_ops`).

pub mod cfg;
pub mod device;
pub mod error;
pub mod flash;
pub mod flash_ops;
pub mod status;

pub use cfg::{
    AppliedCfgKey, ApplyProfileReport, EdidRuntimeReport, OsdLiveReport, OsdUploadMethod,
    TestgenReport,
};
pub use device::{ChipInfo, Device};
pub use error::ChipError;
pub use flash::{DumpScope, FirmwareDump, FlashReadMethod};
pub use flash_ops::{
    DryRunOptions, DryRunReport, FlashEvent, FlashOptions, FlashPlan, FlashReport,
    FlashWriteMethod, HidOnlyOrigin, WriteMode, check_target_id_match, dump_firmware_with_hid_only,
    enter_hid_only, run_dry_run, run_flash,
};
pub use ms213x_proto::regs::{TelemetryExt, TelemetryMirror};
pub use status::{EdidReadResult, LiveStatus, TelemetrySnapshot};
