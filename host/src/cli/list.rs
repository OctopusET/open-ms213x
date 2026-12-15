// SPDX-License-Identifier: GPL-2.0-only

use ms213xtool::hid::{DeviceSelector, enumerate_devices_filtered};

use crate::{CliError, output};

pub fn run(selector: &DeviceSelector, json: bool) -> Result<(), CliError> {
    let filtered = enumerate_devices_filtered(selector)?;

    if json {
        output::print_json(&filtered)?;
    } else {
        output::print_device_list(&filtered);
    }
    Ok(())
}
