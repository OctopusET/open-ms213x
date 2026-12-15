// SPDX-License-Identifier: GPL-2.0-only

use std::path::Path;

use ms213xtool::proto::image::{extract_image_edids, parse_image};

use crate::{CliError, output};

pub fn run(file: &Path, extract_edid: Option<&Path>, json: bool) -> Result<u8, CliError> {
    let data = std::fs::read(file)?;
    let report = parse_image(&data).map_err(|e| CliError::operational(e.to_string()))?;

    if let Some(edid_out) = extract_edid {
        let edids = extract_image_edids(&data).map_err(|e| CliError::operational(e.to_string()))?;
        let Some((off, raw)) = edids.first() else {
            return Err(CliError::operational(format!(
                "no valid embedded EDID found in {}",
                file.display()
            )));
        };
        std::fs::write(edid_out, raw)?;
        eprintln!(
            "extracted {} bytes of EDID from offset 0x{off:04X} -> {}",
            raw.len(),
            edid_out.display()
        );
    }

    if json {
        output::print_json(&report)?;
    } else {
        output::print_image_report(&file.display().to_string(), &report);
    }

    let mscf_ok = report.mscf.as_ref().is_none_or(|m| m.crc_ok);
    Ok(
        if report.header_checksum_ok && report.code_checksum_ok && mscf_ok {
            0
        } else {
            1
        },
    )
}
