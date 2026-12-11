/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "board.h"
#include "cfg.h"
#include "uvc.h"
#include "video.h"
#include "mjpeg.h"
#include "scaler.h"
#if MS_IS_S_SERIES && MS_ENABLE_OSD
#include "osd.h"
#endif
#if MS_IS_S_SERIES && MS_ENABLE_HUD
#include "hud.h"
#endif

#define PIXEL_BUDGET            248832000UL
#define PIXEL_BUDGET_210M       360000000UL
#define OTG_WIN_MAX_W           1920U
#define OTG_WIN_MAX_H           1080U
#define OTG_WIN_HI_MAX_W        2560U
#define OTG_WIN_HI_MAX_H        1440U
#define SC_SHRINK_MAX_W         2048U
#define IN_WIN_CUSTOM           0x80U
#define S_OTG_STROBE_POLLS      50U
#define OSD_PIXCLK_CAP_10K      20000UL
#define HUD_NV12_PIXCLK_CAP_10K 25000UL

#if MS_IS_S_SERIES
/* UVC bFrameIndex 1..8 -> video_modes[] index:
 * 1:1080p, 2:720p, 3:480p, 4:1600x1200, 5:800x600, 6:1440p, 7:4K, 8:DCI 4K */
static const __code uint8_t uvc_frame_mode_idx[UVC_MAX_FRAMES] = {
    2U, 7U, 12U, 3U, 9U, 1U, 0U, 14U
};
#else
/* UVC bFrameIndex 1..6 -> video_modes[] index:
 * 1:1080p, 2:720p, 3:480p, 4:1600x1200, 5:800x600, 6:1440p */
static const __code uint8_t uvc_frame_mode_idx[UVC_MAX_FRAMES] = {
    2U, 7U, 12U, 3U, 9U, 1U
};
#endif

static __xdata uint16_t sc_src_w;
static __xdata uint16_t sc_src_h;
static __xdata uint16_t sc_dst_w;
static __xdata uint16_t sc_dst_h;
static __xdata uint16_t sc_win_w;
static __xdata uint16_t sc_win_h;
static __xdata uint16_t sc_in_vf;
static __xdata uint16_t sc_in_pclk;
static __xdata uint8_t  sc_predec;
static __xdata uint8_t  sc_fps;
static volatile __xdata uint32_t sc_num32;
static volatile __xdata uint32_t sc_den32;
#if !MS_IS_S_SERIES
__xdata uint16_t sc_disp_w;
__xdata uint16_t sc_disp_h;
__xdata uint16_t sc_pad_x;
__xdata uint16_t sc_pad_y;
#endif
#if MS_IS_S_SERIES
static __xdata uint16_t sc1_in_w;
static __xdata uint16_t sc2_out_w;
static __xdata uint16_t sc_stride;
static volatile __xdata uint16_t sc_out_vf;
static __xdata uint8_t  sc_path_mode;
static __xdata uint8_t  sc_half_in;
static __xdata uint8_t  sc_half_out;
#endif

#define WRITE_LE16(addr, val) do { \
    uint16_t _w16 = (val); \
    XBYTE[(addr)]      = (uint8_t)_w16; \
    XBYTE[(addr) + 1U] = (uint8_t)(_w16 >> 8); \
} while (0)

#define WRITE_LE24(addr, val) do { \
    uint32_t _w24 = (val); \
    XBYTE[(addr)]      = (uint8_t)_w24; \
    XBYTE[(addr) + 1U] = (uint8_t)(_w24 >> 8); \
    XBYTE[(addr) + 2U] = (uint8_t)(_w24 >> 16); \
} while (0)

#if !MS_IS_S_SERIES
/* Guarded Q12 upscaler ratio: round((a << 12) / b), clamped to [1, 0x1000]. */
uint16_t scale_ratio_q12(uint16_t a, uint16_t b)
{
    uint16_t r;

    if (b == 0U || b <= a)
        return 0x1000U;
    sc_num32 = ((uint32_t)a << 12) + ((uint32_t)b >> 1);
    sc_den32 = (uint32_t)b;
    r = (uint16_t)(sc_num32 / sc_den32);
    if (r == 0U)
        r = 1U;
    if (r > 0x1000U)
        r = 0x1000U;
    return r;
}
#endif

#if MS_IS_S_SERIES
static void s_otg_commit_strobe(void) MS_SAMEBANK
{
    uint8_t p;

    XBYTE[REG_SCALER_STROBE] |= 0x01U;
    XBYTE[REG_OTG_STROBE]    |= 0x01U;
    for (p = 0U; p < S_OTG_STROBE_POLLS; p++) {
        if ((XBYTE[REG_OTG_STROBE] & 0x01U) == 0U)
            break;
        delay_units(1U);
    }
}

static void s_sdram_win_disable(uint16_t base) MS_SAMEBANK
{
    XBYTE[base + 0x01U] &= (uint8_t)~0x2BU;
    XBYTE[base + 0x0BU] &= (uint8_t)~0xA0U;
}

static void s_sdram_win_enable(uint16_t base, uint16_t stride,
                               uint32_t s1, uint32_t e1,
                               uint32_t s2, uint32_t e2,
                               uint8_t en1, uint8_t enb) MS_SAMEBANK
{
    XBYTE[base + 0x03U] = 0x0DU;
    XBYTE[base + 0x0CU] = 0x25U;
    WRITE_LE16(base + 0x17U, stride);
    WRITE_LE16(base + 0x19U, stride);
    WRITE_LE24(base + 0x11U, s1);
    WRITE_LE24(base + 0x04U, e1);
    WRITE_LE24(base + 0x14U, s2);
    WRITE_LE24(base + 0x07U, e2);
    XBYTE[base + 0x01U] = (XBYTE[base + 0x01U] & (uint8_t)~0x2BU) | en1;
    XBYTE[base + 0x0BU] = (XBYTE[base + 0x0BU] & (uint8_t)~0xA0U) | enb;
}

static void s_mjpeg_tick_setup(uint8_t fps, uint8_t single_2m) MS_SAMEBANK
{
    uint32_t frame_ticks;
    uint32_t active_ticks;

    if (fps == 0U)
        fps = 60U;
    frame_ticks = (1000000UL / (uint32_t)fps) * 150UL;
    active_ticks = (frame_ticks > 62500UL) ? (frame_ticks - 62500UL) : frame_ticks;

    XBYTE[REG_S_MJPEG_TICK_BASE]        = (uint8_t)frame_ticks;
    XBYTE[REG_S_MJPEG_TICK_BASE + 1U]   = (uint8_t)(frame_ticks >> 8);
    XBYTE[REG_S_MJPEG_TICK_BASE + 2U]   = (uint8_t)(frame_ticks >> 16);
    XBYTE[REG_S_MJPEG_TICK_BASE + 3U]   = (uint8_t)(frame_ticks >> 24);
    XBYTE[REG_S_MJPEG_TICK_MARGIN]      = 0x24U;
    XBYTE[REG_S_MJPEG_TICK_MARGIN + 1U] = 0xF4U;
    XBYTE[REG_S_MJPEG_TICK_MARGIN + 2U] = 0x00U;
    XBYTE[REG_S_MJPEG_TICK_MARGIN + 3U] = 0x00U;
    XBYTE[REG_S_MJPEG_TICK_ACT]         = (uint8_t)active_ticks;
    XBYTE[REG_S_MJPEG_TICK_ACT + 1U]    = (uint8_t)(active_ticks >> 8);
    XBYTE[REG_S_MJPEG_TICK_ACT + 2U]    = (uint8_t)(active_ticks >> 16);
    XBYTE[REG_S_MJPEG_TICK_ACT + 3U]    = (uint8_t)(active_ticks >> 24);
    XBYTE[REG_S_MJPEG_TICK_F151]        = 0x10U;
    XBYTE[REG_S_MJPEG_TICK_MODE]        = (single_2m != 0U) ? 0x03U : 0x00U;
}

static uint8_t s_vf_matched(void) MS_SAMEBANK
{
    uint16_t d = (sc_in_vf >= sc_out_vf) ? (uint16_t)(sc_in_vf - sc_out_vf)
                                         : (uint16_t)(sc_out_vf - sc_in_vf);
    return (d < 30U) ? 1U : 0U;
}

static void scaler_apply_state(void) MS_SAMEBANK
{
    uint16_t ratio;
    uint8_t hsel;
    uint8_t v0;
    uint8_t v1;
    uint8_t pu_neutral;
    uint8_t rgb_bypass;

    if (sc_src_w < 4U) sc_src_w = 640U;
    if (sc_src_h < 2U) sc_src_h = 480U;
    if (sc_dst_w < 4U) sc_dst_w = 640U;
    if (sc_dst_h < 2U) sc_dst_h = 480U;
    if (sc_fps == 0U)  sc_fps = 30U;

    /* Interlaced inputs deliver field height to Stage-1 scaler (matching stock). */
    if ((in_timing.polarity & 1U) == 0U && sc_src_h >= 4U)
        sc_src_h >>= 1;

    sc_out_vf = (uint16_t)sc_fps * 100U;
    pu_neutral = (pu_val[0] == 50U && pu_val[1] == 50U
               && pu_val[2] == 50U && pu_val[3] == 50U) ? 1U : 0U;

    /* Select S-series SDRAM window topology in XBYTE[0x1F00] (never __at()). */
#if MS_ENABLE_OSD
    if (osd_logo_active != 0U) {
        sc_path_mode = (cur_format == UVC_FMT_NV12) ? 0x10U : 0x01U;
    } else
#elif MS_ENABLE_HUD
    if (hud_active != 0U) {
        sc_path_mode = (cur_format == UVC_FMT_NV12) ? 0x10U : 0x01U;
    } else
#endif
    if (cur_format == UVC_FMT_NV12) {
        sc_path_mode = 0x10U;
    } else if (signal_present == 0U) {
        sc_path_mode = 0x01U;
    } else if (cur_format == UVC_FMT_RGB24) {
        /* SDRAM-less 0x20 bypass requires 1:1 progressive timing and <0.30 Hz rate match
         * (raw_bypass_mode == 3 relaxes rate match for non-60 Hz hsdaoh sources). */
        if (sc_src_w == sc_dst_w && sc_src_h == sc_dst_h
            && (s_vf_matched() != 0U || raw_bypass_mode == 3U)
            && (in_timing.polarity & 1U) != 0U
            && (raw_bypass_mode != 0U
                || (rx_info.color_space == HDMI_RGB && pu_neutral != 0U))) {
            sc_path_mode = 0x20U;
        } else {
            sc_path_mode = ((uint16_t)(sc_in_vf + 90U) >= sc_out_vf) ? 0x02U : 0x01U;
        }
    } else if (cur_format == UVC_FMT_MJPEG
               && !((sc_dst_h <= 1080U && sc_out_vf <= 6000U)
                    || (in_timing.polarity & 1U) == 0U
                    || sc_src_h <= 600U)) {
        if (sc_dst_w == sc_src_w && sc_dst_h == sc_src_h) {
            sc_path_mode = ((uint16_t)(sc_in_vf + 90U) >= sc_out_vf) ? 0x28U : 0x24U;
        } else {
            sc_path_mode = ((uint16_t)(sc_in_vf + 90U) >= sc_out_vf) ? 0x48U : 0x44U;
        }
    } else {
        /* YUY2 or MJPEG fallback (<=1080p60, interlaced, or <=600p input) */
        sc_path_mode = ((uint16_t)(sc_in_vf + 90U) >= sc_out_vf) ? 0x02U : 0x01U;
    }
    XBYTE[XRAM_PATH_MODE] = sc_path_mode;

    /* Dual-pixel switches (0xF007[6:5] paired with 0xF06C[2:1]):
     * sc_half_out halves output/OTG width on high-rate NV12 and DCI 4K MJPEG;
     * sc_half_in halves Stage-1 input width on >=290 MHz 4:2:0 / >=298 MHz input unless 1:1. */
    sc_half_out = ((cur_format == UVC_FMT_NV12
                    && (sc_dst_w > 1920U || (sc_dst_w == 1920U && sc_fps > 60U)))
                   || (cur_format == UVC_FMT_MJPEG && sc_dst_w >= 4096U)) ? 1U : 0U;
    sc_half_in = 0U;
    if (signal_present != 0U
        && (sc_in_pclk >= 29800U
            || (sc_in_pclk >= 29000U && rx_info.color_space == HDMI_YUV420))) {
        if (!(sc_dst_w == sc_src_w && sc_dst_h == sc_src_h
              && cur_format != UVC_FMT_NV12 && s_vf_matched() != 0U))
            sc_half_in = 1U;
    }

    sc1_in_w = (sc_half_in != 0U) ? (uint16_t)(sc_src_w >> 1) : sc_src_w;
    sc2_out_w = (sc_half_out != 0U) ? (uint16_t)(sc_dst_w >> 1) : sc_dst_w;

    /* Stage 1 handles all downscaling; Stage 2 handles all upscaling. */
    sc_win_w = (sc1_in_w < sc2_out_w) ? sc1_in_w : sc2_out_w;
    sc_win_h = (sc_src_h < sc_dst_h) ? sc_src_h : sc_dst_h;

    if (cur_format == UVC_FMT_YUY2 || cur_format == UVC_FMT_NV12
        || (cur_format == UVC_FMT_MJPEG && (sc_path_mode & 0x40U) == 0U)) {
        if (sc_win_w > OTG_WIN_MAX_W)
            sc_win_w = OTG_WIN_MAX_W;
        if (sc_win_h > OTG_WIN_MAX_H)
            sc_win_h = OTG_WIN_MAX_H;
    } else if (cur_format == UVC_FMT_RGB24 && sc_path_mode != 0x20U
#if MS_ENABLE_OSD
               && osd_logo_active == 0U
#elif MS_ENABLE_HUD
               && hud_active == 0U
#endif
              ) {
        /* 3 B/px RGB24 fits 1M-word (4 MB) SDRAM window up to 1280x720. */
        if (sc_win_w > 1280U)
            sc_win_w = 1280U;
        if (sc_win_h > 720U)
            sc_win_h = 720U;
    } else if (cur_format == UVC_FMT_MJPEG) {
        if (sc_win_w > OTG_WIN_MAX_W)
            sc_win_w = OTG_WIN_MAX_W;
    }
#if MS_ENABLE_OSD
    if (osd_logo_active != 0U) {
        /* OSD has no live HDMI source: size SDRAM canvas directly from output (sc2_out_w <= 1920). */
        sc_win_w = (sc2_out_w < OSD_MAX_CANVAS_W) ? sc2_out_w : OSD_MAX_CANVAS_W;
        sc_win_h = (sc_dst_h < OSD_MAX_CANVAS_H) ? sc_dst_h : OSD_MAX_CANVAS_H;
    }
#elif MS_ENABLE_HUD
    if (hud_active != 0U) {
        /* Diagnostic HUD renders onto a fixed 320x180 SDRAM canvas HW-upscaled by Stage-2. */
        sc_win_w = HUD_CANVAS_W;
        sc_win_h = HUD_CANVAS_H;
    }
#endif

    if (cur_format == UVC_FMT_NV12) {
        sc_win_w = (sc_win_w >= 4U) ? (uint16_t)(sc_win_w & (uint16_t)~3U) : 4U;
        sc_stride = sc_win_w >> 2;
    } else if (cur_format == UVC_FMT_RGB24
#if MS_ENABLE_OSD
               && osd_logo_active == 0U
#elif MS_ENABLE_HUD
               && hud_active == 0U
#endif
              ) {
        sc_win_w = (sc_win_w >= 2U) ? (uint16_t)(sc_win_w & (uint16_t)~1U) : 2U;
        sc_stride = (uint16_t)((((sc_win_w >> 1) * 3U) + 1U) >> 1);
    } else {
        sc_win_w = (sc_win_w >= 2U) ? (uint16_t)(sc_win_w & (uint16_t)~1U) : 2U;
        sc_stride = sc_win_w >> 1;
        if (sc_stride == 0U)
            sc_stride = 320U;
    }

    /* Configure the 3 SDRAM window blocks (0xF580, 0xF860, 0xFE80). */
    XBYTE[REG_RX_F5BF] = 0x00U;
    if ((sc_path_mode & 0x10U) != 0U) {
        /* Dual-buffer NV12 handshake (0xF5BF=0x07, 0x2B/0xA0) deadlocks OTG readout on S silicon
         * when no HDMI frames are written; run single-buffer free-running on no-signal / OSD. */
        uint8_t nv12_dual = (signal_present != 0U
#if MS_ENABLE_OSD
                             && osd_logo_active == 0U
#elif MS_ENABLE_HUD
                             && hud_active == 0U
#endif
                            ) ? 1U : 0U;
        uint8_t en1 = (nv12_dual != 0U) ? 0x2BU : 0x23U;
        uint8_t enb = (nv12_dual != 0U) ? 0xA0U : 0x80U;
        s_sdram_win_disable(REG_S_MJPEG_SDRAM_BASE);
        s_sdram_win_disable(0xF580U);
        s_sdram_win_disable(REG_S_NV12_UV_SDRAM);
        XBYTE[REG_RX_F5A4] = 0x00U;
        if (nv12_dual != 0U)
            XBYTE[REG_RX_F5BF] = 0x07U;
        s_sdram_win_enable(0xF580U, sc_stride,
                           0x000000UL, 0x09FFFFUL, 0x100000UL, 0x19FFFFUL,
                           en1, enb);
        XBYTE[REG_S_NV12_UV_SDRAM + 0x24U]  = 0x01U;
        XBYTE[REG_S_NV12_UV_SDRAM + 0x3DU] |= 0x10U;
        s_sdram_win_enable(REG_S_NV12_UV_SDRAM, sc_stride,
                           0x0A0000UL, 0x0FFFFFUL, 0x1A0000UL, 0x1FFFFFUL,
                           en1, enb);
    } else if ((sc_path_mode & 0x08U) != 0U) {
        s_sdram_win_disable(REG_S_MJPEG_SDRAM_BASE);
        s_sdram_win_disable(0xF580U);
        s_sdram_win_disable(REG_S_NV12_UV_SDRAM);
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x24U] = 0x00U;
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x35U] = 0x80U;
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x36U] = 0xF0U;
        s_sdram_win_enable(REG_S_MJPEG_SDRAM_BASE, sc_stride,
                           0x000000UL, 0x1FFFFFUL, 0x100000UL, 0x1FFFFFUL,
                           0x23U, 0x80U);
        s_mjpeg_tick_setup(sc_fps, 1U);
    } else if ((sc_path_mode & 0x04U) != 0U) {
        s_sdram_win_disable(REG_S_MJPEG_SDRAM_BASE);
        s_sdram_win_disable(0xF580U);
        s_sdram_win_disable(REG_S_NV12_UV_SDRAM);
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x24U] = 0x00U;
        s_sdram_win_enable(REG_S_MJPEG_SDRAM_BASE, sc_stride,
                           0x000000UL, 0x0FFFFFUL, 0x100000UL, 0x1FFFFFUL,
                           0x2BU, 0xA0U);
        s_mjpeg_tick_setup(sc_fps, 0U);
    } else if ((sc_path_mode & 0x02U) != 0U) {
        s_sdram_win_disable(REG_S_MJPEG_SDRAM_BASE);
        s_sdram_win_disable(REG_S_NV12_UV_SDRAM);
        XBYTE[REG_RX_F5A4]    = 0x12U;
        XBYTE[REG_S_CAP_F119] = 0x00U;
        XBYTE[REG_RX_F5B5]    = 0x80U;
        XBYTE[REG_RX_F5B6]    = 0xF0U;
        ratio = (cur_format == UVC_FMT_RGB24) ? (uint16_t)((sc_win_w >> 1) * 3U) : sc_win_w;
        XBYTE[REG_RX_F5BE] = (uint8_t)((ratio + 15U) >> 4);
        ratio = (cur_format == UVC_FMT_RGB24) ? (uint16_t)(sc_win_h * 3U) : (uint16_t)(sc_win_h << 1);
        sc_num32 = (((uint32_t)sc_win_w * (uint32_t)ratio) + 3UL) >> 2;
        if (sc_num32 > 0UL)
            sc_num32 -= 1UL;
        sc_num32 &= 0x1FFFFFUL;
        s_sdram_win_enable(0xF580U, sc_stride,
                           0x000000UL, sc_num32, 0x100000UL, 0x1FFFFFUL,
                           0x23U, 0x80U);
    } else if ((sc_path_mode & 0x01U) != 0U) {
        s_sdram_win_disable(REG_S_MJPEG_SDRAM_BASE);
        s_sdram_win_disable(REG_S_NV12_UV_SDRAM);
        XBYTE[REG_RX_F5A4] = 0x00U;
        s_sdram_win_enable(0xF580U, sc_stride,
                           0x000000UL, 0x0FFFFFUL, 0x100000UL, 0x1FFFFFUL,
                           0x2BU, 0xA0U);
    } else {
        s_sdram_win_disable(0xF580U);
        s_sdram_win_disable(REG_S_MJPEG_SDRAM_BASE);
        s_sdram_win_disable(REG_S_NV12_UV_SDRAM);
    }
#if MS_ENABLE_OSD
    if (osd_logo_active != 0U) {
        XBYTE[REG_RX_F581] &= (uint8_t)~0x08U;
        XBYTE[REG_RX_F58B] &= (uint8_t)~0x20U;
    }
#elif MS_ENABLE_HUD
    if (hud_active != 0U) {
        XBYTE[REG_RX_F581] &= (uint8_t)~0x08U;
        XBYTE[REG_RX_F58B] &= (uint8_t)~0x20U;
    }
#endif

    if ((sc_path_mode & 0x40U) != 0U) {
        XBYTE[REG_RX_SYS_F065] |= 0x01U;
        XBYTE[REG_S_SC_F660]    = 0x41U;
    } else {
        XBYTE[REG_RX_SYS_F065] &= (uint8_t)~0x01U;
        XBYTE[REG_S_SC_F660]    = 0x40U;
    }

    /* Stage 1 pre-SDRAM downscaler (0xF604..0xF618) + mirror 0xF11C..0xF11D. */
    WRITE_LE16(REG_S_SC1_IN_W,  sc1_in_w);
    WRITE_LE16(REG_S_SC1_IN_H,  sc_src_h);
    WRITE_LE16(REG_S_SC1_OUT_W, sc_win_w);
    WRITE_LE16(REG_S_CAP_OUT_W, sc_win_w);
    WRITE_LE16(REG_S_SC1_OUT_H, sc_win_h);

    ratio = (uint16_t)((sc1_in_w - 1U) / sc_win_w);
    if (ratio < 1U)      hsel = 0x04U;
    else if (ratio < 2U) hsel = 0x08U;
    else if (ratio < 4U) hsel = 0x10U;
    else if (ratio < 8U) hsel = 0x20U;
    else                 hsel = 0x30U;
    XBYTE[REG_S_SC1_DECIM] = (XBYTE[REG_S_SC1_DECIM] & 0xC3U) | hsel;

    ratio = (uint16_t)((sc_src_h - 1U) / sc_win_h);
    if (ratio < 1U)      { v0 = 0x30U; v1 = 0x00U; }
    else if (ratio < 4U) { v0 = 0x00U; v1 = 0x00U; }
    else if (ratio < 8U) { v0 = 0x40U; v1 = 0x08U; }
    else                 { v0 = 0x40U; v1 = 0x10U; }
    XBYTE[REG_S_SC1_COEF0] = (XBYTE[REG_S_SC1_COEF0] & 0x0FU) | v0;
    XBYTE[REG_S_SC1_COEF1] = (XBYTE[REG_S_SC1_COEF1] & 0x03U) | v1;

    /* Stage 2 post-SDRAM direct-size upscaler (0xF622..0xF637). */
    WRITE_LE16(REG_S_SC2_IN_W,  sc_win_w);
    WRITE_LE16(REG_S_SC2_OUT_W, sc2_out_w);
    WRITE_LE16(REG_S_SC2_IN_H,  sc_win_h);
    WRITE_LE16(REG_S_SC2_OUT_H, sc_dst_h);
    XBYTE[REG_S_SC2_HMODE] = (sc_win_w == sc2_out_w) ? 0x82U : 0x80U;
    XBYTE[REG_S_SC2_VMODE] = (sc_win_h == sc_dst_h) ? 0x82U : 0x80U;

    /* Restore REG_S_IN_FMT / REG_S_IN_WIN[5] / REG_S_IN_CSC before format override. */
    if (signal_present != 0U) {
        if (rx_info.color_space == HDMI_YCBCR444)
            hsel = 1U;
        else if (rx_info.color_space == HDMI_YCBCR422)
            hsel = 2U;
        else if (rx_info.color_space == HDMI_YUV420)
            hsel = 3U;
        else
            hsel = 0U;
        XBYTE[REG_S_IN_FMT] = (XBYTE[REG_S_IN_FMT] & 0xFCU) | 0x10U | hsel;
        if (rx_info.color_space == HDMI_YUV420)
            XBYTE[REG_S_IN_WIN] |= 0x28U;
        else
            XBYTE[REG_S_IN_WIN] = (XBYTE[REG_S_IN_WIN] | 0x08U) & (uint8_t)~0x20U;
    } else {
        XBYTE[REG_S_IN_FMT] = 0x10U;
    }
    XBYTE[REG_S_IN_CSC] = 0x08U;

    hsel = (((sc_path_mode & 0x20U) != 0U) ? 0x01U : 0x00U)
         | ((sc_half_in != 0U) ? 0x00U : 0x02U)
         | ((sc_half_out != 0U) ? 0x00U : 0x04U);
    XBYTE[REG_S_PATH_F06C] = hsel;
    XBYTE[REG_CAPTURE_CTL] = (XBYTE[REG_CAPTURE_CTL] & (uint8_t)~0x60U)
                           | ((sc_half_out != 0U) ? 0x40U : 0x00U)
                           | ((sc_half_in != 0U) ? 0x20U : 0x00U);

    /* Format-specific output packing, path flags, and transparent RGB24 bypass routing. */
    if (cur_format == UVC_FMT_NV12) {
        XBYTE[REG_S_SC1_FMT]   = 0x03U;
        XBYTE[REG_S_SC2_PACK0] = 0x42U;
        XBYTE[REG_S_SC2_PACK1] = 0x00U;
        XBYTE[REG_S_PATH_F06D] = 0x20U;
        XBYTE[REG_S_PATH_F06E] = 0x00U;
        XBYTE[REG_S_PATH_F06F] = 0x01U;
        XBYTE[REG_S_CAP_F11B] &= (uint8_t)~0x01U;
        XBYTE[REG_S_IN_OUT]    = 0x00U;
        WRITE_LE16(REG_S_SC_F664, 0x0001U);
    } else if (cur_format == UVC_FMT_RGB24) {
#if MS_ENABLE_OSD
        if (osd_logo_active != 0U) {
            /* Match V3b OSD layout: blit YUY2 in SDRAM and convert to RGB24 at output. */
            XBYTE[REG_S_SC1_FMT]   = 0x01U;
            XBYTE[REG_S_SC2_PACK0] = 0x12U;
            XBYTE[REG_S_SC2_PACK1] = 0x01U;
            XBYTE[REG_S_CAP_F11B] |= 0x01U;
            WRITE_LE16(REG_S_SC_F664, 0x0001U);
        } else
#elif MS_ENABLE_HUD
        if (hud_active != 0U) {
            /* Blit YUY2 in SDRAM and convert to RGB24 at output. */
            XBYTE[REG_S_SC1_FMT]   = 0x01U;
            XBYTE[REG_S_SC2_PACK0] = 0x12U;
            XBYTE[REG_S_SC2_PACK1] = 0x01U;
            XBYTE[REG_S_CAP_F11B] |= 0x01U;
            WRITE_LE16(REG_S_SC_F664, 0x0001U);
        } else
#endif
        {
            XBYTE[REG_S_SC1_FMT]   = 0x00U;
            XBYTE[REG_S_SC2_PACK0] = 0x0AU;
            XBYTE[REG_S_SC2_PACK1] = 0x04U;
            XBYTE[REG_S_CAP_F11B] &= (uint8_t)~0x01U;
            WRITE_LE16(REG_S_SC_F664, 0x0007U);
        }
        XBYTE[REG_S_PATH_F06D] &= (uint8_t)~0x20U;
        XBYTE[REG_S_PATH_F06E] = (XBYTE[REG_S_PATH_F06E] & (uint8_t)~0x07U) | 0x02U;
        XBYTE[REG_S_PATH_F06F] &= 0xF8U;

        rgb_bypass = (
#if MS_ENABLE_OSD
                      osd_logo_active == 0U &&
#elif MS_ENABLE_HUD
                      hud_active == 0U &&
#endif
                      (raw_bypass_mode != 0U
                       || (sc_path_mode == 0x20U && rx_info.color_space == HDMI_RGB && pu_neutral != 0U)))
                   ? 1U : 0U;
        if (rgb_bypass != 0U) {
            /* Transparent bit-exact RGB24 bypass (zero CSC / zero sharpening / zero VEHC). */
            XBYTE[REG_S_IN_FMT]    = 0x11U;
            XBYTE[REG_S_IN_WIN]    = 0x08U;
            XBYTE[REG_S_IN_OUT]    = 0x0CU;
            XBYTE[REG_SHARPNESS]   = 0x00U;
            XBYTE[REG_LUMA_PROC]   = 0x11U;
            XBYTE[REG_CHROMA_PROC] = 0x11U;
        } else {
            XBYTE[REG_S_IN_OUT]    = 0x08U;
        }
    } else if (cur_format == UVC_FMT_MJPEG) {
        XBYTE[REG_S_SC1_FMT]   = ((sc_path_mode & 0x20U) != 0U) ? 0x00U : 0x01U;
        XBYTE[REG_S_SC2_PACK0] = 0x12U;
        XBYTE[REG_S_SC2_PACK1] = 0x01U;
        XBYTE[REG_S_PATH_F06D] = 0x20U;
        XBYTE[REG_S_PATH_F06E] = 0x00U;
        XBYTE[REG_S_PATH_F06F] &= 0xF8U;
        if ((sc_path_mode & 0x20U) != 0U) {
            XBYTE[REG_S_CAP_F11B] &= (uint8_t)~0x01U;
            WRITE_LE16(REG_S_SC_F664, 0x0028U);
        } else {
            XBYTE[REG_S_CAP_F11B] |= 0x01U;
            if ((sc_path_mode & 0x40U) == 0U)
                WRITE_LE16(REG_S_SC_F664, 0x0001U);
        }
        XBYTE[REG_S_IN_OUT]    = 0x00U;
    } else {
        if (raw_bypass_mode == 3U
#if MS_ENABLE_OSD
            && osd_logo_active == 0U
#elif MS_ENABLE_HUD
            && hud_active == 0U
#endif
           ) {
            /* Transparent YUY2 4:2:2 raw bypass (hsdaoh): disable chroma interp and VEHC. */
            XBYTE[REG_S_IN_FMT]    = 0x12U;
            XBYTE[REG_S_IN_CSC]    = 0x0AU;
            XBYTE[REG_S_SC1_FMT]   = 0x11U;
            XBYTE[REG_SHARPNESS]   = 0x00U;
            XBYTE[REG_LUMA_PROC]   = 0x11U;
            XBYTE[REG_CHROMA_PROC] = 0x11U;
        } else {
            XBYTE[REG_S_SC1_FMT]   = 0x01U;
        }
        XBYTE[REG_S_SC2_PACK0] = 0x12U;
        XBYTE[REG_S_SC2_PACK1] = 0x01U;
        XBYTE[REG_S_PATH_F06D] = 0x20U;
        XBYTE[REG_S_PATH_F06E] = 0x00U;
        XBYTE[REG_S_PATH_F06F] &= 0xF8U;
        XBYTE[REG_S_CAP_F11B] |= 0x01U;
        XBYTE[REG_S_IN_OUT]    = 0x00U;
        WRITE_LE16(REG_S_SC_F664, 0x0001U);
    }

    s_otg_commit_strobe();
#if MS_ENABLE_OSD
    if (osd_logo_active != 0U) {
        osd_on_mode_change(sc_win_w, sc_win_h,
                           (sc_half_out != 0U && sc_dst_h < 2160U) ? 1U : 0U);
    }
#elif MS_ENABLE_HUD
    if (hud_active != 0U)
        hud_on_mode_change();
#endif
}

static void s_direct_mjpeg_vtotal_adjust(void) MS_SAMEBANK
{
    uint16_t delay_lines;
    uint16_t min_h;
    uint16_t line_us;

    if (in_timing.vactive == 0U || out_timing.vactive == 0U)
        return;

    sc_num32 = (uint32_t)out_timing.vactive * (uint32_t)in_timing.vtotal;
    out_timing.vtotal = (uint16_t)(sc_num32 / (uint32_t)in_timing.vactive);
    if (out_timing.vtotal <= out_timing.vactive)
        out_timing.vtotal = (uint16_t)(out_timing.vactive + 4U);
    if ((uint16_t)(out_timing.vtotal - out_timing.vactive) <= (uint16_t)(out_timing.voffset + 2U))
        out_timing.voffset = (uint16_t)(out_timing.vtotal - out_timing.vactive) >> 1;

    line_us = (uint16_t)(1000000UL / (uint32_t)in_timing.vactive);
    sc_num32 = (uint32_t)line_us * (uint32_t)in_timing.voffset;
    line_us = (uint16_t)(1000000UL / (uint32_t)out_timing.vactive);
    sc_den32 = (uint32_t)line_us * (uint32_t)out_timing.voffset;
    if (sc_num32 >= sc_den32)
        sc_num32 -= sc_den32;
    else
        sc_num32 = sc_den32 - sc_num32;
    line_us = (uint16_t)(1000000UL / (uint32_t)out_timing.vtotal);
    if (line_us == 0U)
        line_us = 1U;
    delay_lines = (uint16_t)(sc_num32 / (uint32_t)line_us);
    while (delay_lines >= out_timing.vtotal)
        delay_lines -= out_timing.vtotal;
    delay_lines += (uint16_t)(out_timing.vactive / in_timing.vactive);

    if (out_timing.vactive >= in_timing.vactive) {
        delay_lines += 6U;
    } else {
        min_h = (in_timing.hactive < sc2_out_w) ? in_timing.hactive : sc2_out_w;
        if (min_h == 0U)
            min_h = 640U;
        delay_lines += (uint16_t)(0xAAAAU / min_h);
        if (delay_lines >= 3U)
            delay_lines -= 3U;
    }

    if (in_timing.hactive == 2560U && out_timing.vactive == 720U)
        delay_lines = 19U;

    WRITE_LE16(REG_S_SC_F664, delay_lines);
}
#else
static uint16_t sc_aspect_scale(uint16_t a, uint16_t b, uint16_t d) MS_SAMEBANK
{
    sc_num32 = (uint32_t)a * (uint32_t)b;
    sc_num32 += (uint32_t)(d >> 1);
    sc_den32 = (uint32_t)d;
    sc_num32 /= sc_den32;
    return (sc_num32 > 0xFFFFUL) ? 0xFFFFU : (uint16_t)sc_num32;
}

static void scaler_compute_aspect(void) MS_SAMEBANK
{
    uint16_t tmp;
    uint16_t ar_w;

    if (sc_src_w < 2U) sc_src_w = 640U;
    if (sc_src_h < 2U) sc_src_h = 480U;
    if (sc_dst_w < 2U) sc_dst_w = 640U;
    if (sc_dst_h < 2U) sc_dst_h = 480U;

    sc_disp_w = sc_dst_w;
    sc_disp_h = sc_dst_h;
    sc_pad_x = 0U;
    sc_pad_y = 0U;

    if (cfg_live.aspect_mode == 0U || signal_present == 0U || raw_bypass_mode != 0U)
        return;

    /* Logical display width divides TMDS link width by (PR+1); REG_SCALER_IN_W keeps sc_src_w. */
    ar_w = (rx_info.clk_rpt != 0U)
         ? (uint16_t)(sc_src_w / (uint16_t)(rx_info.clk_rpt + 1U))
         : sc_src_w;
    if (ar_w < 2U)
        ar_w = 2U;

    /* Integer aspect scaling (in_timing.vactive is already frame height on 1080i/480i). */
    tmp = sc_aspect_scale(ar_w, sc_dst_h, sc_src_h);
    if (tmp < sc_dst_w) {
        tmp &= (uint16_t)~1U;
        if (tmp < 64U)
            tmp = 64U;
        if ((uint16_t)(sc_dst_w - tmp) <= 4U)
            tmp = sc_dst_w;
        sc_disp_w = tmp;
        sc_pad_x = (uint16_t)(((sc_dst_w - tmp) >> 1) & (uint16_t)~1U);
    } else if (tmp > sc_dst_w) {
        tmp = sc_aspect_scale(sc_dst_w, sc_src_h, ar_w) & (uint16_t)~1U;
        if (tmp < 64U)
            tmp = 64U;
        if (tmp > sc_dst_h || (uint16_t)(sc_dst_h - tmp) <= 4U)
            tmp = sc_dst_h;
        sc_disp_h = tmp;
        sc_pad_y = (uint16_t)(((sc_dst_h - tmp) >> 1) & (uint16_t)~1U);
    }
}

static void scaler_compute_win(void) MS_SAMEBANK
{
    uint16_t tot_fps;
    uint8_t hi_res;
    uint16_t max_w;
    uint16_t max_h;
    uint32_t budget;
    uint32_t wr_lim;

    if (sc_fps == 0U) sc_fps = 30U;

    hi_res = video_is_hi_res();
    max_w = (hi_res != 0U) ? OTG_WIN_HI_MAX_W : OTG_WIN_MAX_W;
    max_h = (hi_res != 0U) ? OTG_WIN_HI_MAX_H : OTG_WIN_MAX_H;
    budget = (hi_res != 0U) ? PIXEL_BUDGET_210M : PIXEL_BUDGET;
    wr_lim = (hi_res != 0U) ? 25000UL : 17000UL;

    sc_win_w = (sc_src_w < sc_disp_w) ? sc_src_w : sc_disp_w;
    if (sc_win_w > max_w)
        sc_win_w = max_w;
    sc_win_h = (sc_src_h < sc_disp_h) ? sc_src_h : sc_disp_h;
    if (sc_win_h > max_h)
        sc_win_h = max_h;

    /* Pre-scaler hardware drops pixels past x=2048 whenever shrinking horizontally. */
    if (sc_src_w > sc_win_w && sc_win_w > SC_SHRINK_MAX_W)
        sc_win_w = SC_SHRINK_MAX_W;

    tot_fps = (uint16_t)(sc_in_vf / 100U) + (uint16_t)sc_fps;
    if (tot_fps == 0U)
        tot_fps = 60U;

    if ((raw_bypass_mode & RAW_BYPASS_VEHC_BIT) == 0U) {
        /* 2560-wide rule: clean 3:2 horizontal upscale (1280 -> 1920, HSCALE=0x0AAB). */
        if (sc_src_w == 2560U && sc_src_h >= 1080U && sc_disp_w == 1920U && sc_disp_h == 1080U
            && sc_in_vf >= 4900U && sc_fps > 50U) {
            sc_win_w = 1280U;
        } else {
            uint8_t wr_over = 0U;

            if (sc_predec == 0U && sc_src_w != 0U) {
                sc_num32 = (uint32_t)sc_in_pclk * (uint32_t)sc_win_w;
                sc_num32 /= (uint32_t)sc_src_w;
                if (sc_num32 > wr_lim)
                    wr_over = 1U;
            }
            sc_num32 = budget / (uint32_t)sc_win_h;
            sc_den32 = sc_num32 / (uint32_t)tot_fps;
            if (sc_den32 < (uint32_t)sc_win_w) {
                sc_win_w >>= 1;
            } else if (wr_over != 0U) {
                if (sc_src_w >= 2560U && sc_disp_w == 1920U && sc_win_w > 1280U)
                    sc_win_w = 1280U;
                else
                    sc_win_w >>= 1;
            }
        }
    }

    /* 4:2:2 chroma subsampling even-width invariant. */
    sc_win_w = (sc_win_w >= 2U) ? (uint16_t)(sc_win_w & (uint16_t)~1U) : 2U;
}

static void scaler_apply_state(void) MS_SAMEBANK
{
    uint16_t ratio;
    uint8_t sel;
    uint8_t sctl;

    /* Clear stale H-crop window outside non-standard 4K custom offsets (fixes ustreamer #282). */
    if (sc_predec == 0U)
        XBYTE[REG_IN_WIN_CTRL] &= (uint8_t)~IN_WIN_CUSTOM;

    scaler_compute_aspect();
    /* Keep frame height for aspect calculation, then pass field height to Stage-A scaler. */
    if ((in_timing.polarity & 1U) == 0U && sc_src_h >= 4U)
        sc_src_h >>= 1;
    scaler_compute_win();

    /* Stage A: Pre-SDRAM downscaler / decimator (0xF601..0xF60F). */
    WRITE_LE16(REG_SCALER_IN_W, sc_src_w);
    WRITE_LE16(REG_SCALER_IN_H, sc_src_h);
    WRITE_LE16(REG_OUT_WIDTH,   sc_win_w);
    WRITE_LE16(REG_OUT_HEIGHT,  sc_win_h);

    ratio = (uint16_t)((sc_src_w - 1U) / sc_win_w);
    if (ratio < 1U) {
        XBYTE[REG_SCALER_HDECIM] = (XBYTE[REG_SCALER_HDECIM] & 0xC0U) | 0x04U;
    } else {
        if (ratio < 2U)      sel = 0x08U;
        else if (ratio < 4U) sel = 0x10U;
        else if (ratio < 8U) sel = 0x20U;
        else                 sel = 0x30U;
        XBYTE[REG_SCALER_HDECIM] = (XBYTE[REG_SCALER_HDECIM] & 0xC3U) | sel;
    }

    ratio = (uint16_t)((sc_src_h - 1U) / sc_win_h);
    if (ratio < 1U)      sel = 0x03U;
    else if (ratio < 4U) sel = 0x00U;
    else if (ratio < 8U) sel = 0x24U;
    else                 sel = 0x44U;
    XBYTE[REG_SCALER_VDECIM] = sel;

    /* Stage B: Post-SDRAM Q12 upscaler (0xF65B..0xF663); write disp size to 0xF660/0xF662. */
    WRITE_LE16(REG_HSCALE,      scale_ratio_q12(sc_win_w, sc_disp_w));
    WRITE_LE16(REG_VSCALE,      scale_ratio_q12(sc_win_h, sc_disp_h));
    WRITE_LE16(REG_SCALE_WIN_W, sc_disp_w);
    WRITE_LE16(REG_SCALE_WIN_H, sc_disp_h);

    /* Commit both latches only when OTG/scaler clocks are active; preserve 0xF600[7]. */
    sctl = (XBYTE[REG_SCALER_STROBE] & (uint8_t)~0x80U)
         | ((raw_bypass_mode & RAW_BYPASS_VEHC_BIT) ? 0x80U : 0x00U);
    if ((XBYTE[REG_SYS_F004] & 0x01U) != 0U) {
        XBYTE[REG_SCALER_STROBE] = sctl | 0x01U;
        XBYTE[REG_OTG_STROBE]   |= 0x01U;
    } else {
        XBYTE[REG_SCALER_STROBE] = sctl & (uint8_t)~0x01U;
    }
}
#endif

void scaler_window_apply(void)
{
    in_vfreq_x100 = in_timing.vfreq;
    if ((in_timing.polarity & 1U) == 0U)
        in_vfreq_x100 >>= 1;
    sc_src_w   = in_timing.hactive;
    sc_src_h   = in_timing.vactive;
    sc_in_vf   = in_vfreq_x100;
    sc_in_pclk = in_timing.pixclk;
    sc_predec  = in_predec_4k;
    sc_dst_w   = out_timing.hactive;
    sc_dst_h   = out_timing.vactive;
    sc_fps     = stream_fps;
    scaler_apply_state();
#if !MS_IS_S_SERIES
    {
        uint8_t sb = video_is_hi_res();
        uint16_t pitch = (out_timing.hactive > OTG_WIN_MAX_W)
                       ? (uint16_t)(out_timing.hactive >> 1)
                       : 960U;
        video_frc_win_apply(sb, pitch);
    }
#endif
    rx_interlace_set(((in_timing.polarity & 1U) == 0U && cfg_live.deinterlace == 0U) ? 1U : 0U);
    frame_rate_mode(in_vfreq_x100, out_timing.vfreq);
}

#if !MS_IS_S_SERIES
static uint16_t compute_htotal_for_div(uint8_t div) MS_SAMEBANK
{
    sc_num32 = 480000000UL / (uint32_t)div;
    sc_den32 = (uint32_t)stream_fps * (uint32_t)out_timing.vtotal;
    if (sc_den32 == 0UL)
        return 0U;
    return (uint16_t)(sc_num32 / sc_den32);
}
#endif

void frame_rate_apply(void)
{
    uint8_t idx;
    uint8_t active = (XBYTE[REG_SYS_F004] & 0x01U) ? 1U : 0U;
#if MS_IS_S_SERIES
    uint16_t otg_vt;
    uint8_t pll_fps;
#else
    uint8_t div;
    uint16_t min_ht;
#endif

    if (active != 0U) {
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
    }

    idx = (cur_frame >= 1U && cur_frame <= UVC_MAX_FRAMES)
        ? uvc_frame_mode_idx[cur_frame - 1U]
        : VIDEO_MODE_1080P_IDX;
    copy_timing_code(&out_timing, &video_modes[idx]);
    vehc_apply_pu(0x0FU, pu_val[0], pu_val[1], pu_val[2], pu_val[3]);
    vehc_range_apply();

    if (stream_fps == 0U)
        stream_fps = 30U;
#if MS_IS_S_SERIES
    if (cur_format == UVC_FMT_YUY2 && out_timing.hactive == 3840U && stream_fps == 30U)
        stream_fps = 25U;
#endif
    if (out_timing.vtotal < out_timing.vactive)
        out_timing.vtotal = (uint16_t)(out_timing.vactive + 45U);
    out_timing.vfreq = (uint16_t)stream_fps * 100U;

#if MS_IS_S_SERIES
    /* Configure scaler & XBYTE[0x1F00] PATH_MODE before OTG so NV12/direct-MJPEG rules apply. */
    scaler_window_apply();
    if ((XBYTE[XRAM_PATH_MODE] & 0x40U) != 0U)
        s_direct_mjpeg_vtotal_adjust();

    /* Dual-pixel modes (0xF007[6]=1) divide PLL3 internally by 2, so PLL3 always uses full
     * out_timing.htotal; scaled/high-fps MJPEG (PATH_MODE & 0x40) genlocks OTG to input rate
     * while 0xF141..0xF153 paces USB output. */
    otg_vt = ((XBYTE[XRAM_PATH_MODE] & 0x10U) != 0U)
           ? (uint16_t)(out_timing.vtotal + (out_timing.vactive >> 1))
           : out_timing.vtotal;
    if (cur_format == UVC_FMT_MJPEG && (XBYTE[XRAM_PATH_MODE] & 0x40U) != 0U) {
        pll_fps = (signal_present != 0U && in_vfreq_x100 >= 2000U)
                ? (uint8_t)((in_vfreq_x100 + 50U) / 100U)
                : ((stream_fps > 60U) ? 60U : stream_fps);
        if (pll_fps == 0U)
            pll_fps = 60U;
    } else {
        pll_fps = stream_fps;
    }
    sc_num32 = (uint32_t)out_timing.htotal * (uint32_t)otg_vt;
    sc_num32 *= (uint32_t)pll_fps;
    sc_den32 = sc_num32 / 10000UL;
#if MS_ENABLE_OSD
    /* Cap PATH_MODE=0x01 non-NV12 OSD PLL3 to 200 MHz so Stage-2 -> MJPEG
     * stays centered and REG_SYS_F008[2] stays clear. */
    if (osd_logo_active != 0U && cur_format != UVC_FMT_NV12
        && sc_den32 > OSD_PIXCLK_CAP_10K)
        sc_den32 = OSD_PIXCLK_CAP_10K;
#elif MS_ENABLE_HUD
    /* Keep HUD PLL3 <= 200 MHz (non-NV12) / <= 250 MHz (NV12) so 0xF008[2] stays clear. */
    if (hud_active != 0U) {
        uint32_t cap = (cur_format == UVC_FMT_NV12) ? HUD_NV12_PIXCLK_CAP_10K : OSD_PIXCLK_CAP_10K;
        if (sc_den32 > cap)
            sc_den32 = cap;
    }
#endif
    /* 40 MHz MJPEG floor: widen htotal so low-res/low-fps streams keep exact fps. */
    if (cur_format == UVC_FMT_MJPEG && sc_den32 <= 4000UL) {
        if ((XBYTE[XRAM_PATH_MODE] & 0x03U) != 0U) {
            sc_num32 = 40000000UL / (uint32_t)stream_fps;
            sc_num32 /= (uint32_t)out_timing.vtotal;
            if (sc_num32 > 0xFFFFUL)
                sc_num32 = 0xFFFFUL;
            if ((uint16_t)sc_num32 > out_timing.htotal)
                out_timing.htotal = (uint16_t)sc_num32;
            sc_den32 = 4000UL;
        } else if ((XBYTE[XRAM_PATH_MODE] & 0x40U) != 0U) {
            out_timing.htotal <<= 1;
            sc_num32 = (uint32_t)out_timing.htotal * (uint32_t)out_timing.vtotal;
            sc_num32 *= (uint32_t)pll_fps;
            sc_den32 = sc_num32 / 10000UL;
        }
    }
    if (sc_den32 < 400UL)
        sc_den32 = 400UL;
    if (sc_den32 > 60000UL)
        sc_den32 = 60000UL;
#if MS_ENABLE_OSD
    if (active != 0U && osd_logo_active != 0U) {
        /* Draw complete OSD splash while capture/Stage-2/MJPEG are stopped,
         * REG_SYS_F008[2]==0, and PLL3 < 300 MHz so CPU paged writes land cleanly. */
        XBYTE[REG_SYS_F008] &= (uint8_t)~0x04U;
        mjpeg_encoder_disable();
        XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
        XBYTE[REG_USB_RST_CTL]   |= 0x80U;
        XBYTE[REG_SYS_F004]      &= (uint8_t)~0x10U;
        XBYTE[REG_SYS_F00C]       = (XBYTE[REG_SYS_F00C] & (uint8_t)~0x04U) | 0x01U;
        pixclk_set_s_10k((sc_den32 >= 30000UL) ? 16000U : (uint16_t)sc_den32);
        XBYTE[REG_RX_F510] &= (uint8_t)~0x08U;
        osd_draw_frame_now();
    }
#elif MS_ENABLE_HUD
    if (active != 0U && hud_active != 0U) {
        /* Draw complete HUD frame while capture/Stage-2/MJPEG are stopped,
         * REG_SYS_F008[2]==0, and PLL3 < 300 MHz so CPU paged writes land cleanly. */
        XBYTE[REG_SYS_F008] &= (uint8_t)~0x04U;
        mjpeg_encoder_disable();
        XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
        XBYTE[REG_USB_RST_CTL]   |= 0x80U;
        XBYTE[REG_SYS_F004]      &= (uint8_t)~0x10U;
        XBYTE[REG_SYS_F00C]       = (XBYTE[REG_SYS_F00C] & (uint8_t)~0x04U) | 0x01U;
        pixclk_set_s_10k((sc_den32 >= 30000UL) ? 16000U : (uint16_t)sc_den32);
        XBYTE[REG_RX_F510] &= (uint8_t)~0x08U;
        hud_draw_frame_now();
    }
#endif
    pixclk_set_s_10k((uint16_t)sc_den32);
    if (cur_format == UVC_FMT_MJPEG
        && ((((XBYTE[XRAM_PATH_MODE] & 0x20U) != 0U)
             && rx_info.color_space == HDMI_YUV420
             && in_timing.pixclk >= 20000U)
            || sc_den32 >= 30000UL)) {
        XBYTE[REG_SYS_F008] |= 0x04U;
    } else {
        XBYTE[REG_SYS_F008] &= (uint8_t)~0x04U;
    }
    out_timing_apply(&out_timing);
    frame_rate_mode(in_vfreq_x100, out_timing.vfreq);
#else
    if (out_timing.hactive > OTG_WIN_MAX_W) {
        /* Native 2560x1440@30: 120 MHz read clock (0xF006=3), htotal=2636, vtotal=1518. */
        div = 4U;
    } else {
        min_ht = (uint16_t)(out_timing.hactive + (out_timing.hoffset << 1));
        sc_den32 = (uint32_t)stream_fps * (uint32_t)out_timing.vtotal * (uint32_t)min_ht;
        sc_num32 = (sc_den32 != 0UL) ? (480000000UL / sc_den32 + 2UL) : 240UL;
        if (sc_num32 > 240UL)
            div = 240U;
        else if (sc_num32 < 3UL)
            div = 3U;
        else
            div = (uint8_t)sc_num32;

        for (;;) {
            out_timing.htotal = compute_htotal_for_div(div);
            if (out_timing.htotal > min_ht)
                break;
            if (div == 3U) {
                min_ht = (uint16_t)(out_timing.hactive + out_timing.hoffset);
                while (stream_fps > 1U) {
                    out_timing.htotal = compute_htotal_for_div(3U);
                    if (out_timing.htotal > min_ht)
                        break;
                    stream_fps--;
                }
                break;
            }
            div--;
        }
    }

    out_timing.vfreq = (uint16_t)stream_fps * 100U;
    pixclk_set_divider(div);
    scaler_window_apply();
    out_timing_apply(&out_timing);
    frame_rate_mode(in_vfreq_x100, out_timing.vfreq);
#endif

    if (active != 0U) {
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
#else
        XBYTE[REG_SYS_F00C]      |= 0x01U;
#endif
    }

    /* Path mux: bit 1 selects MJPEG encoder vs uncompressed; S bit 2 enables 0xF860 ring. */
    if (cur_format == UVC_FMT_MJPEG) {
#if MS_IS_S_SERIES
        XBYTE[REG_CAP_PATH_F04C] = (XBYTE[REG_CAP_PATH_F04C] & (uint8_t)~0x06U)
                                 | (((XBYTE[XRAM_PATH_MODE] & 0x0CU) != 0U) ? 0x06U : 0x02U);
#else
        XBYTE[REG_CAP_PATH_F04C] |= 0x02U;
#endif
        if (active != 0U) {
            uint8_t saved_ea = EA ? 1U : 0U;
            EA = 0;
            mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
            if (saved_ea != 0U)
                EA = 1;
        }
    } else {
#if MS_IS_S_SERIES
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x06U;
#else
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x02U;
#endif
        mjpeg_encoder_disable();
    }
    sharpness_apply();

    if (active != 0U) {
        XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
#if MS_IS_S_SERIES
        s_capture_ctl_apply();
        XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
        s_otg_commit_strobe();
#else
        XBYTE[REG_CAPTURE_CTL]   |= 0x03U;
        XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
        XBYTE[REG_SCALER_STROBE] |= 0x01U;
        XBYTE[REG_OTG_STROBE]    |= 0x01U;
#endif
    }
}
