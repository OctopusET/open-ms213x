// SPDX-License-Identifier: GPL-2.0-only

use ms213xtool::chip::{Device, TestgenReport};
use ms213xtool::hid::{DeviceSelector, HidTransport, Transport};
use ms213xtool::proto::cfg::TestgenMode;

use crate::{CliError, output};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestgenCliAction {
    Status,
    Set { mode: TestgenMode, force: bool },
}

fn format_output(rep: &TestgenReport, json: bool) -> Result<String, CliError> {
    if json {
        serde_json::to_string_pretty(rep)
            .map_err(|e| CliError::operational(format!("JSON serialization failed: {e}")))
    } else {
        Ok(output::format_testgen_report(rep))
    }
}

pub fn run_with_device<T: Transport>(
    dev: &mut Device<T>,
    action: TestgenCliAction,
    json: bool,
) -> Result<TestgenReport, CliError> {
    let rep = match action {
        TestgenCliAction::Status => dev.get_testgen()?,
        TestgenCliAction::Set { mode, force } => dev.set_testgen(mode, force)?,
    };
    let text = format_output(&rep, json)?;
    if json {
        println!("{text}");
    } else {
        print!("{text}");
    }
    Ok(rep)
}

pub fn run(
    selector: &DeviceSelector,
    action: TestgenCliAction,
    json: bool,
) -> Result<(), CliError> {
    let transport = HidTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;
    let _ = run_with_device(&mut dev, action, json)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms213xtool::chip::ChipError;
    use ms213xtool::hid::{MockOpenCfg, MockTransport};
    use ms213xtool::proto::cfg::{CAP2_COLD_RESET, CAP2_LIVE_OSD, CAP2_TESTGEN, MscfBody};
    use ms213xtool::proto::chip::ChipModel;

    fn mock_s_open() -> MockTransport {
        let cfg = MockOpenCfg::new(0x33, 0x6F, 0, 4, &MscfBody::default())
            .with_cap2_flags(CAP2_COLD_RESET | CAP2_TESTGEN | CAP2_LIVE_OSD);
        MockTransport::for_model(ChipModel::Ms2131s).with_open_cfg(cfg)
    }

    #[test]
    fn testgen_status_set_and_off_roundtrip() {
        let mut dev = Device::probe(mock_s_open()).expect("probe");
        let st = run_with_device(&mut dev, TestgenCliAction::Status, false).expect("status");
        assert_eq!(st.mode, TestgenMode::Off);
        assert!(!st.active);

        for mode in [
            TestgenMode::Smpte,
            TestgenMode::Checker,
            TestgenMode::Ramp,
            TestgenMode::Avsync,
        ] {
            let rep = run_with_device(&mut dev, TestgenCliAction::Set { mode, force: true }, true)
                .expect("set mode");
            assert_eq!(rep.mode, mode);
            assert!(rep.force);
            assert!(rep.active);
            assert!(rep.volatile);
        }

        let off = run_with_device(
            &mut dev,
            TestgenCliAction::Set {
                mode: TestgenMode::Off,
                force: false,
            },
            false,
        )
        .expect("off");
        assert_eq!(off.mode, TestgenMode::Off);
        assert!(!off.force);
        assert!(!off.active);
    }

    #[test]
    fn testgen_refused_on_v2_stock_and_recovery() {
        // Stock firmware (no open_cfg)
        let mut stock = Device::probe(MockTransport::for_model(ChipModel::Ms2131s)).expect("probe");
        let err = stock
            .set_testgen(TestgenMode::Smpte, false)
            .expect_err("stock refused");
        assert!(matches!(err, ChipError::StockFirmwareConfigRefused));

        // V2 open firmware (cap2_flags == 0)
        let v2_cfg = MockOpenCfg::new(0x31, 0x81, 0, 4, &MscfBody::default()).with_cap2_flags(0);
        let mut v2 =
            Device::probe(MockTransport::for_model(ChipModel::Ms2131).with_open_cfg(v2_cfg))
                .expect("probe");
        let err = v2
            .set_testgen(TestgenMode::Smpte, false)
            .expect_err("v2 unsupported");
        assert!(matches!(err, ChipError::OpenCfgUnsupportedFeature(_)));

        // Recovery mode
        let rec_cfg = MockOpenCfg::new(0x33, 0x6F, 0, 4, &MscfBody::default())
            .with_cap2_flags(CAP2_COLD_RESET | CAP2_TESTGEN | CAP2_LIVE_OSD)
            .with_recovery(true);
        let mut rec =
            Device::probe(MockTransport::for_model(ChipModel::Ms2131s).with_open_cfg(rec_cfg))
                .expect("probe");
        let err = rec
            .set_testgen(TestgenMode::Avsync, false)
            .expect_err("recovery refused");
        assert!(matches!(err, ChipError::OpenCfgRecoveryMode));
    }
}
