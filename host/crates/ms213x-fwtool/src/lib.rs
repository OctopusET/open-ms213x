// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

//! Firmware build driver (`sdcc-build`, `stage`), `3C C3` container packer (`mkimage`),
//! static binary/map analyzer (`check-static`), and OSD bitmap generator (`gen-osd-logo`).

pub mod check_static;
pub mod ihex;
pub mod map;
pub mod mkimage;
pub mod osd;
pub mod sdcc_build;

use std::path::PathBuf;

use ms213x_proto::ProtoError;
use thiserror::Error;

/// Errors returned by `ms213x-fwtool` library operations and CLI subcommands.
#[derive(Debug, Error)]
pub enum FwtoolError {
    #[error("I/O error on {path}: {source}")]
    IoPath {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("protocol/container error: {0}")]
    Proto(#[from] ProtoError),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Intel HEX parse error (line {line}): {msg}")]
    Ihex { line: usize, msg: String },

    #[error("check failed: {0}")]
    Check(String),

    #[error("command failed (rc={code}): {cmd}")]
    Command { code: i32, cmd: String },

    #[error("not yet implemented: {0}")]
    Unimplemented(&'static str),
}
