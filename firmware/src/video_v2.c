/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "reg_ops.h"
#include "config.h"
#include "cfg.h"
#include "irq.h"
#include "board.h"
#include "uvc.h"
#include "video.h"
#include "video_internal.h"
#include "mjpeg.h"
#include "scaler.h"

#define PLL_LOCK_POLLS          100U
#define PIXCLK_MIN_10K          4800U
#define PIXCLK_MAX_10K          34000U
#define PIXCLK_REF_10K          2400UL
#define FRACPLL_VCO_MAX_10K     250000UL
#define STALL_POLLS             1428U

/* Input staging register bitfields (non-S MS2130/MS2131) */
#define IN_FMT_A_UHD            0x01U
#define IN_FMT_A_422            0x02U
#define IN_FMT_A_420            0x20U
#define IN_FMT_A_MASK           0x23U
#define IN_FMT_B_BASE           0xA4U
#define IN_FMT_B_FULL_RGB       0x10U
#define IN_COLOUR_YCBCR         0x02U
#define IN_COLOUR_LINE_X2       0x20U
#define IN_WIN_CUSTOM           0x80U
#define CAPTURE_MUX_MASK        0x70U
#define CAPTURE_MUX_NORMAL      0x00U
#define CAPTURE_MUX_LINE_X2     0x20U
#define CAPTURE_MUX_UHD         0x70U

static const __code uint16_t fracpll_post_div[8] = {
    2U, 4U, 8U, 16U, 32U, 64U, 128U, 256U
};

static __xdata uint16_t pixel_clk_rate;
static __xdata uint16_t otg_in_hs;
static __xdata uint16_t otg_in_he;
static __xdata uint16_t otg_in_vs;
static __xdata uint16_t otg_in_ve;
static __xdata uint8_t eq_tap_cache[2];
static __xdata uint8_t eq_tap_valid;
static __xdata uint8_t pll2_rate_hi;
static __xdata uint8_t frc_single_buf;
static __xdata uint8_t pixclk_div_reg;

static void fracpll_enable(uint8_t on) MS_SAMEBANK
{
    if (on != 0U) {
        XBYTE[REG_FRACPLL_CTL] &= (uint8_t)~0x07U;
        delay_units(10U);
        XBYTE[REG_CLK_GATE] |= 0x01U;
        XBYTE[REG_FRACPLL_CTL1] |= 0x02U;
    } else {
        XBYTE[REG_FRACPLL_CTL] |= 0x07U;
        XBYTE[REG_CLK_GATE] &= (uint8_t)~0x01U;
        XBYTE[REG_FRACPLL_CTL1] &= (uint8_t)~0x02U;
    }
}

static void pixel_pll_program(uint16_t clk_10k) MS_SAMEBANK
{
    uint8_t i;
    uint8_t sel = 0U;
    uint32_t vco = 0UL;
    uint8_t nint;
    uint32_t rem;
    uint32_t frac;
    uint8_t band;

    if (clk_10k < 400U || clk_10k > PIXCLK_MAX_10K)
        return;

    for (i = 1U; i <= 8U; i++) {
        sel = (uint8_t)(8U - i);
        vco = (uint32_t)clk_10k * (uint32_t)fracpll_post_div[sel];
        if (vco < FRACPLL_VCO_MAX_10K)
            break;
    }

    nint = (uint8_t)(vco / PIXCLK_REF_10K);
    rem  = vco - ((uint32_t)((uint16_t)nint * 75U) << 5);
    frac = (rem << 20) / PIXCLK_REF_10K;

    XBYTE[REG_FRACPLL_CTL1] &= (uint8_t)~0x40U;
    fracpll_enable(0U);

    XBYTE[REG_FRACPLL_NINT] = nint;
    reg_write_le24(REG_FRACPLL_FRAC, frac);
    if (frac != 0UL)
        XBYTE[REG_FRACPLL_FRAC_EN] |= 0x01U;
    else
        XBYTE[REG_FRACPLL_FRAC_EN] &= (uint8_t)~0x01U;

    band = (vco <= 148000UL) ? 0x10U : 0x20U;
    XBYTE[REG_FRACPLL_CTL] = (XBYTE[REG_FRACPLL_CTL] & 0x0FU) | band;
    XBYTE[REG_FRACPLL_CTL3] = 0x20U;

    XBYTE[REG_FRACPLL_POSTDIV_SEL] = sel;
    XBYTE[REG_FRACPLL_CTL15] = 0x00U;
    fracpll_enable(1U);
    XBYTE[REG_FRACPLL_CTL16] = 0x01U;
}

static void pixclk_wait_ready(void) MS_SAMEBANK
{
    uint8_t retries;

    for (retries = 0U; retries < PLL_LOCK_POLLS; retries++) {
        if ((XBYTE[REG_FRACPLL_STATUS] & 0x07U) == 0x07U)
            break;
        delay_units(10U);
    }
}

static void pll2_enable(uint8_t hi_210m) MS_SAMEBANK
{
    uint8_t retries;

    /* Slot 2: 180 MHz (M=4, N=150, P=5 -> 900/5) or 210 MHz (M=4, N=140, P=4 -> 840/4). */
    XBYTE[REG_SLOT_HOLD] |= 0x02U;
    delay_units(10U);
    XBYTE[REG_SLOT_PWR1] |= 0x02U;
    delay_units(10U);
    XBYTE[REG_SLOT_PWR2] |= 0x02U;
    XBYTE[REG_SLOT_HOLD] &= (uint8_t)~0x02U;
    XBYTE[REG_PLL2_BASE + PLL_OFF_CTL]  |= 0x10U;
    XBYTE[REG_PLL2_BASE + PLL_OFF_SEED7] = 0x2CU;
    XBYTE[REG_PLL2_BASE + PLL_OFF_SEED8] = 0x90U;

    XBYTE[REG_PLL2_BASE + PLL_OFF_CTL] &= (uint8_t)~0x01U;
    XBYTE[REG_CLK_GATE] &= (uint8_t)~0x02U;

    XBYTE[REG_PLL2_BASE + PLL_OFF_PREDIV]  = 0x03U;
    XBYTE[REG_PLL2_BASE + PLL_OFF_FB_LSB]  = 0x01U;
    XBYTE[REG_PLL2_BASE + PLL_OFF_FB_HI]   = (hi_210m != 0U) ? 69U : 0x4AU;
    XBYTE[REG_PLL2_BASE + PLL_OFF_POSTDIV] = (XBYTE[REG_PLL2_BASE + PLL_OFF_POSTDIV] & 0x0FU) | 0xF0U;
    XBYTE[REG_PLL2_BASE + PLL_OFF_PROF9]   = 0x10U;
    XBYTE[REG_PLL2_BASE + PLL_OFF_PROF10]  = 0x04U;
    XBYTE[REG_PLL2_BASE + PLL_OFF_POSTDIV] = (XBYTE[REG_PLL2_BASE + PLL_OFF_POSTDIV] & 0xF8U)
                                           | ((hi_210m != 0U) ? 0x03U : 0x04U);

    XBYTE[REG_PLL2_BASE + PLL_OFF_CTL] |= 0x01U;
    delay_units(10U);
    XBYTE[REG_CLK_GATE] |= 0x02U;

    for (retries = 0U; retries < PLL_LOCK_POLLS; retries++) {
        if ((XBYTE[REG_PLL2_BASE + PLL_OFF_LOCK] & 0x01U) != 0U)
            break;
        delay_units(10U);
    }
}

static void sdram_eq_tap_apply(uint8_t hi_210m) MS_SAMEBANK
{
    uint8_t bit = (hi_210m != 0U) ? 0x02U : 0x01U;

    if ((eq_tap_valid & bit) == 0U) {
        if (source_scan() != 0U) {
            eq_tap_cache[hi_210m] = XBYTE[REG_RX_EQ_TAP] & 0x1FU;
            eq_tap_valid |= bit;
        }
    } else if (pll2_rate_hi != hi_210m) {
        XBYTE[REG_RX_EQ_TAP] = (XBYTE[REG_RX_EQ_TAP] & (uint8_t)~0x1FU)
                             | eq_tap_cache[hi_210m];
        XBYTE[REG_RX_F5CF] |= 0x80U;
        delay_units(1U);
        XBYTE[REG_RX_F5CF] &= (uint8_t)~0x80U;
    }
    pll2_rate_hi = hi_210m;
}

uint8_t video_is_hi_res(void)
{
    return ((uint32_t)out_timing.hactive * (uint32_t)out_timing.vactive > 2097152UL)
         ? 1U : 0U;
}

void video_frc_win_apply(uint8_t single_buf, uint16_t pitch)
{
    frc_single_buf = single_buf;
    reg_write_le16(REG_RX_WIDTH_A, pitch);
    reg_write_le16(REG_RX_WIDTH_B, pitch);
    reg_write_le24(REG_RX_WIN1_START, 0x000000UL);
    reg_write_le24(REG_RX_WIN1_END,   (single_buf != 0U) ? 0x1FFFFFUL : 0x0FFFFFUL);
    reg_write_le24(REG_RX_WIN2_START, (single_buf != 0U) ? 0x000000UL : 0x100000UL);
    reg_write_le24(REG_RX_WIN2_END,   0x1FFFFFUL);
    reg_write_le24(REG_RX_WIN3_START, 0x180000UL);
    reg_write_le24(REG_RX_WIN3_END,   0x1FFFFFUL);
    if (single_buf != 0U) {
        XBYTE[REG_RX_F58E] |= 0x22U;
        XBYTE[REG_RX_F582] |= 0x80U;
    }
}

static const __code struct reg8_op pll2_off_seq[] = {
    REG8_CLR(REG_PLL2_BASE + PLL_OFF_CTL, 0x01U),
    REG8_CLR(REG_CLK_GATE, 0x02U),
    REG8_SET(REG_SLOT_HOLD, 0x02U),
    REG8_CLR(REG_SLOT_PWR1, 0x02U),
    REG8_CLR(REG_SLOT_PWR2, 0x02U),
    REG8_CLR(REG_PLL2_BASE + PLL_OFF_CTL, 0x10U),
};

static void pll2_power_off(void) MS_SAMEBANK
{
    reg_apply_seq(pll2_off_seq, REG_SEQ_LEN(pll2_off_seq));
}

void frame_rate_mode(uint16_t in_vf, uint16_t out_vf)
{
    if (frc_single_buf != 0U || in_vf > out_vf) {
        XBYTE[REG_RX_F58E] |= 0x22U;
        XBYTE[REG_RX_F582] |= 0x80U;
    } else {
        XBYTE[REG_RX_F58E] &= (uint8_t)~0x22U;
        XBYTE[REG_RX_F582] &= (uint8_t)~0x80U;
    }
}

void video_mute_set(uint8_t on)
{
    if (on != 0U)
        XBYTE[REG_VIDEO_MUTE] |= 0x01U;
    else
        XBYTE[REG_VIDEO_MUTE] &= (uint8_t)~0x01U;
}

void rx_interlace_set(uint8_t interlaced)
{
    if (interlaced != 0U) {
        XBYTE[REG_RX_F582] |= 0x40U;
        XBYTE[REG_RX_F5A4] |= 0x04U;
    } else {
        XBYTE[REG_RX_F582] &= (uint8_t)~0x40U;
        XBYTE[REG_RX_F5A4] &= (uint8_t)~0x04U;
    }
}

static uint16_t abs_diff_u16(uint16_t a, uint16_t b) MS_SAMEBANK
{
    return (a >= b) ? (uint16_t)(a - b) : (uint16_t)(b - a);
}

void input_colour_format_apply(const __xdata struct hdmi_info *info,
                               const __xdata struct video_timing *meas)
{
    uint8_t pixel_mux = CAPTURE_MUX_NORMAL;
    uint8_t format_a = 0U;
    uint8_t format_b = IN_FMT_B_BASE;

    in_timing.polarity   = meas->polarity;
    in_timing.htotal     = meas->htotal;
    in_timing.vtotal     = meas->vtotal;
    in_timing.hactive    = meas->hactive;
    in_timing.vactive    = meas->vactive;
    in_timing.pixclk     = meas->pixclk;
    scale_in_pixclk_dc(info->color_depth);
    in_timing.vfreq      = meas->vfreq;
    in_timing.hoffset    = meas->hoffset;
    in_timing.voffset    = meas->voffset;
    in_timing.hsyncwidth = meas->hsyncwidth;
    in_timing.vsyncwidth = meas->vsyncwidth;

    XBYTE[REG_IN_PIXEL_REP] = (XBYTE[REG_IN_PIXEL_REP] & 0x0FU)
                            | (uint8_t)(info->clk_rpt << 4);
    if (info->color_space != HDMI_RGB)
        XBYTE[REG_IN_COLOUR_CTRL] |= IN_COLOUR_YCBCR;
    else
        XBYTE[REG_IN_COLOUR_CTRL] &= (uint8_t)~IN_COLOUR_YCBCR;

    /* Transparent raw 4:2:2 capture mode (hsdaoh): bypass CSC and pre-decimation. */
    if ((raw_bypass_mode & (RAW_BYPASS_VEHC_BIT | RAW_BYPASS_422_BIT))
        == (RAW_BYPASS_VEHC_BIT | RAW_BYPASS_422_BIT)) {
        in_predec_4k = 0U;
        XBYTE[REG_IN_FORMAT_A]     = 0x02U;
        XBYTE[REG_IN_FORMAT_B]     = 0x00U;
        XBYTE[REG_CAPTURE_CTL]    &= (uint8_t)~CAPTURE_MUX_MASK;
        XBYTE[REG_IN_COLOUR_CTRL] &= (uint8_t)~IN_COLOUR_LINE_X2;
        XBYTE[REG_IN_WIN_CTRL]    &= (uint8_t)~IN_WIN_CUSTOM;
        return;
    }

    if (meas->vactive == 2160U || info->color_space == HDMI_YUV420) {
        in_predec_4k = 1U;
        format_a = IN_FMT_A_UHD;
        if (info->color_space == HDMI_YCBCR444) {
            format_b |= CSC_YCBCR444;
        } else if (info->color_space == HDMI_YCBCR422) {
            format_a |= IN_FMT_A_422;
            format_b |= CSC_YCBCR444;
        } else if (info->color_space == HDMI_YUV420) {
            format_a |= IN_FMT_A_420;
            format_b |= CSC_YCBCR444;
        }

        if ((meas->hactive >= 1910U && meas->hactive <= 1930U)
            || info->color_space == HDMI_YUV420) {
            XBYTE[REG_IN_COLOUR_CTRL] |= IN_COLOUR_LINE_X2;
            pixel_mux = CAPTURE_MUX_LINE_X2;
            if (in_timing.hactive <= 4096U && in_timing.htotal <= 8192U) {
                in_timing.pixclk     <<= 1;
                in_timing.htotal     <<= 1;
                in_timing.hactive    <<= 1;
                in_timing.hoffset    <<= 1;
                in_timing.hsyncwidth <<= 1;
            }
        } else {
            XBYTE[REG_IN_COLOUR_CTRL] &= (uint8_t)~IN_COLOUR_LINE_X2;
            pixel_mux = CAPTURE_MUX_UHD;
        }

        if (in_timing.hactive > 4096U)
            in_timing.hactive = 4096U;

        XBYTE[REG_IN_WIN_CTRL] &= (uint8_t)~IN_WIN_CUSTOM;
        if (abs_diff_u16(in_timing.hoffset, 384U) > 3U
            || abs_diff_u16(in_timing.hactive, 3840U) > 10U) {
            reg_write_le16(REG_IN_HSYNC, in_timing.hsyncwidth);
            reg_write_le16(REG_IN_HWIN_END,
                           (uint16_t)(in_timing.hoffset + in_timing.hactive));
            reg_write_le16(REG_IN_HWIN_START, in_timing.hoffset);
            XBYTE[REG_IN_WIN_CTRL] |= IN_WIN_CUSTOM;
        }

        /* Fixed 2:1 UHD pre-decimator halves both axes and forces +H/+V syncs. */
        in_timing.polarity   |= 0x06U;
        in_timing.pixclk     >>= 2;
        in_timing.htotal     >>= 1;
        in_timing.hactive    >>= 1;
        in_timing.hoffset    >>= 1;
        in_timing.hsyncwidth >>= 1;
        in_timing.vtotal     >>= 1;
        in_timing.vactive    >>= 1;
        in_timing.voffset    >>= 1;
        in_timing.vsyncwidth >>= 1;
    } else {
        in_predec_4k = 0U;
        XBYTE[REG_IN_COLOUR_CTRL] &= (uint8_t)~IN_COLOUR_LINE_X2;
        XBYTE[REG_IN_WIN_CTRL]    &= (uint8_t)~IN_WIN_CUSTOM;
        pixel_mux = CAPTURE_MUX_NORMAL;
        if (info->color_space == HDMI_YCBCR444)
            format_b |= CSC_YCBCR444;
        else if (info->color_space == HDMI_YCBCR422)
            format_b |= CSC_YCBCR422;
        else if (info->color_space != HDMI_RGB)
            format_b |= CSC_BYPASS;
    }

    if (info->color_space == HDMI_RGB) {
        uint8_t q = info->avi_q_yq & 0x03U;
        if (q == 2U || info->hdmi_flag == 0U
            || (q == 0U && (info->vic == 0U || info->vic == 1U)))
            format_b |= IN_FMT_B_FULL_RGB;
    }

    /* Restore bit 4 (0x10) when leaving transparent raw 4:2:2 mode. */
    XBYTE[REG_IN_FORMAT_A] = (XBYTE[REG_IN_FORMAT_A] & (uint8_t)~IN_FMT_A_MASK)
                           | 0x10U | format_a;
    XBYTE[REG_IN_FORMAT_B] = format_b;
    XBYTE[REG_CAPTURE_CTL] = (XBYTE[REG_CAPTURE_CTL] & (uint8_t)~CAPTURE_MUX_MASK)
                           | pixel_mux;
}

static void otg_write_win(uint16_t base, uint16_t hs, uint16_t he, uint16_t vs, uint16_t ve) MS_SAMEBANK
{
    reg_write_le16(base,        hs);
    reg_write_le16(base + 2U,   he);
    reg_write_le16(base + 4U,   vs);
    reg_write_le16(base + 6U,   ve);
    reg_write_le16(base + 8U,   0U);
    reg_write_le16(base + 10U,  0U);
}

void out_timing_apply(const __xdata struct video_timing *t)
{
    uint16_t hs = t->hoffset;
    uint16_t he = (uint16_t)(hs + t->hactive);
    uint16_t vs = t->voffset;
    uint16_t ve = (uint16_t)(vs + t->vactive);
    uint8_t pol = (uint8_t)~(uint8_t)(t->polarity << 4);

    if (sc_disp_w != 0U && sc_disp_h != 0U
        && sc_disp_w <= t->hactive && sc_disp_h <= t->vactive) {
        otg_in_hs = (uint16_t)(hs + sc_pad_x);
        otg_in_he = (uint16_t)(otg_in_hs + sc_disp_w);
        otg_in_vs = (uint16_t)(vs + sc_pad_y);
        otg_in_ve = (uint16_t)(otg_in_vs + sc_disp_h);
    } else {
        otg_in_hs = hs;
        otg_in_he = he;
        otg_in_vs = vs;
        otg_in_ve = ve;
    }

    /* Progressive output: clear bit 0 and apply inverted H/V sync polarity to [6:5]. */
    XBYTE[REG_OTG_CTRL] &= (uint8_t)~0x01U;
    XBYTE[REG_OTG_CTRL] = (XBYTE[REG_OTG_CTRL] & (uint8_t)~0x60U) | (pol & 0x60U);

    reg_write_le16(REG_OTG_HTOTAL, t->htotal);
    reg_write_le16(REG_OTG_VTOTAL, t->vtotal);
    reg_write_le16(REG_OTG_HSYNC,  t->hsyncwidth);
    reg_write_le16(REG_OTG_VSYNC,  t->vsyncwidth);

    otg_write_win(REG_OTG_WIN2, hs, he, vs, ve);
    otg_write_win(REG_OTG_WIN3, otg_in_hs, otg_in_he, otg_in_vs, otg_in_ve);
    otg_write_win(REG_OTG_WIN1, otg_in_hs, otg_in_he, otg_in_vs, otg_in_ve);
}

static void output_recycle_twice(void) MS_SAMEBANK
{
    uint8_t pass;

    for (pass = 0U; pass < 2U; pass++) {
        XBYTE[REG_SYS_F003]       |= 0x40U;
        XBYTE[REG_USB_RST_CTL]    |= 0x40U;
        f5ed_f5cf_enable(1U);
        XBYTE[REG_PATH_STATE]      = 0x23U;
        XBYTE[REG_UNIT_OFF]       &= (uint8_t)~0x01U;
        XBYTE[REG_RX_BLOCK]       |= 0x01U;
        XBYTE[REG_USB_RST_CTL]    &= (uint8_t)~0x20U;
        XBYTE[REG_RX_STREAM_KICK] |= 0x01U;
        XBYTE[REG_PATH_STATE]      = 0x32U;
        XBYTE[REG_UNIT_OFF]       |= 0x01U;
        delay_units(5U);
        f5ed_f5cf_enable(0U);
        XBYTE[REG_USB_RST_CTL]    &= (uint8_t)~0x40U;
        XBYTE[REG_SYS_F003]       &= (uint8_t)~0x40U;
    }
}

void pixclk_set_divider(uint8_t div)
{
    uint32_t v;

    XBYTE[REG_PIXCLK_DIV] = 0xF0U;
    v = 96000UL / (uint32_t)div;
    if (v < PIXCLK_MIN_10K)
        v = PIXCLK_MIN_10K;
    if (v > PIXCLK_MAX_10K)
        v = PIXCLK_MAX_10K;
    pixel_clk_rate = (uint16_t)v;
    pixel_pll_program(pixel_clk_rate);
    pixclk_wait_ready();
    pixclk_div_reg = (uint8_t)(div - 1U);
    XBYTE[REG_PIXCLK_DIV] = pixclk_div_reg;
}

static const __code struct reg8_op vid_v2_pad_seq[] = {
    REG8_W(REG_PAD_F017, 0x22U),
    REG8_W(REG_PAD_F018, 0x22U),
    REG8_W(REG_PAD_F019, 0x22U),
    REG8_W(REG_PAD_F01A, 0x22U),
    REG8_W(REG_PAD_F01B, 0x88U),
    REG8_W(REG_PAD_F01C, 0x88U),
    REG8_W(REG_PAD_F01D, 0x82U),
    REG8_SET(REG_UNIT_OFF, 0x16U),
};

static const __code struct reg8_op vid_v2_in_seq[] = {
    REG8_SET(REG_IN_WIN_CTRL, 0x01U),
    REG8_SET(REG_IN_FORMAT_A, 0x10U),
    REG8_SET(REG_IN_PIXEL_REP, 0x0AU),
    SDRAM_PHY_INIT_OPS,
};

static const __code struct reg8_op vid_v2_border_seq[] = {
    REG8_RMW(REG_PIC_F65F, 0x3FU, 0x06U),
    REG8_CLR(REG_PIC_F65A, 0x7EU),
    REG8_W(REG_OTG_BORDER_Y, 0x10U),
    REG8_W(REG_OTG_BORDER_CB, 0x80U),
    REG8_W(REG_OTG_BORDER_CR, 0x80U),
    REG8_W(REG_OTG_BORDER_CTRL, 0x02U),
};

static const __code struct reg8_op vid_v2_sleep_pad_seq[] = {
    REG8_W(REG_PATH_STATE, 0x32U),
    REG8_SET(REG_UNIT_OFF, 0x01U),
    REG8_W(REG_PAD_F010, 0x44U),
    REG8_W(REG_PAD_F011, 0x44U),
    REG8_W(REG_PAD_F012, 0x44U),
    REG8_W(REG_PAD_F013, 0x04U),
};

void video_hw_pre_rx_init(void) MS_SAMEBANK
{
    pixel_clk_rate = PIXCLK_MIN_10K;
    pixclk_div_reg = 2U;
    eq_tap_valid = 0U;
    pll2_rate_hi = 0U;
    frc_single_buf = 0U;
    XBYTE[REG_SYS_F008] &= 0xFBU;
    pixel_pll_program(pixel_clk_rate);
    pixclk_wait_ready();
    pll2_enable(0U);
    reg_apply_seq(vid_v2_pad_seq, REG_SEQ_LEN(vid_v2_pad_seq));
}

void video_hw_post_rx_init(void) MS_SAMEBANK
{
    reg_apply_seq(vid_v2_in_seq, REG_SEQ_LEN(vid_v2_in_seq));
    f5ed_f5cf_enable(1U);
    if (source_scan() != 0U) {
        eq_tap_cache[0] = XBYTE[REG_RX_EQ_TAP] & 0x1FU;
        eq_tap_valid = 0x01U;
    }
    XBYTE[REG_RX_F583]    = 0x10U;
    XBYTE[REG_RX_F58C]    = 0x25U;
    XBYTE[REG_FRONT_F056] |= 0x01U;
    video_frc_win_apply(0U, 960U);
    XBYTE[REG_RX_F581] |= 0x21U;
    XBYTE[REG_RX_F58B] |= 0x80U;
    reg_apply_seq(vid_v2_border_seq, REG_SEQ_LEN(vid_v2_border_seq));
}

void video_hw_idle_park(void) MS_SAMEBANK
{
    output_recycle_twice();
    reg_apply_seq(vid_v2_sleep_pad_seq, REG_SEQ_LEN(vid_v2_sleep_pad_seq));
    f5ed_f5cf_enable(0U);
    pll2_power_off();
    fracpll_enable(0U);
}

uint8_t video_restart_begin(__xdata uint8_t *settle_ms)
{
    uint8_t st;
    uint8_t saved_ea;
    uint16_t in_fps;
    uint8_t hi_res;

    st = (uint8_t)((XBYTE[REG_VIDEO_MUTE] << 7) | (XBYTE[REG_TST_PAT_SEL] & 0x1FU));
    XBYTE[REG_TST_PAT_SEL] &= (uint8_t)~0x1FU;
    XBYTE[REG_VIDEO_MUTE]  |= 0x01U;

    hi_res = video_is_hi_res();
    pixel_pll_program(pixel_clk_rate);
    pixclk_wait_ready();
    XBYTE[REG_PIXCLK_DIV] = pixclk_div_reg;
    pll2_enable(hi_res);

    XBYTE[REG_SYS_F003]    |= 0xFCU;
    XBYTE[REG_SYS_F004]    |= 0x01U;
    XBYTE[REG_USB_RST_CTL] |= 0xFCU;
    XBYTE[REG_SYS_F00C]    |= 0x01U;

    f5ed_f5cf_enable(1U);
    XBYTE[REG_PATH_STATE]    = 0x23U;
    XBYTE[REG_UNIT_OFF]     &= (uint8_t)~0x01U;
    sdram_eq_tap_apply(hi_res);
    XBYTE[REG_RX_BLOCK]     |= 0x01U;
    XBYTE[REG_CAP_HOLD_F050] &= (uint8_t)~0x01U;

    /* Re-program OTG/scaler with clocks and resets up so stop->restart latches cleanly. */
    scaler_window_apply();
    out_timing_apply(&out_timing);

    if (cur_format == UVC_FMT_MJPEG) {
        XBYTE[REG_CAP_PATH_F04C] |= 0x02U;
        saved_ea = EA ? 1U : 0U;
        EA = 0;
        mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
        if (saved_ea != 0U)
            EA = 1;
    } else {
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x02U;
        mjpeg_encoder_disable();
    }

    XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
    XBYTE[REG_CAPTURE_CTL]   |= 0x03U;
    XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
    XBYTE[REG_SCALER_STROBE] |= 0x01U;
    XBYTE[REG_OTG_STROBE]    |= 0x01U;

    in_fps = in_vfreq_x100 / 100U;
    *settle_ms = (uint8_t)(clamp_settle_ms(in_fps, 50U)
                           + clamp_settle_ms((uint16_t)stream_fps, 100U));
    return st;
}

static const __code struct reg8_op vid_stop_pre_seq[] = {
    REG8_SET(REG_VIDEO_MUTE, 0x01U),
    REG8_CLR(REG_CAP_WIN_F04D, 0x60U),
    REG8_CLR(REG_CAPTURE_CTL, 0x03U),
    REG8_CLR(REG_CAP_PATH_F04C, 0x03U),
};

static const __code struct reg8_op vid_stop_mid_seq[] = {
    REG8_SET(REG_CAP_HOLD_F050, 0x01U),
    REG8_CLR(REG_USB_RST_CTL, 0x20U),
    REG8_SET(REG_RX_STREAM_KICK, 0x01U),
    REG8_W(REG_PATH_STATE, 0x32U),
    REG8_SET(REG_UNIT_OFF, 0x01U),
};

static const __code struct reg8_op vid_stop_gate_seq[] = {
    /* Preserve USB reset bits [1:0] in REG_USB_RST_CTL (0xF00B) and REG_SYS_F003. */
    REG8_W(REG_PIXCLK_DIV, 0x00U),
    REG8_CLR(REG_USB_RST_CTL, 0xFCU),
    REG8_CLR(REG_SYS_F00C, 0x01U),
    REG8_CLR(REG_SYS_F003, 0xFCU),
    REG8_CLR(REG_SYS_F004, 0x01U),
};

static const __code struct reg8_op cap_pause_seq[] = {
    REG8_CLR(REG_CAP_WIN_F04D, 0x60U),
    REG8_CLR(REG_CAPTURE_CTL, 0x03U),
    REG8_CLR(REG_CAP_PATH_F04C, 0x01U),
    REG8_SET(REG_CAP_HOLD_F050, 0x01U),
    REG8_CLR(REG_USB_RST_CTL, 0x80U),
    REG8_CLR(REG_SYS_F00C, 0x01U),
};

static const __code struct reg8_op cap_v2_resume_tail_seq[] = {
    REG8_SET(REG_CAP_PATH_F04C, 0x01U),
    REG8_SET(REG_CAPTURE_CTL, 0x03U),
    REG8_SET(REG_CAP_WIN_F04D, 0x60U),
    REG8_SET(REG_SCALER_STROBE, 0x01U),
    REG8_SET(REG_OTG_STROBE, 0x01U),
};

void video_path_stop(void)
{
    reg_apply_seq(vid_stop_pre_seq, REG_SEQ_LEN(vid_stop_pre_seq));
    mjpeg_encoder_disable();
    reg_apply_seq(vid_stop_mid_seq, REG_SEQ_LEN(vid_stop_mid_seq));
    delay_units(5U);
    f5ed_f5cf_enable(0U);
    pll2_power_off();
    fracpll_enable(0U);
    reg_apply_seq(vid_stop_gate_seq, REG_SEQ_LEN(vid_stop_gate_seq));
}

void video_capture_pause_hw(void)
{
    reg_apply_seq(cap_pause_seq, REG_SEQ_LEN(cap_pause_seq));
}

void video_capture_resume(void)
{
    XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
    XBYTE[REG_USB_RST_CTL]   |= 0x80U;
    XBYTE[REG_SYS_F00C]      |= 0x01U;
    reg_apply_seq(cap_v2_resume_tail_seq, REG_SEQ_LEN(cap_v2_resume_tail_seq));
}

void video_aspect_reapply(void)
{
    uint8_t cap_active = video_capture_pause();

    scaler_window_apply();
    out_timing_apply(&out_timing);
    if (cap_active != 0U)
        video_capture_resume();
}

static void capture_restart(void) MS_SAMEBANK
{
    uint8_t saved_ea;

    video_capture_pause_hw();
    XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
    XBYTE[REG_USB_RST_CTL]   |= 0x80U;
    XBYTE[REG_SYS_F00C]      |= 0x01U;
    if (cur_format == UVC_FMT_MJPEG) {
        saved_ea = EA ? 1U : 0U;
        EA = 0;
        mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
        if (saved_ea != 0U)
            EA = 1;
    }
    reg_apply_seq(cap_v2_resume_tail_seq, REG_SEQ_LEN(cap_v2_resume_tail_seq));
}

/* Non-S OTG/capture stall watchdog. */
void video_housekeeping_poll(void)
{
    uint16_t fc;
    uint16_t lim;
    uint16_t i;
    uint8_t fps;
    uint8_t stalled;

    if (video_running == 0U || (XBYTE[REG_CAPTURE_CTL] & 0x03U) == 0U)
        return;
    fps = (stream_fps != 0U) ? stream_fps : 30U;
    lim = (uint16_t)(((uint16_t)(fps >> 1) + 400U) / (uint16_t)fps);
    EA = 0;
    fc = frame_count;
    EA = 1;
    if (fc <= lim)
        return;

    EA = 0;
    frame_count = 0U;
    EA = 1;
    if ((XBYTE[REG_OTG_STROBE] & 0x01U) != 0U) {
        stalled = 1U;
        for (i = 0U; i < STALL_POLLS; i++) {
            if (XBYTE[REG_CAP_ACT_F041] != 0U) {
                stalled = 0U;
                break;
            }
        }
        if (stalled != 0U)
            capture_restart();
    }
    XBYTE[REG_OTG_STROBE] = 0x01U;
}
