/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "config.h"
#include "cfg.h"
#include "irq.h"
#include "board.h"
#include "dwc3.h"
#include "uvc.h"
#include "uac.h"
#include "video.h"
#include "mjpeg.h"
#include "scaler.h"
#include "audio.h"
#if MS_HAS_HDMI_TX
#include "hdmi_tx.h"
#include "edid_filter.h"
#endif
#if MS_IS_S_SERIES && MS_ENABLE_OSD
#include "osd.h"
#endif
#if MS_IS_S_SERIES && MS_ENABLE_HUD
#include "hud.h"
#endif

#define PLL_LOCK_POLLS          100U
#define OTG_STROBE_POLLS        50U
#if MS_IS_S_SERIES
#define PIXCLK_MIN_10K          400U
#define PIXCLK_MAX_10K          60000U
#define SPLL_MIN_10K            400U
#define SPLL_MAX_10K            60000U
#define SPLL_REF_10K            2400UL
#define SPLL_VCO_MAX_10K        250000UL
#define SPLL_LOCK_POLLS         100U

static const __code uint16_t spll_post_div[8] = {
    2U, 4U, 8U, 16U, 32U, 64U, 128U, 256U
};

/* Fixed 31-byte PLL5 preset for HDMI YUV420 input (0xD240..0xD25E). */
static const __code uint8_t spll5_preset[31] = {
    0x10U, 0x56U, 0xD0U, 0x20U, 0x10U, 0x01U, 0x31U, 0x00U,
    0x40U, 0x00U, 0x00U, 0x0EU, 0x00U, 0xFFU, 0x03U, 0x00U,
    0x00U, 0x21U, 0x00U, 0x02U, 0x00U, 0x04U, 0x07U, 0x00U,
    0x00U, 0x00U, 0x00U, 0x08U, 0x01U, 0x11U, 0x00U
};

void pll_s_enable(uint8_t inst, uint8_t on)
{
    uint16_t base;
    uint8_t gate;

    if (inst > 5U || inst == 4U)
        return;
    base = (uint16_t)(REG_SPLL_BASE + ((uint16_t)inst << 6));
    gate = (uint8_t)(1U << inst);

    if (on != 0U) {
        XBYTE[base + SPLL_OFF_CTL] &= (uint8_t)~0x07U;
        delay_units(10U);
        XBYTE[REG_CLK_GATE] |= gate;
        XBYTE[base + SPLL_OFF_CTL1] |= 0x02U;
    } else {
        XBYTE[base + SPLL_OFF_CTL] |= 0x07U;
        XBYTE[REG_CLK_GATE] &= (uint8_t)~gate;
        XBYTE[base + SPLL_OFF_CTL1] &= (uint8_t)~0x02U;
    }
}

void pll_s_program(uint8_t inst, uint16_t clk_10k)
{
    uint16_t base;
    uint8_t i;
    uint8_t sel = 0U;
    uint32_t vco = 0UL;
    uint8_t nint;
    uint32_t rem;
    uint32_t frac;
    uint8_t band;
    uint8_t retries;

    if (inst > 5U || inst == 4U)
        return;
    if (clk_10k < SPLL_MIN_10K || clk_10k > SPLL_MAX_10K)
        return;
    base = (uint16_t)(REG_SPLL_BASE + ((uint16_t)inst << 6));

    for (i = 1U; i <= 8U; i++) {
        sel = (uint8_t)(8U - i);
        vco = (uint32_t)clk_10k * (uint32_t)spll_post_div[sel];
        if (vco < SPLL_VCO_MAX_10K)
            break;
    }

    nint = (uint8_t)(vco / SPLL_REF_10K);
    rem  = vco - ((uint32_t)((uint16_t)nint * 75U) << 5);
    frac = (rem << 20) / SPLL_REF_10K;

    XBYTE[base + SPLL_OFF_CTL1] &= (uint8_t)~0x40U;
    pll_s_enable(inst, 0U);

    XBYTE[base + SPLL_OFF_NINT]      = nint;
    XBYTE[base + SPLL_OFF_FRAC]      = (uint8_t)frac;
    XBYTE[base + SPLL_OFF_FRAC + 1U] = (uint8_t)(frac >> 8);
    XBYTE[base + SPLL_OFF_FRAC + 2U] = (uint8_t)(frac >> 16);
    if (frac != 0UL)
        XBYTE[base + SPLL_OFF_FRAC_EN] |= 0x01U;
    else
        XBYTE[base + SPLL_OFF_FRAC_EN] &= (uint8_t)~0x01U;

    band = (vco <= 148000UL) ? 0x10U : 0x20U;
    XBYTE[base + SPLL_OFF_CTL]  = (XBYTE[base + SPLL_OFF_CTL] & 0x0FU) | band;
    XBYTE[base + SPLL_OFF_CTL3] = 0x20U;

    /* Clear FRAC_EN[5] after writing POSTDIV_SEL (matches silicon bring-up). */
    XBYTE[base + SPLL_OFF_POSTDIV_SEL] = sel;
    XBYTE[base + SPLL_OFF_FRAC_EN]    &= (uint8_t)~0x20U;
    XBYTE[base + SPLL_OFF_CTL15]       = 0x00U;
    pll_s_enable(inst, 1U);
    XBYTE[base + SPLL_OFF_CTL16]       = 0x01U;

    /* Bounded lock poll (+0x16[2] may stay 0 on low VCO or emulators). */
    for (retries = 0U; retries < SPLL_LOCK_POLLS; retries++) {
        if ((XBYTE[base + SPLL_OFF_STATUS] & 0x07U) == 0x07U)
            break;
        delay_units(10U);
    }
}

void pll_s_fixed_5(void)
{
    uint8_t i;

    XBYTE[REG_PIXCLK_DIV] |= 0x04U;
    for (i = 0U; i < 31U; i++)
        XBYTE[(uint16_t)(REG_SPLL_BASE + (5U * REG_SPLL_STRIDE) + i)] = spll5_preset[i];
}
#else
#define PIXCLK_MIN_10K          4800U
#define PIXCLK_MAX_10K          34000U
#define PIXCLK_REF_10K          2400UL
#define FRACPLL_VCO_MAX_10K     250000UL
#endif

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

/* Full 15-entry progressive mode table (315 B in CONST, 0 B XRAM) */
const __code struct video_timing video_modes[VIDEO_NUM_MODES] = {
    { 7U, 4360U, 2250U, 3840U, 2160U, 29700U, 3000U, 100U, 82U,  10U, 5U },
#if MS_IS_S_SERIES
    { 7U, 3000U, 1500U, 2560U, 1440U, 11980U, 3000U, 100U, 10U,  10U, 5U },
#else
    { 7U, 2636U, 1518U, 2560U, 1440U, 12000U, 3000U,  60U, 10U,  10U, 5U },
#endif
    { 7U, 2200U, 1125U, 1920U, 1080U, 14850U, 6000U,  96U, 20U,  44U, 5U },
    { 7U, 2160U, 1250U, 1600U, 1200U, 16200U, 6000U, 248U, 20U, 192U, 3U },
    { 7U, 1792U,  795U, 1360U,  768U,  8550U, 6002U, 184U, 13U, 112U, 6U },
    { 7U, 1688U, 1066U, 1280U, 1024U, 10800U, 6002U, 180U, 20U, 112U, 3U },
    { 7U, 1712U,  994U, 1280U,  960U, 10200U, 5994U, 176U, 16U, 136U, 3U },
    { 7U, 1650U,  750U, 1280U,  720U,  7425U, 6000U, 130U, 15U,  40U, 5U },
    { 7U, 1344U,  806U, 1024U,  768U,  6500U, 6000U, 148U, 18U, 136U, 6U },
    { 7U, 1056U,  628U,  800U,  600U,  4000U, 6032U, 108U, 14U, 128U, 4U },
    { 7U,  864U,  625U,  720U,  576U,  2700U, 5000U,  64U, 24U,  64U, 5U },
    { 7U,  858U,  525U,  720U,  480U,  2700U, 6000U,  60U, 20U,  62U, 6U },
    { 7U,  800U,  525U,  640U,  480U,  2517U, 5994U,  64U, 20U,  96U, 2U },
    { 7U,  200U,  140U,  160U,  120U,  1680U, 6000U,  20U, 10U,  10U, 2U },
    { 7U, 4360U, 2250U, 4096U, 2160U, 29700U, 3000U, 100U, 82U,  10U, 5U }
};

#if !MS_IS_S_SERIES
static const __code uint16_t fracpll_post_div[8] = {
    2U, 4U, 8U, 16U, 32U, 64U, 128U, 256U
};
#endif

__xdata struct video_timing in_timing;
__xdata struct video_timing out_timing;
__xdata uint16_t in_vfreq_x100;
__xdata uint8_t in_predec_4k;
static __xdata uint16_t pixel_clk_rate;
static __xdata uint32_t vid_pclk32;
static __xdata uint8_t usb_was_asleep;
#if MS_IS_S_SERIES
static __xdata uint16_t pll3_cur_10k;
#else
static __xdata uint16_t otg_in_hs;
static __xdata uint16_t otg_in_he;
static __xdata uint16_t otg_in_vs;
static __xdata uint16_t otg_in_ve;
static __xdata uint8_t eq_tap_cache[2];
static __xdata uint8_t eq_tap_valid;
static __xdata uint8_t pll2_rate_hi;
static __xdata uint8_t frc_single_buf;
static __xdata uint8_t pixclk_div_reg;
#endif

static void write_le16_reg(uint16_t addr, uint16_t val) MS_SAMEBANK
{
    XBYTE[addr]      = (uint8_t)val;
    XBYTE[addr + 1U] = (uint8_t)(val >> 8);
}

static void write_le24_reg(uint16_t addr, uint32_t val) MS_SAMEBANK
{
    XBYTE[addr]      = (uint8_t)val;
    XBYTE[addr + 1U] = (uint8_t)(val >> 8);
    XBYTE[addr + 2U] = (uint8_t)(val >> 16);
}

void copy_timing_code(__xdata struct video_timing *dst,
                      const __code struct video_timing *src)
{
    dst->polarity   = src->polarity;
    dst->htotal     = src->htotal;
    dst->vtotal     = src->vtotal;
    dst->hactive    = src->hactive;
    dst->vactive    = src->vactive;
    dst->pixclk     = src->pixclk;
    dst->vfreq      = src->vfreq;
    dst->hoffset    = src->hoffset;
    dst->voffset    = src->voffset;
    dst->hsyncwidth = src->hsyncwidth;
    dst->vsyncwidth = src->vsyncwidth;
}

void video_reset_in_timing_1080p(void)
{
    copy_timing_code(&in_timing, &video_modes[VIDEO_MODE_1080P_IDX]);
}

#if !MS_IS_S_SERIES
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
    write_le24_reg(REG_FRACPLL_FRAC, frac);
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
    XBYTE[REG_PLL2_CTL]  |= 0x10U;
    XBYTE[REG_PLL2_SEED7] = 0x2CU;
    XBYTE[REG_PLL2_SEED8] = 0x90U;

    XBYTE[REG_PLL2_CTL] &= (uint8_t)~0x01U;
    XBYTE[REG_CLK_GATE] &= (uint8_t)~0x02U;

    XBYTE[REG_PLL2_PREDIV]  = 0x03U;
    XBYTE[REG_PLL2_FB_LSB]  = 0x01U;
    XBYTE[REG_PLL2_FB_HI]   = (hi_210m != 0U) ? 69U : 0x4AU;
    XBYTE[REG_PLL2_POSTDIV] = (XBYTE[REG_PLL2_POSTDIV] & 0x0FU) | 0xF0U;
    XBYTE[REG_PLL2_PROF9]   = 0x10U;
    XBYTE[REG_PLL2_PROF10]  = 0x04U;
    XBYTE[REG_PLL2_POSTDIV] = (XBYTE[REG_PLL2_POSTDIV] & 0xF8U)
                            | ((hi_210m != 0U) ? 0x03U : 0x04U);

    XBYTE[REG_PLL2_CTL] |= 0x01U;
    delay_units(10U);
    XBYTE[REG_CLK_GATE] |= 0x02U;

    for (retries = 0U; retries < PLL_LOCK_POLLS; retries++) {
        if ((XBYTE[REG_PLL2_LOCK] & 0x01U) != 0U)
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
    write_le16_reg(REG_RX_WIDTH_A, pitch);
    write_le16_reg(REG_RX_WIDTH_B, pitch);
    write_le24_reg(REG_RX_WIN1_START, 0x000000UL);
    write_le24_reg(REG_RX_WIN1_END,   (single_buf != 0U) ? 0x1FFFFFUL : 0x0FFFFFUL);
    write_le24_reg(REG_RX_WIN2_START, (single_buf != 0U) ? 0x000000UL : 0x100000UL);
    write_le24_reg(REG_RX_WIN2_END,   0x1FFFFFUL);
    write_le24_reg(REG_RX_WIN3_START, 0x180000UL);
    write_le24_reg(REG_RX_WIN3_END,   0x1FFFFFUL);
    if (single_buf != 0U) {
        XBYTE[REG_RX_F58E] |= 0x22U;
        XBYTE[REG_RX_F582] |= 0x80U;
    }
}

static void pll2_power_off(void) MS_SAMEBANK
{
    XBYTE[REG_PLL2_CTL]  &= (uint8_t)~0x01U;
    XBYTE[REG_CLK_GATE]  &= (uint8_t)~0x02U;
    XBYTE[REG_SLOT_HOLD] |= 0x02U;
    XBYTE[REG_SLOT_PWR1] &= (uint8_t)~0x02U;
    XBYTE[REG_SLOT_PWR2] &= (uint8_t)~0x02U;
    XBYTE[REG_PLL2_CTL]  &= (uint8_t)~0x10U;
}
#endif

void f5ed_f5cf_enable(uint8_t on)
{
    if (on != 0U) {
        XBYTE[REG_RX_F5ED] |= 0x01U;
        delay_units(200U);
        XBYTE[REG_RX_F5CF] &= (uint8_t)~0x20U;
    } else {
        XBYTE[REG_RX_F5CF] |= 0x20U;
        XBYTE[REG_RX_F5ED] &= (uint8_t)~0x01U;
    }
}

void frame_rate_mode(uint16_t in_vf, uint16_t out_vf)
{
#if MS_IS_S_SERIES
    uint8_t pm = XBYTE[XRAM_PATH_MODE];

    if ((pm & 0x02U) != 0U) {
        XBYTE[REG_RX_F58E] |= 0x22U;
        XBYTE[REG_RX_F582] |= 0x80U;
    } else if ((pm & 0x0CU) != 0U) {
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x0EU] &= (uint8_t)~0x22U;
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x02U] &= (uint8_t)~0x80U;
    } else if ((pm & 0x10U) != 0U) {
        XBYTE[REG_RX_F58E] &= (uint8_t)~0x22U;
        XBYTE[REG_RX_F582] &= (uint8_t)~0x80U;
        XBYTE[REG_S_NV12_UV_SDRAM + 0x0EU] &= (uint8_t)~0x22U;
        XBYTE[REG_S_NV12_UV_FE82] &= (uint8_t)~0x80U;
    } else if (in_vf > out_vf) {
        XBYTE[REG_RX_F58E] |= 0x22U;
        XBYTE[REG_RX_F582] |= 0x80U;
    } else {
        XBYTE[REG_RX_F58E] &= (uint8_t)~0x22U;
        XBYTE[REG_RX_F582] &= (uint8_t)~0x80U;
    }
#else
    if (frc_single_buf != 0U || in_vf > out_vf) {
        XBYTE[REG_RX_F58E] |= 0x22U;
        XBYTE[REG_RX_F582] |= 0x80U;
    } else {
        XBYTE[REG_RX_F58E] &= (uint8_t)~0x22U;
        XBYTE[REG_RX_F582] &= (uint8_t)~0x80U;
    }
#endif
}

void video_mute_set(uint8_t on)
{
    if (on != 0U) {
        XBYTE[REG_VIDEO_MUTE] |= 0x01U;
    } else {
#if MS_IS_S_SERIES
        if (video_running != 0U && (XBYTE[XRAM_PATH_MODE] & 0x02U) != 0U)
            XBYTE[REG_CAPTURE_CTL] |= 0x83U;
#endif
        XBYTE[REG_VIDEO_MUTE] &= (uint8_t)~0x01U;
    }
}

void rx_interlace_set(uint8_t interlaced)
{
#if MS_IS_S_SERIES
    uint8_t pm = XBYTE[XRAM_PATH_MODE];
    uint16_t base = ((pm & 0x0CU) != 0U) ? REG_S_MJPEG_SDRAM_BASE : 0xF580U;

    if (interlaced != 0U) {
        XBYTE[base + 0x02U] |= 0x40U;
        if ((pm & 0x10U) != 0U)
            XBYTE[REG_S_NV12_UV_FE82] |= 0x40U;
    } else {
        XBYTE[base + 0x02U] &= (uint8_t)~0x40U;
        if ((pm & 0x10U) != 0U)
            XBYTE[REG_S_NV12_UV_FE82] &= (uint8_t)~0x40U;
    }
#else
    if (interlaced != 0U) {
        XBYTE[REG_RX_F582] |= 0x40U;
        XBYTE[REG_RX_F5A4] |= 0x04U;
    } else {
        XBYTE[REG_RX_F582] &= (uint8_t)~0x40U;
        XBYTE[REG_RX_F5A4] &= (uint8_t)~0x04U;
    }
#endif
}

#if !MS_IS_S_SERIES
static uint16_t abs_diff_u16(uint16_t a, uint16_t b) MS_SAMEBANK
{
    return (a >= b) ? (uint16_t)(a - b) : (uint16_t)(b - a);
}
#endif

static void scale_in_pixclk_dc(uint8_t cd) MS_SAMEBANK
{
    if (cd == 1U) {
        vid_pclk32 = (uint32_t)in_timing.pixclk << 2;
        in_timing.pixclk = (uint16_t)(vid_pclk32 / 5UL);
    } else if (cd == 2U) {
        vid_pclk32 = (uint32_t)in_timing.pixclk << 1;
        in_timing.pixclk = (uint16_t)(vid_pclk32 / 3UL);
    } else if (cd >= 3U) {
        in_timing.pixclk >>= 1;
    }
}

void input_colour_format_apply(const __xdata struct hdmi_info *info,
                               const __xdata struct video_timing *meas)
{
#if MS_IS_S_SERIES
    uint8_t code;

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
    in_predec_4k = 0U;

    if (info->color_space == HDMI_YCBCR444)
        code = 1U;
    else if (info->color_space == HDMI_YCBCR422)
        code = 2U;
    else if (info->color_space == HDMI_YUV420)
        code = 3U;
    else
        code = 0U;

    XBYTE[REG_S_IN_FMT] = (XBYTE[REG_S_IN_FMT] & 0xFCU) | 0x10U | code;
    XBYTE[REG_S_IN_CSC] = 0x08U;

    /* Explicitly clear 0xF131[5] whenever not YUV420 to avoid stale latch state. */
    if (info->color_space == HDMI_YUV420) {
        XBYTE[REG_S_IN_WIN] |= 0x28U;
        pll_s_fixed_5();
        XBYTE[REG_CAPTURE_CTL] |= 0x10U;
        if (in_timing.hactive <= 2048U && in_timing.htotal <= 4096U) {
            in_timing.hactive    <<= 1;
            in_timing.htotal     <<= 1;
            in_timing.hoffset    <<= 1;
            in_timing.hsyncwidth <<= 1;
        }
    } else {
        XBYTE[REG_S_IN_WIN] = (XBYTE[REG_S_IN_WIN] | 0x08U) & (uint8_t)~0x20U;
        XBYTE[REG_CAPTURE_CTL] &= (uint8_t)~0x10U;
    }
#else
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
            write_le16_reg(REG_IN_HSYNC, in_timing.hsyncwidth);
            write_le16_reg(REG_IN_HWIN_END,
                           (uint16_t)(in_timing.hoffset + in_timing.hactive));
            write_le16_reg(REG_IN_HWIN_START, in_timing.hoffset);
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
#endif
}

#if MS_IS_S_SERIES
static void otg_write_win_s(uint16_t base, uint16_t hs, uint16_t he, uint16_t vs, uint16_t ve) MS_SAMEBANK
{
    write_le16_reg(base,      hs);
    write_le16_reg(base + 2U, he);
    write_le16_reg(base + 4U, vs);
    write_le16_reg(base + 6U, ve);
}
#else
static void otg_write_win(uint16_t base, uint16_t hs, uint16_t he, uint16_t vs, uint16_t ve) MS_SAMEBANK
{
    write_le16_reg(base,        hs);
    write_le16_reg(base + 2U,   he);
    write_le16_reg(base + 4U,   vs);
    write_le16_reg(base + 6U,   ve);
    write_le16_reg(base + 8U,   0U);
    write_le16_reg(base + 10U,  0U);
}
#endif

void out_timing_apply(const __xdata struct video_timing *t)
{
    uint16_t hs = t->hoffset;
    uint16_t he = (uint16_t)(hs + t->hactive);
    uint16_t vs = t->voffset;
    uint16_t ve;
#if MS_IS_S_SERIES
    uint16_t otg_ht;
    uint16_t otg_vt;
    uint16_t vblank;
    uint8_t half_h;

    half_h = (((XBYTE[XRAM_PATH_MODE] & 0x10U) != 0U
               && (t->hactive > 1920U || (t->hactive == 1920U && stream_fps > 60U)))
              || (cur_format == UVC_FMT_MJPEG && t->hactive >= 4096U)) ? 1U : 0U;
    if (half_h != 0U) {
        /* Stock dual-pixel halves only htotal and hactive; hoffset and hsync stay unhalved. */
        otg_ht = t->htotal >> 1;
        he     = (uint16_t)(hs + (t->hactive >> 1));
    } else {
        otg_ht = t->htotal;
    }

    if ((XBYTE[XRAM_PATH_MODE] & 0x10U) != 0U) {
        /* NV12 appends vactive/2 UV lines + 7-line active tail (matches silicon). */
        otg_vt = (uint16_t)(t->vtotal + (t->vactive >> 1));
        ve = (uint16_t)(vs + ((t->vactive * 3U) >> 1) + 7U);
    } else {
        otg_vt = t->vtotal;
        ve = (uint16_t)(vs + t->vactive);
    }

    write_le16_reg(REG_S_OTG_HTOTAL, otg_ht);
    write_le16_reg(REG_S_OTG_VTOTAL, otg_vt);
    write_le16_reg(REG_S_OTG_HSYNC,  t->hsyncwidth);
    write_le16_reg(REG_S_OTG_VSYNC,  t->vsyncwidth);

    otg_write_win_s(REG_S_OTG_WIN2, hs, he, vs, ve);
    otg_write_win_s(REG_S_OTG_WIN1, hs, he, vs, ve);

    vblank = (otg_vt >= ve) ? (uint16_t)(otg_vt - ve) : 0U;
    write_le16_reg(REG_S_OTG_VEND,   ve);
    write_le16_reg(REG_S_OTG_VBLANK, vblank);
#else
    uint8_t pol = (uint8_t)~(uint8_t)(t->polarity << 4);

    ve = (uint16_t)(vs + t->vactive);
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

    write_le16_reg(REG_OTG_HTOTAL, t->htotal);
    write_le16_reg(REG_OTG_VTOTAL, t->vtotal);
    write_le16_reg(REG_OTG_HSYNC,  t->hsyncwidth);
    write_le16_reg(REG_OTG_VSYNC,  t->vsyncwidth);

    otg_write_win(REG_OTG_WIN2, hs, he, vs, ve);
    otg_write_win(REG_OTG_WIN3, otg_in_hs, otg_in_he, otg_in_vs, otg_in_ve);
    otg_write_win(REG_OTG_WIN1, otg_in_hs, otg_in_he, otg_in_vs, otg_in_ve);
#endif
}

#if !MS_IS_S_SERIES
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
#endif

#if MS_IS_S_SERIES
void s_capture_ctl_apply(void)
{
    uint8_t pm = XBYTE[XRAM_PATH_MODE];

    /* Preserve bit 3 (hardware sync/mux) and bits [6:4]; clear run bits [7,1:0]. */
    XBYTE[REG_CAPTURE_CTL] &= (uint8_t)~0x83U;
    if (pm == 0x20U) {
        XBYTE[REG_CAPTURE_CTL] |= 0x08U;
        XBYTE[REG_S_PATH_F06C]  = 0x07U;
        return;
    }
    if (av_muted == 0U && (pm & 0x02U) != 0U)
        XBYTE[REG_CAPTURE_CTL] |= 0x83U;
    if ((pm & 0x11U) != 0U)
        XBYTE[REG_CAPTURE_CTL] |= 0x03U;
}

static void s_win_pll2_rearm(void) MS_SAMEBANK
{
    uint8_t pm = XBYTE[XRAM_PATH_MODE];
    uint16_t base = ((pm & 0x0CU) != 0U) ? REG_S_MJPEG_SDRAM_BASE : 0xF580U;

    if (pm != 0x20U) {
        XBYTE[base + 0x01U] &= (uint8_t)~0x01U;
        XBYTE[base + 0x0BU] &= (uint8_t)~0x80U;
    }
    pll_s_program(2U, 20000U);
    (void)source_scan();
    XBYTE[REG_RX_BLOCK] |= 0x01U;
    if (pm != 0x20U) {
        XBYTE[base + 0x01U] |= 0x01U;
        XBYTE[base + 0x0BU] |= 0x80U;
    }
}

void pixclk_set_s_10k(uint16_t clk_10k)
{
    if (clk_10k < PIXCLK_MIN_10K)
        clk_10k = PIXCLK_MIN_10K;
    if (clk_10k > PIXCLK_MAX_10K)
        clk_10k = PIXCLK_MAX_10K;
    pixel_clk_rate = clk_10k;
    if (pll3_cur_10k != pixel_clk_rate) {
        pll_s_program(3U, pixel_clk_rate);
        pll3_cur_10k = pixel_clk_rate;
    }
}
#else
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
#endif

#if MS_IS_S_SERIES
/* Matches scaler_apply_state() transparent RGB24 bypass condition (0xF136=0x0C). */
static uint8_t s_rgb24_bypass_active(void) MS_SAMEBANK
{
    uint8_t pu_neutral;

#if MS_ENABLE_OSD
    if (osd_logo_active != 0U)
        return 0U;
#endif
#if MS_ENABLE_HUD
    if (hud_active != 0U)
        return 0U;
#endif
    if (cur_format != UVC_FMT_RGB24)
        return 0U;
    if (raw_bypass_mode != 0U)
        return 1U;
    pu_neutral = (pu_val[0] == 50U && pu_val[1] == 50U
               && pu_val[2] == 50U && pu_val[3] == 50U) ? 1U : 0U;
    return (XBYTE[XRAM_PATH_MODE] == 0x20U && pu_neutral != 0U) ? 1U : 0U;
}

static void s_rgb24_bypass_sync_pu(uint8_t b, uint8_t c, uint8_t h, uint8_t s) MS_SAMEBANK
{
    uint8_t vf_ok;
    uint8_t eligible;
    uint8_t want_bp;
    uint8_t in_bp;

    if (video_running == 0U || cur_format != UVC_FMT_RGB24 || raw_bypass_mode != 0U)
        return;
    vf_ok = (in_vfreq_x100 >= out_timing.vfreq)
          ? ((uint16_t)(in_vfreq_x100 - out_timing.vfreq) < 30U)
          : ((uint16_t)(out_timing.vfreq - in_vfreq_x100) < 30U);
    eligible = (signal_present != 0U
                && rx_info.color_space == HDMI_RGB
                && (in_timing.polarity & 1U) != 0U
                && in_timing.hactive == out_timing.hactive
                && in_timing.vactive == out_timing.vactive
                && vf_ok != 0U) ? 1U : 0U;
    want_bp = (eligible != 0U
               && b == 50U && c == 50U && h == 50U && s == 50U) ? 1U : 0U;
    in_bp = (XBYTE[XRAM_PATH_MODE] == 0x20U) ? 1U : 0U;
    if (want_bp != in_bp)
        uvc_mark_vs_dirty();
}
#endif

/* Stock peaking control (REG_SHARPNESS[0]): off in MJPEG, raw bypass, or RGB24 bypass. */
void sharpness_apply(void)
{
    uint8_t on = 0U;

    if (cfg_live.sharpness != 0U
        && cur_format != UVC_FMT_MJPEG
        && (raw_bypass_mode & RAW_BYPASS_VEHC_BIT) == 0U
#if MS_IS_S_SERIES
        && s_rgb24_bypass_active() == 0U
#endif
    ) {
        on = 1U;
    }
    if (on != 0U)
        XBYTE[REG_SHARPNESS] |= 0x01U;
    else
        XBYTE[REG_SHARPNESS] &= (uint8_t)~0x01U;
}

/* Clean VEHC bypass and sharpness policy:
 * - Sharpness driven by cfg_live.sharpness (off by default, eliminates stock ringing halos).
 * - Always bypass VEHC (LUMA_PROC/CHROMA_PROC = 0x11) in raw_bypass_mode, S-series
 *   transparent RGB24 bypass, or whenever PU sliders are neutral and stock MJPEG VEHC
 *   midpoint mode is off (avoids neutral VEHC -1 LSB chroma loss on YCbCr/limited video).
 * - Engage VEHC (0x00) only when any PU slider moves off 50 or stock MJPEG VEHC mode is on. */
void vehc_range_apply(void)
{
    uint8_t pu_neutral;

    sharpness_apply();
    if ((raw_bypass_mode & RAW_BYPASS_VEHC_BIT) != 0U
#if MS_IS_S_SERIES
        || s_rgb24_bypass_active() != 0U
#endif
    ) {
#if !MS_IS_S_SERIES
        XBYTE[REG_SCALER_STROBE] |= 0x80U;
#endif
        XBYTE[REG_LUMA_PROC]      = 0x11U;
        XBYTE[REG_CHROMA_PROC]    = 0x11U;
        return;
    }
#if !MS_IS_S_SERIES
    XBYTE[REG_SCALER_STROBE] &= (uint8_t)~0x80U;
#endif

    pu_neutral = (pu_val[0] == 50U && pu_val[1] == 50U
               && pu_val[2] == 50U && pu_val[3] == 50U) ? 1U : 0U;
    if (pu_neutral == 0U
        || (cfg_live.mjpeg_vehc_mode != 0U && cur_format == UVC_FMT_MJPEG)) {
        XBYTE[REG_LUMA_PROC]   = 0x00U;
        XBYTE[REG_CHROMA_PROC] = 0x00U;
    } else {
        XBYTE[REG_LUMA_PROC]   = 0x11U;
        XBYTE[REG_CHROMA_PROC] = 0x11U;
    }
}

static uint8_t vehc_scale_pu(uint8_t v, uint8_t bias) MS_SAMEBANK
{
    uint16_t num;

    if (v < 50U) {
        num = (uint16_t)v * 128U + 25U;
    } else {
        num = (uint16_t)(v - 50U) * 127U + 25U;
        bias ^= 0x80U;
    }
    return (uint8_t)((uint8_t)(num / 50U) + bias);
}

void vehc_apply_pu(uint8_t dirty_mask, uint8_t brt, uint8_t con, uint8_t hue, uint8_t sat)
{
    if (cfg_live.mjpeg_vehc_mode != 0U
        && cur_format == UVC_FMT_MJPEG
        && brt == 50U && con == 50U && hue == 50U && sat == 50U) {
        if (dirty_mask & 0x01U) XBYTE[REG_BRIGHTNESS] = (uint8_t)(256U - 11U);
        if (dirty_mask & 0x02U) XBYTE[REG_CONTRAST]   = 148U;
        if (dirty_mask & 0x04U) XBYTE[REG_HUE]        = 0U;
        if (dirty_mask & 0x08U) XBYTE[REG_SATURATION] = 180U;
        return;
    }
    /* Neutral calibration gains: brightness=0, contrast=128, saturation=128, hue=0. */
    if (dirty_mask & 0x01U) XBYTE[REG_BRIGHTNESS] = vehc_scale_pu(brt, 0x80U);
    if (dirty_mask & 0x02U) XBYTE[REG_CONTRAST]   = vehc_scale_pu(con, 0x00U);
    if (dirty_mask & 0x04U) XBYTE[REG_HUE]        = vehc_scale_pu(hue, 0x80U);
    if (dirty_mask & 0x08U) XBYTE[REG_SATURATION] = vehc_scale_pu(sat, 0x00U);
}

void video_init(void)
{
    /* 1. Pre-PLL and pad setup */
#if MS_IS_S_SERIES
    XBYTE[REG_S_MJPEG_TICK_F151] |= 0xFFU;
    XBYTE[REG_S_MJPEG_TICK_F150]  = 0x40U;
    XBYTE[REG_SYS_GATE]          |= 0x20U;
    XBYTE[REG_DDC_PAD_F016]      |= 0x40U;
    pixel_clk_rate = 16000U;
    XBYTE[REG_SYS_F008] &= 0xFBU;
    XBYTE[REG_CLK_GATE] |= 0x3FU;
    pll_s_program(3U, pixel_clk_rate);
    pll3_cur_10k = pixel_clk_rate;
    pll_s_program(2U, 20000U);
#else
    pixel_clk_rate = PIXCLK_MIN_10K;
    pixclk_div_reg = 2U;
    eq_tap_valid = 0U;
    pll2_rate_hi = 0U;
    frc_single_buf = 0U;
    XBYTE[REG_SYS_F008] &= 0xFBU;
    pixel_pll_program(pixel_clk_rate);
    pixclk_wait_ready();
    pll2_enable(0U);

    XBYTE[REG_PAD_F017] = 0x22U;
    XBYTE[REG_PAD_F018] = 0x22U;
    XBYTE[REG_PAD_F019] = 0x22U;
    XBYTE[REG_PAD_F01A] = 0x22U;
    XBYTE[REG_PAD_F01B] = 0x88U;
    XBYTE[REG_PAD_F01C] = 0x88U;
    XBYTE[REG_PAD_F01D] = 0x82U;
    XBYTE[REG_UNIT_OFF] |= 0x16U;
#endif

    /* 2. DWC HDMI RX core & Synopsys PHY Gen3 init */
    hdmirx_init((uint32_t)MS_CPU_MHZ * 1000000UL);

    /* 3. Input staging, RX/SDRAM front-end, and analog EQ sweep */
#if MS_IS_S_SERIES
    XBYTE[REG_S_IN_FMT]  = 0x10U;
    XBYTE[REG_S_IN_WIN]  = 0x08U;
    XBYTE[REG_S_IN_CSC]  = 0x08U;
    XBYTE[REG_S_IN_OUT]  = 0x00U;
    XBYTE[XRAM_PATH_MODE] = 0x01U;
    (void)source_scan();
    XBYTE[REG_RX_F583]    = 0x0DU;
#else
    XBYTE[REG_IN_WIN_CTRL]  |= 0x01U;
    XBYTE[REG_IN_FORMAT_A]  |= 0x10U;
    XBYTE[REG_IN_PIXEL_REP] |= 0x0AU;

    XBYTE[REG_PATH_STATE]   = 0x33U;
    XBYTE[REG_SYS_F003]    |= 0x40U;
    XBYTE[REG_USB_RST_CTL] |= 0x40U;
    XBYTE[REG_PATH_STATE]   = 0x23U;

    XBYTE[REG_RX_F5EA] &= (uint8_t)~0x06U;
    XBYTE[REG_RX_F5E5]  = 0x51U;
    XBYTE[REG_RX_F508] &= (uint8_t)~0x70U;
    XBYTE[REG_RX_F507] |= 0x04U;
    XBYTE[REG_RX_F513]  = (XBYTE[REG_RX_F513] & (uint8_t)~0x3FU) | 0x32U;
    XBYTE[REG_RX_F510]  = (XBYTE[REG_RX_F510] & (uint8_t)~0x07U) | 0x01U;
    XBYTE[REG_RX_F513] &= (uint8_t)~0x0FU;
    XBYTE[REG_RX_F510] |= 0x08U;
    XBYTE[REG_RX_F514] &= (uint8_t)~0x02U;

    f5ed_f5cf_enable(1U);
    if (source_scan() != 0U) {
        eq_tap_cache[0] = XBYTE[REG_RX_EQ_TAP] & 0x1FU;
        eq_tap_valid = 0x01U;
    }
    XBYTE[REG_RX_F583]    = 0x10U;
#endif

    XBYTE[REG_RX_F58C]    = 0x25U;
    XBYTE[REG_FRONT_F056] |= 0x01U;
#if MS_IS_S_SERIES
    write_le16_reg(REG_RX_WIDTH_A, 960U);
    write_le16_reg(REG_RX_WIDTH_B, 960U);
    write_le24_reg(REG_RX_WIN1_START, 0x000000UL);
    write_le24_reg(REG_RX_WIN1_END,   0x0FFFFFUL);
    write_le24_reg(REG_RX_WIN2_START, 0x100000UL);
    write_le24_reg(REG_RX_WIN2_END,   0x1FFFFFUL);
    write_le24_reg(REG_RX_WIN3_START, 0x180000UL);
    write_le24_reg(REG_RX_WIN3_END,   0x1FFFFFUL);
#else
    video_frc_win_apply(0U, 960U);
#endif
    XBYTE[REG_RX_F581] |= 0x20U;
    XBYTE[REG_RX_F581] |= 0x01U;
    XBYTE[REG_RX_F58B] |= 0x80U;

    /* 4. VEHC defaults and colorbar test pattern */
#if !MS_IS_S_SERIES
    XBYTE[REG_PIC_F65F]    = (XBYTE[REG_PIC_F65F] & (uint8_t)~0x3FU) | 0x06U;
    XBYTE[REG_PIC_F65A]   &= (uint8_t)~0x7EU;
    XBYTE[REG_OTG_BORDER_Y]    = 0x10U;
    XBYTE[REG_OTG_BORDER_CB]   = 0x80U;
    XBYTE[REG_OTG_BORDER_CR]   = 0x80U;
    XBYTE[REG_OTG_BORDER_CTRL] = 0x02U;
#endif
    XBYTE[REG_PIC_F6B5]   &= (uint8_t)~0x02U;
    XBYTE[REG_PIC_F6B4]    = 0x7AU;
    pu_val[0] = cfg_live.pu_def[0];
    pu_val[1] = cfg_live.pu_def[1];
    pu_val[2] = cfg_live.pu_def[2];
    pu_val[3] = cfg_live.pu_def[3];
    XBYTE[REG_SHARPNESS]   = 0x00U;
    vehc_apply_pu(0x0FU, pu_val[0], pu_val[1], pu_val[2], pu_val[3]);
    vehc_range_apply();
    XBYTE[REG_TST_PAT_SEL] &= (uint8_t)~0x1FU;
    XBYTE[REG_VIDEO_MUTE]  |= 0x01U;

    /* 5. Seed valid progressive timing, MJPEG Q-table, audio, HDMI TX, scaler + recycle */
    in_predec_4k = 0U;
    usb_was_asleep = 0U;
    mjpeg_init();
    audio_init();
#if MS_HAS_HDMI_TX
    hdmi_tx_init();
    edid_filter_init();
#endif
    video_reset_in_timing_1080p();
    copy_timing_code(&out_timing, &video_modes[VIDEO_MODE_1080P_IDX]);
    in_vfreq_x100 = 6000U;
    stream_fps = 60U;
    scaler_window_apply();
    out_timing_apply(&out_timing);
#if MS_IS_S_SERIES
    XBYTE[REG_CLK_GATE]     |= 0x3FU;
    /* Gate PLL2/PLL3 off after initial SDRAM calibration until a stream starts. */
    pll_s_enable(2U, 0U);
    pll_s_enable(3U, 0U);
    pll3_cur_10k = 0U;
#else
    output_recycle_twice();

    XBYTE[REG_PATH_STATE]    = 0x32U;
    XBYTE[REG_UNIT_OFF]     |= 0x01U;
    XBYTE[REG_PAD_F010]      = 0x44U;
    XBYTE[REG_PAD_F011]      = 0x44U;
    XBYTE[REG_PAD_F012]      = 0x44U;
    XBYTE[REG_PAD_F013]      = 0x04U;
    f5ed_f5cf_enable(0U);
    pll2_power_off();
    fracpll_enable(0U);
#endif

    /* 6. Load open fallback EDID into 0xF900..0xF9FF with non-blocking boot HPD hold */
    edid_init();

#if MS_IS_S_SERIES
    XBYTE[REG_CAPTURE_CTL] &= 0x0CU;
#else
    XBYTE[REG_CAPTURE_CTL] = 0x00U;
#endif
    video_running = 0U;
    EX1 = 1;
}

static uint8_t clamp_settle_ms(uint16_t fps, uint8_t max_ms) MS_SAMEBANK
{
    uint16_t ms;

    if (fps == 0U)
        return max_ms;
    ms = 1000U / fps;
    if (ms < 1U)
        return 1U;
    if (ms > max_ms)
        return max_ms;
    return (uint8_t)ms;
}

uint8_t video_restart_begin(__xdata uint8_t *settle_ms)
{
    uint8_t st;
    uint8_t saved_ea;
    uint16_t in_fps;
#if MS_IS_S_SERIES
    uint8_t p;
#if MS_ENABLE_OSD
    uint8_t osd_pre;
    uint8_t saved_f008;
    uint16_t saved_pclk;
#elif MS_ENABLE_HUD
    uint8_t hud_pre;
    uint8_t saved_f008;
    uint16_t saved_pclk;
#endif
#else
    uint8_t hi_res;
#endif

    st = (uint8_t)((XBYTE[REG_VIDEO_MUTE] << 7) | (XBYTE[REG_TST_PAT_SEL] & 0x1FU));
    XBYTE[REG_TST_PAT_SEL] &= (uint8_t)~0x1FU;
    XBYTE[REG_VIDEO_MUTE]  |= 0x01U;

#if MS_IS_S_SERIES
#if MS_ENABLE_OSD
    osd_pre = osd_logo_active;
    saved_f008 = XBYTE[REG_SYS_F008] & 0x04U;
    saved_pclk = (pixel_clk_rate != 0U) ? pixel_clk_rate : 16000U;
    if (osd_pre != 0U) {
        uint16_t draw_pclk = (saved_pclk >= 30000U) ? 16000U : saved_pclk;
        XBYTE[REG_SYS_F008] &= (uint8_t)~0x04U;
        if (pll3_cur_10k != draw_pclk) {
            pll_s_program(3U, draw_pclk);
            pll3_cur_10k = draw_pclk;
        }
    } else
#elif MS_ENABLE_HUD
    hud_pre = hud_active;
    saved_f008 = XBYTE[REG_SYS_F008] & 0x04U;
    saved_pclk = (pixel_clk_rate != 0U) ? pixel_clk_rate : 16000U;
    if (hud_pre != 0U) {
        uint16_t draw_pclk = (saved_pclk >= 30000U) ? 16000U : saved_pclk;
        XBYTE[REG_SYS_F008] &= (uint8_t)~0x04U;
        if (pll3_cur_10k != draw_pclk) {
            pll_s_program(3U, draw_pclk);
            pll3_cur_10k = draw_pclk;
        }
    } else
#endif
    {
        uint16_t pclk = (pixel_clk_rate != 0U) ? pixel_clk_rate : 16000U;
        if (pll3_cur_10k != pclk) {
            pll_s_program(3U, pclk);
            pll3_cur_10k = pclk;
        }
    }
    pll_s_program(2U, 20000U);
    if (rx_info.color_space == HDMI_YUV420 && signal_present != 0U) {
        pll_s_fixed_5();
        XBYTE[REG_CAPTURE_CTL] |= 0x10U;
    } else {
        XBYTE[REG_CAPTURE_CTL] &= (uint8_t)~0x10U;
    }

    XBYTE[REG_SYS_F003]    |= 0xFCU;
    XBYTE[REG_USB_RST_CTL] |= 0xFCU;
    XBYTE[REG_SYS_F004]     = (XBYTE[REG_SYS_F004] & (uint8_t)~0x10U) | 0x6FU;
    XBYTE[REG_SYS_F00C]     = (XBYTE[REG_SYS_F00C] & (uint8_t)~0x04U) | 0x7BU;
#else
    hi_res = video_is_hi_res();
    pixel_pll_program(pixel_clk_rate);
    pixclk_wait_ready();
    XBYTE[REG_PIXCLK_DIV] = pixclk_div_reg;
    pll2_enable(hi_res);

    XBYTE[REG_SYS_F003]    |= 0xFCU;
    XBYTE[REG_SYS_F004]    |= 0x01U;
    XBYTE[REG_USB_RST_CTL] |= 0xFCU;
    XBYTE[REG_SYS_F00C]    |= 0x01U;
#endif

    f5ed_f5cf_enable(1U);
    XBYTE[REG_PATH_STATE]    = 0x23U;
    XBYTE[REG_UNIT_OFF]     &= (uint8_t)~0x01U;
#if !MS_IS_S_SERIES
    sdram_eq_tap_apply(hi_res);
#endif
    XBYTE[REG_RX_BLOCK]     |= 0x01U;
    XBYTE[REG_CAP_HOLD_F050] &= (uint8_t)~0x01U;

    /* Re-program OTG/scaler with clocks and resets up so stop->restart latches cleanly. */
#if MS_IS_S_SERIES
    scaler_window_apply();
    if ((XBYTE[XRAM_PATH_MODE] & 0x0CU) != 0U) {
        XBYTE[REG_SYS_F004] |= 0x10U;
        XBYTE[REG_SYS_F00C] |= 0x04U;
    }
    out_timing_apply(&out_timing);
#if MS_ENABLE_OSD
    if (osd_pre != 0U) {
        /* Draw complete OSD splash before unparking capture/Stage-2/MJPEG or
         * engaging high-rate 0xF008[2] / >=300 MHz PLL3. */
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x07U;
        XBYTE[REG_CAP_WIN_F04D]  &= 0x9FU;
        XBYTE[REG_CAPTURE_CTL]   &= (uint8_t)~0x83U;
        mjpeg_encoder_disable();
        s_win_pll2_rearm();
        XBYTE[REG_RX_F510] &= (uint8_t)~0x08U;
        osd_draw_frame_now();
        if (pll3_cur_10k != saved_pclk) {
            pll_s_program(3U, saved_pclk);
            pll3_cur_10k = saved_pclk;
        }
        if (saved_f008 != 0U)
            XBYTE[REG_SYS_F008] |= 0x04U;
    }
#elif MS_ENABLE_HUD
    if (hud_pre != 0U) {
        /* Draw complete HUD frame before unparking capture/Stage-2/MJPEG. */
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x07U;
        XBYTE[REG_CAP_WIN_F04D]  &= 0x9FU;
        XBYTE[REG_CAPTURE_CTL]   &= (uint8_t)~0x83U;
        mjpeg_encoder_disable();
        s_win_pll2_rearm();
        XBYTE[REG_RX_F510] &= (uint8_t)~0x08U;
        hud_draw_frame_now();
        if (pll3_cur_10k != saved_pclk) {
            pll_s_program(3U, saved_pclk);
            pll3_cur_10k = saved_pclk;
        }
        if (saved_f008 != 0U)
            XBYTE[REG_SYS_F008] |= 0x04U;
    }
#endif
#else
    scaler_window_apply();
    out_timing_apply(&out_timing);
#endif

    if (cur_format == UVC_FMT_MJPEG) {
#if MS_IS_S_SERIES
        XBYTE[REG_CAP_PATH_F04C] = (XBYTE[REG_CAP_PATH_F04C] & (uint8_t)~0x06U)
                                 | (((XBYTE[XRAM_PATH_MODE] & 0x0CU) != 0U) ? 0x06U : 0x02U);
#else
        XBYTE[REG_CAP_PATH_F04C] |= 0x02U;
#endif
        saved_ea = EA ? 1U : 0U;
        EA = 0;
        mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
        if (saved_ea != 0U)
            EA = 1;
    } else {
#if MS_IS_S_SERIES
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x06U;
#else
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x02U;
#endif
        mjpeg_encoder_disable();
    }

#if MS_IS_S_SERIES
    s_capture_ctl_apply();
    XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
    XBYTE[REG_SCALER_STROBE] |= 0x01U;
    XBYTE[REG_OTG_STROBE]    |= 0x01U;
    for (p = 0U; p < OTG_STROBE_POLLS; p++) {
        if ((XBYTE[REG_OTG_STROBE] & 0x01U) == 0U)
            break;
        delay_units(1U);
    }
#if MS_ENABLE_OSD
    if (osd_pre != 0U) {
        if (cur_format == UVC_FMT_MJPEG) {
            XBYTE[REG_CAP_PATH_F04C] &= 0xF8U;
            saved_ea = EA ? 1U : 0U;
            EA = 0;
            mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
            XBYTE[REG_CAP_PATH_F04C] |= 0x03U;
            if (saved_ea != 0U)
                EA = 1;
        } else {
            XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
        }
        if (osd_logo_active != 0U && osd_row_idx == OSD_ROW_DONE) {
            *settle_ms = 0U;
            return st;
        }
    } else
#elif MS_ENABLE_HUD
    if (hud_pre != 0U) {
        if (cur_format == UVC_FMT_MJPEG) {
            XBYTE[REG_CAP_PATH_F04C] &= 0xF8U;
            saved_ea = EA ? 1U : 0U;
            EA = 0;
            mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
            XBYTE[REG_CAP_PATH_F04C] |= 0x03U;
            if (saved_ea != 0U)
                EA = 1;
        } else {
            XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
        }
        if (hud_active != 0U && hud_drawn != 0U) {
            *settle_ms = 0U;
            return st;
        }
    } else
#endif
    {
        XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
        s_win_pll2_rearm();
        if (cur_format == UVC_FMT_MJPEG && signal_present == 0U) {
            XBYTE[REG_CAP_PATH_F04C] &= 0xF8U;
            saved_ea = EA ? 1U : 0U;
            EA = 0;
            mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
            XBYTE[REG_CAP_PATH_F04C] |= ((XBYTE[XRAM_PATH_MODE] & 0x0CU) != 0U) ? 0x07U : 0x03U;
            if (saved_ea != 0U)
                EA = 1;
        }
    }
#else
    XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
    XBYTE[REG_CAPTURE_CTL]   |= 0x03U;
    XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
    XBYTE[REG_SCALER_STROBE] |= 0x01U;
    XBYTE[REG_OTG_STROBE]    |= 0x01U;
#endif

    in_fps = in_vfreq_x100 / 100U;
    *settle_ms = (uint8_t)(clamp_settle_ms(in_fps, 50U)
                           + clamp_settle_ms((uint16_t)stream_fps, 100U));
    return st;
}

void video_restart_finish(uint8_t saved_st)
{
    (void)saved_st;
#if MS_IS_S_SERIES && MS_ENABLE_OSD
    if (osd_logo_active != 0U && osd_row_idx == OSD_ROW_DONE) {
        video_mute_set(0U);
    } else
#elif MS_IS_S_SERIES && MS_ENABLE_HUD
    if (hud_active != 0U && hud_drawn != 0U) {
        video_mute_set(0U);
    } else
#endif
    if (signal_present == 0U || av_muted != 0U) {
        XBYTE[REG_TST_PAT_SEL] &= (uint8_t)~0x1FU;
        video_mute_set(1U);
    } else {
        video_mute_set(0U);
    }

    {
        uint8_t saved_ea = EA ? 1U : 0U;
        EA = 0;
        frame_count = 0U;
        if (saved_ea != 0U)
            EA = 1;
    }
}

void video_path_stop(void)
{
#if MS_IS_S_SERIES && MS_ENABLE_OSD
    osd_logo_exit();
#elif MS_IS_S_SERIES && MS_ENABLE_HUD
    hud_exit();
#endif
    XBYTE[REG_VIDEO_MUTE]    |= 0x01U;
    XBYTE[REG_CAP_WIN_F04D]  &= 0x9FU;
#if MS_IS_S_SERIES
    XBYTE[REG_CAPTURE_CTL]   &= 0x0CU;
    XBYTE[REG_CAP_PATH_F04C] &= 0xF8U;
    XBYTE[REG_SYS_F008]      &= (uint8_t)~0x04U;
    XBYTE[REG_RX_SYS_F065]   &= (uint8_t)~0x01U;
    XBYTE[REG_S_SC_F660]     &= (uint8_t)~0x01U;
    XBYTE[REG_S_PATH_F06C]    = (XBYTE[REG_S_PATH_F06C] & (uint8_t)~0x01U) | 0x06U;
    XBYTE[REG_S_PATH_F06D]   |= 0x20U;
    XBYTE[REG_S_PATH_F06E]   &= 0xF8U;
    XBYTE[REG_S_PATH_F06F]   &= 0xF0U;
    XBYTE[REG_S_IN_OUT]      &= 0xF3U;
    XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x01U] &= (uint8_t)~0x2BU;
    XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x0BU] &= (uint8_t)~0xA0U;
#else
    XBYTE[REG_CAPTURE_CTL]   &= (uint8_t)~0x03U;
    XBYTE[REG_CAP_PATH_F04C] &= 0xFCU;
#endif
    mjpeg_encoder_disable();
    XBYTE[REG_CAP_HOLD_F050] |= 0x01U;
    XBYTE[REG_USB_RST_CTL]   &= 0xDFU;
    XBYTE[REG_RX_STREAM_KICK] |= 0x01U;
    XBYTE[REG_PATH_STATE]     = 0x32U;
    XBYTE[REG_UNIT_OFF]      |= 0x01U;
    delay_units(5U);
    f5ed_f5cf_enable(0U);
#if MS_IS_S_SERIES
    /* Power down video PLL2/PLL3 while preserving 0xF00D (UAC audio) and HDMI TX PHY. */
    pll_s_enable(2U, 0U);
    pll_s_enable(3U, 0U);
    pll3_cur_10k = 0U;
    /* S-series stop masks preserve USB reset bits [2:0], ASP/I2S bit 5, and bit 7. */
    XBYTE[REG_USB_RST_CTL] &= 0x07U;
    XBYTE[REG_SYS_F003]    &= 0x07U;
    XBYTE[REG_SYS_F00C]    &= 0xA0U;
    XBYTE[REG_SYS_F004]    &= 0xA0U;
#else
    pll2_power_off();
    fracpll_enable(0U);
    XBYTE[REG_PIXCLK_DIV] = 0x00U;
    /* Preserve USB reset bits [1:0] in REG_USB_RST_CTL (0xF00B) and REG_SYS_F003. */
    XBYTE[REG_USB_RST_CTL] &= 0x03U;
    XBYTE[REG_SYS_F00C]    &= 0xFEU;
    XBYTE[REG_SYS_F003]    &= 0x03U;
    XBYTE[REG_SYS_F004]    &= 0xFEU;
#endif
}

uint8_t video_capture_pause(void)
{
    if (video_running == 0U || (XBYTE[REG_SYS_F004] & 0x01U) == 0U)
        return 0U;
    XBYTE[REG_CAP_WIN_F04D]  &= 0x9FU;
#if MS_IS_S_SERIES
    XBYTE[REG_CAPTURE_CTL]   &= (uint8_t)~0x83U;
#else
    XBYTE[REG_CAPTURE_CTL]   &= (uint8_t)~0x03U;
#endif
    XBYTE[REG_CAP_PATH_F04C] &= 0xFEU;
    XBYTE[REG_CAP_HOLD_F050] |= 0x01U;
    XBYTE[REG_USB_RST_CTL]   &= 0x7FU;
    XBYTE[REG_SYS_F00C]      &= 0xFEU;
    return 1U;
}

void video_capture_resume(void)
{
#if MS_IS_S_SERIES
    uint8_t p;
#endif

    XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
    XBYTE[REG_USB_RST_CTL]   |= 0x80U;
#if MS_IS_S_SERIES
    if ((XBYTE[XRAM_PATH_MODE] & 0x0CU) != 0U) {
        XBYTE[REG_SYS_F004] |= 0x10U;
        XBYTE[REG_SYS_F00C] |= 0x05U;
    } else {
        XBYTE[REG_SYS_F004] &= (uint8_t)~0x10U;
        XBYTE[REG_SYS_F00C]  = (XBYTE[REG_SYS_F00C] & (uint8_t)~0x04U) | 0x01U;
    }
    if (cur_format == UVC_FMT_MJPEG) {
        XBYTE[REG_CAP_PATH_F04C] = (XBYTE[REG_CAP_PATH_F04C] & (uint8_t)~0x06U)
                                 | (((XBYTE[XRAM_PATH_MODE] & 0x0CU) != 0U) ? 0x07U : 0x03U);
    } else {
        XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
    }
    s_capture_ctl_apply();
    XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
    XBYTE[REG_SCALER_STROBE] |= 0x01U;
    XBYTE[REG_OTG_STROBE]    |= 0x01U;
    for (p = 0U; p < OTG_STROBE_POLLS; p++) {
        if ((XBYTE[REG_OTG_STROBE] & 0x01U) == 0U)
            break;
        delay_units(1U);
    }
#else
    XBYTE[REG_SYS_F00C]      |= 0x01U;
    XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
    XBYTE[REG_CAPTURE_CTL]   |= 0x03U;
    XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
    XBYTE[REG_SCALER_STROBE] |= 0x01U;
    XBYTE[REG_OTG_STROBE]    |= 0x01U;
#endif
}

#if !MS_IS_S_SERIES
void video_aspect_reapply(void)
{
    uint8_t cap_active = video_capture_pause();

    scaler_window_apply();
    out_timing_apply(&out_timing);
    if (cap_active != 0U)
        video_capture_resume();
}

#define STALL_POLLS             1428U

static void capture_restart(void) MS_SAMEBANK
{
    uint8_t saved_ea;

    XBYTE[REG_CAP_WIN_F04D]  &= 0x9FU;
    XBYTE[REG_CAPTURE_CTL]   &= (uint8_t)~0x03U;
    XBYTE[REG_CAP_PATH_F04C] &= 0xFEU;
    XBYTE[REG_CAP_HOLD_F050] |= 0x01U;
    XBYTE[REG_USB_RST_CTL]   &= 0x7FU;
    XBYTE[REG_SYS_F00C]      &= 0xFEU;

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
    XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
    XBYTE[REG_CAPTURE_CTL]   |= 0x03U;
    XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
    XBYTE[REG_SCALER_STROBE] |= 0x01U;
    XBYTE[REG_OTG_STROBE]    |= 0x01U;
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
#endif

/* Main-loop stream/PU/UAC sync (placed in BANK0 to preserve HOME headroom). */
void stream_state_sync(void)
{
    uint8_t want;
    uint8_t live;
    uint8_t dirty;
#if MS_IS_S_SERIES
    uint8_t vrun;
    uint8_t stop_pend;
#endif
    uint8_t b, c, h, s;
    uint8_t saved_st;
    uint8_t asleep;
    __xdata uint8_t settle_ms;

    EA = 0;
    asleep = dwc.dev_asleep;
    EA = 1;
    if (asleep != 0U) {
        if (usb_was_asleep == 0U) {
            usb_was_asleep = 1U;
            audio_mute_update();
            if (video_running != 0U) {
                video_running = 0U;
                video_path_stop();
            }
        }
        return;
    }
    if (usb_was_asleep != 0U) {
        usb_was_asleep = 0U;
        EA = 0;
        aud_mute_dirty = 1U;
#if MS_IS_S_SERIES
        aud_cfg_dirty = 1U;
#endif
        vs_dirty = 1U;
        EA = 1;
    }

#if MS_IS_S_SERIES
    /* Apply S-series UAC alt rate/channel/bitwidth updates outside EA=0, keeping
     * aud_cfg_dirty set until hardware setup completes so ISO IN never starts early. */
    if (aud_cfg_dirty != 0U) {
        uint8_t applied_alt;
        EA = 0;
        applied_alt = alt_aud;
        EA = 1;
        audio_s_apply_alt();
        EA = 0;
        if (alt_aud == applied_alt)
            aud_cfg_dirty = 0U;
        EA = 1;
    }
#endif

    /* Apply UAC mute updates outside EA=0. */
    if (aud_mute_dirty != 0U) {
        EA = 0;
        aud_mute_dirty = 0U;
        EA = 1;
        audio_mute_update();
    }

    /* Apply PU VEHC updates in main loop; exit/enter auto RGB24 bypass on neutrality edge. */
    if (pu_dirty != 0U) {
        EA = 0;
        dirty = pu_dirty;
        pu_dirty = 0U;
        b = pu_val[0];
        c = pu_val[1];
        h = pu_val[2];
        s = pu_val[3];
        EA = 1;
        vehc_apply_pu(dirty, b, c, h, s);
        vehc_range_apply();
#if MS_IS_S_SERIES
        s_rgb24_bypass_sync_pu(b, c, h, s);
#endif
    }

    /* Keep EA=0 strictly around shared DWC3/EP7 handoffs, never across PLL/video spins. */
    want = uvc_want_stream();
    EA = 0;
    if (want != 0U) {
        if (dwc.usb_state == USB_STATE_CONFIGURED
            && (dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_ENABLED)
            && !(dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_TRANSFER_STARTED)) {
            uvc_stream_start(0U);
        }
    } else {
        if ((dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_TRANSFER_STARTED)
            || stream_live != 0U) {
            uvc_stream_stop_ep7();
        }
    }
    live = stream_live;
    dirty = vs_dirty;
#if MS_IS_S_SERIES
    vrun = video_running;
    stop_pend = video_stop_pending;
    if (stop_pend != 0U)
        video_stop_pending = 0U;
    if (dirty != 0U && vrun == 0U && live != 0U && want != 0U)
        vs_dirty = 0U;
#else
    if (dirty != 0U && video_running == 0U && live != 0U && want != 0U)
        vs_dirty = 0U;
#endif
    EA = 1;

#if MS_IS_S_SERIES
    if ((vrun != 0U || stop_pend != 0U) && (live == 0U || want == 0U)) {
        video_running = 0U;
        video_path_stop();
        return;
    }
    if (vrun == 0U && live != 0U && want != 0U) {
        if (stop_pend != 0U)
            video_path_stop();
#if MS_ENABLE_OSD
        osd_stream_prepare();
        if (dirty != 0U || stop_pend != 0U || osd_logo_active != 0U)
            frame_rate_apply();
#elif MS_ENABLE_HUD
        hud_stream_prepare();
        if (dirty != 0U || stop_pend != 0U || hud_active != 0U)
            frame_rate_apply();
#else
        if (dirty != 0U || stop_pend != 0U)
            frame_rate_apply();
#endif
#else
    if (video_running != 0U && (live == 0U || want == 0U)) {
        video_running = 0U;
        video_path_stop();
        return;
    }
    if (video_running == 0U && live != 0U && want != 0U) {
        if (dirty != 0U)
            frame_rate_apply();
#endif
        saved_st = video_restart_begin(&settle_ms);
        video_running = 1U;
        /* Keep USB INT0 and timers responsive across the frame settle delay. */
        while (settle_ms != 0U) {
            if (stream_live == 0U || uvc_want_stream() == 0U || vs_dirty != 0U
#if MS_IS_S_SERIES
                || video_stop_pending != 0U
#endif
                )
                break;
            spin2(1U);
            settle_ms--;
        }
        want = uvc_want_stream();
        EA = 0;
        live = stream_live;
        dirty = vs_dirty;
#if MS_IS_S_SERIES
        stop_pend = video_stop_pending;
        if (live == 0U || want == 0U || dirty != 0U || stop_pend != 0U)
            video_stop_pending = 0U;
#endif
        EA = 1;
#if MS_IS_S_SERIES
        if (live != 0U && want != 0U && dirty == 0U && stop_pend == 0U) {
#else
        if (live != 0U && want != 0U && dirty == 0U) {
#endif
            video_restart_finish(saved_st);
        } else {
            video_running = 0U;
            video_path_stop();
        }
        return;
    }
#if MS_IS_S_SERIES
    if (dirty != 0U && vrun != 0U && live != 0U && want != 0U) {
#else
    if (dirty != 0U && video_running != 0U && live != 0U && want != 0U) {
#endif
        video_running = 0U;
        video_path_stop();
    }
}

/* Main-loop config consumer body (BANK0): applies snapshot claimed under EA=0 in cfg.c. */
void cfg_apply_claimed(void)
{
    uint8_t dirty = cfg_claim.dirty;
    uint8_t dirty2 = cfg_claim.dirty2;
    uint8_t pu_mask = cfg_claim.pu_mask;
    uint8_t b, c, h, s;
    uint8_t q_def;
    uint8_t row;

    if (dirty & CFG_DIRTY_NOSIG) {
        nosig_mode = cfg_live.nosig_mode;
        if (signal_present == 0U && video_running != 0U)
            uvc_mark_vs_dirty();
    }

    if (dirty & CFG_DIRTY_PU) {
        b = cfg_live.pu_def[0];
        c = cfg_live.pu_def[1];
        h = cfg_live.pu_def[2];
        s = cfg_live.pu_def[3];
        EA = 0;
        if (pu_mask & 0x01U) pu_val[0] = b;
        if (pu_mask & 0x02U) pu_val[1] = c;
        if (pu_mask & 0x04U) pu_val[2] = h;
        if (pu_mask & 0x08U) pu_val[3] = s;
        EA = 1;
    }

    if (dirty & (CFG_DIRTY_PU | CFG_DIRTY_MJPEG_VEHC | CFG_DIRTY_SHARPNESS)) {
        EA = 0;
        b = pu_val[0];
        c = pu_val[1];
        h = pu_val[2];
        s = pu_val[3];
        EA = 1;
    } else {
        b = 50U;
        c = 50U;
        h = 50U;
        s = 50U;
    }

    if (dirty & CFG_DIRTY_RAW_BYPASS) {
        raw_bypass_mode = cfg_live.raw_bypass_mode;
        hdmi_rx_reapply_raw_bypass();
    }

    if (dirty & (CFG_DIRTY_PU | CFG_DIRTY_MJPEG_VEHC)) {
        uint8_t apply_mask = (dirty & CFG_DIRTY_MJPEG_VEHC) ? 0x0FU : pu_mask;
        if (apply_mask != 0U)
            vehc_apply_pu(apply_mask, b, c, h, s);
    }

    if (dirty & (CFG_DIRTY_SHARPNESS | CFG_DIRTY_PU | CFG_DIRTY_MJPEG_VEHC)) {
        vehc_range_apply();
#if MS_IS_S_SERIES
        if ((dirty & CFG_DIRTY_PU) != 0U)
            s_rgb24_bypass_sync_pu(b, c, h, s);
#endif
    }

    if (dirty & CFG_DIRTY_MJPEG_Q) {
        q_def = cfg_live.mjpeg_q_default;
        row = (q_def >= 1U && q_def <= MJPEG_QTAB_ROWS)
            ? (uint8_t)(q_def - 1U)
            : uvc_qtab_req;
        if (row != mjpeg_qtab_row)
            mjpeg_qtab_load(row);
    }

#if MS_SPDIF_CAPABLE
    if (dirty & CFG_DIRTY_SPDIF)
        audio_spdif_i2s_sync();
#endif

#if MS_HAS_HDMI_TX
    if (dirty & CFG_DIRTY_EDID)
        edid_filter_on_mode_change();
#endif

    if (dirty2 & CFG_DIRTY2_EDID_CMD)
        edid_apply_runtime_cmd(cfg_claim.edid_act, cfg_claim.edid_hold);

#if MS_ASPECT_CAPABLE
    if (dirty2 & CFG_DIRTY2_ASPECT) {
        video_aspect_reapply();
    } else
#endif
    if (dirty2 & CFG_DIRTY2_DEINT) {
        uint8_t cap_active = video_capture_pause();
        scaler_window_apply();
        if (cap_active != 0U)
            video_capture_resume();
    }
}
