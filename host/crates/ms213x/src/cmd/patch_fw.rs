// SPDX-License-Identifier: GPL-2.0-only

use std::io::BufReader;
use std::path::{Path, PathBuf};

use ms213x_proto::cfg::{
    AspectMode, DeinterlaceMode, EdidMode, MjpegQDefault, MjpegVehcMode, MscfProfile, NosigMode,
    PatchChange, PatchOutput, PatchRequest, patch_firmware_image,
};
use ms213x_proto::edid_presets::{find_preset, preset_names_csv};
use ms213x_proto::image::{
    OSD_LOGO_RAW_LEN, OSD_SLOT0_OFFSET, OsdFit, encode_osd_4bpp_from_rgba, parse_image,
    patch_v3b_osd_slot0, sha256_hex,
};
use serde::Serialize;

use crate::output::OsdPatchInfo;
use crate::{CliError, output};

/// Arguments for strictly offline `ms213x patch`.
#[derive(Debug, Clone)]
pub struct PatchFwOptions {
    pub input: PathBuf,
    pub out: PathBuf,
    pub force: bool,
    pub profile: Option<PathBuf>,
    pub edid: Option<PathBuf>,
    pub edid_preset: Option<String>,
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
    pub aspect_mode: Option<AspectMode>,
    pub deinterlace: Option<DeinterlaceMode>,
    pub osd_png: Option<PathBuf>,
    pub osd_fit: OsdFit,
    pub osd_dither: bool,
    pub osd_raw: Option<PathBuf>,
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
    osd_patched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    osd_file_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    osd_sha256: Option<&'a str>,
    changes: &'a [PatchChange],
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

fn decode_png_to_rgba8(path: &Path) -> Result<(u32, u32, Vec<u8>), CliError> {
    let file = std::fs::File::open(path).map_err(|e| {
        CliError::operational(format!("failed to open OSD PNG {}: {e}", path.display()))
    })?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(|e| {
        CliError::operational(format!("failed to decode OSD PNG {}: {e}", path.display()))
    })?;
    let buf_size = reader.output_buffer_size().ok_or_else(|| {
        CliError::operational(format!(
            "OSD PNG {} exceeds supported output buffer size",
            path.display()
        ))
    })?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).map_err(|e| {
        CliError::operational(format!("failed to read OSD PNG {}: {e}", path.display()))
    })?;
    if info.bit_depth != png::BitDepth::Eight {
        return Err(CliError::operational(format!(
            "unexpected decoded bit depth {:?} for OSD PNG {}",
            info.bit_depth,
            path.display()
        )));
    }
    let samples = &buf[..info.buffer_size()];
    let pixel_count = (info.width as usize)
        .checked_mul(info.height as usize)
        .ok_or_else(|| CliError::operational("OSD PNG dimensions overflow pixel count"))?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            if samples.len() != pixel_count * 4 {
                return Err(CliError::operational(
                    "decoded RGBA PNG buffer size mismatch",
                ));
            }
            samples.to_vec()
        }
        png::ColorType::Rgb => {
            if samples.len() != pixel_count * 3 {
                return Err(CliError::operational(
                    "decoded RGB PNG buffer size mismatch",
                ));
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for px in samples.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 0xFF]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if samples.len() != pixel_count * 2 {
                return Err(CliError::operational(
                    "decoded GrayscaleAlpha PNG buffer size mismatch",
                ));
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for px in samples.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if samples.len() != pixel_count {
                return Err(CliError::operational(
                    "decoded Grayscale PNG buffer size mismatch",
                ));
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for &y in samples {
                out.extend_from_slice(&[y, y, y, 0xFF]);
            }
            out
        }
        png::ColorType::Indexed => {
            return Err(CliError::operational(format!(
                "OSD PNG {} remained indexed after EXPAND transformation",
                path.display()
            )));
        }
    };
    Ok((info.width, info.height, rgba))
}

fn load_osd_slot0(
    opts: &PatchFwOptions,
) -> Result<Option<([u8; OSD_LOGO_RAW_LEN], String)>, CliError> {
    if opts.osd_png.is_some() && opts.osd_raw.is_some() {
        return Err(CliError::usage(
            "--splash and --splash-raw cannot be used together",
        ));
    }
    if let Some(ref png_path) = opts.osd_png {
        let (width, height, rgba) = decode_png_to_rgba8(png_path)?;
        let slot0 = encode_osd_4bpp_from_rgba(width, height, &rgba, opts.osd_fit, opts.osd_dither)
            .map_err(|e| CliError::operational(e.to_string()))?;
        let source = format!(
            "png {}x{}, fit={}, dither={}",
            width, height, opts.osd_fit, opts.osd_dither
        );
        return Ok(Some((slot0, source)));
    }
    if let Some(ref raw_path) = opts.osd_raw {
        let bytes = std::fs::read(raw_path).map_err(|e| {
            CliError::operational(format!(
                "failed to read OSD raw bitmap {}: {e}",
                raw_path.display()
            ))
        })?;
        let slot0: [u8; OSD_LOGO_RAW_LEN] = bytes.try_into().map_err(|v: Vec<u8>| {
            CliError::operational(format!(
                "OSD raw bitmap {} must be exactly {OSD_LOGO_RAW_LEN} bytes, got {}",
                raw_path.display(),
                v.len()
            ))
        })?;
        return Ok(Some((slot0, "raw".to_string())));
    }
    Ok(None)
}

fn short_hash(hex: &str) -> &str {
    hex.get(..12).unwrap_or(hex)
}

fn apply_osd_slot0_and_record(
    bytes: &mut [u8],
    slot0: &[u8; OSD_LOGO_RAW_LEN],
    source: String,
    changes: &mut Vec<PatchChange>,
) -> Result<OsdPatchInfo, CliError> {
    let before_slice = bytes
        .get(OSD_SLOT0_OFFSET..OSD_SLOT0_OFFSET + OSD_LOGO_RAW_LEN)
        .map(|s| s.to_vec());

    patch_v3b_osd_slot0(bytes, slot0).map_err(|e| CliError::operational(e.to_string()))?;

    let new_sha = sha256_hex(slot0);
    if let Some(before) = before_slice
        && before.as_slice() != slot0.as_slice()
    {
        let before_desc = if before.iter().all(|&b| b == 0xFF) {
            "blank".to_string()
        } else {
            format!("sha256:{}", short_hash(&sha256_hex(&before)))
        };
        changes.push(PatchChange {
            field: "osd_slot0".into(),
            before: before_desc,
            after: format!("sha256:{} ({source})", short_hash(&new_sha)),
        });
    }

    Ok(OsdPatchInfo {
        file_offset: OSD_SLOT0_OFFSET,
        byte_len: OSD_LOGO_RAW_LEN,
        sha256: new_sha,
        source,
    })
}

pub fn run(opts: PatchFwOptions, json: bool) -> Result<(), CliError> {
    if !opts.force && is_same_file(&opts.input, &opts.out) {
        return Err(CliError::usage(format!(
            "refusing to overwrite input file {} in place (use a distinct -o path or pass --force)",
            opts.input.display()
        )));
    }

    let osd_input = load_osd_slot0(&opts)?;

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
        aspect_mode: opts.aspect_mode,
        deinterlace: opts.deinterlace,
    };
    profile.merge_override(&cli_overrides);
    profile
        .validate()
        .map_err(|e| CliError::usage(e.to_string()))?;

    let edid = if opts.edid.is_some() && opts.edid_preset.is_some() {
        return Err(CliError::usage(
            "--edid and --edid-preset cannot be used together",
        ));
    } else if let Some(ref preset_name) = opts.edid_preset {
        let preset = find_preset(preset_name).ok_or_else(|| {
            CliError::usage(format!(
                "unknown EDID preset '{preset_name}' (available: {})",
                preset_names_csv()
            ))
        })?;
        Some(preset.bytes.to_vec())
    } else if let Some(ref edid_path) = opts.edid {
        let bytes = std::fs::read(edid_path).map_err(|e| {
            CliError::operational(format!("failed to read EDID {}: {e}", edid_path.display()))
        })?;
        Some(bytes)
    } else {
        None
    };

    let input_bytes = std::fs::read(&opts.input).map_err(|e| {
        CliError::operational(format!(
            "failed to read input {}: {e}",
            opts.input.display()
        ))
    })?;

    let has_mscf_or_edid = opts.profile.is_some() || !profile.is_empty() || edid.is_some();

    let (patched, osd_info) = if let (Some((slot0, source)), false) = (&osd_input, has_mscf_or_edid)
    {
        let mut out_bytes = input_bytes;
        let mut changes = Vec::new();
        let osd_info =
            apply_osd_slot0_and_record(&mut out_bytes, slot0, source.clone(), &mut changes)?;
        let report = parse_image(&out_bytes).map_err(|e| CliError::operational(e.to_string()))?;
        let patched = PatchOutput {
            container_kind: report.container_kind,
            file_size: out_bytes.len(),
            code_len: report.code_len,
            v3_mirror_synced: false,
            edid_patched: false,
            edid_file_offset: None,
            changes,
            mscf_crc16: report.mscf.as_ref().map_or(0, |m| m.computed_crc16),
            header_sum: report.computed_header_sum,
            code_sum: report.computed_code_sum,
            report,
            bytes: out_bytes,
        };
        (patched, Some(osd_info))
    } else {
        let mut patched = patch_firmware_image(&input_bytes, &PatchRequest { profile, edid })
            .map_err(|e| CliError::operational(e.to_string()))?;
        let osd_info = if let Some((slot0, source)) = osd_input {
            let info = apply_osd_slot0_and_record(
                &mut patched.bytes,
                &slot0,
                source,
                &mut patched.changes,
            )?;
            let report =
                parse_image(&patched.bytes).map_err(|e| CliError::operational(e.to_string()))?;
            patched.container_kind = report.container_kind;
            patched.file_size = patched.bytes.len();
            patched.report = report;
            Some(info)
        } else {
            None
        };
        (patched, osd_info)
    };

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
            osd_patched: osd_info.is_some(),
            osd_file_offset: osd_info.as_ref().map(|o| o.file_offset),
            osd_sha256: osd_info.as_ref().map(|o| o.sha256.as_str()),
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
            osd_info.as_ref(),
        );
    }

    Ok(())
}
