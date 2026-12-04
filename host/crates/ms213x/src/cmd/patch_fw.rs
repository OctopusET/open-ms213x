// SPDX-License-Identifier: GPL-2.0-only

use std::path::{Path, PathBuf};

use ms213x_hid::DeviceSelector;
use ms213x_proto::cfg::{
    EdidMode, MjpegQDefault, MjpegVehcMode, MscfProfile, NosigMode, PatchRequest,
    patch_firmware_image,
};
use serde::Serialize;

use crate::{CliError, output};

/// Arguments for strictly offline `ms213x patch-fw`.
#[derive(Debug, Clone)]
pub struct PatchFwOptions {
    pub input: PathBuf,
    pub out: PathBuf,
    pub force: bool,
    pub profile: Option<PathBuf>,
    pub edid: Option<PathBuf>,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub video: Option<String>,
    pub audio: Option<String>,
    pub serial: Option<String>,
    pub nosig: Option<NosigMode>,
    pub raw_bypass: Option<u8>,
    pub sharpness: Option<bool>,
    pub mjpeg_q: Option<MjpegQDefault>,
    pub mjpeg_vehc: Option<MjpegVehcMode>,
    pub spdif_out: Option<bool>,
    pub edid_mode: Option<EdidMode>,
    pub pu_def: Option<[u8; 4]>,
}

#[derive(Debug, Serialize)]
struct PatchJsonSummary<'a> {
    input: String,
    output: String,
    container_kind: ms213x_proto::image::ContainerKind,
    file_size: usize,
    code_len: usize,
    v3_mirror_synced: bool,
    edid_patched: bool,
    edid_file_offset: Option<usize>,
    changes: &'a [ms213x_proto::cfg::PatchChange],
    mscf_crc16: u16,
    header_sum: u16,
    code_sum: u16,
    full_sha256: &'a str,
    code_sha256: &'a str,
    mscf: Option<&'a ms213x_proto::cfg::MscfBlob>,
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

pub fn run(selector: &DeviceSelector, opts: PatchFwOptions, json: bool) -> Result<(), CliError> {
    if selector.path.is_some() || selector.port.is_some() || selector.index.is_some() {
        return Err(CliError::usage(
            "patch-fw is strictly offline and does not accept --path, --port, or --index device selectors",
        ));
    }

    if !opts.force && is_same_file(&opts.input, &opts.out) {
        return Err(CliError::usage(format!(
            "refusing to overwrite input file {} in place (use a distinct -o path or pass --force)",
            opts.input.display()
        )));
    }

    let mut profile = if let Some(ref prof_path) = opts.profile {
        let text = std::fs::read_to_string(prof_path).map_err(|e| {
            CliError::operational(format!(
                "failed to read profile {}: {e}",
                prof_path.display()
            ))
        })?;
        let ext = prof_path.extension().and_then(|s| s.to_str());
        MscfProfile::parse_auto(&text, ext).map_err(|e| CliError::operational(e.to_string()))?
    } else {
        MscfProfile::default()
    };

    let cli_overrides = MscfProfile {
        vid: opts.vid,
        pid: opts.pid,
        video_name: opts.video,
        audio_name: opts.audio,
        serial: opts.serial,
        nosig_mode: opts.nosig,
        raw_bypass_mode: opts.raw_bypass,
        sharpness: opts.sharpness,
        mjpeg_q_default: opts.mjpeg_q,
        mjpeg_vehc_mode: opts.mjpeg_vehc,
        spdif_out_mode: opts.spdif_out,
        edid_mode: opts.edid_mode,
        pu_def: opts.pu_def,
    };
    profile.merge_override(&cli_overrides);
    profile
        .validate()
        .map_err(|e| CliError::usage(e.to_string()))?;

    let edid = match opts.edid {
        Some(ref edid_path) => {
            let bytes = std::fs::read(edid_path).map_err(|e| {
                CliError::operational(format!("failed to read EDID {}: {e}", edid_path.display()))
            })?;
            Some(bytes)
        }
        None => None,
    };

    let input_bytes = std::fs::read(&opts.input).map_err(|e| {
        CliError::operational(format!(
            "failed to read input {}: {e}",
            opts.input.display()
        ))
    })?;

    let patched = patch_firmware_image(&input_bytes, &PatchRequest { profile, edid })
        .map_err(|e| CliError::operational(e.to_string()))?;

    std::fs::write(&opts.out, &patched.bytes).map_err(|e| {
        CliError::operational(format!(
            "failed to write output {}: {e}",
            opts.out.display()
        ))
    })?;

    if json {
        let summary = PatchJsonSummary {
            input: opts.input.display().to_string(),
            output: opts.out.display().to_string(),
            container_kind: patched.container_kind,
            file_size: patched.file_size,
            code_len: patched.code_len,
            v3_mirror_synced: patched.v3_mirror_synced,
            edid_patched: patched.edid_patched,
            edid_file_offset: patched.edid_file_offset,
            changes: &patched.changes,
            mscf_crc16: patched.mscf_crc16,
            header_sum: patched.header_sum,
            code_sum: patched.code_sum,
            full_sha256: &patched.report.full_sha256,
            code_sha256: &patched.report.code_sha256,
            mscf: patched.report.mscf.as_ref(),
        };
        output::print_json(&summary)?;
    } else {
        output::print_patch_summary(
            &opts.input.display().to_string(),
            &opts.out.display().to_string(),
            &patched,
        );
    }

    Ok(())
}
