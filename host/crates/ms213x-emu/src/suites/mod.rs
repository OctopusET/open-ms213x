// SPDX-License-Identifier: GPL-2.0-only

//! Firmware regression test suites (`m1`..`m5`, `cfg`, `flash`, `codec`).

use std::path::{Path, PathBuf};

pub mod cfg;
pub mod codec;
pub mod flash;
pub mod m1;
pub mod m2;
pub mod m3;
pub mod m4;
pub mod m5;

/// Locate a per-TU sibling file (`.asm`/`.rst`) for `map_path`, supporting both
/// flat Meson `<variant>__<filename>` naming and per-directory `<filename>`.
pub(crate) fn variant_sibling(map_path: &Path, filename: &str) -> PathBuf {
    let dir = map_path.parent().unwrap_or_else(|| Path::new("."));
    if let Some(stem) = map_path.file_stem().and_then(|s| s.to_str()) {
        let prefixed = dir.join(format!("{stem}__{filename}"));
        if prefixed.is_file() {
            return prefixed;
        }
    }
    dir.join(filename)
}
