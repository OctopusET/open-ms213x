// SPDX-License-Identifier: GPL-2.0-only

//! Pack and roundtrip-verify `3C C3` V2 flat and V3/V3b banked SPI NOR containers.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use clap::Args;
use ms213x_proto::cfg::{crc16_ccitt_false, find_mscf_magic_positions, stamp_mscf_in_code};
use ms213x_proto::image::{
    ContainerKind, HEADER_LEN, OSD_BYTE_LEN, OSD_SLOT0_OFFSET, OsdFit, PackOptions,
    RoundtripReport, V3_BANKED_CODE_LEN, encode_osd_4bpp_from_rgba, pack_v2, pack_v3,
    roundtrip_verify,
};

use crate::FwtoolError;
use crate::ihex::parse_ihx_banked;
use crate::map::parse_map_symbols_file;

/// CLI arguments for `ms213x-fwtool mkimage`.
#[derive(Debug, Clone, Args)]
pub struct MkimageArgs {
    /// Raw flat CODE binary (V2) or banked IHX (`--v3`).
    pub input: Option<PathBuf>,
    /// Packed V2/V3/V3b container output path.
    pub output: Option<PathBuf>,
    /// Verify V2/V3/V3b container via unpack+repack.
    #[arg(long)]
    pub roundtrip: Option<PathBuf>,
    /// Pack 98,356 B banked V3 (or 116,736 B V3b with `--osd`).
    #[arg(long)]
    pub v3: bool,
    /// Optional PNG image or raw 10,010 B 4bpp OSD bitmap for V3b (`--v3` only).
    #[arg(long)]
    pub osd: Option<PathBuf>,
    /// SDCC `.map` file for stamping MSCF `edid_code_addr` and `crc16`.
    #[arg(long)]
    pub map: Option<PathBuf>,
    /// Optional stamped CODE payload output (V2 `.raw` or V3 `.code`).
    #[arg(long)]
    pub code_out: Option<PathBuf>,
    /// USB VID override (hex or decimal; default `0xFFFF`).
    #[arg(long, default_value = "0xFFFF")]
    pub vid: String,
    /// USB PID override (hex or decimal; default `0xFFFF`).
    #[arg(long, default_value = "0xFFFF")]
    pub pid: String,
    /// Optional video USB string slot (1..15 ASCII chars).
    #[arg(long)]
    pub video: Option<String>,
    /// Optional audio USB string slot (1..15 ASCII chars).
    #[arg(long)]
    pub audio: Option<String>,
    /// Print packing summary to stdout.
    #[arg(long, short)]
    pub verbose: bool,
}

fn parse_u16_auto(s: &str, name: &str) -> Result<u16, FwtoolError> {
    let trimmed = s.trim();
    let parsed = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u16::from_str_radix(hex, 16)
    } else if let Some(bin) = trimmed
        .strip_prefix("0b")
        .or_else(|| trimmed.strip_prefix("0B"))
    {
        u16::from_str_radix(bin, 2)
    } else if let Some(oct) = trimmed
        .strip_prefix("0o")
        .or_else(|| trimmed.strip_prefix("0O"))
    {
        u16::from_str_radix(oct, 8)
    } else {
        trimmed.parse::<u16>()
    };
    parsed.map_err(|e| FwtoolError::Check(format!("invalid --{name} '{s}': {e}")))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, FwtoolError> {
    fs::read(path).map_err(|source| FwtoolError::IoPath {
        path: path.to_path_buf(),
        source,
    })
}

fn load_osd_bytes(path: &Path) -> Result<Vec<u8>, FwtoolError> {
    let raw = read_bytes(path)?;
    if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(raw);
    }
    let mut decoder = png::Decoder::new(Cursor::new(&raw));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| FwtoolError::Check(format!("failed to decode PNG {}: {e}", path.display())))?;
    let buf_size = reader.output_buffer_size().ok_or_else(|| {
        FwtoolError::Check(format!("PNG {} buffer size overflow", path.display()))
    })?;
    let mut buf = vec![0u8; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| FwtoolError::Check(format!("failed to read PNG {}: {e}", path.display())))?;
    let samples = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => samples.to_vec(),
        png::ColorType::Rgb => samples
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[1], px[2], 0xFF])
            .collect(),
        png::ColorType::GrayscaleAlpha => samples
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[0], px[0], px[1]])
            .collect(),
        png::ColorType::Grayscale => samples.iter().flat_map(|&y| [y, y, y, 0xFF]).collect(),
        png::ColorType::Indexed => {
            return Err(FwtoolError::Check(format!(
                "PNG {} remained indexed after EXPAND",
                path.display()
            )));
        }
    };
    let encoded =
        encode_osd_4bpp_from_rgba(info.width, info.height, &rgba, OsdFit::Contain, false)?;
    Ok(encoded.to_vec())
}

fn write_bytes(path: &Path, data: &[u8]) -> Result<(), FwtoolError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| FwtoolError::IoPath {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    fs::write(path, data).map_err(|source| FwtoolError::IoPath {
        path: path.to_path_buf(),
        source,
    })
}

/// Stamp MSCF `edid_code_addr` and CRC-16 in `code` using symbols from `map_path`.
pub fn stamp_mscf_with_map(
    code: &mut [u8],
    map_path: Option<&Path>,
    v3: bool,
) -> Result<Option<usize>, FwtoolError> {
    let matches = find_mscf_magic_positions(code);
    if matches.is_empty() {
        if map_path.is_some() {
            return Err(FwtoolError::Check(
                "MSCF marker not found in CODE image".into(),
            ));
        }
        return Ok(None);
    }
    if matches.len() != 1 {
        let hex_offs: Vec<String> = matches.iter().map(|o| format!("0x{o:X}")).collect();
        return Err(FwtoolError::Check(format!(
            "MSCF marker must appear exactly once, found {} at [{}]",
            matches.len(),
            hex_offs.join(", ")
        )));
    }
    let Some(map_file) = map_path else {
        return Err(FwtoolError::Check(
            "--map is required to stamp MSCF edid_code_addr and crc16".into(),
        ));
    };

    let syms = parse_map_symbols_file(map_file)?;
    let expected_mscf = syms.get("_ms_cfg_default").map(|&v| v as usize);
    let Some(&edid_u32) = syms.get("_fallback_edid") else {
        return Err(FwtoolError::Check(format!(
            "_fallback_edid symbol missing from {}",
            map_file.display()
        )));
    };
    let edid_addr = u16::try_from(edid_u32).map_err(|_| {
        FwtoolError::Check(format!(
            "_fallback_edid 0x{edid_u32:X} exceeds 16-bit CODE address space"
        ))
    })?;
    let off = stamp_mscf_in_code(code, edid_addr, expected_mscf, v3)?;
    Ok(Some(off))
}

/// Pack a flat V2 `3C C3` container from a raw binary file, optionally stamping MSCF.
pub fn pack_v2_file(
    input_raw: &Path,
    output_bin: &Path,
    map_path: Option<&Path>,
    code_out: Option<&Path>,
    opts: &PackOptions<'_>,
) -> Result<Vec<u8>, FwtoolError> {
    let mut code = read_bytes(input_raw)?;
    let _ = stamp_mscf_with_map(&mut code, map_path, false)?;
    let packed = pack_v2(&code, opts)?;
    if let Some(out_raw) = code_out {
        write_bytes(out_raw, &code)?;
    }
    write_bytes(output_bin, &packed)?;
    Ok(packed)
}

/// Pack a banked V3/V3b `3C C3` container from a banked Intel HEX file, optionally stamping MSCF.
pub fn pack_v3_file(
    input_ihx: &Path,
    output_bin: &Path,
    map_path: Option<&Path>,
    code_out: Option<&Path>,
    osd: Option<&[u8]>,
    opts: &PackOptions<'_>,
) -> Result<Vec<u8>, FwtoolError> {
    let ihx_text = fs::read_to_string(input_ihx).map_err(|source| FwtoolError::IoPath {
        path: input_ihx.to_path_buf(),
        source,
    })?;
    let mut raw_code = parse_ihx_banked(&ihx_text)?;
    let _ = stamp_mscf_with_map(&mut raw_code, map_path, true)?;
    let packed = pack_v3(&raw_code, opts, osd)?;
    if let Some(out_code) = code_out {
        write_bytes(
            out_code,
            &packed[HEADER_LEN..HEADER_LEN + V3_BANKED_CODE_LEN],
        )?;
    }
    write_bytes(output_bin, &packed)?;
    Ok(packed)
}

/// Unpack, repack, and verify a V2/V3/V3b `3C C3` container file byte-for-byte.
pub fn roundtrip_verify_file(path: &Path) -> Result<RoundtripReport, FwtoolError> {
    let data = read_bytes(path)?;
    Ok(roundtrip_verify(&data)?)
}

fn kind_label(kind: ContainerKind) -> &'static str {
    match kind {
        ContainerKind::V2Flat => "V2",
        ContainerKind::V3Banked => "V3",
        ContainerKind::V3bBankedOsd => "V3b",
        ContainerKind::V1Eeprom => "V1",
        ContainerKind::Ms9120Flash => "MS9120",
    }
}

/// Execute `mkimage` subcommand.
pub fn run_cli(args: MkimageArgs) -> Result<(), FwtoolError> {
    debug_assert_eq!(crc16_ccitt_false(b"123456789"), 0x29B1);

    if let Some(rt_path) = args.roundtrip.as_deref() {
        let rep = roundtrip_verify_file(rt_path)?;
        let kind = kind_label(rep.kind);
        let mut extra = if rep.is_v3 {
            ", B0:FFD0-FFFF mirror".to_string()
        } else {
            String::new()
        };
        if rep.kind == ContainerKind::V3bBankedOsd {
            extra.push_str(&format!(
                ", OSD 0x{:X}..0x{:X}",
                OSD_SLOT0_OFFSET,
                OSD_SLOT0_OFFSET + OSD_BYTE_LEN - 1
            ));
        }
        println!(
            "{}: {kind}, {} bytes, roundtrip equal; len_field=0x{:04X}{extra}, hsum=0x{:04X} csum=0x{:04X}",
            rt_path.display(),
            rep.file_size,
            rep.len_field,
            rep.hsum,
            rep.csum
        );
        return Ok(());
    }

    let (Some(input), Some(output)) = (args.input.as_deref(), args.output.as_deref()) else {
        return Err(FwtoolError::Check(
            "input and output are required unless --roundtrip is given".into(),
        ));
    };
    if args.osd.is_some() && !args.v3 {
        return Err(FwtoolError::Check(
            "--osd is only supported with --v3".into(),
        ));
    }

    let opts = PackOptions {
        vid: parse_u16_auto(&args.vid, "vid")?,
        pid: parse_u16_auto(&args.pid, "pid")?,
        video_str: args.video.as_deref(),
        audio_str: args.audio.as_deref(),
        ..PackOptions::default()
    };

    let packed = if args.v3 {
        let osd_bytes = match args.osd.as_deref() {
            Some(p) => Some(load_osd_bytes(p)?),
            None => None,
        };
        pack_v3_file(
            input,
            output,
            args.map.as_deref(),
            args.code_out.as_deref(),
            osd_bytes.as_deref(),
            &opts,
        )?
    } else {
        pack_v2_file(
            input,
            output,
            args.map.as_deref(),
            args.code_out.as_deref(),
            &opts,
        )?
    };

    if args.verbose {
        let rep = roundtrip_verify(&packed)?;
        println!(
            "{}: packed {} ({} bytes), len_field=0x{:04X}, hsum=0x{:04X} csum=0x{:04X}",
            output.display(),
            kind_label(rep.kind),
            rep.file_size,
            rep.len_field,
            rep.hsum,
            rep.csum
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_auto_radix_u16() {
        assert_eq!(parse_u16_auto("0x345F", "vid").unwrap(), 0x345F);
        assert_eq!(parse_u16_auto("0X2131", "pid").unwrap(), 0x2131);
        assert_eq!(parse_u16_auto("65535", "vid").unwrap(), 0xFFFF);
        assert!(parse_u16_auto("0x10000", "vid").is_err());
    }
}
