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

#[derive(Debug, Clone, Copy)]
enum Shape {
    /// Axis-aligned rectangle `[x0, x1] x [y0, y1]`.
    Rect { x0: f32, y0: f32, x1: f32, y1: f32 },
    /// Line segment from `(x0, y0)` to `(x1, y1)` with half-width `r`.
    Seg {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        r: f32,
        clip_y: Option<(f32, f32)>,
    },
    /// Circular arc centered at `(cx, cy)` with radius `rad`, half-width `r`,
    /// spanning angle `[a0, a1]` radians (measured from +X, +Y downward).
    Arc {
        cx: f32,
        cy: f32,
        rad: f32,
        r: f32,
        a0: f32,
        a1: f32,
    },
}

fn dist_seg_sq(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-6 {
        let ex = px - x0;
        let ey = py - y0;
        return ex * ex + ey * ey;
    }
    let tc = (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0);
    let ex = px - (x0 + tc * dx);
    let ey = py - (y0 + tc * dy);
    ex * ex + ey * ey
}

fn shape_contains(shape: &Shape, px: f32, py: f32) -> bool {
    match *shape {
        Shape::Rect { x0, y0, x1, y1 } => px >= x0 && px <= x1 && py >= y0 && py <= y1,
        Shape::Seg {
            x0,
            y0,
            x1,
            y1,
            r,
            clip_y,
        } => {
            if let Some((cy0, cy1)) = clip_y
                && (py < cy0 || py > cy1)
            {
                return false;
            }
            dist_seg_sq(px, py, x0, y0, x1, y1) <= r * r
        }
        Shape::Arc {
            cx,
            cy,
            rad,
            r,
            a0,
            a1,
        } => {
            let dx = px - cx;
            let dy = py - cy;
            let d = (dx * dx + dy * dy).sqrt();
            if (d - rad).abs() > r {
                return false;
            }
            let mut ang = dy.atan2(dx);
            if ang < a0 {
                ang += std::f32::consts::TAU;
            }
            if ang >= a0 && ang <= a1 {
                return true;
            }
            let ex0 = cx + rad * a0.cos();
            let ey0 = cy + rad * a0.sin();
            let ex1 = cx + rad * a1.cos();
            let ey1 = cy + rad * a1.sin();
            (px - ex0).hypot(py - ey0) <= r || (px - ex1).hypot(py - ey1) <= r
        }
    }
}

fn shape_bbox(shape: &Shape) -> (f32, f32, f32, f32) {
    match *shape {
        Shape::Rect { x0, y0, x1, y1 } => (x0, y0, x1, y1),
        Shape::Seg {
            x0, y0, x1, y1, r, ..
        } => (
            x0.min(x1) - r,
            y0.min(y1) - r,
            x0.max(x1) + r,
            y0.max(y1) + r,
        ),
        Shape::Arc { cx, cy, rad, r, .. } => {
            (cx - rad - r, cy - rad - r, cx + rad + r, cy + rad + r)
        }
    }
}

/// Rasterize vector shapes onto the 4bpp canvas with 4x4 supersampling.
fn rasterize_layer(canvas: &mut [[u8; OSD_W]; OSD_H], shapes: &[Shape], peak_level: u8) {
    if shapes.is_empty() {
        return;
    }
    let mut min_x = OSD_W as f32;
    let mut min_y = OSD_H as f32;
    let mut max_x = 0.0f32;
    let mut max_y = 0.0f32;
    for s in shapes {
        let (x0, y0, x1, y1) = shape_bbox(s);
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    }
    let ix0 = (min_x.floor().max(0.0) as usize).min(OSD_W);
    let iy0 = (min_y.floor().max(0.0) as usize).min(OSD_H);
    let ix1 = (max_x.ceil().max(0.0) as usize).min(OSD_W);
    let iy1 = (max_y.ceil().max(0.0) as usize).min(OSD_H);

    for (py, row) in canvas.iter_mut().enumerate().take(iy1).skip(iy0) {
        for (px, cell) in row.iter_mut().enumerate().take(ix1).skip(ix0) {
            let mut hits = 0u32;
            for sy in 0..4 {
                let fy = py as f32 + (sy as f32 + 0.5) * 0.25;
                for sx in 0..4 {
                    let fx = px as f32 + (sx as f32 + 0.5) * 0.25;
                    if shapes.iter().any(|s| shape_contains(s, fx, fy)) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let val = ((hits * u32::from(peak_level) + 8) / 16).min(15) as u8;
                if val > *cell {
                    *cell = val;
                }
            }
        }
    }
}

fn push_rect(out: &mut Vec<Shape>, x0: f32, y0: f32, x1: f32, y1: f32) {
    out.push(Shape::Rect { x0, y0, x1, y1 });
}

fn push_seg(
    out: &mut Vec<Shape>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    w: f32,
    clip_y: Option<(f32, f32)>,
) {
    out.push(Shape::Seg {
        x0,
        y0,
        x1,
        y1,
        r: w * 0.5,
        clip_y,
    });
}

fn push_arc(out: &mut Vec<Shape>, cx: f32, cy: f32, rad: f32, w: f32, a0: f32, a1: f32) {
    out.push(Shape::Arc {
        cx,
        cy,
        rad,
        r: w * 0.5,
        a0,
        a1,
    });
}

/// Add geometric sans-serif glyph at `(x, y)` with height `h` and stroke `t`.
fn push_glyph(out: &mut Vec<Shape>, ch: char, x: f32, y: f32, h: f32, t: f32) -> f32 {
    use std::f32::consts::{FRAC_PI_2, PI};
    let s = h / 30.0;
    let ht = t * 0.5;
    let clip = Some((y, y + h));
    match ch {
        'N' => {
            let w = 20.5 * s;
            push_rect(out, x, y, x + t, y + h);
            push_rect(out, x + w - t, y, x + w, y + h);
            push_seg(
                out,
                x + ht + 0.3 * s,
                y + 0.4 * s,
                x + w - ht - 0.3 * s,
                y + h - 0.4 * s,
                t * 0.94,
                clip,
            );
            w
        }
        'O' => {
            let w = 21.5 * s;
            let rad = (w - t) * 0.5;
            let cy_top = y + rad + ht;
            let cy_bot = y + h - rad - ht;
            push_rect(out, x, cy_top, x + t, cy_bot);
            push_rect(out, x + w - t, cy_top, x + w, cy_bot);
            push_arc(out, x + w * 0.5, cy_top, rad, t, PI, 2.0 * PI);
            push_arc(out, x + w * 0.5, cy_bot, rad, t, 0.0, PI);
            w
        }
        'S' => {
            let w = 19.5 * s;
            let rx = w * 0.5;
            let r_top = 6.4 * s;
            let r_bot = 7.0 * s;
            let cy_top = y + r_top + ht;
            let cy_bot = y + h - r_bot - ht;
            push_arc(out, x + rx, cy_top, r_top, t, PI * 0.62, PI * 1.88);
            push_seg(
                out,
                x + rx - r_top * 0.42,
                cy_top + r_top * 0.90,
                x + rx + r_bot * 0.42,
                cy_bot - r_bot * 0.90,
                t,
                clip,
            );
            push_arc(out, x + rx, cy_bot, r_bot, t, -PI * 0.34, PI * 0.90);
            w
        }
        'I' => {
            let w = t;
            push_rect(out, x, y, x + w, y + h);
            w
        }
        'G' => {
            let w = 21.5 * s;
            let rad = (w - t) * 0.5;
            let cy_top = y + rad + ht;
            let cy_bot = y + h - rad - ht;
            push_rect(out, x, cy_top, x + t, cy_bot);
            push_arc(out, x + w * 0.5, cy_top, rad, t, PI, PI * 1.88);
            push_arc(out, x + w * 0.5, cy_bot, rad, t, 0.0, PI);
            push_rect(out, x + w - t, y + h * 0.5, x + w, cy_bot);
            push_rect(out, x + w * 0.5, y + h * 0.5, x + w, y + h * 0.5 + t * 0.95);
            w
        }
        'A' => {
            let w = 21.0 * s;
            let apex_x = x + w * 0.5;
            push_seg(out, apex_x, y + 0.5 * s, x + ht, y + h, t * 0.96, clip);
            push_seg(out, apex_x, y + 0.5 * s, x + w - ht, y + h, t * 0.96, clip);
            push_rect(
                out,
                x + 4.2 * s,
                y + 19.2 * s,
                x + w - 4.2 * s,
                y + 19.2 * s + t * 0.92,
            );
            w
        }
        'L' => {
            let w = 17.0 * s;
            push_rect(out, x, y, x + t, y + h);
            push_rect(out, x, y + h - t, x + w, y + h);
            w
        }
        'P' => {
            let w = 19.0 * s;
            let rad = 6.8 * s;
            let cy = y + rad + ht;
            push_rect(out, x, y, x + t, y + h);
            push_rect(out, x, y, x + w - rad - ht, y + t);
            push_rect(out, x, cy + rad - ht, x + w - rad - ht, cy + rad + ht);
            push_arc(out, x + w - rad - ht, cy, rad, t, -FRAC_PI_2, FRAC_PI_2);
            w
        }
        'E' => {
            let w = 18.0 * s;
            push_rect(out, x, y, x + t, y + h);
            push_rect(out, x, y, x + w, y + t);
            push_rect(
                out,
                x,
                y + (h - t) * 0.48,
                x + w - 2.0 * s,
                y + (h + t) * 0.48,
            );
            push_rect(out, x, y + h - t, x + w, y + h);
            w
        }
        'M' => {
            let w = 25.0 * s;
            push_rect(out, x, y, x + t, y + h);
            push_rect(out, x + w - t, y, x + w, y + h);
            push_seg(
                out,
                x + ht + 0.4 * s,
                y + 1.0 * s,
                x + w * 0.5,
                y + 20.5 * s,
                t * 0.92,
                clip,
            );
            push_seg(
                out,
                x + w - ht - 0.4 * s,
                y + 1.0 * s,
                x + w * 0.5,
                y + 20.5 * s,
                t * 0.92,
                clip,
            );
            w
        }
        '2' => {
            let w = 19.5 * s;
            let rad = (w - t) * 0.5;
            let cy = y + rad + ht;
            push_arc(out, x + w * 0.5, cy, rad, t, PI * 1.04, PI * 2.15);
            push_seg(
                out,
                x + w * 0.5 + rad * (PI * 2.15).cos(),
                cy + rad * (PI * 2.15).sin(),
                x + ht + 0.5 * s,
                y + h - ht,
                t * 0.96,
                clip,
            );
            push_rect(out, x, y + h - t, x + w, y + h);
            w
        }
        '1' => {
            let w = 13.5 * s;
            let stem_x = x + (w - t) * 0.55;
            push_rect(out, stem_x, y, stem_x + t, y + h);
            push_seg(
                out,
                stem_x + ht,
                y + ht + 0.4 * s,
                x + 1.2 * s,
                y + 6.8 * s,
                t * 0.92,
                clip,
            );
            push_rect(out, x, y + h - t, x + w, y + h);
            w
        }
        '3' => {
            let w = 19.5 * s;
            let r_top = 6.2 * s;
            let r_bot = 7.0 * s;
            let cy_top = y + r_top + ht;
            let cy_bot = y + h - r_bot - ht;
            push_arc(out, x + w * 0.5, cy_top, r_top, t, PI * 1.10, PI * 2.50);
            push_arc(out, x + w * 0.5, cy_bot, r_bot, t, -FRAC_PI_2, PI * 0.92);
            push_rect(
                out,
                x + w * 0.36,
                y + (h - t) * 0.47,
                x + w * 0.55,
                y + (h + t) * 0.47,
            );
            w
        }
        'X' => {
            let w = 20.5 * s;
            push_seg(out, x + ht, y, x + w - ht, y + h, t * 0.96, clip);
            push_seg(out, x + w - ht, y, x + ht, y + h, t * 0.96, clip);
            w
        }
        '-' => {
            let w = 12.0 * s;
            push_rect(out, x, y + (h - t) * 0.5, x + w, y + (h + t) * 0.5);
            w
        }
        ' ' => 11.0 * s,
        other => panic!("unsupported OSD glyph: {other:?}"),
    }
}

fn measure_text(text: &str, h: f32, t: f32, tracking: f32) -> f32 {
    let mut dummy = Vec::new();
    let mut x = 0.0f32;
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            x += tracking;
        }
        x += push_glyph(&mut dummy, ch, x, 0.0, h, t);
    }
    x
}

fn push_centered_text(out: &mut Vec<Shape>, text: &str, y: f32, h: f32, t: f32, tracking: f32) {
    let total_w = measure_text(text, h, t, tracking);
    let mut x = ((OSD_W as f32) - total_w) * 0.5;
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            x += tracking;
        }
        x += push_glyph(out, ch, x, y, h, t);
    }
}

/// Render the open-source 260x77 4bpp no-signal splash (10,010 bytes).
pub fn render_osd_4bpp() -> Vec<u8> {
    let mut canvas = [[0u8; OSD_W]; OSD_H];

    // Main broadcast-style "NO SIGNAL" header (y = 14..41).
    let mut hero = Vec::new();
    push_centered_text(&mut hero, "NO SIGNAL", 14.0, 27.0, 3.8, 6.2);

    // Subtle wide-tracked "OPEN-MS213X" subtitle (y = 53..64).
    let mut subtitle = Vec::new();
    push_centered_text(&mut subtitle, "OPEN-MS213X", 53.0, 10.5, 1.85, 4.8);

    rasterize_layer(&mut canvas, &subtitle, 11);
    rasterize_layer(&mut canvas, &hero, 15);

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
        // Top and bottom margins remain transparent black.
        assert!(raw[0..10 * OSD_ROW_BYTES].iter().all(|&b| b == 0));
        assert!(raw[68 * OSD_ROW_BYTES..].iter().all(|&b| b == 0));
        // Main "NO SIGNAL" header has full peak white pixels (0xFF).
        assert!(raw[22 * OSD_ROW_BYTES..23 * OSD_ROW_BYTES].contains(&0xFF));
        // Subtitle "OPEN-MS213X" row uses level 11 (0xBB).
        assert!(raw[57 * OSD_ROW_BYTES..58 * OSD_ROW_BYTES].contains(&0xBB));
        let preview = render_ascii_preview(&raw);
        assert_eq!(preview.lines().count(), OSD_H.div_ceil(2));
    }
}
