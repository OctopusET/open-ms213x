// SPDX-License-Identifier: GPL-2.0-only

use std::path::{Path, PathBuf};

pub mod cfg;
pub mod codec;
pub mod flash;
pub mod m1;
pub mod m2;
pub mod m3;
pub mod m4;
pub mod m5;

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
