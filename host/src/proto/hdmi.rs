// SPDX-License-Identifier: GPL-2.0-only

//! HDMI RX timing, clock, sync polarity, AVI/GCP/VSI/DRM InfoFrame, and HDCP decoders.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::proto::regs::{
    RX_CLKMON_VAL, RX_HDCP_STS, RX_LINK_STS, RX_MUTE_CH01, RX_MUTE_CH2, RX_PKT_AVI_DATA,
    RX_PKT_AVI_HDR, RX_PKT_DRM_LEN, RX_PKT_GCP, RX_PKT_STS, RX_PKT_VSI0, RX_TIM_HACT_BLK,
    RX_TIM_HACT_RAW, RX_TIM_HFP_RAW, RX_TIM_HFP_SYNC, RX_TIM_HPER, RX_TIM_HTOT, RX_TIM_STS,
    RX_TIM_VACT, RX_TIM_VACT_BLK, RX_TIM_VBACK, RX_TIM_VCNT, RX_TIM_VSC, RX_TIM_VSYNC, RX_TIM_VTOT,
    SRC_DETECT_BIT,
};

pub const DRM_INFOFRAME_TYPE: u8 = 0x87;
pub const DRM_INFOFRAME_VER: u8 = 0x01;
pub const DRM_INFOFRAME_LEN: u8 = 0x1A;

pub const MD_STS_SYNC_VALID: u32 = 0x1107;
pub const MD_STS_ILACE_BIT: u32 = 0x0008;
pub const HDMI_XTAL_HZ: u64 = 24_000_000;
pub const MDT_HT_CLK_HZ: u64 = 16 * HDMI_XTAL_HZ;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HdmiRxRegs {
    pub src_detect: Option<u8>,
    pub ckm_result: u32,
    pub vm_cfg_ch_0_1: u32,
    pub vm_cfg_ch_2: u32,
    pub hdmi_sts: u32,
    pub hdcp_sts: u32,
    pub md_ht0: u32,
    pub md_ht1: u32,
    pub md_vsc: u32,
    pub md_vtc: u32,
    pub md_val: u32,
    pub md_vtl: u32,
    pub md_sts: u32,
    pub md_htiming1: u32,
    pub md_htiming2: u32,
    pub md_vtiming1: u32,
    pub md_vtiming2: u32,
    pub md_vtiming3: u32,
    pub md_htiming1_ll: u32,
    pub md_htiming2_ll: u32,
    pub pdec_sts: u32,
    pub pdec_vsi_payload0: u32,
    pub pdec_gcp_avmute: u32,
    pub pdec_avi_hb: u32,
    pub pdec_avi_pb: u32,
}

impl HdmiRxRegs {
    /// Extract HDMI RX registers from an XDATA slice covering at least `0xE09C..0xE3A8`.
    pub fn from_xdata_slice(base_addr: u16, data: &[u8], src_detect: Option<u8>) -> Option<Self> {
        let read_u32 = |addr: u16| -> Option<u32> {
            let off = usize::from(addr.checked_sub(base_addr)?);
            let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
            Some(u32::from_le_bytes(bytes))
        };

        Some(Self {
            src_detect,
            ckm_result: read_u32(RX_CLKMON_VAL)?,
            vm_cfg_ch_0_1: read_u32(RX_MUTE_CH01)?,
            vm_cfg_ch_2: read_u32(RX_MUTE_CH2)?,
            hdmi_sts: read_u32(RX_LINK_STS)?,
            hdcp_sts: read_u32(RX_HDCP_STS)?,
            md_ht0: read_u32(RX_TIM_HPER)?,
            md_ht1: read_u32(RX_TIM_HTOT)?,
            md_vsc: read_u32(RX_TIM_VSC)?,
            md_vtc: read_u32(RX_TIM_VCNT)?,
            md_val: read_u32(RX_TIM_VACT)?,
            md_vtl: read_u32(RX_TIM_VTOT)?,
            md_sts: read_u32(RX_TIM_STS)?,
            md_htiming1: read_u32(RX_TIM_HACT_RAW)?,
            md_htiming2: read_u32(RX_TIM_HFP_RAW)?,
            md_vtiming1: read_u32(RX_TIM_VACT_BLK)?,
            md_vtiming2: read_u32(RX_TIM_VSYNC)?,
            md_vtiming3: read_u32(RX_TIM_VBACK)?,
            md_htiming1_ll: read_u32(RX_TIM_HACT_BLK)?,
            md_htiming2_ll: read_u32(RX_TIM_HFP_SYNC)?,
            pdec_sts: read_u32(RX_PKT_STS)?,
            pdec_vsi_payload0: read_u32(RX_PKT_VSI0)?,
            pdec_gcp_avmute: read_u32(RX_PKT_GCP)?,
            pdec_avi_hb: read_u32(RX_PKT_AVI_HDR)?,
            pdec_avi_pb: read_u32(RX_PKT_AVI_DATA)?,
        })
    }

    /// Deep color depth in bits per channel (`HDMI_STS[31:28]` gated by `PDEC_GCP_AVMUTE[7:4]`).
    pub const fn color_depth_bpc(&self) -> u8 {
        let gcp_cd = ((self.pdec_gcp_avmute >> 4) & 0x0F) as u8;
        if gcp_cd == 0 {
            return 8;
        }
        match (self.hdmi_sts >> 28) as u8 {
            5 => 10,
            6 => 12,
            7 => 16,
            _ => 8,
        }
    }

    /// Effective TMDS-to-pixel clock bits per channel (`8` for DVI or YCbCr 4:2:2,
    /// where TMDS clock stays 1x even for 10/12 bpc deep color).
    pub const fn tmds_clock_bpc(&self) -> u8 {
        let dvi_mode = ((self.pdec_sts >> 28) & 1) != 0;
        let avi_y = ((self.pdec_avi_pb >> 5) & 0x03) as u8;
        if dvi_mode || avi_y == 1 {
            8
        } else {
            self.color_depth_bpc()
        }
    }

    /// Torn-read coherence check across redundant HDMI RX timing registers.
    ///
    /// In deep-color RGB/4:4:4/4:2:0 modes (`> 8 bpc`), `MD_HTIMING1` (`0xE184`) runs on the TMDS
    /// clock while `MD_HTIMING1_LL` (`0xE198`) runs on the divided pixel clock, so `h_act_1` scales
    /// by `bpc / 8` (`*5/4` at 10 bpc, `*3/2` at 12 bpc, `*2` at 16 bpc) within `+-2` pixels to
    /// allow for fractional TMDS clock rounding (e.g. `2400..2401` for `1920 @ 10 bpc`). In DVI or
    /// YCbCr 4:2:2, the TMDS clock stays 1x.
    pub const fn timing_is_coherent(&self) -> bool {
        let h_act_1 = (self.md_htiming1 & 0xFFFF) as u16;
        let h_blk_1 = (self.md_htiming1 >> 16) as u16;
        let h_act_ll = (self.md_htiming1_ll & 0xFFFF) as u16;
        let h_fp = (self.md_htiming2 & 0xFFFF) as u16;
        let h_sync = (self.md_htiming2 >> 16) as u16;
        let h_tot_1 = (self.md_ht1 >> 16) as u16;

        let v_act_1 = (self.md_vtiming1 & 0xFFFF) as u16;
        let v_blk_1 = (self.md_vtiming1 >> 16) as u16;
        let v_act_val = (self.md_val & 0xFFFF) as u16;
        let v_tot_vtl = (self.md_vtl & 0xFFFF) as u16;

        let h_act_coherent = match self.tmds_clock_bpc() {
            10 => {
                let expected = ((h_act_ll as u32) * 5 + 2) / 4;
                (h_act_ll > 0 || h_act_1 == 0) && (h_act_1 as u32).abs_diff(expected) <= 2
            }
            12 => {
                let expected = ((h_act_ll as u32) * 3).div_ceil(2);
                (h_act_ll > 0 || h_act_1 == 0) && (h_act_1 as u32).abs_diff(expected) <= 2
            }
            16 => {
                let expected = (h_act_ll as u32) * 2;
                (h_act_ll > 0 || h_act_1 == 0) && (h_act_1 as u32).abs_diff(expected) <= 2
            }
            _ => h_act_1 == h_act_ll,
        };

        h_act_coherent
            && v_act_1 == v_act_val
            && h_tot_1 == h_act_1.saturating_add(h_blk_1)
            && v_tot_vtl == v_act_1.saturating_add(v_blk_1)
            && h_blk_1 >= h_fp.saturating_add(h_sync)
    }
}

/// AVI InfoFrame color space (`Y1:Y0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdmiColorSpace {
    Rgb,
    YCbCr422,
    YCbCr444,
    YCbCr420,
}

impl HdmiColorSpace {
    pub const fn from_avi_y(y: u8) -> Self {
        match y & 0x03 {
            0 => Self::Rgb,
            1 => Self::YCbCr422,
            2 => Self::YCbCr444,
            _ => Self::YCbCr420,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::YCbCr422 => "YCbCr 4:2:2",
            Self::YCbCr444 => "YCbCr 4:4:4",
            Self::YCbCr420 => "YCbCr 4:2:0",
        }
    }
}

/// Canonical CTA-861 AVI InfoFrame colorimetry name (`C[1:0]` + `EC[2:0]` encoded `0..=10`).
pub const fn avi_colorimetry_name(code: u8) -> &'static str {
    match code {
        0 => "none",
        1 => "BT.601",
        2 => "BT.709",
        3 => "xvYCC601",
        4 => "xvYCC709",
        5 => "sYCC601",
        6 => "opYCC601",
        7 => "opRGB",
        8 => "BT.2020cYCC",
        9 => "BT.2020",
        10 => "extended",
        _ => "unknown",
    }
}

/// CTA-861 AVI InfoFrame RGB quantization range (`PB3[3:2]`, `Q`).
pub const fn avi_rgb_quantization_name(q: u8) -> &'static str {
    match q & 0x03 {
        0 => "Default",
        1 => "Limited",
        2 => "Full",
        _ => "Reserved",
    }
}

/// CTA-861 AVI InfoFrame YCbCr quantization range (`PB5[7:6]`, `YQ`).
pub const fn avi_ycc_quantization_name(yq: u8) -> &'static str {
    match yq & 0x03 {
        0 => "Limited",
        1 => "Full",
        _ => "Reserved",
    }
}

/// Effective AVI InfoFrame quantization range for the active color space.
pub const fn avi_quantization_name(cs: HdmiColorSpace, q: u8, yq: u8) -> &'static str {
    match cs {
        HdmiColorSpace::Rgb => avi_rgb_quantization_name(q),
        HdmiColorSpace::YCbCr422 | HdmiColorSpace::YCbCr444 | HdmiColorSpace::YCbCr420 => {
            avi_ycc_quantization_name(yq)
        }
    }
}

/// CTA-861 AVI InfoFrame coded frame aspect ratio (`PB2[5:4]`, `M`).
pub const fn avi_aspect_ratio_name(ar: u8) -> &'static str {
    match ar & 0x03 {
        0 => "No Data",
        1 => "4:3",
        2 => "16:9",
        _ => "Future",
    }
}

/// CTA-861 AVI InfoFrame scan info (`PB1[1:0]`, `S`).
pub const fn avi_scan_info_name(scan: u8) -> &'static str {
    match scan & 0x03 {
        0 => "No Data",
        1 => "Overscan",
        2 => "Underscan",
        _ => "Reserved",
    }
}

/// CTA-861 AVI InfoFrame IT content type (`ITC=1` -> `CN[1:0] + 1`).
pub const fn avi_it_content_name(itc: u8) -> Option<&'static str> {
    match itc {
        1 => Some("Graphics"),
        2 => Some("Photo"),
        3 => Some("Cinema"),
        4 => Some("Game"),
        _ => None,
    }
}

/// HDMI 1.4b Vendor-Specific InfoFrame extended 4K VIC name.
pub const fn vsi_hdmi_vic_name(hdmi_vic: u8) -> Option<&'static str> {
    match hdmi_vic {
        1 => Some("3840x2160@30Hz"),
        2 => Some("3840x2160@25Hz"),
        3 => Some("3840x2160@24Hz"),
        4 => Some("4096x2160@24Hz"),
        _ => None,
    }
}

/// HDMI 1.4b Vendor-Specific InfoFrame 3D structure name.
pub const fn vsi_structure_3d_name(structure_3d: u8) -> Option<&'static str> {
    match structure_3d {
        0 => Some("Frame Packing"),
        1 => Some("Field Alternative"),
        2 => Some("Line Alternative"),
        3 => Some("Side-by-Side (Full)"),
        4 => Some("L+Depth"),
        5 => Some("L+Depth+GFX"),
        6 => Some("Top-and-Bottom"),
        8 => Some("Side-by-Side (Half)"),
        _ => None,
    }
}

/// Compute effective HDMI pixel clock in Hz from raw TMDS character clock, deep-color depth,
/// YCbCr 4:2:0 half-clocking, and AVI pixel repetition.
pub const fn compute_pixel_clock_hz(
    tmds_clock_hz: u32,
    color_depth_bpc: u8,
    yuv420: bool,
    pixel_repetition: u8,
) -> u32 {
    if tmds_clock_hz == 0 {
        return 0;
    }
    let bpc = if color_depth_bpc >= 8 {
        color_depth_bpc as u64
    } else {
        8
    };
    let mut pclk = (tmds_clock_hz as u64) * 8 / bpc;
    if yuv420 {
        pclk *= 2;
    } else if pixel_repetition > 0 {
        pclk /= (pixel_repetition as u64) + 1;
    }
    pclk as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AviInfoFrame {
    pub vic: u8,
    pub pixel_repetition: u8,
    pub scan_info: u8,
    pub color_space: HdmiColorSpace,
    pub aspect_ratio: u8,
    pub colorimetry: u8,
    pub rgb_quantization: u8,
    pub ycc_quantization: u8,
    pub it_content: u8,
}

impl AviInfoFrame {
    pub const fn colorimetry_name(&self) -> &'static str {
        avi_colorimetry_name(self.colorimetry)
    }

    pub const fn rgb_quantization_name(&self) -> &'static str {
        avi_rgb_quantization_name(self.rgb_quantization)
    }

    pub const fn ycc_quantization_name(&self) -> &'static str {
        avi_ycc_quantization_name(self.ycc_quantization)
    }

    pub const fn quantization_name(&self) -> &'static str {
        avi_quantization_name(
            self.color_space,
            self.rgb_quantization,
            self.ycc_quantization,
        )
    }

    pub const fn aspect_ratio_name(&self) -> &'static str {
        avi_aspect_ratio_name(self.aspect_ratio)
    }

    pub const fn scan_info_name(&self) -> &'static str {
        avi_scan_info_name(self.scan_info)
    }

    pub const fn it_content_name(&self) -> Option<&'static str> {
        avi_it_content_name(self.it_content)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VsiVideoFormat {
    None,
    Extended4k,
    Stereo3d,
}

/// Decoded VSI fields (`PDEC_VSI_PAYLOAD0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VsiInfo {
    pub video_format: VsiVideoFormat,
    pub hdmi_vic: Option<u8>,
    pub structure_3d: Option<u8>,
}

impl VsiInfo {
    pub const fn hdmi_vic_name(&self) -> Option<&'static str> {
        match self.hdmi_vic {
            Some(v) => vsi_hdmi_vic_name(v),
            None => None,
        }
    }

    pub const fn structure_3d_name(&self) -> Option<&'static str> {
        match self.structure_3d {
            Some(s) => vsi_structure_3d_name(s),
            None => None,
        }
    }
}

/// CTA-861-G Dynamic Range and Mastering (DRM) InfoFrame (`0x87`) EOTF (`PB1[2:0]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrEotf {
    Sdr,
    HdrGamma,
    Pq,
    Hlg,
    Unknown(u8),
}

impl HdrEotf {
    pub const fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::Sdr,
            1 => Self::HdrGamma,
            2 => Self::Pq,
            3 => Self::Hlg,
            other => Self::Unknown(other),
        }
    }

    pub const fn to_raw(self) -> u8 {
        match self {
            Self::Sdr => 0,
            Self::HdrGamma => 1,
            Self::Pq => 2,
            Self::Hlg => 3,
            Self::Unknown(raw) => raw,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sdr => "SDR",
            Self::HdrGamma => "HDR Gamma",
            Self::Pq => "PQ/HDR10",
            Self::Hlg => "HLG",
            Self::Unknown(_) => "Unknown",
        }
    }
}

impl fmt::Display for HdrEotf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Unknown(raw) => write!(f, "Unknown({raw})"),
            known => f.write_str(known.as_str()),
        }
    }
}

/// Decoded CTA-861-G HDR Static Metadata (`DRM InfoFrame 0x87` from `0xE4C0..0xE4DF`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HdrStaticMetadata {
    pub eotf: HdrEotf,
    pub metadata_id: u8,
    pub display_primaries: [(u16, u16); 3],
    pub white_point: (u16, u16),
    pub max_display_mastering_lum: u16,
    pub min_display_mastering_lum: u16,
    pub max_cll: u16,
    pub max_fall: u16,
}

/// Decode a 32-byte `RX_PKT_DRM_HDR` + `RX_PKT_DRM0..6` snapshot (`0xE4C0..0xE4DF`).
///
/// Verifies version `0x01` (`raw[0]`), length `0x1A` (`raw[1]`, 26 payload bytes), and the
/// CTA-861 InfoFrame checksum `(0x87 + 0x01 + 0x1A + sum(raw[4..31])) & 0xFF == 0`.
pub fn decode_drm_infoframe(raw: &[u8; RX_PKT_DRM_LEN]) -> Option<HdrStaticMetadata> {
    if raw[0] != DRM_INFOFRAME_VER || raw[1] != DRM_INFOFRAME_LEN {
        return None;
    }

    let mut sum = DRM_INFOFRAME_TYPE.wrapping_add(raw[0]).wrapping_add(raw[1]);
    for &b in &raw[4..31] {
        sum = sum.wrapping_add(b);
    }
    if sum != 0 {
        return None;
    }

    let eotf = HdrEotf::from_raw(raw[5] & 0x07);
    let metadata_id = raw[6] & 0x07;
    let display_primaries = [
        (
            u16::from_le_bytes([raw[7], raw[8]]),
            u16::from_le_bytes([raw[9], raw[10]]),
        ),
        (
            u16::from_le_bytes([raw[11], raw[12]]),
            u16::from_le_bytes([raw[13], raw[14]]),
        ),
        (
            u16::from_le_bytes([raw[15], raw[16]]),
            u16::from_le_bytes([raw[17], raw[18]]),
        ),
    ];
    let white_point = (
        u16::from_le_bytes([raw[19], raw[20]]),
        u16::from_le_bytes([raw[21], raw[22]]),
    );
    let max_display_mastering_lum = u16::from_le_bytes([raw[23], raw[24]]);
    let min_display_mastering_lum = u16::from_le_bytes([raw[25], raw[26]]);
    let max_cll = u16::from_le_bytes([raw[27], raw[28]]);
    let max_fall = u16::from_le_bytes([raw[29], raw[30]]);

    Some(HdrStaticMetadata {
        eotf,
        metadata_id,
        display_primaries,
        white_point,
        max_display_mastering_lum,
        min_display_mastering_lum,
        max_cll,
        max_fall,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HdmiTiming {
    pub h_active: u16,
    pub h_blank: u16,
    pub h_total: u16,
    pub h_front_porch: u16,
    pub h_sync: u16,
    pub h_back_porch: u16,
    pub v_active: u16,
    pub v_blank: u16,
    pub v_total: u16,
    pub v_front_porch: u16,
    pub v_sync: u16,
    pub v_back_porch: u16,
    pub interlaced: bool,
    pub yuv420_doubled: bool,
    pub pixel_repetition: u8,
    pub h_freq_hz: u32,
    pub v_freq_mhz: u32,
    pub coherent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HdmiRxStatus {
    pub source_detected: Option<bool>,
    pub tmds_clock_stable: bool,
    pub tmds_clock_hz: u32,
    pub tmds_clock_10khz: u16,
    #[serde(default)]
    pub pixel_clock_hz: u32,
    pub timing_locked: bool,
    pub dvi_mode: bool,
    pub hdcp_active: bool,
    pub av_mute: bool,
    pub color_depth_bpc: u8,
    pub hsync_positive: bool,
    pub vsync_positive: bool,
    pub md_sts: u32,
    pub timing: Option<HdmiTiming>,
    pub avi: AviInfoFrame,
    pub vsi: VsiInfo,
}

pub fn decode_hdmi_rx(regs: &HdmiRxRegs) -> HdmiRxStatus {
    let source_detected = regs.src_detect.map(|v| (v & SRC_DETECT_BIT) != 0);

    let tmds_clock_stable = ((regs.ckm_result >> 17) & 1) != 0;
    let ckm_count = u64::from(regs.ckm_result & 0xFFFF);
    let (tmds_clock_hz, tmds_clock_10khz) = if tmds_clock_stable {
        (
            (ckm_count * HDMI_XTAL_HZ / 4095) as u32,
            (ckm_count * 2400 / 4095) as u16,
        )
    } else {
        (0, 0)
    };

    let timing_locked = (regs.md_sts & MD_STS_SYNC_VALID) == MD_STS_SYNC_VALID;
    let interlaced = (regs.md_sts & MD_STS_ILACE_BIT) != 0;
    let dvi_mode = ((regs.pdec_sts >> 28) & 1) != 0;
    let hdcp_active = ((regs.hdcp_sts >> 9) & 1) != 0;
    let av_mute = (regs.pdec_gcp_avmute & 0x02) != 0;

    // Deep color depth: HDMI_STS[31:28] (4->8, 5->10, 6->12, 7->16), cleared to 8 bpc
    // when GCP carries no color depth (matches hdmi_rx_controller_get_input_config).
    let color_depth_bpc = regs.color_depth_bpc();

    let hsync_positive = ((regs.hdmi_sts >> 8) & 1) != 0;
    let vsync_positive = ((regs.hdmi_sts >> 9) & 1) != 0;

    let avi = decode_avi(regs.pdec_avi_hb, regs.pdec_avi_pb);
    let vsi = decode_vsi(regs.pdec_vsi_payload0);

    // 4:2:0 horizontal doubling: AVI color space Y==3 (or VM_CFG_CH_0_1 bit 15 without CH_2 bit 15).
    // DVI mode carries no AVI/GCP metadata, so ignore AVI-only YCbCr 4:2:0 and pixel repetition.
    let vm_420 = ((regs.vm_cfg_ch_0_1 & 0x8000) != 0) && ((regs.vm_cfg_ch_2 & 0x8000) == 0);
    let yuv420_doubled = (!dvi_mode && avi.color_space == HdmiColorSpace::YCbCr420) || vm_420;
    let h_mul: u16 = if yuv420_doubled { 2 } else { 1 };
    let effective_pr = if dvi_mode { 0 } else { avi.pixel_repetition };
    let pr_div: u16 = if !yuv420_doubled && effective_pr > 0 {
        u16::from(effective_pr) + 1
    } else {
        1
    };

    let timing = if timing_locked {
        // Use pixel-clock Link-Layer horizontal timing (0xE198/0xE19C) when present;
        // raw MD_HTIMING1/2 (0xE184/0xE188) run on the TMDS clock and are scaled by
        // color_depth/8 in deep-color modes. Fall back to 0xE184/0xE188 if 0xE198 == 0
        // (legacy synthetic fixtures).
        let (htiming1, htiming2) = if regs.md_htiming1_ll != 0 {
            (regs.md_htiming1_ll, regs.md_htiming2_ll)
        } else {
            (regs.md_htiming1, regs.md_htiming2)
        };
        let raw_h_active = (htiming1 & 0xFFFF) as u16;
        let raw_h_blank = (htiming1 >> 16) as u16;
        let raw_h_fp = (htiming2 & 0xFFFF) as u16;
        let raw_h_sync = (htiming2 >> 16) as u16;
        let raw_h_bp = raw_h_blank
            .saturating_sub(raw_h_fp)
            .saturating_sub(raw_h_sync);

        let raw_v_active = (regs.md_vtiming1 & 0xFFFF) as u16;
        let raw_v_blank = (regs.md_vtiming1 >> 16) as u16;
        let v_fp = (regs.md_vtiming2 & 0xFFFF) as u16;
        let v_sync = (regs.md_vtiming2 >> 16) as u16;
        let v_bp = (regs.md_vtiming3 & 0xFFFF) as u16;

        let raw_v_total = (regs.md_vtl & 0xFFFF) as u16;
        let v_total = if interlaced {
            if raw_v_total == 625 {
                1250
            } else if (raw_v_total & 1) != 0 {
                raw_v_total.saturating_mul(2).saturating_sub(1)
            } else {
                raw_v_total.saturating_mul(2).saturating_add(1)
            }
        } else if raw_v_total > 0 {
            raw_v_total
        } else {
            raw_v_active.saturating_add(raw_v_blank)
        };
        let v_active = if interlaced {
            raw_v_active.saturating_mul(2)
        } else {
            raw_v_active
        };

        let ht0_div = regs.md_ht0 >> 16;
        let h_freq_hz = if ht0_div > 0 {
            (MDT_HT_CLK_HZ / u64::from(ht0_div)) as u32
        } else {
            0
        };

        let vtc = regs.md_vtc & 0x00FF_FFFF;
        let v_freq_mhz = if vtc > 0 {
            (HDMI_XTAL_HZ * 1000 / u64::from(vtc)) as u32
        } else if v_total > 0 && h_freq_hz > 0 {
            let base = u64::from(h_freq_hz) * 1000 / u64::from(v_total);
            (if interlaced { base * 2 } else { base }) as u32
        } else {
            0
        };

        let raw_h_total = raw_h_active.saturating_add(raw_h_blank);
        let scale_h = |v: u16| -> u16 { v.saturating_mul(h_mul) / pr_div };

        Some(HdmiTiming {
            h_active: scale_h(raw_h_active),
            h_blank: scale_h(raw_h_blank),
            h_total: scale_h(raw_h_total),
            h_front_porch: scale_h(raw_h_fp),
            h_sync: scale_h(raw_h_sync),
            h_back_porch: scale_h(raw_h_bp),
            v_active,
            v_blank: raw_v_blank,
            v_total,
            v_front_porch: v_fp,
            v_sync,
            v_back_porch: v_bp,
            interlaced,
            yuv420_doubled,
            pixel_repetition: effective_pr,
            h_freq_hz,
            v_freq_mhz,
            coherent: regs.timing_is_coherent(),
        })
    } else {
        None
    };

    let pixel_clock_hz = compute_pixel_clock_hz(
        tmds_clock_hz,
        regs.tmds_clock_bpc(),
        yuv420_doubled,
        effective_pr,
    );

    HdmiRxStatus {
        source_detected,
        tmds_clock_stable,
        tmds_clock_hz,
        tmds_clock_10khz,
        pixel_clock_hz,
        timing_locked,
        dvi_mode,
        hdcp_active,
        av_mute,
        color_depth_bpc,
        hsync_positive,
        vsync_positive,
        md_sts: regs.md_sts,
        timing,
        avi,
        vsi,
    }
}

fn decode_avi(hb: u32, pb: u32) -> AviInfoFrame {
    let vic = ((pb >> 24) & 0x7F) as u8;
    let pixel_repetition = ((hb >> 24) & 0x0F) as u8;
    let scan_info = (pb & 0x03) as u8;
    let color_space = HdmiColorSpace::from_avi_y(((pb >> 5) & 0x03) as u8);
    let aspect_ratio = ((pb >> 12) & 0x03) as u8;
    let c = ((pb >> 14) & 0x03) as u8;
    let colorimetry = match c {
        1 => 1,
        2 => 2,
        3 => (((pb >> 20) & 0x07) as u8) + 3,
        _ => 0,
    };
    let rgb_quantization = ((pb >> 18) & 0x03) as u8;
    let ycc_quantization = ((hb >> 30) & 0x03) as u8;
    let it_content = if (pb & 0x0080_0000) != 0 {
        (((hb >> 28) & 0x03) as u8) + 1
    } else {
        0
    };

    AviInfoFrame {
        vic,
        pixel_repetition,
        scan_info,
        color_space,
        aspect_ratio,
        colorimetry,
        rgb_quantization,
        ycc_quantization,
        it_content,
    }
}

fn decode_vsi(payload0: u32) -> VsiInfo {
    let vfmt = ((payload0 >> 5) & 0x07) as u8;
    match vfmt {
        1 => VsiInfo {
            video_format: VsiVideoFormat::Extended4k,
            hdmi_vic: Some(((payload0 >> 8) & 0xFF) as u8),
            structure_3d: None,
        },
        2 => VsiInfo {
            video_format: VsiVideoFormat::Stereo3d,
            hdmi_vic: None,
            structure_3d: Some(((payload0 >> 20) & 0x0F) as u8),
        },
        _ => VsiInfo {
            video_format: VsiVideoFormat::None,
            hdmi_vic: None,
            structure_3d: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::regs::REG_SRC_DETECT;

    #[test]
    fn decode_synthetic_1080p60_and_420_doubling() {
        let regs = HdmiRxRegs {
            src_detect: Some(0x01),
            ckm_result: 0x0003_6301,
            vm_cfg_ch_0_1: 0,
            vm_cfg_ch_2: 0,
            hdmi_sts: 0x0F00_4740,
            hdcp_sts: 0,
            md_ht0: 0x1680_0000,
            md_ht1: (2200u32 << 16),
            md_vsc: 0,
            md_vtc: 400_000,
            md_val: 1080,
            md_vtl: 1125,
            md_sts: 0x0000_7F07,
            md_htiming1: (280u32 << 16) | 1920,
            md_htiming2: (44u32 << 16) | 88,
            md_vtiming1: (45u32 << 16) | 1080,
            md_vtiming2: (5u32 << 16) | 4,
            md_vtiming3: 36,
            md_htiming1_ll: (280u32 << 16) | 1920,
            md_htiming2_ll: (44u32 << 16) | 88,
            pdec_sts: 0,
            pdec_vsi_payload0: 0,
            pdec_gcp_avmute: 0,
            pdec_avi_hb: 0x00E5_0D02,
            pdec_avi_pb: 0x1000_6812,
        };

        let status = decode_hdmi_rx(&regs);
        assert!(status.timing_locked);
        assert_eq!(status.source_detected, Some(true));
        assert!(!status.dvi_mode);
        assert_eq!(status.avi.vic, 16);
        assert_eq!(status.color_depth_bpc, 8);
        assert!(status.hsync_positive);
        assert!(status.vsync_positive);
        let t = status.timing.unwrap();
        assert_eq!(t.h_active, 1920);
        assert_eq!(t.v_active, 1080);
        assert_eq!(t.h_total, 2200);
        assert_eq!(t.v_total, 1125);
        assert_eq!(t.v_freq_mhz, 60_000);
        assert!(t.coherent);

        let mut regs_420 = regs;
        regs_420.pdec_avi_pb = (3u32 << 5) | (97u32 << 24);
        let st_420 = decode_hdmi_rx(&regs_420);
        let t420 = st_420.timing.unwrap();
        assert!(t420.yuv420_doubled);
        assert_eq!(t420.h_active, 3840);
        assert_eq!(t420.h_total, 4400);
    }

    #[test]
    fn decode_synthetic_xdata_slice_1080p60() {
        let mut data = vec![0u8; 0x10000];
        let put_u32 = |buf: &mut [u8], addr: u16, val: u32| {
            let off = usize::from(addr);
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        };
        data[usize::from(REG_SRC_DETECT)] = SRC_DETECT_BIT;
        put_u32(&mut data, RX_CLKMON_VAL, 0x0003_6301);
        put_u32(&mut data, RX_LINK_STS, 0x0F00_4740);
        put_u32(&mut data, RX_TIM_HPER, 0x1680_0000);
        put_u32(&mut data, RX_TIM_HTOT, 2200u32 << 16);
        put_u32(&mut data, RX_TIM_VCNT, 400_000);
        put_u32(&mut data, RX_TIM_VACT, 1080);
        put_u32(&mut data, RX_TIM_VTOT, 1125);
        put_u32(&mut data, RX_TIM_STS, 0x0000_7F07);
        put_u32(&mut data, RX_TIM_HACT_RAW, (280u32 << 16) | 1920);
        put_u32(&mut data, RX_TIM_HFP_RAW, (44u32 << 16) | 88);
        put_u32(&mut data, RX_TIM_VACT_BLK, (45u32 << 16) | 1080);
        put_u32(&mut data, RX_TIM_VSYNC, (5u32 << 16) | 4);
        put_u32(&mut data, RX_TIM_VBACK, 36);
        put_u32(&mut data, RX_TIM_HACT_BLK, (280u32 << 16) | 1920);
        put_u32(&mut data, RX_TIM_HFP_SYNC, (44u32 << 16) | 88);
        put_u32(&mut data, RX_PKT_AVI_HDR, 0x00E5_0D02);
        put_u32(&mut data, RX_PKT_AVI_DATA, 0x1000_6812);

        let regs = HdmiRxRegs::from_xdata_slice(0, &data, Some(data[usize::from(REG_SRC_DETECT)]))
            .unwrap();
        let st = decode_hdmi_rx(&regs);
        assert_eq!(st.source_detected, Some(true));
        assert!(st.timing_locked);
        assert!(st.tmds_clock_stable);
        assert!((148_000_000..=149_000_000).contains(&st.tmds_clock_hz));
        assert_eq!(st.avi.vic, 16);
        let t = st.timing.unwrap();
        assert_eq!(t.h_active, 1920);
        assert_eq!(t.v_active, 1080);
        assert_eq!(t.h_total, 2200);
        assert_eq!(t.v_total, 1125);
        assert!((59_900..=60_100).contains(&t.v_freq_mhz));
        assert!(t.coherent);
    }

    #[test]
    fn decode_pixel_repetition_480i_and_240p() {
        // CEA-861 VIC 6: 720(1440)x480i @ 60 Hz with PR=1 (2x pixel repetition).
        let regs_480i = HdmiRxRegs {
            src_detect: Some(0x01),
            ckm_result: 0x0002_1200, // ~27 MHz TMDS stable
            vm_cfg_ch_0_1: 0,
            vm_cfg_ch_2: 0,
            hdmi_sts: 0x0000_4000,
            hdcp_sts: 0,
            md_ht0: 24_400u32 << 16,
            md_ht1: 1716u32 << 16,
            md_vsc: 0,
            md_vtc: 400_400,
            md_val: 240,
            md_vtl: 263,
            md_sts: MD_STS_SYNC_VALID | MD_STS_ILACE_BIT,
            md_htiming1: (276u32 << 16) | 1440,
            md_htiming2: (124u32 << 16) | 38,
            md_vtiming1: (23u32 << 16) | 240,
            md_vtiming2: (3u32 << 16) | 4,
            md_vtiming3: 15,
            md_htiming1_ll: (276u32 << 16) | 1440,
            md_htiming2_ll: (124u32 << 16) | 38,
            pdec_sts: 0,
            pdec_vsi_payload0: 0,
            pdec_gcp_avmute: 0,
            pdec_avi_hb: 1u32 << 24, // PR = 1
            pdec_avi_pb: 6u32 << 24, // VIC = 6, RGB
        };

        let st_480i = decode_hdmi_rx(&regs_480i);
        assert_eq!(st_480i.avi.pixel_repetition, 1);
        let t_480i = st_480i.timing.expect("locked 480i timing");
        assert!(t_480i.interlaced);
        assert!(!t_480i.yuv420_doubled);
        assert_eq!(t_480i.pixel_repetition, 1);
        assert_eq!(t_480i.h_active, 720);
        assert_eq!(t_480i.h_blank, 138);
        assert_eq!(t_480i.h_total, 858);
        assert_eq!(t_480i.h_front_porch, 19);
        assert_eq!(t_480i.h_sync, 62);
        assert_eq!(t_480i.h_back_porch, 57);
        assert_eq!(t_480i.v_active, 480);
        assert_eq!(t_480i.v_total, 525);
        assert!(t_480i.coherent);

        // CEA-861 VIC 8: 720(1440)x240p @ 60 Hz with PR=1 (progressive).
        let mut regs_240p = regs_480i;
        regs_240p.md_sts = MD_STS_SYNC_VALID;
        regs_240p.md_vtl = 262;
        regs_240p.md_vtiming1 = (22u32 << 16) | 240;
        regs_240p.pdec_avi_pb = 8u32 << 24; // VIC = 8, RGB

        let st_240p = decode_hdmi_rx(&regs_240p);
        assert_eq!(st_240p.avi.pixel_repetition, 1);
        let t_240p = st_240p.timing.expect("locked 240p timing");
        assert!(!t_240p.interlaced);
        assert!(!t_240p.yuv420_doubled);
        assert_eq!(t_240p.pixel_repetition, 1);
        assert_eq!(t_240p.h_active, 720);
        assert_eq!(t_240p.h_blank, 138);
        assert_eq!(t_240p.h_total, 858);
        assert_eq!(t_240p.h_front_porch, 19);
        assert_eq!(t_240p.h_sync, 62);
        assert_eq!(t_240p.h_back_porch, 57);
        assert_eq!(t_240p.v_active, 240);
        assert_eq!(t_240p.v_total, 262);
        assert!(t_240p.coherent);

        let mut regs_420_pr = regs_240p;
        regs_420_pr.pdec_avi_pb = (3u32 << 5) | (97u32 << 24);
        let t_420_pr = decode_hdmi_rx(&regs_420_pr).timing.unwrap();
        assert!(t_420_pr.yuv420_doubled);
        assert_eq!(t_420_pr.pixel_repetition, 1);
        assert_eq!(t_420_pr.h_active, 2880);
    }

    #[test]
    fn decode_drm_infoframe_silicon_capture_and_full_hdr10_metadata() {
        // Exact MS2130 silicon capture from 0xE4C0..0xE4DF during live HDR10 output:
        // ver=0x01, len=0x1A, checksum=0x5C, eotf=0x02 (PQ/HDR10), metadata_id=0x00 (Type 1).
        let mut raw = [0u8; RX_PKT_DRM_LEN];
        raw[0..16].copy_from_slice(&[
            0x01, 0x1A, 0x00, 0x00, 0x5C, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00,
        ]);

        let hdr = decode_drm_infoframe(&raw).expect("valid silicon HDR10 DRM InfoFrame");
        assert_eq!(hdr.eotf, HdrEotf::Pq);
        assert_eq!(hdr.eotf.to_raw(), 2);
        assert_eq!(hdr.eotf.to_string(), "PQ/HDR10");
        assert_eq!(hdr.metadata_id, 0);
        assert_eq!(hdr.display_primaries, [(0, 0), (0, 0), (0, 0)]);
        assert_eq!(hdr.white_point, (0, 0));
        assert_eq!(hdr.max_display_mastering_lum, 0);
        assert_eq!(hdr.min_display_mastering_lum, 0);
        assert_eq!(hdr.max_cll, 0);
        assert_eq!(hdr.max_fall, 0);

        // Full CTA-861-G Static Metadata Type 1 with Display P3 / BT.2020 primaries + luminance.
        let mut full = [0u8; RX_PKT_DRM_LEN];
        full[0] = 0x01;
        full[1] = 0x1A;
        full[5] = 0x02; // PQ
        full[6] = 0x00; // Type 1
        full[7..9].copy_from_slice(&13250u16.to_le_bytes()); // G x
        full[9..11].copy_from_slice(&34500u16.to_le_bytes()); // G y
        full[11..13].copy_from_slice(&7500u16.to_le_bytes()); // B x
        full[13..15].copy_from_slice(&3000u16.to_le_bytes()); // B y
        full[15..17].copy_from_slice(&34000u16.to_le_bytes()); // R x
        full[17..19].copy_from_slice(&16000u16.to_le_bytes()); // R y
        full[19..21].copy_from_slice(&15635u16.to_le_bytes()); // WP x
        full[21..23].copy_from_slice(&16450u16.to_le_bytes()); // WP y
        full[23..25].copy_from_slice(&1000u16.to_le_bytes()); // max mastering = 1000 nits
        full[25..27].copy_from_slice(&50u16.to_le_bytes()); // min mastering = 0.005 nits
        full[27..29].copy_from_slice(&1000u16.to_le_bytes()); // MaxCLL = 1000 nits
        full[29..31].copy_from_slice(&400u16.to_le_bytes()); // MaxFALL = 400 nits
        let sum_no_cks = full[5..31].iter().fold(
            DRM_INFOFRAME_TYPE
                .wrapping_add(full[0])
                .wrapping_add(full[1]),
            |a, &b| a.wrapping_add(b),
        );
        full[4] = 0u8.wrapping_sub(sum_no_cks);

        let dec_full = decode_drm_infoframe(&full).expect("valid full HDR10 metadata");
        assert_eq!(dec_full.eotf, HdrEotf::Pq);
        assert_eq!(dec_full.metadata_id, 0);
        assert_eq!(
            dec_full.display_primaries,
            [(13250, 34500), (7500, 3000), (34000, 16000)]
        );
        assert_eq!(dec_full.white_point, (15635, 16450));
        assert_eq!(dec_full.max_display_mastering_lum, 1000);
        assert_eq!(dec_full.min_display_mastering_lum, 50);
        assert_eq!(dec_full.max_cll, 1000);
        assert_eq!(dec_full.max_fall, 400);

        for (code, expected) in [
            (0u8, HdrEotf::Sdr),
            (1, HdrEotf::HdrGamma),
            (2, HdrEotf::Pq),
            (3, HdrEotf::Hlg),
            (5, HdrEotf::Unknown(5)),
        ] {
            let mut v = [0u8; RX_PKT_DRM_LEN];
            v[0] = 0x01;
            v[1] = 0x1A;
            v[5] = code;
            v[4] = 0u8.wrapping_sub(
                DRM_INFOFRAME_TYPE
                    .wrapping_add(v[0])
                    .wrapping_add(v[1])
                    .wrapping_add(v[5]),
            );
            let d = decode_drm_infoframe(&v).unwrap();
            assert_eq!(d.eotf, expected);
            assert_eq!(d.eotf.to_raw(), code);
        }

        assert_eq!(decode_drm_infoframe(&[0u8; RX_PKT_DRM_LEN]), None);
        let mut bad_ver = raw;
        bad_ver[0] = 0x02;
        assert_eq!(decode_drm_infoframe(&bad_ver), None);
        let mut bad_len = raw;
        bad_len[1] = 0x19;
        assert_eq!(decode_drm_infoframe(&bad_len), None);
        let mut bad_cks = raw;
        bad_cks[4] ^= 0x01;
        assert_eq!(decode_drm_infoframe(&bad_cks), None);
    }

    #[test]
    fn decode_deep_color_10bpc_silicon_capture_and_12bpc() {
        // Live MS2130 1080p60 10-bit Deep Color silicon capture:
        // TMDS-clock 0xE184 = 2401+349 (2750), 0xE188 = fp110+sync55, 0xE14C = 2750;
        // pixel-clock LL 0xE198 = 1920+280 (2200), 0xE19C = fp88+sync44; dcm = 5, gcp_cd = 5.
        let regs_10b = HdmiRxRegs {
            src_detect: Some(0x01),
            ckm_result: 0x0002_7BC1, // ~185.68 MHz TMDS stable
            vm_cfg_ch_0_1: 0,
            vm_cfg_ch_2: 0,
            hdmi_sts: 0x5200_0752,
            hdcp_sts: 0,
            md_ht0: 0x1680_0000,
            md_ht1: 2750u32 << 16,
            md_vsc: 0,
            md_vtc: 400_000,
            md_val: 1080,
            md_vtl: 1125,
            md_sts: 0x0000_7F07,
            md_htiming1: (349u32 << 16) | 2401,
            md_htiming2: (55u32 << 16) | 110,
            md_vtiming1: (45u32 << 16) | 1080,
            md_vtiming2: (5u32 << 16) | 4,
            md_vtiming3: 36,
            md_htiming1_ll: (280u32 << 16) | 1920,
            md_htiming2_ll: (44u32 << 16) | 88,
            pdec_sts: 0,
            pdec_vsi_payload0: 0,
            pdec_gcp_avmute: 0x0000_0251,
            pdec_avi_hb: 0x00E5_0D02,
            pdec_avi_pb: 0x1000_6812,
        };

        let st_10b = decode_hdmi_rx(&regs_10b);
        assert!(st_10b.timing_locked);
        assert_eq!(st_10b.color_depth_bpc, 10);
        let t_10b = st_10b.timing.expect("locked 10bpc timing");
        assert!(!t_10b.interlaced);
        assert_eq!(t_10b.h_active, 1920);
        assert_eq!(t_10b.h_blank, 280);
        assert_eq!(t_10b.h_total, 2200);
        assert_eq!(t_10b.h_front_porch, 88);
        assert_eq!(t_10b.h_sync, 44);
        assert_eq!(t_10b.h_back_porch, 148);
        assert_eq!(t_10b.v_active, 1080);
        assert_eq!(t_10b.v_total, 1125);
        assert!(t_10b.coherent);

        let mut regs_10b_exact = regs_10b;
        regs_10b_exact.md_htiming1 = (350u32 << 16) | 2400;
        assert!(regs_10b_exact.timing_is_coherent());

        let mut regs_10b_torn = regs_10b;
        regs_10b_torn.md_htiming1 = (345u32 << 16) | 2405;
        assert!(!regs_10b_torn.timing_is_coherent());

        let regs_12b = HdmiRxRegs {
            hdmi_sts: 0x6200_0752,
            pdec_gcp_avmute: 0x0000_0061,
            md_ht1: 3300u32 << 16,
            md_htiming1: (420u32 << 16) | 2880,
            md_htiming2: (66u32 << 16) | 132,
            ..regs_10b
        };
        let st_12b = decode_hdmi_rx(&regs_12b);
        assert_eq!(st_12b.color_depth_bpc, 12);
        let t_12b = st_12b.timing.expect("locked 12bpc timing");
        assert_eq!(t_12b.h_active, 1920);
        assert_eq!(t_12b.h_blank, 280);
        assert_eq!(t_12b.h_total, 2200);
        assert_eq!(t_12b.h_front_porch, 88);
        assert_eq!(t_12b.h_sync, 44);
        assert_eq!(t_12b.h_back_porch, 148);
        assert_eq!(t_12b.v_active, 1080);
        assert!(t_12b.coherent);

        let regs_16b = HdmiRxRegs {
            hdmi_sts: 0x7200_0752,
            pdec_gcp_avmute: 0x0000_0071,
            md_ht1: 4400u32 << 16,
            md_htiming1: (560u32 << 16) | 3840,
            md_htiming2: (88u32 << 16) | 176,
            ..regs_10b
        };
        assert_eq!(regs_16b.color_depth_bpc(), 16);
        assert!(regs_16b.timing_is_coherent());

        let regs_8b_skew = HdmiRxRegs {
            hdmi_sts: 0x4200_0752,
            pdec_gcp_avmute: 0,
            md_ht1: 2200u32 << 16,
            md_htiming1: (279u32 << 16) | 1921,
            md_htiming2: (44u32 << 16) | 88,
            ..regs_10b
        };
        assert_eq!(regs_8b_skew.color_depth_bpc(), 8);
        assert!(!regs_8b_skew.timing_is_coherent());

        let regs_legacy = HdmiRxRegs {
            hdmi_sts: 0x4200_0752,
            pdec_gcp_avmute: 0,
            md_ht1: 2200u32 << 16,
            md_htiming1: (280u32 << 16) | 1920,
            md_htiming2: (44u32 << 16) | 88,
            md_htiming1_ll: 0,
            md_htiming2_ll: 0,
            ..regs_10b
        };
        let t_legacy = decode_hdmi_rx(&regs_legacy).timing.expect("legacy timing");
        assert_eq!(t_legacy.h_active, 1920);
        assert_eq!(t_legacy.h_blank, 280);
        assert_eq!(t_legacy.h_total, 2200);
        assert_eq!(t_legacy.h_front_porch, 88);
        assert_eq!(t_legacy.h_sync, 44);
        assert_eq!(t_legacy.h_back_porch, 148);
    }

    #[test]
    fn decode_full_avi_vsi_and_pixel_clock_variants() {
        assert_eq!(compute_pixel_clock_hz(0, 8, false, 0), 0);
        assert_eq!(
            compute_pixel_clock_hz(148_500_000, 8, false, 0),
            148_500_000
        );
        assert_eq!(
            compute_pixel_clock_hz(185_625_000, 10, false, 0),
            148_500_000
        );
        assert_eq!(
            compute_pixel_clock_hz(222_750_000, 12, false, 0),
            148_500_000
        );
        assert_eq!(
            compute_pixel_clock_hz(297_000_000, 16, false, 0),
            148_500_000
        );
        assert_eq!(compute_pixel_clock_hz(297_000_000, 8, true, 0), 594_000_000);
        assert_eq!(compute_pixel_clock_hz(27_000_000, 8, false, 1), 13_500_000);

        // AVI: YCbCr 4:4:4 (Y=2), BT.2020 (C=3, EC=6 -> 9), YQ=1 (Full), M=2 (16:9),
        // S=2 (Underscan), ITC=1, CN=3 (Game -> 4), VIC=97, PR=0.
        let avi_pb = 2u32
            | (2u32 << 5)
            | (2u32 << 12)
            | (3u32 << 14)
            | (2u32 << 18)
            | (6u32 << 20)
            | (1u32 << 23)
            | (97u32 << 24);
        let avi_hb = (3u32 << 28) | (1u32 << 30);
        let regs = HdmiRxRegs {
            ckm_result: 0x0003_C5FF, // ~297 MHz
            hdmi_sts: 0x5200_0752,   // 10bpc
            pdec_gcp_avmute: 0x0000_0050,
            pdec_avi_hb: avi_hb,
            pdec_avi_pb: avi_pb,
            pdec_vsi_payload0: (1u32 << 5) | (1u32 << 8), // 4K@30Hz HDMI VIC 1
            ..HdmiRxRegs::default()
        };
        let st = decode_hdmi_rx(&regs);
        assert_eq!(st.avi.color_space, HdmiColorSpace::YCbCr444);
        assert_eq!(st.avi.colorimetry, 9);
        assert_eq!(st.avi.colorimetry_name(), "BT.2020");
        assert_eq!(st.avi.rgb_quantization_name(), "Full");
        assert_eq!(st.avi.ycc_quantization_name(), "Full");
        assert_eq!(st.avi.quantization_name(), "Full");
        assert_eq!(st.avi.aspect_ratio_name(), "16:9");
        assert_eq!(st.avi.scan_info_name(), "Underscan");
        assert_eq!(st.avi.it_content_name(), Some("Game"));
        assert_eq!(st.avi.vic, 97);
        assert_eq!(st.vsi.video_format, VsiVideoFormat::Extended4k);
        assert_eq!(st.vsi.hdmi_vic, Some(1));
        assert_eq!(st.vsi.hdmi_vic_name(), Some("3840x2160@30Hz"));
        assert_eq!(st.color_depth_bpc, 10);
        assert!((237_000_000..=238_000_000).contains(&st.pixel_clock_hz));

        // VSI 3D Frame Packing and RGB Limited quantization
        let mut regs_3d = regs;
        regs_3d.pdec_avi_pb = (1u32 << 14) | (1u32 << 18) | (16u32 << 24); // RGB, BT.601, Q=Limited
        regs_3d.pdec_avi_hb = 0;
        regs_3d.pdec_vsi_payload0 = (2u32 << 5) | (6u32 << 20); // 3D Top-and-Bottom
        let st_3d = decode_hdmi_rx(&regs_3d);
        assert_eq!(st_3d.avi.color_space, HdmiColorSpace::Rgb);
        assert_eq!(st_3d.avi.colorimetry_name(), "BT.601");
        assert_eq!(st_3d.avi.quantization_name(), "Limited");
        assert_eq!(st_3d.avi.it_content_name(), None);
        assert_eq!(st_3d.vsi.video_format, VsiVideoFormat::Stereo3d);
        assert_eq!(st_3d.vsi.structure_3d, Some(6));
        assert_eq!(st_3d.vsi.structure_3d_name(), Some("Top-and-Bottom"));
    }

    #[test]
    fn ycbcr422_deep_color_and_dvi_keep_1x_tmds_clock_and_coherence() {
        // 1080p60 YCbCr 4:2:2 with 10-bit/12-bit GCP: TMDS clock remains 148.5 MHz (1x)
        // and md_htiming1 matches md_htiming1_ll without 5/4 or 3/2 scaling.
        let base_422 = HdmiRxRegs {
            src_detect: Some(0x01),
            ckm_result: 0x0003_6301,
            vm_cfg_ch_0_1: 0,
            vm_cfg_ch_2: 0,
            hdmi_sts: 0x5200_0752,
            hdcp_sts: 0,
            md_ht0: 0x1680_0000,
            md_ht1: 2200u32 << 16,
            md_vsc: 0,
            md_vtc: 400_000,
            md_val: 1080,
            md_vtl: 1125,
            md_sts: MD_STS_SYNC_VALID,
            md_htiming1: (280u32 << 16) | 1920,
            md_htiming2: (44u32 << 16) | 88,
            md_vtiming1: (45u32 << 16) | 1080,
            md_vtiming2: (5u32 << 16) | 4,
            md_vtiming3: 36,
            md_htiming1_ll: (280u32 << 16) | 1920,
            md_htiming2_ll: (44u32 << 16) | 88,
            pdec_sts: 0,
            pdec_vsi_payload0: 0,
            pdec_gcp_avmute: 0x0000_0050,
            pdec_avi_hb: 0x00E5_0D02,
            pdec_avi_pb: (1u32 << 5) | (16u32 << 24),
        };

        let st_10 = decode_hdmi_rx(&base_422);
        assert_eq!(st_10.avi.color_space, HdmiColorSpace::YCbCr422);
        assert_eq!(st_10.color_depth_bpc, 10);
        assert_eq!(base_422.tmds_clock_bpc(), 8);
        assert_eq!(st_10.pixel_clock_hz, st_10.tmds_clock_hz);
        assert!(st_10.timing.unwrap().coherent);

        let regs_12 = HdmiRxRegs {
            hdmi_sts: 0x6200_0752,
            pdec_gcp_avmute: 0x0000_0060,
            ..base_422
        };
        let st_12 = decode_hdmi_rx(&regs_12);
        assert_eq!(st_12.color_depth_bpc, 12);
        assert_eq!(regs_12.tmds_clock_bpc(), 8);
        assert_eq!(st_12.pixel_clock_hz, st_12.tmds_clock_hz);
        assert!(st_12.timing.unwrap().coherent);

        // DVI mode: ignore stale AVI 4:2:0 / PR and stale GCP deep color for TMDS scaling.
        let regs_dvi = HdmiRxRegs {
            pdec_sts: 1u32 << 28,
            pdec_avi_hb: 1u32 << 24,
            pdec_avi_pb: (3u32 << 5) | (97u32 << 24),
            ..base_422
        };
        let st_dvi = decode_hdmi_rx(&regs_dvi);
        assert!(st_dvi.dvi_mode);
        assert_eq!(regs_dvi.tmds_clock_bpc(), 8);
        assert_eq!(st_dvi.pixel_clock_hz, st_dvi.tmds_clock_hz);
        let t_dvi = st_dvi.timing.unwrap();
        assert!(!t_dvi.yuv420_doubled);
        assert_eq!(t_dvi.pixel_repetition, 0);
        assert_eq!(t_dvi.h_active, 1920);
        assert!(t_dvi.coherent);
    }
}
