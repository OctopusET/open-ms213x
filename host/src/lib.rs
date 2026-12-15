// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

//! Protocol, HID transport, and high-level device API for MacroSilicon MS213x capture chips.

pub mod proto;

#[cfg(feature = "hid")]
pub mod hid;

#[cfg(feature = "hid")]
pub mod chip;
