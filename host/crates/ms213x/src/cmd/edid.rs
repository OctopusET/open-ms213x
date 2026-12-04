// SPDX-License-Identifier: GPL-2.0-only

use std::path::Path;

use ms213x_chip::{Device, EdidReadResult};
use ms213x_hid::{DeviceSelector, HidTransport};

use crate::{CliError, output};

pub fn run(selector: &DeviceSelector, raw_out: Option<&Path>, json: bool) -> Result<(), CliError> {
    let transport = HidTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;
    let res = dev.read_edid()?;

    if let Some(path) = raw_out {
        match &res {
            EdidReadResult::Found { raw, .. } => {
                std::fs::write(path, raw)?;
                eprintln!(
                    "wrote {} bytes of raw EDID to {}",
                    raw.len(),
                    path.display()
                );
            }
            EdidReadResult::Unavailable { reason, .. } => {
                return Err(CliError::operational(format!(
                    "cannot write --raw {}: {reason}",
                    path.display()
                )));
            }
        }
    }

    if json {
        output::print_json(&res)?;
    } else {
        output::print_edid_read_result(&res);
    }
    Ok(())
}
