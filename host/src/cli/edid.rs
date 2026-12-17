// SPDX-License-Identifier: GPL-2.0-only

use std::path::PathBuf;

use ms213xtool::chip::{Device, EdidReadResult, EdidRuntimeReport};
use ms213xtool::hid::{DeviceSelector, HidTransport, Transport};
use ms213xtool::proto::cfg::prepare_runtime_edid;
use ms213xtool::proto::edid_presets::{find_preset, list_presets, preset_names_csv};

use crate::{CliError, output};

#[derive(Debug, Clone)]
pub struct EdidCliArgs {
    pub raw_out: Option<PathBuf>,
    pub write_path: Option<PathBuf>,
    pub write_preset: Option<String>,
    pub restore: bool,
    pub hpd_pulse: bool,
    pub hold_ms: u16,
}

pub fn format_presets_json() -> Result<String, CliError> {
    let infos: Vec<_> = list_presets().iter().map(|p| p.info()).collect();
    serde_json::to_string_pretty(&infos)
        .map_err(|e| CliError::operational(format!("JSON serialization failed: {e}")))
}

pub fn run_presets(json: bool) -> Result<(), CliError> {
    if json {
        let text = format_presets_json()?;
        println!("{text}");
    } else {
        output::print_edid_presets(list_presets());
    }
    Ok(())
}

pub fn resolve_staged_edid(args: &EdidCliArgs) -> Result<Option<Vec<u8>>, CliError> {
    if args.write_path.is_some() && args.write_preset.is_some() {
        return Err(CliError::usage(
            "<FILE> and --preset cannot be used together",
        ));
    }
    if let Some(ref preset_name) = args.write_preset {
        let preset = find_preset(preset_name).ok_or_else(|| {
            CliError::usage(format!(
                "unknown EDID preset '{preset_name}' (available: {})",
                preset_names_csv()
            ))
        })?;
        let _ =
            prepare_runtime_edid(preset.bytes).map_err(|e| CliError::operational(e.to_string()))?;
        return Ok(Some(preset.bytes.to_vec()));
    }
    if let Some(ref path) = args.write_path {
        let bytes = std::fs::read(path).map_err(|e| {
            CliError::operational(format!("failed to read EDID {}: {e}", path.display()))
        })?;
        let _ = prepare_runtime_edid(&bytes).map_err(|e| CliError::operational(e.to_string()))?;
        return Ok(Some(bytes));
    }
    Ok(None)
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
                    "cannot write EDID output {}: {reason}",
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
    let staged_edid = resolve_staged_edid(&args)?;

    let transport = HidTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;
    run_with_device(&mut dev, &args, staged_edid.as_deref(), json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213xtool::hid::{MockOpenCfg, MockTransport};
    use ms213xtool::proto::cfg::{EdidRuntimeAction, MscfBody, TARGET_MS2131S};
    use ms213xtool::proto::chip::ChipModel;
    use ms213xtool::proto::edid::EDID_HEADER;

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

    #[test]
    fn edid_presets_json_and_human_table_list_all_six() {
        let json_text = format_presets_json().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        let arr = parsed.as_array().expect("JSON array");
        assert_eq!(arr.len(), 6);

        let names: Vec<&str> = arr
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "1080p60-2ch",
                "1080p60-5.1",
                "1440p60-2ch",
                "1440p30-2ch",
                "4k30-2ch",
                "fosdem-1080p60",
            ]
        );
        for item in arr {
            assert_eq!(item["size_bytes"], 256);
            assert!(item["preferred_timing"].as_str().is_some());
            assert!(item["audio_channels"].as_u64().is_some());
            assert!(item["description"].as_str().is_some());
        }

        let human = output::format_edid_presets(list_presets());
        for name in &names {
            assert!(human.contains(name), "human table missing {name}");
        }
    }

    #[test]
    fn edid_preset_stage_and_upload_via_mock_device() {
        let cfg = MockOpenCfg::new(TARGET_MS2131S, 0x23, 0, 5, &MscfBody::default());
        let mut dev =
            Device::probe(MockTransport::for_model(ChipModel::Ms2131s).with_open_cfg(cfg)).unwrap();

        for preset in list_presets() {
            let args = EdidCliArgs {
                raw_out: None,
                write_path: None,
                write_preset: Some(preset.name.to_string()),
                restore: false,
                hpd_pulse: false,
                hold_ms: 300,
            };
            let staged = resolve_staged_edid(&args).unwrap().expect("staged bytes");
            assert_eq!(staged.as_slice(), preset.bytes.as_slice());
            let rep = dev.upload_runtime_edid(&staged, args.hold_ms).unwrap();
            assert_eq!(rep.action, EdidRuntimeAction::Commit);
            assert_eq!(rep.bytes_staged, 256);
        }

        let bad = EdidCliArgs {
            raw_out: None,
            write_path: None,
            write_preset: Some("no-such-preset".to_string()),
            restore: false,
            hpd_pulse: false,
            hold_ms: 300,
        };
        let err = resolve_staged_edid(&bad).unwrap_err();
        assert_eq!(err.code, 2);
        assert!(err.message.contains("unknown EDID preset"));
        assert!(err.message.contains("fosdem-1080p60"));

        let conflict = EdidCliArgs {
            raw_out: None,
            write_path: Some(PathBuf::from("a.edid")),
            write_preset: Some("1080p60-2ch".to_string()),
            restore: false,
            hpd_pulse: false,
            hold_ms: 300,
        };
        let err = resolve_staged_edid(&conflict).unwrap_err();
        assert_eq!(err.code, 2);
        assert!(err.message.contains("cannot be used together"));
    }
}
