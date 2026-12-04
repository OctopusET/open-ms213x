// SPDX-License-Identifier: GPL-2.0-only

//! Family-divergent (V2 vs V3) video pipeline decoders: picture controls, scaler/OTG,
//! MJPEG encoder, HDMI TX loop-out shell, and V3/z6 OSD state.

use serde::{Deserialize, Serialize};

use crate::chip::ChipFamily;
use crate::regs::{
    REG_FRAME_BYTES_V2, REG_HD_TX_SHELL_AVMUTE, REG_HD_TX_SHELL_DVI, REG_HD_TX_SHELL_MODE,
    REG_HD_TX_SHELL_STATUS, REG_V2_BRIGHTNESS, REG_V2_CHROMA_PROC, REG_V2_CONTRAST, REG_V2_HSCALE,
    REG_V2_HUE, REG_V2_LUMA_PROC, REG_V2_MJPEG_BASE, REG_V2_OTG_HSYNC, REG_V2_OTG_HTOTAL,
    REG_V2_OTG_VSYNC, REG_V2_OTG_VTOTAL, REG_V2_OUT_HEIGHT, REG_V2_OUT_WIDTH, REG_V2_SATURATION,
    REG_V2_SCALE_WIN_H, REG_V2_SCALE_WIN_W, REG_V2_SCALER_IN_H, REG_V2_SCALER_IN_W,
    REG_V2_SHARPNESS, REG_V2_VIDEO_MUTE, REG_V2_VSCALE, REG_V3_BRIGHTNESS, REG_V3_CAP_MODE,
    REG_V3_CHROMA_PROC, REG_V3_CLK_EN_1, REG_V3_CONTRAST, REG_V3_HSCALE, REG_V3_HUE,
    REG_V3_LUMA_PROC, REG_V3_MJPEG_BASE, REG_V3_OTG_HSYNC, REG_V3_OTG_HTOTAL, REG_V3_OTG_VSYNC,
    REG_V3_OTG_VTOTAL, REG_V3_OUT_FMT_0, REG_V3_OUT_FMT_1, REG_V3_PATH_FLAGS, REG_V3_RST_CTRL_0,
    REG_V3_RST_CTRL_1, REG_V3_S1_OUT_H, REG_V3_S1_OUT_W, REG_V3_S2_H_CTRL, REG_V3_S2_OUT_H,
    REG_V3_S2_OUT_W, REG_V3_S2_V_CTRL, REG_V3_SATURATION, REG_V3_SCALE_WIN_H, REG_V3_SCALE_WIN_W,
    REG_V3_SCALER_IN_H, REG_V3_SCALER_IN_W, REG_V3_SDRAM_FILL_CTRL, REG_V3_SHARPNESS,
    REG_V3_VIDEO_MUTE, REG_V3_VSCALE, REG_Z6_OSD_AREA_H, REG_Z6_OSD_AREA_W, REG_Z6_OSD_DELAY,
    REG_Z6_OSD_ROW_IDX, REG_Z6_OSD_STATE, V2_MJPEG_BLOCK_LEN, V3_CLK_EN_1_VIDEO_MASK,
    V3_MJPEG_BLOCK_LEN, V3_PATH_SINGLE_PX_OUT_BIT, V3_RST_CTRL_0_VIDEO_MASK,
    V3_RST_CTRL_1_VIDEO_MASK, V3_S2_BYPASS_BIT, V3_S2_DIRECT_SIZE_BIT,
};

/// UVC processing unit picture controls and video mute state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureControls {
    pub sharpness_enabled: bool,
    pub sharpness_raw: u8,
    pub luma_proc: u8,
    pub chroma_proc: u8,
    pub brightness: i8,
    pub contrast: u8,
    pub saturation: u8,
    pub hue: i8,
    pub video_muted: bool,
}

/// V3 XDATA `0x1F00` (`PATH_MODE`) SDRAM window and MJPEG ring routing mode.
pub const XRAM_V3_PATH_MODE: u16 = 0x1F00;

/// V3 video path mode (`XDATA 0x1F00`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V3PathMode {
    /// `0x01`: slow/no-input 2x1M double buffer on `0xF580`.
    SlowDoubleBuffer,
    /// `0x02`: scaler single buffer on `0xF580` (YUY2, scaled RGB24, scaler-path MJPEG).
    ScalerSingleBuffer,
    /// `0x04`: direct 2x1M MJPEG ring on `0xF860` (`0x000000..0x0FFFFF` + `0x100000..0x1FFFFF`).
    #[serde(rename = "direct_mjpeg_2x1m")]
    DirectMjpeg2x1m,
    /// `0x08`: direct 1x2M MJPEG ring on `0xF860` (`0x000000..0x1FFFFF`).
    #[serde(rename = "direct_mjpeg_1x2m")]
    DirectMjpeg1x2m,
    /// `0x10`: NV12 dual-plane (`0xF580` Y + `0xFE80` UV).
    Nv12DualPlane,
    /// `0x20`: 1:1 bypass (all three SDRAM windows disabled, `0xF06C[0] = 1`).
    Bypass,
    /// `0x28`: 4K direct single-2M MJPEG (`mjpg_4k60`/`mjpg_4k30`, `0xF06C=0x07`/`0x05`,
    /// `0xF860 0x000000..0x1FFFFF`).
    #[serde(rename = "direct_4k_mjpeg_1x2m")]
    Direct4kMjpeg1x2m,
    /// `0x44`: scaled/high-fps 2x1M MJPEG (`1080p120`/`1080p240`/`1440p144`,
    /// `0xF860 0x000000..0x0FFFFF`).
    #[serde(rename = "scaled_mjpeg_2x1m")]
    ScaledMjpeg2x1m,
    /// `0x48`: scaled/DCI-4K single-2M MJPEG (`1440p60`/`4096x2160`,
    /// `0xF860 0x000000..0x1FFFFF`).
    #[serde(rename = "scaled_mjpeg_1x2m")]
    ScaledMjpeg1x2m,
    Other(u8),
}

impl V3PathMode {
    pub const fn from_reg(v: u8) -> Self {
        match v {
            0x01 => Self::SlowDoubleBuffer,
            0x02 => Self::ScalerSingleBuffer,
            0x04 => Self::DirectMjpeg2x1m,
            0x08 => Self::DirectMjpeg1x2m,
            0x10 => Self::Nv12DualPlane,
            0x20 => Self::Bypass,
            0x28 => Self::Direct4kMjpeg1x2m,
            0x44 => Self::ScaledMjpeg2x1m,
            0x48 => Self::ScaledMjpeg1x2m,
            other => Self::Other(other),
        }
    }

    pub const fn to_reg(self) -> u8 {
        match self {
            Self::SlowDoubleBuffer => 0x01,
            Self::ScalerSingleBuffer => 0x02,
            Self::DirectMjpeg2x1m => 0x04,
            Self::DirectMjpeg1x2m => 0x08,
            Self::Nv12DualPlane => 0x10,
            Self::Bypass => 0x20,
            Self::Direct4kMjpeg1x2m => 0x28,
            Self::ScaledMjpeg2x1m => 0x44,
            Self::ScaledMjpeg1x2m => 0x48,
            Self::Other(v) => v,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SlowDoubleBuffer => "slow-double-buffer",
            Self::ScalerSingleBuffer => "scaler-single-buffer",
            Self::DirectMjpeg2x1m => "direct-mjpeg-2x1m",
            Self::DirectMjpeg1x2m => "direct-mjpeg-1x2m",
            Self::Nv12DualPlane => "nv12-dual-plane",
            Self::Bypass => "bypass",
            Self::Direct4kMjpeg1x2m => "direct-4k-mjpeg-1x2m",
            Self::ScaledMjpeg2x1m => "scaled-mjpeg-2x1m",
            Self::ScaledMjpeg1x2m => "scaled-mjpeg-1x2m",
            Self::Other(_) => "other",
        }
    }

    /// Returns `true` when the path routes MJPEG through SDRAM window 1 (`0xF860`).
    pub const fn uses_mjpeg_ring(self) -> bool {
        matches!(
            self,
            Self::DirectMjpeg2x1m
                | Self::DirectMjpeg1x2m
                | Self::Direct4kMjpeg1x2m
                | Self::ScaledMjpeg2x1m
                | Self::ScaledMjpeg1x2m
        )
    }

    /// Returns `true` when the `0xF860` MJPEG ring uses a single 2M-word buffer
    /// (`0x000000..0x1FFFFF`, `0xF14F = 0x01`).
    pub const fn is_single_2m_ring(self) -> bool {
        matches!(
            self,
            Self::DirectMjpeg1x2m | Self::Direct4kMjpeg1x2m | Self::ScaledMjpeg1x2m
        )
    }

    /// Returns `true` when the `0xF860` MJPEG ring uses 2x 1M-word buffers
    /// (`0x000000..0x0FFFFF` + `0x100000..0x1FFFFF`, `0xF14F = 0x00`).
    pub const fn is_dual_1m_ring(self) -> bool {
        matches!(self, Self::DirectMjpeg2x1m | Self::ScaledMjpeg2x1m)
    }
}

/// Decode V3 `XDATA 0x1F00` (`PATH_MODE`) register byte.
pub const fn decode_v3_path_mode(raw: u8) -> V3PathMode {
    V3PathMode::from_reg(raw)
}

/// V3 scaler capture path mode (`0xF618[2:0]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V3CaptureMode {
    Rgb24OrDirectMjpeg,
    Yuy2OrScaledMjpeg,
    Nv12,
    Other(u8),
}

impl V3CaptureMode {
    pub const fn from_reg(v: u8) -> Self {
        match v & 0x07 {
            0 => Self::Rgb24OrDirectMjpeg,
            1 => Self::Yuy2OrScaledMjpeg,
            3 => Self::Nv12,
            other => Self::Other(other),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rgb24OrDirectMjpeg => "rgb24/mjpeg-direct",
            Self::Yuy2OrScaledMjpeg => "yuy2/mjpeg-scaled",
            Self::Nv12 => "nv12",
            Self::Other(_) => "other",
        }
    }
}

/// V3 Stage-2 scaler state (`0xF622..0xF633`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct V3Stage2Scaler {
    pub in_width: u16,
    pub in_height: u16,
    pub out_width: u16,
    pub out_height: u16,
    pub h_ctrl_f632: u8,
    pub v_ctrl_f633: u8,
    pub h_direct_size: bool,
    pub v_direct_size: bool,
    pub h_bypass: bool,
    pub v_bypass: bool,
}

/// Decoded scaler and output timing generator state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScalerStatus {
    pub in_width: u16,
    pub in_height: u16,
    pub out_width: u16,
    pub out_height: u16,
    pub win_width: u16,
    pub win_height: u16,
    pub hscale_q12: u16,
    pub vscale_q12: u16,
    pub otg_htotal: u16,
    pub otg_vtotal: u16,
    pub otg_hsync: u16,
    pub otg_vsync: u16,
    pub v3_stage2: Option<V3Stage2Scaler>,
    pub v3_capture_mode: Option<V3CaptureMode>,
    pub v3_out_fmt_f636: Option<u8>,
    pub v3_out_fmt_f637: Option<u8>,
    pub v3_path_flags_f06c: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v3_path_mode: Option<V3PathMode>,
    pub dual_pixel: bool,
    pub frame_bytes_v2: Option<u32>,
}

impl ScalerStatus {
    /// Apply V3 `0xF06C` path flags to update `v3_path_flags_f06c` and `dual_pixel`.
    pub fn apply_v3_path_flags(&mut self, f06c: u8) {
        let s2_in_w = self.v3_stage2.map_or(0, |s2| s2.in_width);
        self.v3_path_flags_f06c = Some(f06c);
        self.dual_pixel = v3_is_dual_pixel_out(f06c, s2_in_w);
    }

    /// Apply V3 `XDATA 0x1F00` (`PATH_MODE`) to update `v3_path_mode`.
    pub fn apply_v3_path_mode(&mut self, path_mode: u8) {
        self.v3_path_mode = Some(V3PathMode::from_reg(path_mode));
    }

    /// Effective horizontal display width of the final scaler output in pixels
    /// (doubled when V3 runs 2-px/clk dual-pixel output mode, e.g. `0xF06C=0x02`).
    pub const fn effective_out_width(&self) -> u16 {
        let raw = match self.v3_stage2 {
            Some(s2) => s2.out_width,
            None => self.out_width,
        };
        if self.dual_pixel {
            raw.saturating_mul(2)
        } else {
            raw
        }
    }
}

/// Returns `true` when V3 `0xF06C` indicates 2-px/clk dual-pixel output mode (bit 2 clear,
/// e.g. `0x02` on 2560x1440 NV12, or `0x00` when input is also 2-px/clk with an active scaler).
pub const fn v3_is_dual_pixel_out(f06c: u8, s2_in_width: u16) -> bool {
    (f06c & V3_PATH_SINGLE_PX_OUT_BIT) == 0 && (f06c != 0 || s2_in_width > 0)
}

/// Returns `true` when V3 video/MJPEG clock/reset gates (`0xF004`, `0xF00B`, `0xF00C`)
/// are in the stopped state set by `output_recycle()`.
pub const fn v3_video_clock_gated(f004: u8, f00b: u8, f00c: u8) -> bool {
    (f004 & V3_CLK_EN_1_VIDEO_MASK) == 0
        && (f00b & V3_RST_CTRL_0_VIDEO_MASK) == 0
        && (f00c & V3_RST_CTRL_1_VIDEO_MASK) == 0
}

/// Decoded MJPEG encoder registers (`0xF800..0xF824` on V2, `0xFE00..0xFE2A` on V3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MjpegStatus {
    pub head: [u8; 4],
    pub ctrl: u8,
    pub enabled: bool,
    pub clock_gated: bool,
    pub reset_asserted: bool,
    pub frame_width: u16,
    pub frame_height: u16,
    pub enc_width: u16,
    pub enc_height: u16,
    pub slices: Option<u8>,
    pub frame_bytes: Option<u32>,
}

impl MjpegStatus {
    /// Clean disabled status used when the V3 `0xFE00..0xFE6F` block is clock-gated.
    pub const fn clock_gated() -> Self {
        Self {
            head: [0; 4],
            ctrl: 0,
            enabled: false,
            clock_gated: true,
            reset_asserted: false,
            frame_width: 0,
            frame_height: 0,
            enc_width: 0,
            enc_height: 0,
            slices: None,
            frame_bytes: None,
        }
    }
}

/// Decoded HDMI TX loop-out shell status (`MS2131` / `MS2131S`, `0xFB02..0xFB08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HdmiTxStatus {
    pub sink_hpd: bool,
    pub dvi_mode: bool,
    pub video_muted: bool,
    pub audio_muted: bool,
    pub status_reg: u8,
    pub avmute_reg: u8,
    pub mode_reg: u8,
}

/// Firmware-fingerprint-gated (`fwdate_mark == 0x0B`) z6 OSD globals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Z6OsdState {
    pub state: u8,
    pub state_name: String,
    pub delay: u8,
    pub area_width: u16,
    pub area_height: u16,
    pub row_idx: u16,
}

/// V3 OSD hardware and optional z6 firmware state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OsdStatus {
    pub sdram_fill_ctrl: u8,
    pub video_muted: bool,
    pub z6: Option<Z6OsdState>,
}

fn read_u8(base: u16, data: &[u8], addr: u16) -> Option<u8> {
    let off = usize::from(addr.checked_sub(base)?);
    data.get(off).copied()
}

fn read_u16_le(base: u16, data: &[u8], addr: u16) -> Option<u16> {
    let lo = read_u8(base, data, addr)?;
    let hi = read_u8(base, data, addr.checked_add(1)?)?;
    Some(u16::from_le_bytes([lo, hi]))
}

fn read_u24_le(base: u16, data: &[u8], addr: u16) -> Option<u32> {
    let b0 = read_u8(base, data, addr)?;
    let b1 = read_u8(base, data, addr.checked_add(1)?)?;
    let b2 = read_u8(base, data, addr.checked_add(2)?)?;
    Some(u32::from(b0) | (u32::from(b1) << 8) | (u32::from(b2) << 16))
}

/// Decode picture controls from an XDATA slice.
pub fn decode_picture_controls(
    family: ChipFamily,
    base: u16,
    data: &[u8],
) -> Option<PictureControls> {
    let (sharp, luma, chroma, bright, cont, sat, hue, mute) = match family {
        ChipFamily::V2 => (
            REG_V2_SHARPNESS,
            REG_V2_LUMA_PROC,
            REG_V2_CHROMA_PROC,
            REG_V2_BRIGHTNESS,
            REG_V2_CONTRAST,
            REG_V2_SATURATION,
            REG_V2_HUE,
            REG_V2_VIDEO_MUTE,
        ),
        ChipFamily::V3 => (
            REG_V3_SHARPNESS,
            REG_V3_LUMA_PROC,
            REG_V3_CHROMA_PROC,
            REG_V3_BRIGHTNESS,
            REG_V3_CONTRAST,
            REG_V3_SATURATION,
            REG_V3_HUE,
            REG_V3_VIDEO_MUTE,
        ),
        ChipFamily::V1 => return None,
    };

    let sharpness_raw = read_u8(base, data, sharp)?;
    Some(PictureControls {
        sharpness_enabled: (sharpness_raw & 0x01) != 0,
        sharpness_raw,
        luma_proc: read_u8(base, data, luma)?,
        chroma_proc: read_u8(base, data, chroma)?,
        brightness: read_u8(base, data, bright)? as i8,
        contrast: read_u8(base, data, cont)?,
        saturation: read_u8(base, data, sat)?,
        hue: read_u8(base, data, hue)? as i8,
        video_muted: (read_u8(base, data, mute)? & 0x01) != 0,
    })
}

/// Decode scaler and OTG registers from an XDATA slice.
pub fn decode_scaler(family: ChipFamily, base: u16, data: &[u8]) -> Option<ScalerStatus> {
    match family {
        ChipFamily::V2 => Some(ScalerStatus {
            in_width: read_u16_le(base, data, REG_V2_SCALER_IN_W)?,
            in_height: read_u16_le(base, data, REG_V2_SCALER_IN_H)?,
            out_width: read_u16_le(base, data, REG_V2_OUT_WIDTH)?,
            out_height: read_u16_le(base, data, REG_V2_OUT_HEIGHT)?,
            win_width: read_u16_le(base, data, REG_V2_SCALE_WIN_W)?,
            win_height: read_u16_le(base, data, REG_V2_SCALE_WIN_H)?,
            hscale_q12: read_u16_le(base, data, REG_V2_HSCALE)?,
            vscale_q12: read_u16_le(base, data, REG_V2_VSCALE)?,
            otg_htotal: read_u16_le(base, data, REG_V2_OTG_HTOTAL)?,
            otg_vtotal: read_u16_le(base, data, REG_V2_OTG_VTOTAL)?,
            otg_hsync: read_u16_le(base, data, REG_V2_OTG_HSYNC)?,
            otg_vsync: read_u16_le(base, data, REG_V2_OTG_VSYNC)?,
            v3_stage2: None,
            v3_capture_mode: None,
            v3_out_fmt_f636: None,
            v3_out_fmt_f637: None,
            v3_path_flags_f06c: None,
            v3_path_mode: None,
            dual_pixel: false,
            frame_bytes_v2: read_u24_le(base, data, REG_FRAME_BYTES_V2),
        }),
        ChipFamily::V3 => {
            let s2_in_w = read_u16_le(base, data, REG_V3_SCALE_WIN_W)?;
            let s2_in_h = read_u16_le(base, data, REG_V3_SCALE_WIN_H)?;
            let s2_out_w = read_u16_le(base, data, REG_V3_S2_OUT_W)?;
            let s2_out_h = read_u16_le(base, data, REG_V3_S2_OUT_H)?;
            let h_ctrl = read_u8(base, data, REG_V3_S2_H_CTRL)?;
            let v_ctrl = read_u8(base, data, REG_V3_S2_V_CTRL)?;
            let v3_path_flags_f06c = read_u8(base, data, REG_V3_PATH_FLAGS);
            let v3_path_mode = read_u8(base, data, XRAM_V3_PATH_MODE)
                .filter(|&v| v != 0)
                .map(V3PathMode::from_reg);
            let dual_pixel = v3_path_flags_f06c.is_some_and(|v| v3_is_dual_pixel_out(v, s2_in_w));
            Some(ScalerStatus {
                in_width: read_u16_le(base, data, REG_V3_SCALER_IN_W)?,
                in_height: read_u16_le(base, data, REG_V3_SCALER_IN_H)?,
                out_width: read_u16_le(base, data, REG_V3_S1_OUT_W)?,
                out_height: read_u16_le(base, data, REG_V3_S1_OUT_H)?,
                win_width: s2_in_w,
                win_height: s2_in_h,
                hscale_q12: read_u16_le(base, data, REG_V3_HSCALE)?,
                vscale_q12: read_u16_le(base, data, REG_V3_VSCALE)?,
                otg_htotal: read_u16_le(base, data, REG_V3_OTG_HTOTAL)?,
                otg_vtotal: read_u16_le(base, data, REG_V3_OTG_VTOTAL)?,
                otg_hsync: read_u16_le(base, data, REG_V3_OTG_HSYNC)?,
                otg_vsync: read_u16_le(base, data, REG_V3_OTG_VSYNC)?,
                v3_stage2: Some(V3Stage2Scaler {
                    in_width: s2_in_w,
                    in_height: s2_in_h,
                    out_width: s2_out_w,
                    out_height: s2_out_h,
                    h_ctrl_f632: h_ctrl,
                    v_ctrl_f633: v_ctrl,
                    h_direct_size: (h_ctrl & V3_S2_DIRECT_SIZE_BIT) != 0,
                    v_direct_size: (v_ctrl & V3_S2_DIRECT_SIZE_BIT) != 0,
                    h_bypass: (h_ctrl & V3_S2_BYPASS_BIT) != 0,
                    v_bypass: (v_ctrl & V3_S2_BYPASS_BIT) != 0,
                }),
                v3_capture_mode: read_u8(base, data, REG_V3_CAP_MODE).map(V3CaptureMode::from_reg),
                v3_out_fmt_f636: read_u8(base, data, REG_V3_OUT_FMT_0),
                v3_out_fmt_f637: read_u8(base, data, REG_V3_OUT_FMT_1),
                v3_path_flags_f06c,
                v3_path_mode,
                dual_pixel,
                frame_bytes_v2: None,
            })
        }
        ChipFamily::V1 => None,
    }
}

/// Decode the MJPEG encoder block (`0xF800..0xF824` on V2, `0xFE00..0xFE2A` on V3).
pub fn decode_mjpeg_block(family: ChipFamily, block: &[u8]) -> Option<MjpegStatus> {
    if block.len() < V2_MJPEG_BLOCK_LEN {
        return None;
    }
    // Clock-gated V3 0xFE00..0xFE6F echoes a single latched byte across the whole window
    // (observed all-0x01 or all-0xFF after stopping UVC streaming on MS2131S).
    if family == ChipFamily::V3
        && block[0] != 0
        && block[..V2_MJPEG_BLOCK_LEN].iter().all(|&b| b == block[0])
    {
        return Some(MjpegStatus::clock_gated());
    }

    let head = [block[0], block[1], block[2], block[3]];
    let frame_height = u16::from_be_bytes([block[0x04], block[0x05]]);
    let frame_width = u16::from_be_bytes([block[0x0C], block[0x0D]]);
    let ctrl = block[0x20];
    let enabled = (ctrl & 0x01) != 0;
    let enc_width = u16::from_le_bytes([block[0x21], block[0x22]]);
    let enc_height = u16::from_le_bytes([block[0x23], block[0x24]]);
    let slices = match family {
        ChipFamily::V3 if enabled => Some(match (ctrl >> 6) & 0x03 {
            0 => 8,
            1 => 4,
            2 => 2,
            _ => 1,
        }),
        _ => None,
    };
    let frame_bytes = if family == ChipFamily::V3 && enabled && block.len() >= V3_MJPEG_BLOCK_LEN {
        Some(
            u32::from(block[0x28]) | (u32::from(block[0x29]) << 8) | (u32::from(block[0x2A]) << 16),
        )
    } else {
        None
    };

    Some(MjpegStatus {
        head,
        ctrl,
        enabled,
        clock_gated: false,
        reset_asserted: (ctrl & 0x02) != 0,
        frame_width,
        frame_height,
        enc_width,
        enc_height,
        slices,
        frame_bytes,
    })
}

/// Decode MJPEG registers from an XDATA slice.
pub fn decode_mjpeg(family: ChipFamily, base: u16, data: &[u8]) -> Option<MjpegStatus> {
    if family == ChipFamily::V3
        && let (Some(f004), Some(f00b), Some(f00c)) = (
            read_u8(base, data, REG_V3_CLK_EN_1),
            read_u8(base, data, REG_V3_RST_CTRL_0),
            read_u8(base, data, REG_V3_RST_CTRL_1),
        )
        && v3_video_clock_gated(f004, f00b, f00c)
    {
        return Some(MjpegStatus::clock_gated());
    }
    let mjpeg_base = match family {
        ChipFamily::V2 => REG_V2_MJPEG_BASE,
        ChipFamily::V3 => REG_V3_MJPEG_BASE,
        ChipFamily::V1 => return None,
    };
    let off = usize::from(mjpeg_base.checked_sub(base)?);
    if data.len() < off + V2_MJPEG_BLOCK_LEN {
        return None;
    }
    let want = match family {
        ChipFamily::V3 => V3_MJPEG_BLOCK_LEN,
        _ => V2_MJPEG_BLOCK_LEN,
    };
    let end = (off + want).min(data.len());
    decode_mjpeg_block(family, &data[off..end])
}

/// Decode HDMI TX loop-out shell status from `0xFB02..0xFB08`.
pub fn decode_hdmi_tx(base: u16, data: &[u8]) -> Option<HdmiTxStatus> {
    let status_reg = read_u8(base, data, REG_HD_TX_SHELL_STATUS)?;
    let dvi_reg = read_u8(base, data, REG_HD_TX_SHELL_DVI)?;
    let avmute_reg = read_u8(base, data, REG_HD_TX_SHELL_AVMUTE)?;
    let mode_reg = read_u8(base, data, REG_HD_TX_SHELL_MODE)?;
    Some(HdmiTxStatus {
        sink_hpd: (status_reg & 0x01) != 0,
        dvi_mode: (dvi_reg & 0x01) != 0,
        video_muted: (avmute_reg & 0x02) != 0,
        audio_muted: (avmute_reg & 0x04) != 0,
        status_reg,
        avmute_reg,
        mode_reg,
    })
}

/// Decode z6 OSD XDATA globals (`0x28E1..0x28E8`).
///
/// Note: C51 stores 16-bit ints big-endian in XDATA (`osd_row_idx`, `osd_area`).
pub fn decode_z6_osd(base: u16, data: &[u8]) -> Option<Z6OsdState> {
    let row_hi = read_u8(base, data, REG_Z6_OSD_ROW_IDX)?;
    let row_lo = read_u8(base, data, REG_Z6_OSD_ROW_IDX + 1)?;
    let delay = read_u8(base, data, REG_Z6_OSD_DELAY)?;
    let w_hi = read_u8(base, data, REG_Z6_OSD_AREA_W)?;
    let w_lo = read_u8(base, data, REG_Z6_OSD_AREA_W + 1)?;
    let h_hi = read_u8(base, data, REG_Z6_OSD_AREA_H)?;
    let h_lo = read_u8(base, data, REG_Z6_OSD_AREA_H + 1)?;
    let state = read_u8(base, data, REG_Z6_OSD_STATE)?;

    let state_name = match state {
        0 => "live",
        1 => "suppress",
        3 => "no_signal_logo",
        _ => "unknown",
    };

    Some(Z6OsdState {
        state,
        state_name: state_name.to_string(),
        delay,
        area_width: u16::from_be_bytes([w_hi, w_lo]),
        area_height: u16::from_be_bytes([h_hi, h_lo]),
        row_idx: u16::from_be_bytes([row_hi, row_lo]),
    })
}

/// Decode V3 OSD hardware registers and optional z6 firmware globals.
pub fn decode_osd(base: u16, data: &[u8], is_z6: bool) -> Option<OsdStatus> {
    let sdram_fill_ctrl = read_u8(base, data, REG_V3_SDRAM_FILL_CTRL)?;
    let video_muted = (read_u8(base, data, REG_V3_VIDEO_MUTE)? & 0x01) != 0;
    let z6 = if is_z6 {
        decode_z6_osd(base, data)
    } else {
        None
    };
    Some(OsdStatus {
        sdram_fill_ctrl,
        video_muted,
        z6,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_synthetic_v2_scaler_and_picture_controls() {
        let mut data = vec![0u8; 0x4000]; // base 0xC000..0xFFFF
        let put_u8 = |buf: &mut [u8], addr: u16, v: u8| {
            buf[usize::from(addr - 0xC000)] = v;
        };
        let put_u16 = |buf: &mut [u8], addr: u16, v: u16| {
            let off = usize::from(addr - 0xC000);
            buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
        };
        let put_u24 = |buf: &mut [u8], addr: u16, v: u32| {
            let off = usize::from(addr - 0xC000);
            buf[off] = (v & 0xFF) as u8;
            buf[off + 1] = ((v >> 8) & 0xFF) as u8;
            buf[off + 2] = ((v >> 16) & 0xFF) as u8;
        };

        put_u16(&mut data, REG_V2_SCALER_IN_W, 1920);
        put_u16(&mut data, REG_V2_SCALER_IN_H, 1080);
        put_u16(&mut data, REG_V2_OUT_WIDTH, 1920);
        put_u16(&mut data, REG_V2_OUT_HEIGHT, 1080);
        put_u16(&mut data, REG_V2_SCALE_WIN_W, 1920);
        put_u16(&mut data, REG_V2_SCALE_WIN_H, 1080);
        put_u16(&mut data, REG_V2_HSCALE, 0x1000);
        put_u16(&mut data, REG_V2_VSCALE, 0x1000);
        put_u16(&mut data, REG_V2_OTG_HTOTAL, 2370);
        put_u16(&mut data, REG_V2_OTG_VTOTAL, 1125);
        put_u16(&mut data, REG_V2_OTG_HSYNC, 44);
        put_u16(&mut data, REG_V2_OTG_VSYNC, 5);
        put_u24(&mut data, REG_FRAME_BYTES_V2, 0x031AC7);

        put_u8(&mut data, REG_V2_SHARPNESS, 0x00);
        put_u8(&mut data, REG_V2_LUMA_PROC, 0x01);
        put_u8(&mut data, REG_V2_CHROMA_PROC, 0x01);
        put_u8(&mut data, REG_V2_BRIGHTNESS, (-11i8) as u8);
        put_u8(&mut data, REG_V2_CONTRAST, 0x94);
        put_u8(&mut data, REG_V2_SATURATION, 0xB4);
        put_u8(&mut data, REG_V2_HUE, 0);
        put_u8(&mut data, REG_V2_VIDEO_MUTE, 0x00);

        let scaler = decode_scaler(ChipFamily::V2, 0xC000, &data).unwrap();
        assert_eq!(scaler.in_width, 1920);
        assert_eq!(scaler.in_height, 1080);
        assert_eq!(scaler.out_width, 1920);
        assert_eq!(scaler.out_height, 1080);
        assert_eq!(scaler.hscale_q12, 0x1000);
        assert_eq!(scaler.vscale_q12, 0x1000);
        assert_eq!(scaler.otg_htotal, 2370);
        assert_eq!(scaler.otg_vtotal, 1125);
        assert_eq!(scaler.frame_bytes_v2, Some(0x031AC7));

        let pic = decode_picture_controls(ChipFamily::V2, 0xC000, &data).unwrap();
        assert!(!pic.sharpness_enabled);
        assert_eq!(pic.brightness, -11);
        assert_eq!(pic.contrast, 0x94);
        assert_eq!(pic.saturation, 0xB4);
        assert_eq!(pic.hue, 0);
        assert!(!pic.video_muted);
    }

    #[test]
    fn decode_v3_mjpeg_slices() {
        let mut blk = [0u8; 0x25];
        // Disabled encoder (MJPEG_CTRL == 0x00) must not report active slices.
        let idle = decode_mjpeg_block(ChipFamily::V3, &blk).unwrap();
        assert!(!idle.enabled);
        assert_eq!(idle.ctrl, 0x00);
        assert_eq!(idle.slices, None);

        blk[0..4].copy_from_slice(&[0, 0, 0, 1]);
        blk[0x04..0x06].copy_from_slice(&1080u16.to_be_bytes());
        blk[0x0C..0x0E].copy_from_slice(&1920u16.to_be_bytes());
        blk[0x21..0x23].copy_from_slice(&1920u16.to_le_bytes());
        blk[0x23..0x25].copy_from_slice(&1080u16.to_le_bytes());

        for (ctrl, expected) in [(0x01u8, 8u8), (0x41, 4), (0x81, 2), (0xC1, 1)] {
            blk[0x20] = ctrl;
            let st = decode_mjpeg_block(ChipFamily::V3, &blk).unwrap();
            assert!(st.enabled);
            assert_eq!(st.frame_width, 1920);
            assert_eq!(st.frame_height, 1080);
            assert_eq!(st.enc_width, 1920);
            assert_eq!(st.enc_height, 1080);
            assert_eq!(st.slices, Some(expected));
        }
    }

    #[test]
    fn decode_synthetic_v3_stage2_idle_snapshot() {
        let mut data = vec![0u8; 0x10000];
        let put_u16 = |buf: &mut [u8], addr: u16, v: u16| {
            let off = usize::from(addr);
            buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
        };
        put_u16(&mut data, REG_V3_S2_OUT_W, 640);
        put_u16(&mut data, REG_V3_S2_OUT_H, 480);
        data[usize::from(REG_V3_S2_H_CTRL)] = 0x80;
        data[usize::from(REG_V3_S2_V_CTRL)] = 0x80;
        data[usize::from(REG_V3_OUT_FMT_0)] = 0x0A;
        data[usize::from(REG_V3_OUT_FMT_1)] = 0x04;
        put_u16(&mut data, REG_V3_OTG_HTOTAL, 800);
        put_u16(&mut data, REG_V3_OTG_VTOTAL, 525);
        put_u16(&mut data, REG_V3_OTG_HSYNC, 96);
        put_u16(&mut data, REG_V3_OTG_VSYNC, 2);
        data[usize::from(REG_V3_PATH_FLAGS)] = 0x06;

        let scaler = decode_scaler(ChipFamily::V3, 0x0000, &data).unwrap();
        assert_eq!(scaler.in_width, 0);
        assert_eq!(scaler.in_height, 0);
        assert_eq!(scaler.out_width, 0);
        assert_eq!(scaler.out_height, 0);
        assert_eq!(scaler.otg_htotal, 800);
        assert_eq!(scaler.otg_vtotal, 525);
        assert_eq!(scaler.otg_hsync, 96);
        assert_eq!(scaler.otg_vsync, 2);
        assert_eq!(scaler.v3_out_fmt_f636, Some(0x0A));
        assert_eq!(scaler.v3_out_fmt_f637, Some(0x04));
        assert!(!scaler.dual_pixel);

        let s2 = scaler.v3_stage2.expect("V3 stage-2 scaler");
        assert_eq!(s2.in_width, 0);
        assert_eq!(s2.in_height, 0);
        assert_eq!(s2.out_width, 640);
        assert_eq!(s2.out_height, 480);
        assert_eq!(s2.h_ctrl_f632, 0x80);
        assert_eq!(s2.v_ctrl_f633, 0x80);
        assert!(s2.h_direct_size);
        assert!(s2.v_direct_size);
        assert!(!s2.h_bypass);
        assert!(!s2.v_bypass);
    }

    #[test]
    fn decode_v3_stage2_direct_size_and_bypass_flags() {
        let mut blk = [0u8; 0x30]; // 0xF610..0xF63F
        let put_u16 = |buf: &mut [u8], addr: u16, v: u16| {
            let off = usize::from(addr - 0xF610);
            buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
        };
        put_u16(&mut blk, REG_V3_SCALER_IN_W, 1920);
        put_u16(&mut blk, REG_V3_SCALER_IN_H, 1080);
        put_u16(&mut blk, REG_V3_S1_OUT_W, 1280);
        put_u16(&mut blk, REG_V3_S1_OUT_H, 1080);
        blk[usize::from(REG_V3_CAP_MODE - 0xF610)] = 0x03; // NV12
        put_u16(&mut blk, REG_V3_SCALE_WIN_W, 1280);
        put_u16(&mut blk, REG_V3_S2_OUT_W, 2560);
        put_u16(&mut blk, REG_V3_SCALE_WIN_H, 1080);
        put_u16(&mut blk, REG_V3_S2_OUT_H, 1080);
        put_u16(&mut blk, REG_V3_HSCALE, 0x0800);
        put_u16(&mut blk, REG_V3_VSCALE, 0x1000);
        blk[usize::from(REG_V3_S2_H_CTRL - 0xF610)] = 0x80; // direct-size H, active
        blk[usize::from(REG_V3_S2_V_CTRL - 0xF610)] = 0x82; // direct-size V, bypassed (in == out)
        blk[usize::from(REG_V3_OUT_FMT_0 - 0xF610)] = 0x42;
        blk[usize::from(REG_V3_OUT_FMT_1 - 0xF610)] = 0x00;
        put_u16(&mut blk, REG_V3_OTG_HTOTAL, 3000);
        put_u16(&mut blk, REG_V3_OTG_VTOTAL, 1640);
        put_u16(&mut blk, REG_V3_OTG_HSYNC, 44);
        put_u16(&mut blk, REG_V3_OTG_VSYNC, 5);

        let sc = decode_scaler(ChipFamily::V3, 0xF610, &blk).unwrap();
        assert_eq!(sc.in_width, 1920);
        assert_eq!(sc.in_height, 1080);
        assert_eq!(sc.out_width, 1280);
        assert_eq!(sc.out_height, 1080);
        assert_eq!(sc.win_width, 1280);
        assert_eq!(sc.win_height, 1080);
        assert_eq!(sc.v3_capture_mode, Some(V3CaptureMode::Nv12));

        let s2 = sc.v3_stage2.expect("stage 2");
        assert_eq!(s2.in_width, 1280);
        assert_eq!(s2.in_height, 1080);
        assert_eq!(s2.out_width, 2560);
        assert_eq!(s2.out_height, 1080);
        assert!(s2.h_direct_size);
        assert!(s2.v_direct_size);
        assert!(!s2.h_bypass);
        assert!(s2.v_bypass);
    }

    #[test]
    fn decode_v3_mjpeg_clock_gated_stuck_latch_and_live_frame_bytes() {
        // Stuck uniform non-zero fill (0x01 after stopping MJPG, 0xFF after peeking 0xFE2F)
        // must never report bogus 257x257 or 65535x65535 active MJPEG.
        for stuck in [0x01u8, 0xFF] {
            let blk = [stuck; V3_MJPEG_BLOCK_LEN];
            let st = decode_mjpeg_block(ChipFamily::V3, &blk).unwrap();
            assert!(!st.enabled);
            assert!(st.clock_gated);
            assert_eq!(st.frame_width, 0);
            assert_eq!(st.frame_height, 0);
            assert_eq!(st.enc_width, 0);
            assert_eq!(st.enc_height, 0);
            assert_eq!(st.slices, None);
            assert_eq!(st.frame_bytes, None);
        }

        // V3 video/MJPEG clock gate helper: stopped (00/07/00) vs active (6F/FF/7B).
        assert!(v3_video_clock_gated(0x00, 0x07, 0x00));
        assert!(!v3_video_clock_gated(0x6F, 0xFF, 0x7B));

        // Live MS2131S 1080p60 MJPG block from hardware capture (frame_bytes = 0x008D31 = 36,145 B).
        let mut live = [0u8; V3_MJPEG_BLOCK_LEN];
        live[0x00..0x10].copy_from_slice(&[
            0x00, 0x00, 0x00, 0x01, 0x04, 0x38, 0x01, 0xE6, 0x00, 0x00, 0x07, 0xE8, 0x07, 0x80,
            0x00, 0x00,
        ]);
        live[0x10..0x20].copy_from_slice(&[
            0x00, 0x00, 0x21, 0x10, 0x00, 0x00, 0x11, 0x07, 0x00, 0x00, 0x11, 0x07, 0x00, 0x00,
            0x00, 0x01,
        ]);
        live[0x20..0x2B].copy_from_slice(&[
            0x01, 0x80, 0x07, 0x38, 0x04, 0xFF, 0xFF, 0xFF, 0x31, 0x8D, 0x00,
        ]);

        let st = decode_mjpeg_block(ChipFamily::V3, &live).unwrap();
        assert!(st.enabled);
        assert!(!st.clock_gated);
        assert!(!st.reset_asserted);
        assert_eq!(st.head, [0, 0, 0, 1]);
        assert_eq!(st.frame_width, 1920);
        assert_eq!(st.frame_height, 1080);
        assert_eq!(st.enc_width, 1920);
        assert_eq!(st.enc_height, 1080);
        assert_eq!(st.slices, Some(8));
        assert_eq!(st.frame_bytes, Some(36_145));

        // Disabled ungated encoder (YUYV reset state) must keep frame_bytes = None.
        let mut yuyv = [0u8; V3_MJPEG_BLOCK_LEN];
        yuyv[0x20..0x2B].copy_from_slice(&[
            0x00, 0xD0, 0x02, 0xF0, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00,
        ]);
        let idle = decode_mjpeg_block(ChipFamily::V3, &yuyv).unwrap();
        assert!(!idle.enabled);
        assert!(!idle.clock_gated);
        assert_eq!(idle.enc_width, 720);
        assert_eq!(idle.enc_height, 240);
        assert_eq!(idle.slices, None);
        assert_eq!(idle.frame_bytes, None);
    }

    #[test]
    fn decode_v3_dual_pixel_nv12_indicator() {
        let mut blk = [0u8; 0x30]; // 0xF610..0xF63F
        let put_u16 = |buf: &mut [u8], addr: u16, v: u16| {
            let off = usize::from(addr - 0xF610);
            buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
        };
        // Live MS2131S 1080p60 -> NV12 2560x1440@60 (2-px/clk halved raster 1280x1440).
        put_u16(&mut blk, REG_V3_SCALER_IN_W, 1920);
        put_u16(&mut blk, REG_V3_SCALER_IN_H, 1080);
        put_u16(&mut blk, REG_V3_S1_OUT_W, 1280);
        put_u16(&mut blk, REG_V3_S1_OUT_H, 1080);
        blk[usize::from(REG_V3_CAP_MODE - 0xF610)] = 0x03;
        put_u16(&mut blk, REG_V3_SCALE_WIN_W, 1280);
        put_u16(&mut blk, REG_V3_S2_OUT_W, 1280);
        put_u16(&mut blk, REG_V3_SCALE_WIN_H, 1080);
        put_u16(&mut blk, REG_V3_S2_OUT_H, 1440);
        put_u16(&mut blk, REG_V3_HSCALE, 0x1000);
        put_u16(&mut blk, REG_V3_VSCALE, 0x1000);
        blk[usize::from(REG_V3_S2_H_CTRL - 0xF610)] = 0x82;
        blk[usize::from(REG_V3_S2_V_CTRL - 0xF610)] = 0x80;
        blk[usize::from(REG_V3_OUT_FMT_0 - 0xF610)] = 0x42;
        blk[usize::from(REG_V3_OUT_FMT_1 - 0xF610)] = 0x00;
        put_u16(&mut blk, REG_V3_OTG_HTOTAL, 1500);
        put_u16(&mut blk, REG_V3_OTG_VTOTAL, 2220);
        put_u16(&mut blk, REG_V3_OTG_HSYNC, 10);
        put_u16(&mut blk, REG_V3_OTG_VSYNC, 5);

        let mut sc = decode_scaler(ChipFamily::V3, 0xF610, &blk).unwrap();
        assert!(!sc.dual_pixel);
        assert_eq!(sc.effective_out_width(), 1280);

        sc.apply_v3_path_flags(0x02);
        assert!(sc.dual_pixel);
        assert_eq!(sc.v3_path_flags_f06c, Some(0x02));
        assert_eq!(sc.effective_out_width(), 2560);

        // Single-pixel modes (0x06 standard, 0x04 4K halved-in only, 0x05/0x07 bypass) clear dual_pixel.
        for f06c in [0x06u8, 0x04, 0x05, 0x07] {
            sc.apply_v3_path_flags(f06c);
            assert!(
                !sc.dual_pixel,
                "expected single-pixel for 0xF06C=0x{f06c:02X}"
            );
            assert_eq!(sc.effective_out_width(), 1280);
        }
    }

    #[test]
    fn decode_v3_path_mode_highres_mjpeg_and_json_compat() {
        let cases = [
            (
                0x01u8,
                V3PathMode::SlowDoubleBuffer,
                "slow-double-buffer",
                false,
                false,
                false,
            ),
            (
                0x02,
                V3PathMode::ScalerSingleBuffer,
                "scaler-single-buffer",
                false,
                false,
                false,
            ),
            (
                0x04,
                V3PathMode::DirectMjpeg2x1m,
                "direct-mjpeg-2x1m",
                true,
                false,
                true,
            ),
            (
                0x08,
                V3PathMode::DirectMjpeg1x2m,
                "direct-mjpeg-1x2m",
                true,
                true,
                false,
            ),
            (
                0x10,
                V3PathMode::Nv12DualPlane,
                "nv12-dual-plane",
                false,
                false,
                false,
            ),
            (0x20, V3PathMode::Bypass, "bypass", false, false, false),
            (
                0x28,
                V3PathMode::Direct4kMjpeg1x2m,
                "direct-4k-mjpeg-1x2m",
                true,
                true,
                false,
            ),
            (
                0x44,
                V3PathMode::ScaledMjpeg2x1m,
                "scaled-mjpeg-2x1m",
                true,
                false,
                true,
            ),
            (
                0x48,
                V3PathMode::ScaledMjpeg1x2m,
                "scaled-mjpeg-1x2m",
                true,
                true,
                false,
            ),
            (0xFF, V3PathMode::Other(0xFF), "other", false, false, false),
        ];

        for (raw, expected, label, ring, single_2m, dual_1m) in cases {
            let mode = decode_v3_path_mode(raw);
            assert_eq!(mode, expected);
            assert_eq!(mode.to_reg(), raw);
            assert_eq!(mode.as_str(), label);
            assert_eq!(mode.uses_mjpeg_ring(), ring);
            assert_eq!(mode.is_single_2m_ring(), single_2m);
            assert_eq!(mode.is_dual_1m_ring(), dual_1m);
        }

        // Live MS2131S 4K60/4K30 direct MJPEG (0x28), 1080p120/240/1440p144 (0x44),
        // and 1440p60 / DCI-4K60 half-width dual-pixel MJPEG (0x48).
        let mut xdata = vec![0u8; 0x10000];
        let put_u16 = |buf: &mut [u8], addr: u16, v: u16| {
            let off = usize::from(addr);
            buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
        };
        put_u16(&mut xdata, REG_V3_SCALER_IN_W, 1920);
        put_u16(&mut xdata, REG_V3_SCALER_IN_H, 2160);
        put_u16(&mut xdata, REG_V3_S1_OUT_W, 1920);
        put_u16(&mut xdata, REG_V3_S1_OUT_H, 2160);
        xdata[usize::from(REG_V3_CAP_MODE)] = 0x01;
        put_u16(&mut xdata, REG_V3_SCALE_WIN_W, 1920);
        put_u16(&mut xdata, REG_V3_S2_OUT_W, 2048);
        put_u16(&mut xdata, REG_V3_SCALE_WIN_H, 2160);
        put_u16(&mut xdata, REG_V3_S2_OUT_H, 2160);
        xdata[usize::from(REG_V3_S2_H_CTRL)] = 0x80;
        xdata[usize::from(REG_V3_S2_V_CTRL)] = 0x82;
        xdata[usize::from(REG_V3_OUT_FMT_0)] = 0x12;
        xdata[usize::from(REG_V3_OUT_FMT_1)] = 0x01;
        put_u16(&mut xdata, REG_V3_OTG_HTOTAL, 2180);
        put_u16(&mut xdata, REG_V3_OTG_VTOTAL, 2250);
        xdata[usize::from(REG_V3_PATH_FLAGS)] = 0x00;
        xdata[usize::from(XRAM_V3_PATH_MODE)] = 0x48;

        let dci = decode_scaler(ChipFamily::V3, 0x0000, &xdata).unwrap();
        assert_eq!(dci.v3_path_mode, Some(V3PathMode::ScaledMjpeg1x2m));
        assert!(dci.dual_pixel);
        assert_eq!(dci.effective_out_width(), 4096);

        let mut sc = decode_scaler(ChipFamily::V3, 0xF610, &xdata[0xF610..0xF640]).unwrap();
        assert_eq!(sc.v3_path_mode, None);
        let json_without_path_mode = serde_json::to_value(sc).unwrap();
        assert!(json_without_path_mode.get("v3_path_mode").is_none());

        sc.apply_v3_path_mode(0x28);
        sc.apply_v3_path_flags(0x07);
        assert_eq!(sc.v3_path_mode, Some(V3PathMode::Direct4kMjpeg1x2m));
        assert!(!sc.dual_pixel);
        sc.apply_v3_path_flags(0x05);
        assert!(!sc.dual_pixel);
        let json_28 = serde_json::to_value(sc).unwrap();
        assert_eq!(json_28["v3_path_mode"], "direct_4k_mjpeg_1x2m");

        sc.apply_v3_path_mode(0x44);
        sc.apply_v3_path_flags(0x04);
        assert_eq!(sc.v3_path_mode, Some(V3PathMode::ScaledMjpeg2x1m));
        assert!(!sc.dual_pixel);
        let json_44 = serde_json::to_value(sc).unwrap();
        assert_eq!(json_44["v3_path_mode"], "scaled_mjpeg_2x1m");

        sc.apply_v3_path_mode(0x48);
        sc.apply_v3_path_flags(0x04);
        assert_eq!(sc.v3_path_mode, Some(V3PathMode::ScaledMjpeg1x2m));
        assert!(!sc.dual_pixel);
        let json_48 = serde_json::to_value(sc).unwrap();
        assert_eq!(json_48["v3_path_mode"], "scaled_mjpeg_1x2m");

        let roundtrip: ScalerStatus = serde_json::from_value(json_without_path_mode).unwrap();
        assert_eq!(roundtrip.v3_path_mode, None);
    }
}
