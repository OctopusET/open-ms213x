// SPDX-License-Identifier: GPL-2.0-only

use ms213x_chip::Device;
use ms213x_hid::{DeviceSelector, UnifiedTransport};

use crate::{CliError, output};

pub fn run(selector: &DeviceSelector, json: bool) -> Result<(), CliError> {
    let transport = UnifiedTransport::open(selector)?;
    let dev = Device::probe(transport)?;
    if json {
        output::print_json(dev.info())?;
    } else {
        output::print_chip_info(dev.info());
    }
    Ok(())
}
