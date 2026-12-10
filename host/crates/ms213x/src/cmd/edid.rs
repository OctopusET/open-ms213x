// SPDX-License-Identifier: GPL-2.0-only

use std::path::PathBuf;

use ms213x_chip::{Device, EdidReadResult, EdidRuntimeReport};
use ms213x_hid::{DeviceSelector, HidTransport, Transport};
use ms213x_proto::cfg::prepare_runtime_edid;

use crate::{CliError, output};

#[derive(Debug, Clone)]
pub struct EdidCliArgs {
    pub raw_out: Option<PathBuf>,
    pub write_path: Option<PathBuf>,
    pub restore: bool,
    pub hpd_pulse: bool,
    pub hold_ms: u16,
}

fn format_runtime_output(rep: &EdidRuntimeReport, json: bool) -> Result<String, CliError> {
    if json {
        serde_json::to_string_pretty(rep)
            .map_err(|e| CliError::operational(format!("JSON serialization failed: {e}")))
    } else {
        Ok(output::format_edid_runtime_report(rep))
    }
}

pub fn run_with_device<T: Transport>(
    dev: &mut Device<T>,
    args: &EdidCliArgs,
    staged_edid: Option<&[u8]>,
    json: bool,
) -> Result<(), CliError> {
    if let Some(edid_bytes) = staged_edid {
        let rep = dev.upload_runtime_edid(edid_bytes, args.hold_ms)?;
        let text = format_runtime_output(&rep, json)?;
        if json {
            println!("{text}");
        } else {
            print!("{text}");
        }
        return Ok(());
    }

    if args.restore {
        let rep = dev.restore_runtime_edid(args.hold_ms)?;
        let text = format_runtime_output(&rep, json)?;
        if json {
            println!("{text}");
        } else {
            print!("{text}");
        }
        return Ok(());
    }

    if args.hpd_pulse {
        let rep = dev.pulse_hpd(args.hold_ms)?;
        let text = format_runtime_output(&rep, json)?;
        if json {
            println!("{text}");
        } else {
            print!("{text}");
        }
        return Ok(());
    }

    let res = dev.read_edid()?;

    if let Some(ref path) = args.raw_out {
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

pub fn run(selector: &DeviceSelector, args: EdidCliArgs, json: bool) -> Result<(), CliError> {
    let staged_edid = match args.write_path.as_ref() {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|e| {
                CliError::operational(format!("failed to read EDID {}: {e}", path.display()))
            })?;
            // Validate EDID locally before touching USB hardware.
            let _ =
                prepare_runtime_edid(&bytes).map_err(|e| CliError::operational(e.to_string()))?;
            Some(bytes)
        }
        None => None,
    };

    let transport = HidTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;
    run_with_device(&mut dev, &args, staged_edid.as_deref(), json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213x_hid::{MockOpenCfg, MockTransport};
    use ms213x_proto::cfg::{EdidRuntimeAction, MscfBody, TARGET_MS2131S};
    use ms213x_proto::chip::ChipModel;
    use ms213x_proto::edid::EDID_HEADER;

    fn make_base_edid_128() -> [u8; 128] {
        let mut blk = [0u8; 128];
        blk[0..8].copy_from_slice(&EDID_HEADER);
        blk[8] = 0x3D;
        blk[9] = 0xB3;
        blk[10..12].copy_from_slice(&0x2131u16.to_le_bytes());
        blk[18] = 1;
        blk[19] = 3;
        blk[126] = 0;
        let sum0 = blk[0..127].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        blk[127] = 0u8.wrapping_sub(sum0);
        blk
    }

    #[test]
    fn edid_cli_runtime_actions_human_and_json_roundtrip() {
        let cfg = MockOpenCfg::new(TARGET_MS2131S, 0x23, 0, 5, &MscfBody::default());
        let mut dev =
            Device::probe(MockTransport::for_model(ChipModel::Ms2131s).with_open_cfg(cfg)).unwrap();

        let edid128 = make_base_edid_128();
        let rep_wr = dev.upload_runtime_edid(&edid128, 200).unwrap();
        let txt_wr = format_runtime_output(&rep_wr, false).unwrap();
        assert!(txt_wr.contains("Action:       commit"));
        assert!(txt_wr.contains("HPD Hold:     200 ms (20 ticks)"));
        assert!(txt_wr.contains("Staged:       256 B (volatile; reverts on power cycle)"));
        let json_wr: serde_json::Value =
            serde_json::from_str(&format_runtime_output(&rep_wr, true).unwrap()).unwrap();
        assert_eq!(json_wr["action"], "commit");
        assert_eq!(json_wr["hold_ms"], 200);
        assert_eq!(json_wr["hold_ticks"], 20);
        assert_eq!(json_wr["bytes_staged"], 256);
        assert_eq!(json_wr["volatile"], true);
        assert_eq!(json_wr["summary"]["manufacturer"], "OMS");

        let rep_pulse = dev.pulse_hpd(150).unwrap();
        assert_eq!(rep_pulse.action, EdidRuntimeAction::HpdPulse);
        let txt_pulse = format_runtime_output(&rep_pulse, false).unwrap();
        assert!(txt_pulse.contains("Action:       hpd_pulse"));
        assert!(txt_pulse.contains("HPD Hold:     150 ms (15 ticks)"));

        let rep_rst = dev.restore_runtime_edid(100).unwrap();
        assert_eq!(rep_rst.action, EdidRuntimeAction::Restore);
        let json_rst: serde_json::Value =
            serde_json::from_str(&format_runtime_output(&rep_rst, true).unwrap()).unwrap();
        assert_eq!(json_rst["action"], "restore");
        assert_eq!(json_rst["hold_ticks"], 10);
        assert!(json_rst.get("summary").is_none());
    }
}
