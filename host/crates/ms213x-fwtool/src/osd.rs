// SPDX-License-Identifier: GPL-2.0-only

//! 260x77 4bpp grayscale no-signal OSD splash bitmap generator (10,010 B).

use std::fs;
use std::path::PathBuf;

use clap::Args;
use ms213x_proto::image::{OSD_BYTE_LEN, OSD_HEIGHT, OSD_WIDTH};

use crate::FwtoolError;

const OSD_W: usize = OSD_WIDTH as usize;
const OSD_H: usize = OSD_HEIGHT as usize;
const OSD_ROW_BYTES: usize = OSD_W / 2;

/// CLI arguments for `ms213x-fwtool gen-osd-logo`.
#[derive(Debug, Clone, Args)]
pub struct GenOsdLogoArgs {
    /// Output raw 10,010-byte 4bpp bitmap path.
    pub output: PathBuf,
    /// Print ASCII preview to stdout.
    #[arg(long)]
    pub ascii: bool,
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        other => panic!("unsupported OSD glyph: {other:?}"),
    }
}

fn draw_text(canvas: &mut [[u8; OSD_W]; OSD_H], text: &str, y0: usize, scale: usize, level: u8) {
    let cols = text.len() * 6 - 1;
    let x0 = (OSD_W - cols * scale) / 2;
    for (idx, ch) in text.chars().enumerate() {
        let glyph = glyph_5x7(ch);
        let gx = x0 + idx * 6 * scale;
        for (row_i, bits) in glyph.into_iter().enumerate() {
            for col_i in 0..5 {
                if (bits & (0x10 >> col_i)) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    let py = y0 + row_i * scale + dy;
                    if py < OSD_H {
                        let row = &mut canvas[py];
                        for dx in 0..scale {
                            let px = gx + col_i * scale + dx;
                            if px < OSD_W {
                                row[px] = level;
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Render the open-source 260x77 4bpp no-signal splash (10,010 bytes).
pub fn render_osd_4bpp() -> Vec<u8> {
    let mut canvas = [[0u8; OSD_W]; OSD_H];

    // Subtle outer frame (level 5) leaving rows 0..1 and 75..76 transparent black.
    let (fx0, fx1, fy0, fy1) = (6usize, OSD_W - 7, 2usize, OSD_H - 3);
    for x in fx0..=fx1 {
        canvas[fy0][x] = 0x5;
        canvas[fy1][x] = 0x5;
    }
    for row in &mut canvas[fy0..=fy1] {
        row[fx0] = 0x5;
        row[fx1] = 0x5;
    }

    // Main title (3x scale, full luma 0xF) + divider rule (level 6) + subtitle (2x scale, 0xB).
    draw_text(&mut canvas, "NO SIGNAL", 13, 3, 0xF);
    canvas[41][36..(OSD_W - 36)].fill(0x6);
    draw_text(&mut canvas, "MS213X OPEN", 49, 2, 0xB);

    let mut out = vec![0u8; OSD_BYTE_LEN];
    let mut pos = 0usize;
    for row in &canvas {
        for pair in row.as_chunks::<2>().0 {
            out[pos] = ((pair[0] & 0x0F) << 4) | (pair[1] & 0x0F);
            pos += 1;
        }
    }
    debug_assert_eq!(pos, OSD_BYTE_LEN);
    out
}

/// Render an ASCII preview of a 10,010-byte 4bpp OSD splash bitmap.
pub fn render_ascii_preview(raw: &[u8]) -> String {
    const SHADES: &[u8] = b" .:-=+*#%@";
    let mut out = String::new();
    for y in (0..OSD_H).step_by(2) {
        for x in (0..OSD_W).step_by(2) {
            let byte = raw.get(y * OSD_ROW_BYTES + (x >> 1)).copied().unwrap_or(0);
            let n = usize::from(byte >> 4);
            let idx = (n * (SHADES.len() - 1)) / 15;
            out.push(SHADES[idx] as char);
        }
        out.push('\n');
    }
    out
}

/// Execute `gen-osd-logo` subcommand.
pub fn run_cli(args: GenOsdLogoArgs) -> Result<(), FwtoolError> {
    let raw = render_osd_4bpp();
    debug_assert_eq!(raw.len(), OSD_BYTE_LEN);
    if let Some(parent) = args.output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| FwtoolError::IoPath {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    fs::write(&args.output, &raw).map_err(|source| FwtoolError::IoPath {
        path: args.output.clone(),
        source,
    })?;
    if args.ascii {
        print!("{}", render_ascii_preview(&raw));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_exact_10010b_4bpp_logo_and_preview() {
        let raw = render_osd_4bpp();
        assert_eq!(raw.len(), OSD_BYTE_LEN);
        // Rows 0..1 and 75..76 remain transparent black.
        assert!(raw[0..2 * OSD_ROW_BYTES].iter().all(|&b| b == 0));
        assert!(raw[75 * OSD_ROW_BYTES..].iter().all(|&b| b == 0));
        // Frame corner at (6, 2) has luma 5 in high nibble of byte 3.
        assert_eq!(raw[2 * OSD_ROW_BYTES + 3], 0x55);
        // Divider rule at y=41, x=36..224 has level 6.
        assert_eq!(raw[41 * OSD_ROW_BYTES + 18], 0x66);
        let preview = render_ascii_preview(&raw);
        assert_eq!(preview.lines().count(), OSD_H.div_ceil(2));
    }
}
