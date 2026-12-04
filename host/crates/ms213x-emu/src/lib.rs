// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

//! 8051 CPU core, unified MS213x/MS213xS peripheral models, USB host harness,
//! `ucsim_51` cross-checkers, and offline firmware regression test suites.

pub mod cpu;
pub mod fixtures;
pub mod periph;
pub mod runner;
pub mod suites;

use std::path::PathBuf;

use ms213x_fwtool::FwtoolError;
use ms213x_proto::ProtoError;
use thiserror::Error;

/// Errors returned by `ms213x-emu` core, runners, and regression suites.
#[derive(Debug, Error)]
pub enum EmuError {
    #[error("I/O error on {path}: {source}")]
    IoPath {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("fwtool error: {0}")]
    Fwtool(#[from] FwtoolError),

    #[error("protocol error: {0}")]
    Proto(#[from] ProtoError),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("undefined 8051 opcode 0xA5 at PC 0x{pc:04X}")]
    UndefinedOpcode { pc: u16 },

    #[error("assertion failed: {0}")]
    Assertion(String),

    #[error("external tool failed (rc={code}): {cmd}")]
    Tool { code: i32, cmd: String },

    #[error("not yet implemented: {0}")]
    Unimplemented(&'static str),
}
