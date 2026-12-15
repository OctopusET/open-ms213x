// SPDX-License-Identifier: GPL-2.0-only

use serde::Serialize;

use ms213xtool::chip::{ChipInfo, Device};
use ms213xtool::hid::{DeviceSelector, Transport, UnifiedTransport};
use ms213xtool::proto::regs::{REG_PIN_MUX, SFR_P2, SFR_P3, SFR_SPIM_CFG, SFR_SPIM_CTRL};
use ms213xtool::proto::wire::{is_sfr_writable, sfr_info};

use crate::{CliError, WriteSpace, output};

#[derive(Debug, Clone, Copy)]
pub struct WriteOptions {
    pub space: WriteSpace,
    pub addr: u16,
    pub value: u8,
    pub mask: Option<u8>,
    pub apply: bool,
    pub force: bool,
}

#[derive(Debug, Serialize)]
struct WriteOutput {
    space: &'static str,
    addr: u16,
    sfr_name: Option<&'static str>,
    mask: Option<u8>,
    old: u8,
    new: u8,
    readback: Option<u8>,
    dry_run: bool,
    written: bool,
    warnings: Vec<String>,
}

fn evaluate_hazards(
    info: &ChipInfo,
    space: WriteSpace,
    addr: u16,
    old: u8,
    new: u8,
) -> Vec<String> {
    let mut warnings = Vec::new();

    if info.usb.pid == 0x0001 {
        warnings.push(
            "device is in 345f:0001 recovery mode; register writes may disrupt recovery".into(),
        );
    }

    match space {
        WriteSpace::Xdata => {
            if addr == 0xDDFF && new == 0x5A {
                warnings
                    .push("0xDDFF = 0x5A triggers soft USB re-enumeration (0xB6 DD FF 5A)".into());
            }
            if (addr == 0x7F02 || addr == 0x3F02) && new != 0 {
                warnings.push(format!(
                    "0x{addr:04X} is XRAM_REENUM_FLAG; writing non-zero triggers USB re-enumeration"
                ));
            }
            if (0x1FD0..=0x1FFF).contains(&addr) {
                warnings.push(format!(
                    "0x{addr:04X} lies in the Mask ROM boot header mirror (0x1FD0..=0x1FFF)"
                ));
            }
            if (0xE000..=0xEFFF).contains(&addr) {
                warnings.push(format!(
                    "0x{addr:04X} is in 32-bit latched HDMI RX MMIO (0xE000..=0xEFFF); \
                     a single-byte write splits a 4-byte transaction and may wedge HDMI RX"
                ));
            }
            if addr == REG_PIN_MUX && (old & 0x10) != 0 && (new & 0x10) == 0 {
                warnings.push(
                    "clearing PIN_MUX (0xF01F) bit 4 (0x10) disables the SPI flash master pins"
                        .into(),
                );
            }
        }
        WriteSpace::Sfr => {
            let sfr = addr as u8;
            if matches!(sfr, SFR_P2 | SFR_P3) {
                warnings.push(format!(
                    "SFR 0x{sfr:02X} drives SPI CS# and external codec I2C lines"
                ));
            } else if matches!(sfr, SFR_SPIM_CFG | SFR_SPIM_CTRL) {
                warnings.push(format!(
                    "SFR 0x{sfr:02X} controls the SPI flash master peripheral"
                ));
            }
        }
    }

    warnings
}

fn validate_write_options(opts: WriteOptions) -> Result<(), CliError> {
    if opts.mask == Some(0) {
        return Err(CliError::usage("--mask must be non-zero (0x01..=0xFF)"));
    }
    match opts.space {
        WriteSpace::Xdata => {
            if opts.addr < 0x0100 {
                return Err(CliError::usage(format!(
                    "XDATA address 0x{:04X} out of range 0x0100..=0xFFFF (IDATA is not writable)",
                    opts.addr
                )));
            }
        }
        WriteSpace::Sfr => {
            if !(0x80..=0xFE).contains(&opts.addr) {
                return Err(CliError::usage(format!(
                    "SFR address 0x{:04X} out of range 0x80..=0xFE",
                    opts.addr
                )));
            }
        }
    }
    Ok(())
}

fn run_with_device<T: Transport>(
    dev: &mut Device<T>,
    opts: WriteOptions,
) -> Result<WriteOutput, CliError> {
    validate_write_options(opts)?;

    let (space_name, old, sfr_name) = match opts.space {
        WriteSpace::Xdata => ("xdata", dev.read_xdata_u8(opts.addr)?, None),
        WriteSpace::Sfr => {
            let sfr = opts.addr as u8;
            if !is_sfr_writable(dev.info().family, sfr) {
                return Err(CliError::usage(format!(
                    "SFR 0x{sfr:02X} is not writable on {:?}",
                    dev.info().family
                )));
            }
            let name = sfr_info(dev.info().family, sfr).map(|s| s.name);
            ("sfr", dev.read_sfr(sfr)?, name)
        }
    };

    let new = match opts.mask {
        Some(mask) => (old & !mask) | (opts.value & mask),
        None => opts.value,
    };

    let warnings = evaluate_hazards(dev.info(), opts.space, opts.addr, old, new);

    if !opts.apply {
        return Ok(WriteOutput {
            space: space_name,
            addr: opts.addr,
            sfr_name,
            mask: opts.mask,
            old,
            new,
            readback: None,
            dry_run: true,
            written: false,
            warnings,
        });
    }

    if !warnings.is_empty() && !opts.force {
        return Err(CliError::operational(format!(
            "refusing hazardous write without --force: {}",
            warnings.join("; ")
        )));
    }

    let readback = match opts.space {
        WriteSpace::Xdata => {
            dev.write_xdata_u8(opts.addr, new)?;
            dev.read_xdata_u8(opts.addr)?
        }
        WriteSpace::Sfr => {
            let sfr = opts.addr as u8;
            dev.write_sfr(sfr, new)?;
            dev.read_sfr(sfr)?
        }
    };

    Ok(WriteOutput {
        space: space_name,
        addr: opts.addr,
        sfr_name,
        mask: opts.mask,
        old,
        new,
        readback: Some(readback),
        dry_run: false,
        written: true,
        warnings,
    })
}

pub fn run(selector: &DeviceSelector, opts: WriteOptions, json: bool) -> Result<(), CliError> {
    validate_write_options(opts)?;
    let transport = UnifiedTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;
    let out = run_with_device(&mut dev, opts)?;

    if json {
        output::print_json(&out)?;
        return Ok(());
    }

    for w in &out.warnings {
        eprintln!("warning: {w}");
    }

    let label = match opts.space {
        WriteSpace::Xdata => format!("XDATA 0x{:04X}", out.addr),
        WriteSpace::Sfr => format!(
            "SFR 0x{:02X} ({})",
            out.addr,
            out.sfr_name.unwrap_or("unknown")
        ),
    };
    let mask_suffix = match out.mask {
        Some(m) => format!(" [mask 0x{m:02X}]"),
        None => String::new(),
    };

    if out.dry_run {
        eprintln!(
            "warning: dry-run mode (no bytes written; pass --apply to write volatile register)"
        );
        println!(
            "DRY RUN {label}{mask_suffix}: 0x{:02X} -> 0x{:02X}",
            out.old, out.new
        );
    } else {
        let rb = out.readback.unwrap_or(out.new);
        println!(
            "WROTE {label}{mask_suffix}: 0x{:02X} -> 0x{:02X} (readback: 0x{rb:02X})",
            out.old, out.new
        );
        if rb != out.new {
            eprintln!(
                "warning: readback 0x{rb:02X} differs from written value 0x{:02X} (hardware or firmware may have modified it)",
                out.new
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213xtool::hid::MockTransport;
    use ms213xtool::proto::chip::ChipModel;

    fn mock_v2_device() -> Device<MockTransport> {
        let t = MockTransport::for_model(ChipModel::Ms2131)
            .with_xdata_slice(0xF015, &[0x16])
            .with_xdata_slice(0xF01D, &[0x82])
            .with_xdata_slice(0xF01F, &[0x10]);
        Device::probe(t).unwrap()
    }

    #[test]
    fn dry_run_is_default_and_writes_nothing() {
        let mut dev = mock_v2_device();
        let out = run_with_device(
            &mut dev,
            WriteOptions {
                space: WriteSpace::Xdata,
                addr: 0xF01D,
                value: 0x80,
                mask: None,
                apply: false,
                force: false,
            },
        )
        .unwrap();

        assert!(out.dry_run);
        assert!(!out.written);
        assert_eq!(out.old, 0x82);
        assert_eq!(out.new, 0x80);
        assert_eq!(out.readback, None);
        assert_eq!(dev.read_xdata_u8(0xF01D).unwrap(), 0x82);
    }

    #[test]
    fn apply_with_mask_performs_read_modify_write() {
        let mut dev = mock_v2_device();
        let out = run_with_device(
            &mut dev,
            WriteOptions {
                space: WriteSpace::Xdata,
                addr: 0xF015,
                value: 0x00,
                mask: Some(0x04),
                apply: true,
                force: false,
            },
        )
        .unwrap();

        assert!(!out.dry_run);
        assert!(out.written);
        assert_eq!(out.old, 0x16);
        assert_eq!(out.new, 0x12);
        assert_eq!(out.readback, Some(0x12));
        assert_eq!(dev.read_xdata_u8(0xF015).unwrap(), 0x12);
    }

    #[test]
    fn guards_block_hazardous_writes_until_force_is_passed() {
        let mut dev = mock_v2_device();

        let dry = run_with_device(
            &mut dev,
            WriteOptions {
                space: WriteSpace::Xdata,
                addr: REG_PIN_MUX,
                value: 0x00,
                mask: None,
                apply: false,
                force: false,
            },
        )
        .unwrap();
        assert!(!dry.warnings.is_empty());

        let err = run_with_device(
            &mut dev,
            WriteOptions {
                space: WriteSpace::Xdata,
                addr: REG_PIN_MUX,
                value: 0x00,
                mask: None,
                apply: true,
                force: false,
            },
        )
        .unwrap_err();
        assert!(err.message.contains("--force"));
        assert_eq!(dev.read_xdata_u8(REG_PIN_MUX).unwrap(), 0x10);

        let err_rx = run_with_device(
            &mut dev,
            WriteOptions {
                space: WriteSpace::Xdata,
                addr: 0xE260,
                value: 0x00,
                mask: None,
                apply: true,
                force: false,
            },
        )
        .unwrap_err();
        assert!(err_rx.message.contains("0xE000..=0xEFFF"));

        let forced = run_with_device(
            &mut dev,
            WriteOptions {
                space: WriteSpace::Xdata,
                addr: REG_PIN_MUX,
                value: 0x00,
                mask: None,
                apply: true,
                force: true,
            },
        )
        .unwrap();
        assert!(forced.written);
        assert_eq!(forced.readback, Some(0x00));
    }

    #[test]
    fn rejects_idata_and_unwritable_sfr_even_with_force() {
        let mut dev = mock_v2_device();

        let idata_err = run_with_device(
            &mut dev,
            WriteOptions {
                space: WriteSpace::Xdata,
                addr: 0x0050,
                value: 0x01,
                mask: None,
                apply: true,
                force: true,
            },
        )
        .unwrap_err();
        assert_eq!(idata_err.code, 2);

        for bad_sfr in [0x7Fu16, 0xFFu16, 0x81u16] {
            let sfr_err = run_with_device(
                &mut dev,
                WriteOptions {
                    space: WriteSpace::Sfr,
                    addr: bad_sfr,
                    value: 0x00,
                    mask: None,
                    apply: true,
                    force: true,
                },
            )
            .unwrap_err();
            assert_eq!(sfr_err.code, 2, "expected code 2 for SFR 0x{bad_sfr:02X}");
        }
    }
}
