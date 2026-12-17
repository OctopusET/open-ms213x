/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "reg_ops.h"
#include "board.h"
#include "cfg.h"
#include "uvc.h"
#include "video.h"
#include "video_internal.h"
#include "mjpeg.h"
#include "scaler.h"
#include "nosig_overlay.h"

#define OTG_WIN_MAX_W           1920U
#define OTG_WIN_MAX_H           1080U

static const __code uint8_t uvc_frame_mode_idx[UVC_MAX_FRAMES] = {
    UVC_FRAME_MODE_IDX_INIT
};

static __xdata uint16_t sc_src_w;
static __xdata uint16_t sc_src_h;
static __xdata uint16_t sc_dst_w;
static __xdata uint16_t sc_dst_h;
static __xdata uint16_t sc_win_w;
static __xdata uint16_t sc_win_h;
static __xdata uint16_t sc_in_vf;
static __xdata uint16_t sc_in_pclk;
static __xdata uint8_t  sc_fps;
static __xdata uint32_t sc_num32;
static __xdata uint32_t sc_den32;
static __xdata uint32_t sw_e1_ov;
static __xdata uint16_t sc1_in_w;
static __xdata uint16_t sc2_out_w;
static __xdata uint16_t sc_stride;
static volatile __xdata uint16_t sc_out_vf;
static __xdata uint8_t  sc_path_mode;
static __xdata uint8_t  sc_half_in;
static __xdata uint8_t  sc_half_out;
#if MS_DEMO_HOOKS
static __xdata struct demo_scaler_win demo_sc_win;
#endif

struct s_fmt_route {
    uint8_t sc1_fmt;
    uint8_t pack0;
    uint8_t pack1;
    uint8_t f06d;     /* 0x80 => RMW clear 0x20, else direct write */
    uint8_t f06e;     /* 0x82 => RMW (clr 0x07 | 0x02), else direct write */
    uint8_t f06f;     /* 0x01 => direct write 0x01, else RMW &= 0xF8 */
    uint8_t f11b_set; /* 1 => set bit 0, 0 => clear bit 0 */
    uint8_t f664_lo;  /* 0 => leave untouched, else reg_write_le16(val) */
};

enum s_route_id {
    S_ROUTE_YUY2        = 0,
    S_ROUTE_NV12        = 1,
    S_ROUTE_MJPEG       = 2,
    S_ROUTE_MJPEG_DIR   = 3,
    S_ROUTE_RGB24       = 4,
    S_ROUTE_RGB24_OVL   = 5,
};

static const __code struct s_fmt_route s_fmt_routes[6] = {
    { 0x01U, 0x12U, 0x01U, 0x20U, 0x00U, 0x00U, 1U, 0x01U }, /* YUY2 */
    { 0x03U, 0x42U, 0x00U, 0x20U, 0x00U, 0x01U, 0U, 0x01U }, /* NV12 */
    { 0x01U, 0x12U, 0x01U, 0x20U, 0x00U, 0x00U, 1U, 0x01U }, /* MJPEG buffered */
    { 0x00U, 0x12U, 0x01U, 0x20U, 0x00U, 0x00U, 0U, 0x28U }, /* MJPEG direct (0x20) */
    { 0x00U, 0x0AU, 0x04U, 0x80U, 0x82U, 0x00U, 0U, 0x07U }, /* RGB24 native */
    { 0x01U, 0x12U, 0x01U, 0x80U, 0x82U, 0x00U, 1U, 0x01U }, /* RGB24 overlay (YUY2->RGB) */
};

#if !MS_DEMO_HOOKS
static const __code struct reg8_op s_rgb24_bypass_seq[] = {
    REG8_W(REG_S_IN_FMT, 0x11U),
    REG8_W(REG_S_IN_WIN, 0x08U),
    REG8_W(REG_S_IN_OUT, 0x0CU),
    REG8_W(REG_SHARPNESS, 0x00U),
    REG8_W(REG_LUMA_PROC, 0x11U),
    REG8_W(REG_CHROMA_PROC, 0x11U),
};
#endif

static const __code struct reg8_op s_yuy2_raw_seq[] = {
    REG8_W(REG_S_IN_FMT, 0x12U),
    REG8_W(REG_S_IN_CSC, 0x0AU),
    REG8_W(REG_S_SC1_FMT, 0x11U),
    REG8_W(REG_SHARPNESS, 0x00U),
    REG8_W(REG_LUMA_PROC, 0x11U),
    REG8_W(REG_CHROMA_PROC, 0x11U),
};

static void s_apply_fmt_route(uint8_t id, uint8_t skip_f664) MS_SAMEBANK
{
    const __code struct s_fmt_route *r = &s_fmt_routes[id];

    XBYTE[REG_S_SC1_FMT]   = r->sc1_fmt;
    XBYTE[REG_S_SC2_PACK0] = r->pack0;
    XBYTE[REG_S_SC2_PACK1] = r->pack1;
    if ((r->f06d & 0x80U) != 0U)
        XBYTE[REG_S_PATH_F06D] &= (uint8_t)~0x20U;
    else
        XBYTE[REG_S_PATH_F06D] = r->f06d;
    if ((r->f06e & 0x80U) != 0U)
        XBYTE[REG_S_PATH_F06E] = (XBYTE[REG_S_PATH_F06E] & (uint8_t)~0x07U) | (r->f06e & 0x07U);
    else
        XBYTE[REG_S_PATH_F06E] = r->f06e;
    if (r->f06f != 0U)
        XBYTE[REG_S_PATH_F06F] = r->f06f;
    else
        XBYTE[REG_S_PATH_F06F] &= 0xF8U;
    if (r->f11b_set != 0U)
        XBYTE[REG_S_CAP_F11B] |= 0x01U;
    else
        XBYTE[REG_S_CAP_F11B] &= (uint8_t)~0x01U;
    if (skip_f664 == 0U && r->f664_lo != 0U)
        reg_write_le16(REG_S_SC_F664, (uint16_t)r->f664_lo);
}

static void s_sdram_win_disable(uint16_t base) MS_SAMEBANK
{
    XBYTE[base + 0x01U] &= (uint8_t)~0x2BU;
    XBYTE[base + 0x0BU] &= (uint8_t)~0xA0U;
}

static void s_sdram_win_disable_all(void) MS_SAMEBANK
{
    s_sdram_win_disable(REG_S_MJPEG_SDRAM_BASE);
    s_sdram_win_disable(0xF580U);
    s_sdram_win_disable(REG_S_NV12_UV_SDRAM);
}

struct s_sdram_cfg {
    uint16_t base;
    uint32_t s1;
    uint32_t e1;
    uint32_t s2;
    uint32_t e2;
};

static const __code struct s_sdram_cfg s_sdram_cfgs[5] = {
#if MS_DEMO_HOOKS
    { 0xF580U,               0x000000UL,            MS_DEMO_NV12_Y_END,    MS_DEMO_NV12_Y_BASE1,  MS_DEMO_NV12_Y_END1 },
    { REG_S_NV12_UV_SDRAM,   MS_DEMO_NV12_UV_BASE0, MS_DEMO_NV12_UV_END0,  MS_DEMO_NV12_UV_BASE1, MS_DEMO_NV12_UV_END1 },
    { REG_S_MJPEG_SDRAM_BASE, 0x000000UL,           0x1FFFFFUL,            0x100000UL,            0x1FFFFFUL },
    { REG_S_MJPEG_SDRAM_BASE, 0x000000UL,           0x0FFFFFUL,            0x100000UL,            0x1FFFFFUL },
    { 0xF580U,               0x000000UL,            MS_DEMO_YUY2_END0,     MS_DEMO_YUY2_BASE1,    MS_DEMO_YUY2_END1 },
#else
    { 0xF580U,               0x000000UL, 0x09FFFFUL, 0x100000UL, 0x19FFFFUL },
    { REG_S_NV12_UV_SDRAM,   0x0A0000UL, 0x0FFFFFUL, 0x1A0000UL, 0x1FFFFFUL },
    { REG_S_MJPEG_SDRAM_BASE, 0x000000UL, 0x1FFFFFUL, 0x100000UL, 0x1FFFFFUL },
    { REG_S_MJPEG_SDRAM_BASE, 0x000000UL, 0x0FFFFFUL, 0x100000UL, 0x1FFFFFUL },
    { 0xF580U,               0x000000UL, 0x0FFFFFUL, 0x100000UL, 0x1FFFFFUL },
#endif
};

static void s_sdram_win_cfg(uint8_t idx, uint8_t dual, uint8_t use_ov) MS_SAMEBANK
{
    static __xdata struct s_sdram_cfg sw_cur;
    const __code uint8_t *src = (const __code uint8_t *)&s_sdram_cfgs[idx];
    __xdata uint8_t *dst = (__xdata uint8_t *)&sw_cur;
    uint8_t i;
    uint8_t en1 = (dual != 0U) ? 0x2BU : 0x23U;
    uint8_t enb = (dual != 0U) ? 0xA0U : 0x80U;

    for (i = 0U; i < (uint8_t)sizeof(sw_cur); i++)
        dst[i] = src[i];
    if (use_ov != 0U)
        sw_cur.e1 = sw_e1_ov;

    XBYTE[sw_cur.base + 0x03U] = 0x0DU;
    XBYTE[sw_cur.base + 0x0CU] = 0x25U;
    reg_write_le16(sw_cur.base + 0x17U, sc_stride);
    reg_write_le16(sw_cur.base + 0x19U, sc_stride);
    reg_write_le24(sw_cur.base + 0x11U, sw_cur.s1);
    reg_write_le24(sw_cur.base + 0x04U, sw_cur.e1);
    reg_write_le24(sw_cur.base + 0x14U, sw_cur.s2);
    reg_write_le24(sw_cur.base + 0x07U, sw_cur.e2);
    XBYTE[sw_cur.base + 0x01U] = (XBYTE[sw_cur.base + 0x01U] & (uint8_t)~0x2BU) | en1;
    XBYTE[sw_cur.base + 0x0BU] = (XBYTE[sw_cur.base + 0x0BU] & (uint8_t)~0xA0U) | enb;
}

static uint8_t s_decim_band(uint16_t num, uint16_t den) MS_SAMEBANK
{
    uint16_t r = (uint16_t)((num - 1U) / den);

    if (r < 1U) return 0U;
    if (r < 2U) return 1U;
    if (r < 4U) return 2U;
    if (r < 8U) return 3U;
    return 4U;
}

static const __code uint8_t s_sc1_hsel_tbl[5] = { 0x04U, 0x08U, 0x10U, 0x20U, 0x30U };
static const __code uint8_t s_sc1_v0_tbl[5]   = { 0x30U, 0x00U, 0x00U, 0x40U, 0x40U };
static const __code uint8_t s_sc1_v1_tbl[5]   = { 0x00U, 0x00U, 0x00U, 0x08U, 0x10U };

#if !MS_DEMO_HOOKS
static void s_write_le32_x(uint16_t addr, uint32_t v) MS_SAMEBANK
{
    reg_write_le24(addr, v);
    XBYTE[addr + 3U] = (uint8_t)(v >> 24);
}

static uint8_t s_vf_diff_le(uint16_t lim) MS_SAMEBANK
{
    uint16_t d = (sc_in_vf >= sc_out_vf) ? (uint16_t)(sc_in_vf - sc_out_vf)
                                         : (uint16_t)(sc_out_vf - sc_in_vf);
    return (d <= lim) ? 1U : 0U;
}

static uint8_t s_lowlat_close(void) MS_SAMEBANK
{
    return (cfg_live.low_latency != 0U && signal_present != 0U
            && (in_timing.polarity & 1U) != 0U && s_vf_diff_le(150U) != 0U)
         ? 1U : 0U;
}

static uint8_t s_pick_vf_mode(uint8_t hi_mode, uint8_t lo_mode) MS_SAMEBANK
{
    uint16_t tol;

    if (cfg_live.low_latency != 0U && (in_timing.polarity & 1U) != 0U)
        tol = 150U;
    else
        tol = (hi_mode == 0x02U) ? 0U : 90U;

    /* Avoid single-buffer line-chase on >65 Hz inputs or 0x48 MJPEG decimation. */
    if ((hi_mode == 0x48U || (hi_mode == 0x02U && sc_in_vf > 6500U))
        && sc_in_vf > (uint16_t)(sc_out_vf + tol))
        return lo_mode;
    return ((uint16_t)(sc_in_vf + tol) >= sc_out_vf) ? hi_mode : lo_mode;
}

static void s_mjpeg_tick_setup(uint8_t fps, uint8_t single_2m) MS_SAMEBANK
{
    if (fps == 0U)
        fps = 60U;
    sc_num32 = (1000000UL / (uint32_t)fps) * 150UL;
    sc_den32 = (sc_num32 > 62500UL) ? (sc_num32 - 62500UL) : sc_num32;

    s_write_le32_x(REG_S_MJPEG_TICK_BASE, sc_num32);
    s_write_le32_x(REG_S_MJPEG_TICK_MARGIN, 62500UL);
    s_write_le32_x(REG_S_MJPEG_TICK_ACT, sc_den32);
    XBYTE[REG_S_MJPEG_TICK_F151] = 0x10U;
    XBYTE[REG_S_MJPEG_TICK_MODE] = (single_2m != 0U) ? 0x03U : 0x00U;
}
#endif

static const __code uint8_t s_in_fmt_cs_tbl[4] = { 0U, 2U, 1U, 3U };

static void scaler_apply_state(void) MS_SAMEBANK
{
    uint16_t ratio;
    uint8_t hsel;
#if !MS_DEMO_HOOKS
    uint8_t pu_neutral;
    uint8_t rgb_bypass;
    uint8_t is_1to1;
#endif

    if (sc_src_w < 4U) sc_src_w = 640U;
    if (sc_src_h < 2U) sc_src_h = 480U;
    if (sc_dst_w < 4U) sc_dst_w = 640U;
    if (sc_dst_h < 2U) sc_dst_h = 480U;
    if (sc_fps == 0U)  sc_fps = 30U;

    /* Interlaced inputs deliver field height to Stage-1 scaler (matching stock). */
    if ((in_timing.polarity & 1U) == 0U && sc_src_h >= 4U)
        sc_src_h >>= 1;

    sc_out_vf = (uint16_t)sc_fps * 100U;
#if !MS_DEMO_HOOKS
    pu_neutral = (pu_val[0] == 50U && pu_val[1] == 50U
               && pu_val[2] == 50U && pu_val[3] == 50U) ? 1U : 0U;
    is_1to1 = (sc_src_w == sc_dst_w && sc_src_h == sc_dst_h) ? 1U : 0U;
#endif

    /* Select S-series SDRAM window topology in XBYTE[0x1F00] (never __at()). */
#if MS_DEMO_HOOKS
    sc_path_mode = (cur_format == UVC_FMT_NV12) ? 0x10U : 0x01U;
#else
#if MS_HAS_OVERLAY
    if (overlay_active() != 0U) {
        sc_path_mode = (cur_format == UVC_FMT_NV12) ? 0x10U : 0x01U;
    } else
#endif
    if (cur_format == UVC_FMT_NV12) {
        sc_path_mode = 0x10U;
    } else if (signal_present == 0U) {
        sc_path_mode = 0x01U;
    } else if (cur_format == UVC_FMT_RGB24) {
        /* SDRAM-less 0x20 bypass requires 1:1 progressive timing and <0.30 Hz rate match
         * (raw_bypass_mode == 3 relaxes rate match; low_latency relaxes gate to 1.50 Hz). */
        if (is_1to1 != 0U
            && (s_vf_diff_le(29U) != 0U || raw_bypass_mode == 3U || s_lowlat_close() != 0U)
            && (in_timing.polarity & 1U) != 0U
            && (raw_bypass_mode != 0U
                || (rx_info.color_space == HDMI_RGB && pu_neutral != 0U))) {
            sc_path_mode = 0x20U;
        } else {
            sc_path_mode = s_pick_vf_mode(0x02U, 0x01U);
        }
    } else if (cur_format == UVC_FMT_MJPEG
               && !((sc_dst_h <= 1080U && sc_out_vf <= 6000U)
                    || (in_timing.polarity & 1U) == 0U
                    || sc_src_h <= 600U
                    || (sc_in_vf > 6500U && sc_in_vf > (uint16_t)(sc_out_vf + 90U)))) {
        if (is_1to1 != 0U)
            sc_path_mode = s_pick_vf_mode(0x28U, 0x24U);
        else
            sc_path_mode = s_pick_vf_mode(0x48U, 0x44U);
    } else {
        /* YUY2 or MJPEG fallback (<=1080p60, interlaced, or <=600p input) */
        sc_path_mode = s_pick_vf_mode(0x02U, 0x01U);
    }
#endif
    XBYTE[XRAM_PATH_MODE] = sc_path_mode;

    /* Dual-pixel switches (0xF007[6:5] paired with 0xF06C[2:1]):
     * sc_half_out halves output/OTG width on high-rate NV12 and DCI 4K MJPEG;
     * sc_half_in halves Stage-1 input width on >=290 MHz 4:2:0 / >=298 MHz input unless 1:1. */
    sc_half_out = ((cur_format == UVC_FMT_NV12
                    && (sc_dst_w > 1920U || (sc_dst_w == 1920U && sc_fps > 60U)))
                   || (cur_format == UVC_FMT_MJPEG && sc_dst_w >= 4096U)) ? 1U : 0U;
    sc_half_in = 0U;
#if MS_DEMO_HOOKS
    sc1_in_w = sc_src_w;
    sc2_out_w = (sc_half_out != 0U) ? (uint16_t)(sc_dst_w >> 1) : sc_dst_w;
    demo_sc_win.win_w = sc2_out_w;
    demo_sc_win.win_h = sc_dst_h;
    demo_scaler_params(cur_format, sc2_out_w, sc_dst_h, &demo_sc_win);
    sc_win_w = demo_sc_win.win_w;
    sc_win_h = demo_sc_win.win_h;
    sc_stride = (cur_format == UVC_FMT_NV12) ? (sc_win_w >> 2) : (sc_win_w >> 1);
#else
    if (signal_present != 0U
        && (sc_in_pclk >= 29800U
            || (sc_in_pclk >= 29000U
                && (rx_info.color_space == HDMI_YUV420 || sc_in_vf > 6500U)))) {
        if (!(is_1to1 != 0U && cur_format != UVC_FMT_NV12 && s_vf_diff_le(29U) != 0U))
            sc_half_in = 1U;
    }

    sc1_in_w = (sc_half_in != 0U) ? (uint16_t)(sc_src_w >> 1) : sc_src_w;
    sc2_out_w = (sc_half_out != 0U) ? (uint16_t)(sc_dst_w >> 1) : sc_dst_w;

    /* Stage 1 handles all downscaling; Stage 2 handles all upscaling. */
    sc_win_w = (sc1_in_w < sc2_out_w) ? sc1_in_w : sc2_out_w;
    sc_win_h = (sc_src_h < sc_dst_h) ? sc_src_h : sc_dst_h;

    {
        uint16_t max_w = 0U;
        uint16_t max_h = 0U;
        uint16_t max_px64 = 0U;

        if (cur_format == UVC_FMT_NV12) {
            /* Dual-buffer NV12 Y window is 0x0A0000 words (2,621,440 px = 40,960 * 64). */
            max_w = OTG_WIN_MAX_W;
            max_h = 1440U;
            max_px64 = 40960U;
        } else if (OVERLAY_AND_INACTIVE(cur_format == UVC_FMT_RGB24 && sc_path_mode != 0x20U)) {
            if (sc_path_mode == 0x01U) {
                /* Dual-buffer RGB24 (4 MiB per half): fits up to 1280x720. */
                max_w = 1280U;
                max_h = 720U;
            } else {
                /* Single-buffer RGB24 (8 MiB = 2M words): fits 1920x1080 and 1600x1200. */
                max_w = OTG_WIN_MAX_W;
                max_h = 1200U;
                max_px64 = 32768U;
            }
        } else if (cur_format == UVC_FMT_YUY2
                   || (cur_format == UVC_FMT_MJPEG && (sc_path_mode & 0x60U) == 0U)) {
            if ((sc_path_mode & 0x02U) != 0U) {
                /* Single-buffer YUY2 (8 MiB = 2M words): fits native 2560x1440. */
                max_w = 2560U;
                max_h = 1440U;
            } else {
                /* Dual-buffer YUY2/MJPEG (4 MiB = 1M words): fits 1920x1080 and 1600x1200. */
                max_w = OTG_WIN_MAX_W;
                max_h = 1200U;
                max_px64 = 32768U;
            }
        }
        if (max_w != 0U) {
            if (sc_win_w > max_w)
                sc_win_w = max_w;
            if (sc_win_h > max_h)
                sc_win_h = max_h;
            if (max_px64 != 0U
                && ((uint16_t)(uint8_t)(sc_win_w >> 3) * (uint8_t)(sc_win_h >> 3)) > max_px64)
                sc_win_h = OTG_WIN_MAX_H;
        }
    }
#if MS_HAS_OVERLAY
    if (overlay_active() != 0U) {
        overlay_set_canvas(sc_win_w, sc_win_h, sc2_out_w, sc_dst_h);
    }
#endif

    if (cur_format == UVC_FMT_NV12) {
        sc_win_w = (sc_win_w >= 4U) ? (uint16_t)(sc_win_w & (uint16_t)~3U) : 4U;
        sc_stride = sc_win_w >> 2;
    } else {
        sc_win_w = (sc_win_w >= 2U) ? (uint16_t)(sc_win_w & (uint16_t)~1U) : 2U;
        if (OVERLAY_AND_INACTIVE(cur_format == UVC_FMT_RGB24)) {
            sc_stride = (uint16_t)((((sc_win_w >> 1) * 3U) + 1U) >> 1);
        } else {
            sc_stride = sc_win_w >> 1;
            if (sc_stride == 0U)
                sc_stride = 320U;
        }
    }
#endif

    /* Configure the 3 SDRAM window blocks (0xF580, 0xF860, 0xFE80). */
    XBYTE[REG_RX_F5BF] = 0x00U;
    s_sdram_win_disable_all();
    if ((sc_path_mode & 0x10U) != 0U) {
        /* Dual-buffer NV12 handshake (0xF5BF=0x07, 0x2B/0xA0) deadlocks OTG readout on S silicon
         * when no HDMI frames are written; run single-buffer free-running on no-signal / OSD. */
#if MS_DEMO_HOOKS
        uint8_t nv12_dual = 0U;
#else
        uint8_t nv12_dual = OVERLAY_AND_INACTIVE(signal_present != 0U
                                                 && s_lowlat_close() == 0U) ? 1U : 0U;
        if (nv12_dual != 0U)
            XBYTE[REG_RX_F5BF] = 0x07U;
#endif
        XBYTE[REG_RX_F5A4] = 0x00U;
        s_sdram_win_cfg(0U, nv12_dual, 0U);
        XBYTE[REG_S_NV12_UV_SDRAM + 0x24U]  = 0x01U;
        XBYTE[REG_S_NV12_UV_SDRAM + 0x3DU] |= 0x10U;
        s_sdram_win_cfg(1U, nv12_dual, 0U);
#if !MS_DEMO_HOOKS
    } else if ((sc_path_mode & 0x08U) != 0U) {
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x24U] = 0x00U;
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x35U] = 0x80U;
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x36U] = 0xF0U;
        s_sdram_win_cfg(2U, 0U, 0U);
        s_mjpeg_tick_setup(sc_fps, 1U);
    } else if ((sc_path_mode & 0x04U) != 0U) {
        XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x24U] = 0x00U;
        s_sdram_win_cfg(3U, 1U, 0U);
        s_mjpeg_tick_setup(sc_fps, 0U);
    } else if ((sc_path_mode & 0x02U) != 0U) {
        XBYTE[REG_RX_F5A4]    = 0x12U;
        XBYTE[REG_S_CAP_F119] = 0x00U;
        XBYTE[REG_RX_F5B5]    = 0x80U;
        XBYTE[REG_RX_F5B6]    = 0xF0U;
        ratio = (cur_format == UVC_FMT_RGB24) ? (uint16_t)((sc_win_w >> 1) * 3U) : sc_win_w;
        XBYTE[REG_RX_F5BE] = (uint8_t)((ratio + 15U) >> 4);
        sw_e1_ov = (uint32_t)sc_stride * (uint32_t)sc_win_h;
        if (sw_e1_ov > 0UL)
            sw_e1_ov -= 1UL;
        sw_e1_ov &= 0x1FFFFFUL;
        s_sdram_win_cfg(4U, 0U, 1U);
#endif
    } else if ((sc_path_mode & 0x01U) != 0U) {
        XBYTE[REG_RX_F5A4] = 0x00U;
        s_sdram_win_cfg(4U, 1U, 0U);
    }
#if MS_DEMO_HOOKS
    XBYTE[REG_RX_F581] &= (uint8_t)~0x08U;
    XBYTE[REG_RX_F58B] &= (uint8_t)~0x20U;
#elif MS_HAS_OVERLAY
    if (overlay_active() != 0U) {
        XBYTE[REG_RX_F581] &= (uint8_t)~0x08U;
        XBYTE[REG_RX_F58B] &= (uint8_t)~0x20U;
    }
#endif

#if MS_DEMO_HOOKS
    XBYTE[REG_RX_SYS_F065] &= (uint8_t)~0x01U;
    XBYTE[REG_S_SC_F660]    = 0x40U;
#else
    if ((sc_path_mode & 0x40U) != 0U) {
        XBYTE[REG_RX_SYS_F065] |= 0x01U;
        XBYTE[REG_S_SC_F660]    = 0x41U;
    } else {
        XBYTE[REG_RX_SYS_F065] &= (uint8_t)~0x01U;
        XBYTE[REG_S_SC_F660]    = 0x40U;
    }
#endif

    /* Stage 1 pre-SDRAM downscaler (0xF604..0xF618) + mirror 0xF11C..0xF11D. */
    reg_write_le16(REG_S_SC1_IN_W,  sc1_in_w);
    reg_write_le16(REG_S_SC1_IN_H,  sc_src_h);
    reg_write_le16(REG_S_SC1_OUT_W, sc_win_w);
    reg_write_le16(REG_S_CAP_OUT_W, sc_win_w);
    reg_write_le16(REG_S_SC1_OUT_H, sc_win_h);

    hsel = s_decim_band(sc1_in_w, sc_win_w);
    XBYTE[REG_S_SC1_DECIM] = (XBYTE[REG_S_SC1_DECIM] & 0xC3U) | s_sc1_hsel_tbl[hsel];

    hsel = s_decim_band(sc_src_h, sc_win_h);
    XBYTE[REG_S_SC1_COEF0] = (XBYTE[REG_S_SC1_COEF0] & 0x0FU) | s_sc1_v0_tbl[hsel];
    XBYTE[REG_S_SC1_COEF1] = (XBYTE[REG_S_SC1_COEF1] & 0x03U) | s_sc1_v1_tbl[hsel];

    /* Stage 2 post-SDRAM direct-size upscaler (0xF622..0xF637). */
    reg_write_le16(REG_S_SC2_IN_W,  sc_win_w);
    reg_write_le16(REG_S_SC2_OUT_W, sc2_out_w);
    reg_write_le16(REG_S_SC2_IN_H,  sc_win_h);
    reg_write_le16(REG_S_SC2_OUT_H, sc_dst_h);
#if MS_DEMO_HOOKS
#if (MS_DEMO_SCALER_NV12_MARGIN > 0U) || (MS_DEMO_SCALER_YUY2_MARGIN > 0U)
    {
        /* Clamp Q12 HSCALE to (sc_win_w - edge) when upscaling CPU SDRAM canvases:
         * 4 taps for NV12 4:2:0 chroma, 2 taps for YUY2/RGB24/MJPEG. */
        uint16_t edge_margin = (cur_format == UVC_FMT_NV12)
                             ? (uint16_t)MS_DEMO_SCALER_NV12_MARGIN
                             : (uint16_t)MS_DEMO_SCALER_YUY2_MARGIN;
        if (sc_win_w < sc2_out_w && sc_win_w > edge_margin
#if (MS_DEMO_SCALER_NV12_MARGIN == 0U) || (MS_DEMO_SCALER_YUY2_MARGIN == 0U)
            && edge_margin != 0U
#endif
           ) {
            sc_num32 = ((uint32_t)(sc_win_w - edge_margin) << 12) / (uint32_t)sc2_out_w;
            reg_write_le16(REG_S_SC2_HSCALE, (uint16_t)sc_num32);
            XBYTE[REG_S_SC2_HMODE] = 0x00U;
        } else {
            XBYTE[REG_S_SC2_HMODE] = (sc_win_w == sc2_out_w) ? 0x82U : 0x80U;
        }
    }
#else
    XBYTE[REG_S_SC2_HMODE] = (sc_win_w == sc2_out_w) ? 0x82U : 0x80U;
#endif
#elif MS_HAS_OVERLAY
    {
        uint16_t edge_margin = (cur_format == UVC_FMT_NV12) ? 4U : 2U;
        if (overlay_active() != 0U && sc_win_w < sc2_out_w && sc_win_w > edge_margin) {
            sc_num32 = ((uint32_t)(sc_win_w - edge_margin) << 12) / (uint32_t)sc2_out_w;
            reg_write_le16(REG_S_SC2_HSCALE, (uint16_t)sc_num32);
            XBYTE[REG_S_SC2_HMODE] = 0x00U;
        } else {
            XBYTE[REG_S_SC2_HMODE] = (sc_win_w == sc2_out_w) ? 0x82U : 0x80U;
        }
    }
#else
    XBYTE[REG_S_SC2_HMODE] = (sc_win_w == sc2_out_w) ? 0x82U : 0x80U;
#endif
    XBYTE[REG_S_SC2_VMODE] = (sc_win_h == sc_dst_h) ? 0x82U : 0x80U;

    /* Restore REG_S_IN_FMT / REG_S_IN_WIN[5] / REG_S_IN_CSC before format override. */
    if (signal_present != 0U) {
        hsel = s_in_fmt_cs_tbl[rx_info.color_space & 0x03U];
        XBYTE[REG_S_IN_FMT] = (XBYTE[REG_S_IN_FMT] & 0xFCU) | 0x10U | hsel;
        if (rx_info.color_space == HDMI_YUV420)
            XBYTE[REG_S_IN_WIN] |= 0x28U;
        else
            XBYTE[REG_S_IN_WIN] = (XBYTE[REG_S_IN_WIN] | 0x08U) & (uint8_t)~0x20U;
    } else {
        XBYTE[REG_S_IN_FMT] = 0x10U;
    }
    XBYTE[REG_S_IN_CSC] = (signal_present != 0U) ? s_in_csc_val() : 0x08U;

#if MS_DEMO_HOOKS
    hsel = 0x02U | ((sc_half_out != 0U) ? 0x00U : 0x04U);
    XBYTE[REG_S_PATH_F06C] = hsel;
    XBYTE[REG_CAPTURE_CTL] = (XBYTE[REG_CAPTURE_CTL] & (uint8_t)~0x60U)
                           | ((sc_half_out != 0U) ? 0x40U : 0x00U);
#else
    hsel = (((sc_path_mode & 0x20U) != 0U) ? 0x01U : 0x00U)
         | ((sc_half_in != 0U) ? 0x00U : 0x02U)
         | ((sc_half_out != 0U) ? 0x00U : 0x04U);
    XBYTE[REG_S_PATH_F06C] = hsel;
    XBYTE[REG_CAPTURE_CTL] = (XBYTE[REG_CAPTURE_CTL] & (uint8_t)~0x60U)
                           | ((sc_half_out != 0U) ? 0x40U : 0x00U)
                           | ((sc_half_in != 0U) ? 0x20U : 0x00U);
#endif

    /* Format-specific output packing, path flags, and transparent RGB24/YUY2 bypass routing. */
    if (cur_format == UVC_FMT_NV12) {
        s_apply_fmt_route(S_ROUTE_NV12, 0U);
        XBYTE[REG_S_IN_OUT] = 0x00U;
    } else if (cur_format == UVC_FMT_RGB24) {
#if MS_DEMO_HOOKS
        s_apply_fmt_route(S_ROUTE_RGB24_OVL, 0U);
        XBYTE[REG_S_IN_OUT] = 0x08U;
#else
#if MS_HAS_OVERLAY
        s_apply_fmt_route((overlay_active() != 0U) ? S_ROUTE_RGB24_OVL : S_ROUTE_RGB24, 0U);
#else
        s_apply_fmt_route(S_ROUTE_RGB24, 0U);
#endif
        rgb_bypass = OVERLAY_AND_INACTIVE(raw_bypass_mode != 0U
                                          || (sc_path_mode == 0x20U && rx_info.color_space == HDMI_RGB
                                              && pu_neutral != 0U))
                   ? 1U : 0U;
        if (rgb_bypass != 0U) {
            /* Transparent bit-exact RGB24 bypass (zero CSC / zero sharpening / zero VEHC). */
            reg_apply_seq(s_rgb24_bypass_seq, REG_SEQ_LEN(s_rgb24_bypass_seq));
        } else {
            XBYTE[REG_S_IN_OUT] = 0x08U;
        }
#endif
    } else if (cur_format == UVC_FMT_MJPEG) {
        uint8_t dir = ((sc_path_mode & 0x20U) != 0U) ? 1U : 0U;
        s_apply_fmt_route((dir != 0U) ? S_ROUTE_MJPEG_DIR : S_ROUTE_MJPEG,
                          (dir == 0U && (sc_path_mode & 0x40U) != 0U) ? 1U : 0U);
        XBYTE[REG_S_IN_OUT] = 0x00U;
    } else {
        s_apply_fmt_route(S_ROUTE_YUY2, 0U);
        if (OVERLAY_AND_INACTIVE(raw_bypass_mode == 3U)) {
            /* Transparent YUY2 4:2:2 raw bypass (hsdaoh): disable chroma interp and VEHC. */
            reg_apply_seq(s_yuy2_raw_seq, REG_SEQ_LEN(s_yuy2_raw_seq));
        }
        XBYTE[REG_S_IN_OUT] = 0x00U;
    }

    s_otg_strobe_wait();
#if MS_HAS_OVERLAY
    if (overlay_active() != 0U) {
        overlay_on_mode_change(sc_win_w, sc_win_h,
                               (sc_half_out != 0U && sc_dst_h < 2160U) ? 1U : 0U);
    }
#endif
}

#if !MS_DEMO_HOOKS
static uint16_t s_div_1m(uint16_t d) MS_SAMEBANK
{
    return (uint16_t)(1000000UL / (uint32_t)d);
}

void s_direct_mjpeg_vtotal_adjust(void)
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

    line_us = s_div_1m(in_timing.vactive);
    sc_num32 = (uint32_t)line_us * (uint32_t)in_timing.voffset;
    line_us = s_div_1m(out_timing.vactive);
    sc_den32 = (uint32_t)line_us * (uint32_t)out_timing.voffset;
    sc_num32 = (sc_num32 >= sc_den32) ? (sc_num32 - sc_den32) : (sc_den32 - sc_num32);
    line_us = s_div_1m(out_timing.vtotal);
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

    reg_write_le16(REG_S_SC_F664, delay_lines);
}
#endif

void scaler_window_apply(void)
{
    in_vfreq_x100 = in_timing.vfreq;
    if ((in_timing.polarity & 1U) == 0U && cfg_live.deinterlace == 0U)
        in_vfreq_x100 >>= 1;
    sc_src_w   = in_timing.hactive;
    sc_src_h   = in_timing.vactive;
    sc_in_vf   = in_vfreq_x100;
    sc_in_pclk = in_timing.pixclk;
    sc_dst_w   = out_timing.hactive;
    sc_dst_h   = out_timing.vactive;
    sc_fps     = stream_fps;
    scaler_apply_state();
    rx_interlace_set(((in_timing.polarity & 1U) == 0U && cfg_live.deinterlace == 0U) ? 1U : 0U);
    frame_rate_mode(in_vfreq_x100, out_timing.vfreq);
}

#if MS_DEMO_HOOKS
void scaler_demo_retarget(uint16_t w, uint16_t h)
{
    uint16_t stride;
    uint16_t edge_margin;

    sc_win_w = w;
    sc_win_h = h;
    stride = (cur_format == UVC_FMT_NV12) ? (w >> 2) : (w >> 1);
    sc_stride = stride;

    reg_write_le16(0xF580U + 0x17U, stride);
    reg_write_le16(0xF580U + 0x19U, stride);
    if (cur_format == UVC_FMT_NV12) {
        reg_write_le16(REG_S_NV12_UV_SDRAM + 0x17U, stride);
        reg_write_le16(REG_S_NV12_UV_SDRAM + 0x19U, stride);
    }

    reg_write_le16(REG_S_SC1_OUT_W, w);
    reg_write_le16(REG_S_CAP_OUT_W, w);
    reg_write_le16(REG_S_SC1_OUT_H, h);
    reg_write_le16(REG_S_SC2_IN_W,  w);
    reg_write_le16(REG_S_SC2_IN_H,  h);

#if (MS_DEMO_SCALER_NV12_MARGIN > 0U) || (MS_DEMO_SCALER_YUY2_MARGIN > 0U)
    edge_margin = (cur_format == UVC_FMT_NV12)
                ? (uint16_t)MS_DEMO_SCALER_NV12_MARGIN
                : (uint16_t)MS_DEMO_SCALER_YUY2_MARGIN;
    if (w < sc2_out_w && w > edge_margin
#if (MS_DEMO_SCALER_NV12_MARGIN == 0U) || (MS_DEMO_SCALER_YUY2_MARGIN == 0U)
        && edge_margin != 0U
#endif
       ) {
        sc_num32 = ((uint32_t)(w - edge_margin) << 12) / (uint32_t)sc2_out_w;
        reg_write_le16(REG_S_SC2_HSCALE, (uint16_t)sc_num32);
        XBYTE[REG_S_SC2_HMODE] = 0x00U;
    } else {
        XBYTE[REG_S_SC2_HMODE] = (w == sc2_out_w) ? 0x82U : 0x80U;
    }
#else
    (void)edge_margin;
    XBYTE[REG_S_SC2_HMODE] = (w == sc2_out_w) ? 0x82U : 0x80U;
#endif
    XBYTE[REG_S_SC2_VMODE] = (h == sc_dst_h) ? 0x82U : 0x80U;

    s_otg_strobe_wait();
}
#endif

static void s_calc_pclk_10k_x100(uint16_t vt, uint16_t vf_x100) MS_SAMEBANK
{
    uint32_t px = (uint32_t)out_timing.htotal * (uint32_t)vt;
    uint32_t q = px / 100UL;
    uint8_t r = (uint8_t)(px - q * 100UL);

    sc_num32 = q * (uint32_t)vf_x100 + (((uint32_t)r * (uint32_t)vf_x100) / 100UL);
    sc_den32 = (sc_num32 + 5000UL) / 10000UL;
}

void frame_rate_apply(void)
{
    uint8_t idx;
    uint8_t active = (XBYTE[REG_SYS_F004] & 0x01U) ? 1U : 0U;
    uint16_t otg_vt;
    uint16_t pll_vf;
    uint8_t pm;

    if (active != 0U)
        video_capture_pause_hw();

    idx = (cur_frame >= 1U && cur_frame <= UVC_MAX_FRAMES)
        ? uvc_frame_mode_idx[cur_frame - 1U]
        : VIDEO_MODE_1080P_IDX;
    copy_timing_code(&out_timing, &video_modes[idx]);

    if (stream_fps == 0U)
        stream_fps = 30U;
    if (cur_format == UVC_FMT_YUY2 && out_timing.hactive == 3840U && stream_fps == 30U)
        stream_fps = 25U;
    if (out_timing.vtotal < out_timing.vactive)
        out_timing.vtotal = (uint16_t)(out_timing.vactive + 45U);
    out_timing.vfreq = (uint16_t)stream_fps * 100U;

    /* Configure scaler & XBYTE[0x1F00] PATH_MODE before VEHC/OTG so bypass/NV12 rules apply. */
    scaler_window_apply();
    vehc_apply_pu(0x0FU, pu_val[0], pu_val[1], pu_val[2], pu_val[3]);
    vehc_range_apply();
    pm = XBYTE[XRAM_PATH_MODE];
#if !MS_DEMO_HOOKS
    if ((pm & 0x40U) != 0U)
        s_direct_mjpeg_vtotal_adjust();
#endif

    /* Dual-pixel modes (0xF007[6]=1) divide PLL3 internally by 2, so PLL3 always uses full
     * out_timing.htotal; scaled/high-fps MJPEG (PATH_MODE & 0x40) genlocks OTG to exact
     * 0.01 Hz input rate while 0xF141..0xF153 paces USB output. */
    if ((pm & 0x10U) != 0U) {
        uint16_t min_vt = (uint16_t)(out_timing.voffset + ((out_timing.vactive * 3U) >> 1) + 11U);
        otg_vt = (uint16_t)(out_timing.vtotal + (out_timing.vactive >> 1));
        if (otg_vt < min_vt)
            otg_vt = min_vt;
    } else {
        otg_vt = out_timing.vtotal;
    }
    if (cur_format == UVC_FMT_MJPEG && (pm & 0x40U) != 0U) {
        pll_vf = (signal_present != 0U && in_vfreq_x100 >= 2000U)
               ? in_vfreq_x100
               : ((stream_fps > 60U) ? 6000U : (uint16_t)stream_fps * 100U);
        if (pll_vf == 0U)
            pll_vf = 6000U;
    } else {
        pll_vf = (uint16_t)stream_fps * 100U;
    }
    s_calc_pclk_10k_x100(otg_vt, pll_vf);
#if MS_DEMO_HOOKS
    if (sc_den32 > MS_DEMO_PIXCLK_CAP_10K)
        sc_den32 = MS_DEMO_PIXCLK_CAP_10K;
#elif MS_HAS_OVERLAY
    if (overlay_active() != 0U) {
        OVERLAY_CAP_PIXCLK_10K(sc_den32, cur_format);
    }
#endif
    /* 40 MHz MJPEG floor: widen htotal so low-res/low-fps streams keep exact fps. */
    if (cur_format == UVC_FMT_MJPEG && sc_den32 <= 4000UL) {
        if ((pm & 0x03U) != 0U) {
            sc_num32 = 40000000UL / (uint32_t)stream_fps;
            sc_num32 /= (uint32_t)out_timing.vtotal;
            if (sc_num32 > 0xFFFFUL)
                sc_num32 = 0xFFFFUL;
            if ((uint16_t)sc_num32 > out_timing.htotal)
                out_timing.htotal = (uint16_t)sc_num32;
            sc_den32 = 4000UL;
        } else if ((pm & 0x40U) != 0U) {
            out_timing.htotal <<= 1;
            s_calc_pclk_10k_x100(out_timing.vtotal, pll_vf);
        }
    }
    if (sc_den32 < 400UL)
        sc_den32 = 400UL;
    if (sc_den32 > 60000UL)
        sc_den32 = 60000UL;
#if MS_HAS_OVERLAY
    if (active != 0U && overlay_active() != 0U) {
        /* Draw complete overlay frame while capture/Stage-2/MJPEG are stopped,
         * REG_SYS_F008[2]==0, and PLL3 < 300 MHz so CPU paged writes land cleanly. */
        XBYTE[REG_SYS_F008] &= (uint8_t)~0x04U;
        mjpeg_encoder_disable();
        XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
        EA = 0;
        XBYTE[REG_USB_RST_CTL]   |= 0x80U;
        XBYTE[REG_SYS_F004]      &= (uint8_t)~0x10U;
        XBYTE[REG_SYS_F00C]       = (XBYTE[REG_SYS_F00C] & (uint8_t)~0x04U) | 0x01U;
        EA = 1;
        pixclk_set_s_10k((sc_den32 >= 30000UL) ? 16000U : (uint16_t)sc_den32);
        XBYTE[REG_RX_F510] &= (uint8_t)~0x08U;
        overlay_draw_now();
    }
#endif
    pixclk_set_s_10k((uint16_t)sc_den32);
    if (cur_format == UVC_FMT_MJPEG
        && ((((pm & 0x20U) != 0U)
             && rx_info.color_space == HDMI_YUV420
             && in_timing.pixclk >= 20000U)
            || sc_den32 >= 30000UL)) {
        XBYTE[REG_SYS_F008] |= 0x04U;
    } else {
        XBYTE[REG_SYS_F008] &= (uint8_t)~0x04U;
    }
    out_timing_apply(&out_timing);
    frame_rate_mode(in_vfreq_x100, out_timing.vfreq);

    if (active != 0U) {
        XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
        EA = 0;
        XBYTE[REG_USB_RST_CTL]   |= 0x80U;
        if ((pm & 0x0CU) != 0U) {
            XBYTE[REG_SYS_F004] |= 0x10U;
            XBYTE[REG_SYS_F00C] |= 0x05U;
        } else {
            XBYTE[REG_SYS_F004] &= (uint8_t)~0x10U;
            XBYTE[REG_SYS_F00C]  = (XBYTE[REG_SYS_F00C] & (uint8_t)~0x04U) | 0x01U;
        }
        EA = 1;
    }

    /* Path mux: bit 1 selects MJPEG encoder vs uncompressed; S bit 2 enables 0xF860 ring. */
    if (cur_format == UVC_FMT_MJPEG) {
        XBYTE[REG_CAP_PATH_F04C] = (XBYTE[REG_CAP_PATH_F04C] & (uint8_t)~0x06U)
                                 | (((pm & 0x0CU) != 0U) ? 0x06U : 0x02U);
        if (active != 0U)
            mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
    } else {
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x06U;
        mjpeg_encoder_disable();
    }
    sharpness_apply();

    if (active != 0U) {
        XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
        s_capture_ctl_apply();
        XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
        s_otg_strobe_wait();
    }
}
