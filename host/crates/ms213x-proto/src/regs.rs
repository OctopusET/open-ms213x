// SPDX-License-Identifier: GPL-2.0-only

//! Verified XDATA register addresses (V2 vs V3) and the 0x1FC0..0x1FFF InfoBlock decoder.

use serde::{Deserialize, Serialize};

use crate::image::{HeaderInfo, parse_header};

// Chip identity
pub const REG_CHIP_ID_213X: u16 = 0xFF00;
pub const REG_CHIP_ID_2109: u16 = 0xF800;

// Fixed info block (64 bytes, 0x1FC0..0x1FFF on V2 and V3)
pub const INFO_BLOCK_ADDR: u16 = 0x1FC0;
pub const INFO_BLOCK_LEN: usize = 64;

// Loop-out firmware EDID RAM scan window (XDATA)
pub const EDID_XDATA_SCAN_START: u16 = 0x2000;
pub const EDID_XDATA_SCAN_END: u16 = 0x2900;

// System control (shared V2 & V3)
pub const REG_PIN_MUX: u16 = 0xF01F;
pub const PIN_MUX_SPI_BIT: u8 = 0x10;
pub const PIN_MUX_ALT_BIT: u8 = 0x80;
pub const SFR_P2: u8 = 0xA0;
pub const SFR_P3: u8 = 0xB0;
pub const SPI_OUT_GPIOS: u8 = 0x1C;
pub const SPI_IN_GPIOS: u8 = 0x20;
pub const SFR_SPIM_CFG: u8 = 0xC7;
pub const SFR_SPIM_CMD: u8 = 0xC8;
pub const SFR_SPIM_CTRL: u8 = 0xCA;
pub const SPIM_CFG_ENABLE_MASK: u8 = 0xD0;
pub const SPIM_CTRL_BURST_MASK: u8 = 0xC0;
pub const SPIM_CMD_NEXT: u8 = 0xC0;
pub const REG_SRC_DETECT: u16 = 0xF024;
pub const SRC_DETECT_BIT: u8 = 0x01;
pub const REG_V3_UAC_RATE_BASE: u16 = 0xF025;
pub const REG_EDID_GATE: u16 = 0xF062;
pub const EDID_GATE_OPEN_BIT: u8 = 0x80;
pub const REG_V3_PATH_FLAGS: u16 = 0xF06C;
pub const V3_PATH_SINGLE_PX_IN_BIT: u8 = 0x02;
pub const V3_PATH_SINGLE_PX_OUT_BIT: u8 = 0x04;
pub const REG_FRAME_BYTES_V2: u16 = 0xF070;
pub const REG_AUD_CTRL: u16 = 0xF0B0;
pub const AUD_CTRL_ACTIVE_BIT: u8 = 0x01;
pub const AUD_CTRL_MUTE_BIT: u8 = 0x04;
pub const AUD_CTRL_24BIT_BIT: u8 = 0x10;
pub const AUD_CTRL_6CH_BIT: u8 = 0x40;
pub const REG_ASP_FORMAT: u16 = 0xD096;
pub const REG_V3_AUD_MIX_COEFF: u16 = 0xD2A2;
pub const V3_AUD_COEFF_6CH: u8 = 0x00;
pub const V3_AUD_COEFF_2CH: u8 = 0x09;

// V3 video/MJPEG clock and reset gates (cleared by output_recycle, set by capture_release)
pub const REG_V3_CLK_EN_1: u16 = 0xF004;
pub const REG_V3_RST_CTRL_0: u16 = 0xF00B;
pub const REG_V3_RST_CTRL_1: u16 = 0xF00C;
pub const V3_CLK_EN_1_VIDEO_MASK: u8 = 0x6F;
pub const V3_RST_CTRL_0_VIDEO_MASK: u8 = 0xF8;
pub const V3_RST_CTRL_1_VIDEO_MASK: u8 = 0x7B;

// V2 audio hardware rate counter
pub const REG_AUD_RATE_STS_V2: u16 = 0xF841;
pub const REG_AUD_RATE_HZ_V2: u16 = 0xF842;

// HDMI RX 32-bit LE register block (identical offsets on V2 and V3)
pub const REG_HDMI_CKM_RESULT: u16 = 0xE09C;
pub const REG_HDMI_VM_CFG_CH_0_1: u16 = 0xE0B0;
pub const REG_HDMI_VM_CFG_CH_2: u16 = 0xE0B4;
pub const REG_HDMI_STS: u16 = 0xE0BC;
pub const REG_HDCP_STS: u16 = 0xE0FC;
pub const REG_MD_HT0: u16 = 0xE148;
pub const REG_MD_HT1: u16 = 0xE14C;
pub const REG_MD_VSC: u16 = 0xE15C;
pub const REG_MD_VTC: u16 = 0xE160;
pub const REG_MD_VAL: u16 = 0xE168;
pub const REG_MD_VTL: u16 = 0xE170;
pub const REG_MD_STS: u16 = 0xE180;
pub const REG_MD_HTIMING1: u16 = 0xE184;
pub const REG_MD_HTIMING2: u16 = 0xE188;
pub const REG_MD_VTIMING1: u16 = 0xE18C;
pub const REG_MD_VTIMING2: u16 = 0xE190;
pub const REG_MD_VTIMING3: u16 = 0xE194;
pub const REG_MD_HTIMING1_LL: u16 = 0xE198;
pub const REG_MD_HTIMING2_LL: u16 = 0xE19C;
pub const REG_AUD_FIFO_STS: u16 = 0xE27C;
pub const REG_PDEC_STS: u16 = 0xE360;
pub const REG_PDEC_AUD_STS: u16 = 0xE364;
pub const PDEC_AUD_STS_ACTIVE_BIT: u32 = 1 << 7;
pub const REG_PDEC_VSI_PAYLOAD0: u16 = 0xE368;
pub const REG_PDEC_GCP_AVMUTE: u16 = 0xE380;
pub const REG_PDEC_ACR_CTS: u16 = 0xE390;
pub const REG_PDEC_ACR_N: u16 = 0xE394;
pub const REG_PDEC_AVI_HB: u16 = 0xE3A0;
pub const REG_PDEC_AVI_PB: u16 = 0xE3A4;
pub const REG_PDEC_AIF_PB0: u16 = 0xE3C8;

// V2 scaler, OTG, picture controls, and MJPEG
pub const REG_V2_SCALER_IN_W: u16 = 0xF604;
pub const REG_V2_OUT_WIDTH: u16 = 0xF606;
pub const REG_V2_SCALER_IN_H: u16 = 0xF60C;
pub const REG_V2_OUT_HEIGHT: u16 = 0xF60E;
pub const REG_V2_OTG_HTOTAL: u16 = 0xF622;
pub const REG_V2_OTG_VTOTAL: u16 = 0xF624;
pub const REG_V2_OTG_HSYNC: u16 = 0xF626;
pub const REG_V2_OTG_VSYNC: u16 = 0xF628;
pub const REG_V2_HSCALE: u16 = 0xF65B;
pub const REG_V2_VSCALE: u16 = 0xF65D;
pub const REG_V2_SCALE_WIN_W: u16 = 0xF660;
pub const REG_V2_SCALE_WIN_H: u16 = 0xF662;
pub const REG_V2_SHARPNESS: u16 = 0xF6B0;
pub const REG_V2_LUMA_PROC: u16 = 0xF6BE;
pub const REG_V2_CHROMA_PROC: u16 = 0xF6BF;
pub const REG_V2_BRIGHTNESS: u16 = 0xF6C0;
pub const REG_V2_CONTRAST: u16 = 0xF6C1;
pub const REG_V2_SATURATION: u16 = 0xF6C2;
pub const REG_V2_HUE: u16 = 0xF6C3;
pub const REG_V2_VIDEO_MUTE: u16 = 0xF6E9;
pub const REG_V2_MJPEG_BASE: u16 = 0xF800;
pub const V2_MJPEG_BLOCK_LEN: usize = 0x25;

// V3 scaler, OTG, picture controls, MJPEG, and OSD
pub const REG_V3_SCALER_IN_W: u16 = 0xF610;
pub const REG_V3_SCALER_IN_H: u16 = 0xF612;
pub const REG_V3_S1_OUT_W: u16 = 0xF614;
pub const REG_V3_S1_OUT_H: u16 = 0xF616;
pub const REG_V3_CAP_MODE: u16 = 0xF618;
pub const REG_V3_SCALE_WIN_W: u16 = 0xF622;
pub const REG_V3_S2_OUT_W: u16 = 0xF624;
pub const REG_V3_SCALE_WIN_H: u16 = 0xF626;
pub const REG_V3_S2_OUT_H: u16 = 0xF628;
pub const REG_V3_HSCALE: u16 = 0xF62E;
pub const REG_V3_VSCALE: u16 = 0xF630;
pub const REG_V3_S2_H_CTRL: u16 = 0xF632;
pub const REG_V3_S2_V_CTRL: u16 = 0xF633;
pub const V3_S2_DIRECT_SIZE_BIT: u8 = 0x80;
pub const V3_S2_BYPASS_BIT: u8 = 0x02;
pub const REG_V3_OUT_FMT_0: u16 = 0xF636;
pub const REG_V3_OUT_FMT_1: u16 = 0xF637;
pub const REG_V3_OTG_HTOTAL: u16 = 0xF638;
pub const REG_V3_OTG_VTOTAL: u16 = 0xF63A;
pub const REG_V3_OTG_HSYNC: u16 = 0xF63C;
pub const REG_V3_OTG_VSYNC: u16 = 0xF63E;
pub const REG_V3_SHARPNESS: u16 = 0xFC80;
pub const REG_V3_LUMA_PROC: u16 = 0xFC8E;
pub const REG_V3_CHROMA_PROC: u16 = 0xFC8F;
pub const REG_V3_BRIGHTNESS: u16 = 0xFC90;
pub const REG_V3_CONTRAST: u16 = 0xFC91;
pub const REG_V3_SATURATION: u16 = 0xFC92;
pub const REG_V3_HUE: u16 = 0xFC93;
pub const REG_V3_VIDEO_MUTE: u16 = 0xFCB9;
pub const REG_V3_MJPEG_BASE: u16 = 0xFE00;
pub const V3_MJPEG_BLOCK_LEN: usize = 0x2B;
pub const REG_V3_SDRAM_FILL_CTRL: u16 = 0xF120;

// z6 OSD XDATA globals (valid ONLY when fwdate_mark == 0x0B)
pub const FWDATE_MARK_Z6: u8 = 0x0B;
pub const REG_Z6_OSD_ROW_IDX: u16 = 0x28E1;
pub const REG_Z6_OSD_DELAY: u16 = 0x28E3;
pub const REG_Z6_OSD_AREA_W: u16 = 0x28E4;
pub const REG_Z6_OSD_AREA_H: u16 = 0x28E6;
pub const REG_Z6_OSD_STATE: u16 = 0x28E8;

// HDMI TX loop-out shell (MS2131 / MS2131S)
pub const REG_HD_TX_SHELL_STATUS: u16 = 0xFB02;
pub const REG_HD_TX_SHELL_DVI: u16 = 0xFB03;
pub const REG_HD_TX_SHELL_AVMUTE: u16 = 0xFB07;
pub const REG_HD_TX_SHELL_MODE: u16 = 0xFB08;

/// Decoded `0x1FC0..0x1FFF` firmware info block and mirrored flash header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfoBlock {
    pub fwdate_mark: u8,
    pub raw_date_bytes: [u8; 4],
    pub fw_build_date: Option<String>,
    pub mirrored_header: Option<HeaderInfo>,
}

impl InfoBlock {
    /// Decode the 64-byte block read from XDATA `0x1FC0..0x1FFF`.
    pub fn from_bytes(buf: &[u8; INFO_BLOCK_LEN]) -> Self {
        let fwdate_mark = buf[0];
        let raw_date_bytes = [buf[0], buf[1], buf[2], buf[3]];
        let year = buf[1];
        let month = buf[2];
        let day = buf[3];

        let fw_build_date =
            if year != 99 && year != 0xFF && (1..=12).contains(&month) && (1..=31).contains(&day) {
                Some(format!(
                    "{:04}-{:02}-{:02}",
                    2000u16 + u16::from(year),
                    month,
                    day
                ))
            } else {
                None
            };

        let mut hdr = [0u8; 48];
        hdr.copy_from_slice(&buf[0x10..0x40]);
        let mirrored_header = parse_header(&hdr).ok();

        Self {
            fwdate_mark,
            raw_date_bytes,
            fw_build_date,
            mirrored_header,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_block_decodes_date_and_mirrored_header() {
        let mut buf = [0xFFu8; 64];
        buf[0..4].copy_from_slice(&[0x01, 0x19, 0x08, 0x1A]); // 2025-08-26
        buf[0x10..0x20].copy_from_slice(&[
            0x3C, 0xC3, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x14, 0x19,
            0x08, 0x1A,
        ]);

        let info = InfoBlock::from_bytes(&buf);
        assert_eq!(info.fwdate_mark, 0x01);
        assert_eq!(info.fw_build_date.as_deref(), Some("2025-08-26"));
        let hdr = info.mirrored_header.expect("mirrored header");
        assert_eq!(hdr.code_len_field, 0x8000);
        assert_eq!(hdr.build_stamp.to_string(), "2025-08-26");
    }
}
