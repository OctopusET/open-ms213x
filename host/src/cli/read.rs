// SPDX-License-Identifier: GPL-2.0-only

use serde::Serialize;

use ms213xtool::chip::Device;
use ms213xtool::hid::{DeviceSelector, UnifiedTransport};
use ms213xtool::proto::wire::sfr_info;

use crate::{CliError, ReadSpace, output};

#[derive(Debug, Serialize)]
struct ReadOutput {
    space: &'static str,
    addr: u16,
    len: usize,
    sfr_name: Option<&'static str>,
    bytes: Vec<u8>,
}

pub fn run(
    selector: &DeviceSelector,
    space: ReadSpace,
    addr: u16,
    len: Option<usize>,
    json: bool,
) -> Result<(), CliError> {
    match space {
        ReadSpace::Xdata => {
            if len == Some(0) {
                return Err(CliError::usage("length must be >= 1"));
            }
        }
        ReadSpace::Idata => {
            if addr > 0xFF {
                return Err(CliError::usage(format!(
                    "IDATA address 0x{addr:04X} out of range 0x00..=0xFF"
                )));
            }
            if len == Some(0) {
                return Err(CliError::usage("length must be >= 1"));
            }
        }
        ReadSpace::Sfr => {
            if !(0x80..=0xFE).contains(&addr) {
                return Err(CliError::usage(format!(
                    "SFR address 0x{addr:04X} out of range 0x80..=0xFE"
                )));
            }
            if len.is_some_and(|l| l != 1) {
                return Err(CliError::usage("SFR read reads exactly 1 byte at a time"));
            }
        }
    }

    let transport = UnifiedTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;

    let (space_name, bytes, sfr_name) = match space {
        ReadSpace::Xdata => {
            let count = len.unwrap_or(16);
            ("xdata", dev.read_xdata(addr, count)?, None)
        }
        ReadSpace::Idata => {
            let count = len.unwrap_or(16);
            ("idata", dev.read_idata(addr as u8, count)?, None)
        }
        ReadSpace::Sfr => {
            let sfr = addr as u8;
            let val = dev.read_sfr(sfr)?;
            let name = sfr_info(dev.info().family, sfr).map(|s| s.name);
            ("sfr", vec![val], name)
        }
    };

    if json {
        output::print_json(&ReadOutput {
            space: space_name,
            addr,
            len: bytes.len(),
            sfr_name,
            bytes,
        })?;
    } else if space == ReadSpace::Sfr {
        println!(
            "SFR 0x{:02X} ({}): 0x{:02X} ({})",
            addr,
            sfr_name.unwrap_or("unknown"),
            bytes[0],
            bytes[0]
        );
    } else {
        output::print_hex_dump(addr, &bytes);
    }

    Ok(())
}
