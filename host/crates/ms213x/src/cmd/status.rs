// SPDX-License-Identifier: GPL-2.0-only

use std::thread;
use std::time::Duration;

use ms213x_chip::Device;
use ms213x_hid::{DeviceSelector, HidTransport};

use crate::{CliError, output};

const MIN_WATCH_MS: u64 = 200;

fn format_status_json<T: serde::Serialize>(value: &T, watch: bool) -> Result<String, CliError> {
    if watch {
        serde_json::to_string(value)
    } else {
        serde_json::to_string_pretty(value)
    }
    .map_err(|e| CliError::operational(format!("JSON serialization failed: {e}")))
}

pub fn run(selector: &DeviceSelector, watch_ms: Option<u64>, json: bool) -> Result<(), CliError> {
    if let Some(ms) = watch_ms
        && ms < MIN_WATCH_MS
    {
        return Err(CliError::usage(format!(
            "--watch interval must be at least {MIN_WATCH_MS} ms (got {ms} ms) to avoid starving the 8051 main loop"
        )));
    }

    let transport = HidTransport::open(selector)?;
    let mut dev = Device::probe(transport)?;

    loop {
        let status = dev.read_status()?;
        if json {
            let formatted = format_status_json(&status, watch_ms.is_some())?;
            println!("{formatted}");
        } else {
            output::print_live_status(&status);
        }

        let Some(ms) = watch_ms else {
            break;
        };
        if !json {
            println!("---");
        }
        thread::sleep(Duration::from_millis(ms));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_json_pretty_prints_once_and_ndjson_for_watch() {
        let sample = serde_json::json!({"family": "v3", "model": "ms2131s"});

        let single = format_status_json(&sample, false).unwrap();
        assert!(
            single.contains('\n'),
            "non-watch --json should be pretty-printed"
        );

        let watch = format_status_json(&sample, true).unwrap();
        assert!(
            !watch.contains('\n'),
            "--watch --json must remain single-line NDJSON"
        );
    }
}
