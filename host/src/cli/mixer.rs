// SPDX-License-Identifier: GPL-2.0-only

use serde::Serialize;

use ms213xtool::chip::Device;
use ms213xtool::hid::{DeviceSelector, HidTransport, Transport};
use ms213xtool::proto::audio::{
    MixerCaptureSource, MixerMonitorSource, MixerParam, MixerState, format_balance_label,
};
use ms213xtool::proto::cfg::parse_bool_str;
use ms213xtool::proto::wire::NvsStatus;

use crate::{CliError, MixerCommand, output};

#[derive(Debug, Clone, Serialize)]
struct MixerSetOutput {
    key: &'static str,
    param_id: u8,
    raw_value: u8,
    value: String,
    volatile: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    nvs: Option<NvsStatus>,
}

#[derive(Debug, Clone, Serialize)]
struct MixerSaveOutput {
    saved: bool,
    volatile: bool,
    state: MixerState,
    nvs: NvsStatus,
}

#[derive(Debug, Clone, Serialize)]
struct MixerResetOutput {
    reset: bool,
    volatile: bool,
    state: MixerState,
}

pub fn validate_mixer_args(action: Option<&MixerCommand>, save: bool) -> Result<(), CliError> {
    if save && matches!(action, Some(MixerCommand::Get | MixerCommand::Reset)) {
        return Err(CliError::usage(
            "--save can only be used standalone (`ms213xtool mixer --save`) or with `ms213xtool mixer set <KEY> <VALUE> --save`",
        ));
    }
    Ok(())
}

pub fn parse_mixer_key_value(key: &str, value: &str) -> Result<(MixerParam, u8), CliError> {
    let norm = key.trim().to_ascii_lowercase().replace('-', "_");
    match norm.as_str() {
        "capture" | "capture_source" => {
            let v: MixerCaptureSource = value.parse().map_err(CliError::usage)?;
            Ok((MixerParam::Capture, v.to_raw()))
        }
        "monitor" | "monitor_source" | "headphone" => {
            let v: MixerMonitorSource = value.parse().map_err(CliError::usage)?;
            Ok((MixerParam::Monitor, v.to_raw()))
        }
        "balance" | "mix_balance" => {
            let v = parse_u8_value("balance", value, 0, 255)?;
            Ok((MixerParam::Balance, v))
        }
        "mic_gain" | "pga" | "pga_gain" => {
            let v = parse_u8_value("mic_gain", value, 0, 63)?;
            Ok((MixerParam::MicGain, v))
        }
        "mic_mute" => {
            let v =
                parse_bool_str("mic_mute", value).map_err(|e| CliError::usage(e.to_string()))?;
            Ok((MixerParam::MicMute, u8::from(v)))
        }
        "adc_vol" | "mic_vol" => {
            let v = parse_u8_value("adc_vol", value, 0, 255)?;
            Ok((MixerParam::AdcVol, v))
        }
        "hp_vol" | "dac_vol" | "headphone_vol" => {
            let v = parse_u8_value("hp_vol", value, 0, 255)?;
            Ok((MixerParam::HpVol, v))
        }
        "hp_mute" | "dac_mute" | "headphone_mute" => {
            let v = parse_bool_str("hp_mute", value).map_err(|e| CliError::usage(e.to_string()))?;
            Ok((MixerParam::HpMute, u8::from(v)))
        }
        _ => Err(CliError::usage(format!(
            "unknown mixer key '{key}' (valid: capture, monitor, balance, mic_gain, mic_mute, adc_vol, hp_vol, hp_mute)"
        ))),
    }
}

fn parse_u8_value(name: &str, raw: &str, min: u8, max: u8) -> Result<u8, CliError> {
    let s = raw.trim();
    let val = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u8::from_str_radix(hex, 16)
    } else {
        s.parse::<u8>()
    }
    .map_err(|_| {
        CliError::usage(format!(
            "invalid integer '{raw}' for {name} (expected {min}..={max})"
        ))
    })?;

    if val < min || val > max {
        return Err(CliError::usage(format!(
            "{name} value {val} out of range ({min}..={max})"
        )));
    }
    Ok(val)
}

pub fn format_mixer_state(st: &MixerState) -> String {
    let adc_db = match st.adc_vol_db {
        Some(db) => format!("{db:+.1} dB"),
        None => "mute".to_string(),
    };
    let hp_db = match st.hp_vol_db {
        Some(db) => format!("{db:+.1} dB"),
        None => "mute".to_string(),
    };
    format!(
        "Capture Source:  {}\n\
         Monitor Source:  {}\n\
         Mix Balance:     {} ({})\n\
         Mic PGA Gain:    {} ({:+.2} dB)\n\
         Mic Mute:        {}\n\
         ADC Volume:      {} ({adc_db})\n\
         Headphone Vol:   {} ({hp_db})\n\
         Headphone Mute:  {}\n\
         Mic Jack:        {}\n\
         CJC8988 Codec:   {}\n\
         USB Audio OUT:   {}\n",
        st.capture,
        st.monitor,
        st.balance,
        format_balance_label(st.balance),
        st.mic_gain,
        st.mic_gain_db,
        if st.mic_mute { "muted" } else { "unmuted" },
        st.adc_vol,
        st.hp_vol,
        if st.hp_mute { "muted" } else { "unmuted" },
        if st.mic_plugged {
            "plugged"
        } else {
            "unplugged"
        },
        if st.codec_inited {
            "ready"
        } else {
            "not detected"
        },
        if st.uac_out_active {
            "streaming"
        } else {
            "idle"
        },
    )
}

#[allow(dead_code)]
pub fn run_with_device<T: Transport>(
    dev: &mut Device<T>,
    action: MixerCommand,
    json: bool,
) -> Result<(), CliError> {
    run_with_device_opts(dev, Some(action), false, json)
}

pub fn run_with_device_opts<T: Transport>(
    dev: &mut Device<T>,
    action: Option<MixerCommand>,
    save: bool,
    json: bool,
) -> Result<(), CliError> {
    validate_mixer_args(action.as_ref(), save)?;

    let action = match action {
        None if save => {
            let st = dev.read_mixer()?;
            let nvs = dev.save_cfg_nvs()?;
            if json {
                output::print_json(&MixerSaveOutput {
                    saved: true,
                    volatile: false,
                    state: st,
                    nvs,
                })?;
            } else {
                print!("{}", format_mixer_state(&st));
                println!(
                    "Saved config and mixer settings to SPI flash NVS (sector={}, slot={}, seq_lo={}).",
                    nvs.active_sector, nvs.active_slot, nvs.seq_lo
                );
            }
            return Ok(());
        }
        None => MixerCommand::Get,
        Some(act) => act,
    };

    match action {
        MixerCommand::Get => {
            let st = dev.read_mixer()?;
            if json {
                output::print_json(&st)?;
            } else {
                print!("{}", format_mixer_state(&st));
            }
            Ok(())
        }
        MixerCommand::Set { key, value } => {
            let (param, raw_val) = parse_mixer_key_value(&key, &value)?;
            let applied = dev.set_mixer_param(param, raw_val)?;
            let nvs = if save {
                Some(dev.save_cfg_nvs()?)
            } else {
                None
            };
            let out = MixerSetOutput {
                key: param.name(),
                param_id: param.id(),
                raw_value: applied,
                value: param.format_raw_value(applied),
                volatile: nvs.is_none(),
                nvs,
            };
            if json {
                output::print_json(&out)?;
            } else if let Some(nvs) = out.nvs {
                println!(
                    "set {} = {} and saved to SPI flash NVS (sector={}, slot={})",
                    out.key, out.value, nvs.active_sector, nvs.active_slot
                );
            } else {
                println!(
                    "set {} = {} (volatile RAM; resets on unplug)",
                    out.key, out.value
                );
            }
            Ok(())
        }
        MixerCommand::Reset => {
            dev.reset_mixer()?;
            let st = dev.read_mixer()?;
            let out = MixerResetOutput {
                reset: true,
                volatile: true,
                state: st,
            };
            if json {
                output::print_json(&out)?;
            } else {
                println!("reset audio mixer to boot defaults (volatile RAM)");
                print!("{}", format_mixer_state(&out.state));
            }
            Ok(())
        }
    }
}

pub fn run(
    selector: &DeviceSelector,
    action: Option<MixerCommand>,
    save: bool,
    json: bool,
) -> Result<(), CliError> {
    validate_mixer_args(action.as_ref(), save)?;
    if let Some(MixerCommand::Set { ref key, ref value }) = action {
        let _ = parse_mixer_key_value(key, value)?;
    }

    let transport = HidTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;
    run_with_device_opts(&mut dev, action, save, json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213xtool::chip::ChipError;
    use ms213xtool::hid::{MockOpenCfg, MockTransport};
    use ms213xtool::proto::cfg::{
        CAP_EXT_CODEC, CAP_FLASH_SAVE, CAP_HDMI_TX, CAP_S_SERIES, CAP_SPDIF_OUT, CAP2_AUDIO_MIXER,
        CAP2_COLD_RESET, CAP2_UAC_OUT, MscfBody, MscfSource, TARGET_MS2130S, TARGET_MS2131S,
    };
    use ms213xtool::proto::chip::ChipModel;

    fn mock_ms2131s(uac_out: bool) -> Device<MockTransport> {
        let caps = CAP_HDMI_TX | CAP_SPDIF_OUT | CAP_EXT_CODEC | CAP_S_SERIES;
        let mut cap2 = CAP2_COLD_RESET | CAP2_AUDIO_MIXER;
        if uac_out {
            cap2 |= CAP2_UAC_OUT;
        }
        let cfg =
            MockOpenCfg::new(TARGET_MS2131S, caps, 0, 4, &MscfBody::default()).with_cap2(cap2);
        Device::probe(MockTransport::for_model(ChipModel::Ms2131s).with_open_cfg(cfg)).unwrap()
    }

    #[test]
    fn parse_mixer_keys_and_reject_invalid_values() {
        assert_eq!(
            parse_mixer_key_value("capture", "hdmi").unwrap(),
            (MixerParam::Capture, 1)
        );
        assert_eq!(
            parse_mixer_key_value("capture", "mic").unwrap(),
            (MixerParam::Capture, 2)
        );
        assert_eq!(
            parse_mixer_key_value("capture", "mix").unwrap(),
            (MixerParam::Capture, 3)
        );
        assert_eq!(
            parse_mixer_key_value("monitor", "usb_out").unwrap(),
            (MixerParam::Monitor, 2)
        );
        assert_eq!(
            parse_mixer_key_value("monitor", "mix_usb").unwrap(),
            (MixerParam::Monitor, 3)
        );
        assert_eq!(
            parse_mixer_key_value("balance", "64").unwrap(),
            (MixerParam::Balance, 64)
        );
        assert_eq!(
            parse_mixer_key_value("mic_gain", "0x23").unwrap(),
            (MixerParam::MicGain, 0x23)
        );
        assert_eq!(
            parse_mixer_key_value("mic_mute", "on").unwrap(),
            (MixerParam::MicMute, 1)
        );
        assert_eq!(
            parse_mixer_key_value("adc_vol", "195").unwrap(),
            (MixerParam::AdcVol, 195)
        );
        assert_eq!(
            parse_mixer_key_value("hp_vol", "232").unwrap(),
            (MixerParam::HpVol, 232)
        );
        assert_eq!(
            parse_mixer_key_value("hp_mute", "false").unwrap(),
            (MixerParam::HpMute, 0)
        );

        assert!(parse_mixer_key_value("mic_gain", "64").is_err());
        assert!(parse_mixer_key_value("capture", "bogus").is_err());
        assert!(parse_mixer_key_value("no_such_key", "1").is_err());
    }

    #[test]
    fn mixer_get_set_reset_roundtrip_on_mock_ms2131s() {
        let mut dev = mock_ms2131s(true);

        let st0 = dev.read_mixer().unwrap();
        assert_eq!(st0.capture, MixerCaptureSource::Auto);
        assert_eq!(st0.monitor, MixerMonitorSource::Hdmi);
        assert_eq!(st0.balance, 128);
        assert_eq!(st0.mic_gain, 0x23);
        assert_eq!(st0.adc_vol, 0xC3);
        assert_eq!(st0.hp_vol, 0xE8);
        assert!(!st0.mic_mute);
        assert!(!st0.hp_mute);
        assert!(st0.codec_inited);

        let txt = format_mixer_state(&st0);
        assert!(txt.contains("Capture Source:  auto"));
        assert!(txt.contains("Monitor Source:  hdmi"));
        assert!(txt.contains("Mic PGA Gain:    35 (+9.00 dB)"));
        assert!(txt.contains("Headphone Vol:   232 (-11.5 dB)"));

        run_with_device(
            &mut dev,
            MixerCommand::Set {
                key: "capture".into(),
                value: "mix".into(),
            },
            false,
        )
        .unwrap();
        run_with_device(
            &mut dev,
            MixerCommand::Set {
                key: "monitor".into(),
                value: "usb_out".into(),
            },
            true,
        )
        .unwrap();
        run_with_device(
            &mut dev,
            MixerCommand::Set {
                key: "balance".into(),
                value: "200".into(),
            },
            false,
        )
        .unwrap();
        run_with_device(
            &mut dev,
            MixerCommand::Set {
                key: "mic_gain".into(),
                value: "48".into(),
            },
            false,
        )
        .unwrap();
        run_with_device(
            &mut dev,
            MixerCommand::Set {
                key: "mic_mute".into(),
                value: "true".into(),
            },
            false,
        )
        .unwrap();
        run_with_device(
            &mut dev,
            MixerCommand::Set {
                key: "hp_vol".into(),
                value: "240".into(),
            },
            false,
        )
        .unwrap();

        let st1 = dev.read_mixer().unwrap();
        assert_eq!(st1.capture, MixerCaptureSource::Mix);
        assert_eq!(st1.monitor, MixerMonitorSource::UsbOut);
        assert_eq!(st1.balance, 200);
        assert_eq!(st1.mic_gain, 48);
        assert!(st1.mic_mute);
        assert_eq!(st1.hp_vol, 240);

        run_with_device(&mut dev, MixerCommand::Reset, true).unwrap();
        let st2 = dev.read_mixer().unwrap();
        assert_eq!(st2.capture, MixerCaptureSource::Auto);
        assert_eq!(st2.monitor, MixerMonitorSource::Hdmi);
        assert_eq!(st2.balance, 128);
        assert_eq!(st2.mic_gain, 0x23);
        assert!(!st2.mic_mute);
        assert_eq!(st2.hp_vol, 0xE8);
    }

    #[test]
    fn mixer_enforces_uac_out_ext_codec_and_recovery_gates() {
        let mut no_uac_out = mock_ms2131s(false);
        assert!(matches!(
            no_uac_out.set_mixer_param(MixerParam::Monitor, 2),
            Err(ChipError::OpenCfgUnsupportedFeature(_))
        ));
        assert!(matches!(
            no_uac_out.set_mixer_param(MixerParam::Monitor, 3),
            Err(ChipError::OpenCfgUnsupportedFeature(_))
        ));
        assert_eq!(
            no_uac_out.set_mixer_param(MixerParam::Monitor, 1).unwrap(),
            1
        );

        let cfg_30s = MockOpenCfg::new(TARGET_MS2130S, CAP_S_SERIES, 0, 4, &MscfBody::default());
        let mut dev_30s =
            Device::probe(MockTransport::for_model(ChipModel::Ms2130s).with_open_cfg(cfg_30s))
                .unwrap();
        assert!(matches!(
            dev_30s.read_mixer(),
            Err(ChipError::OpenCfgUnsupportedFeature(_))
        ));

        let caps = CAP_HDMI_TX | CAP_SPDIF_OUT | CAP_EXT_CODEC | CAP_S_SERIES;
        let cfg_rec =
            MockOpenCfg::new(TARGET_MS2131S, caps, 0, 4, &MscfBody::default()).with_recovery(true);
        let mut dev_rec =
            Device::probe(MockTransport::for_model(ChipModel::Ms2131s).with_open_cfg(cfg_rec))
                .unwrap();
        assert!(matches!(
            dev_rec.set_mixer_param(MixerParam::MicGain, 35),
            Err(ChipError::OpenCfgRecoveryMode)
        ));
    }

    #[test]
    fn mixer_nvs_save_and_validation_matrix() {
        let caps = CAP_HDMI_TX | CAP_SPDIF_OUT | CAP_EXT_CODEC | CAP_FLASH_SAVE | CAP_S_SERIES;
        let cap2 = CAP2_COLD_RESET | CAP2_AUDIO_MIXER | CAP2_UAC_OUT;
        let cfg =
            MockOpenCfg::new(TARGET_MS2131S, caps, 0, 6, &MscfBody::default()).with_cap2(cap2);
        let mut dev =
            Device::probe(MockTransport::for_model(ChipModel::Ms2131s).with_open_cfg(cfg)).unwrap();

        run_with_device_opts(
            &mut dev,
            Some(MixerCommand::Set {
                key: "capture".into(),
                value: "mix".into(),
            }),
            true,
            true,
        )
        .unwrap();
        assert_eq!(
            dev.probe_open_cfg().unwrap().unwrap().cfg_source,
            MscfSource::FlashNvs
        );
        let nvs = dev.read_nvs_status().unwrap();
        assert!(nvs.has_saved);
        assert!(nvs.mixer_saved);
        assert_eq!(nvs.seq_lo, 1);

        run_with_device_opts(&mut dev, None, true, false).unwrap();
        let nvs2 = dev.read_nvs_status().unwrap();
        assert_eq!(nvs2.seq_lo, 2);

        assert_eq!(
            validate_mixer_args(Some(&MixerCommand::Get), true)
                .unwrap_err()
                .code,
            2
        );
        assert_eq!(
            validate_mixer_args(Some(&MixerCommand::Reset), true)
                .unwrap_err()
                .code,
            2
        );
    }
}
