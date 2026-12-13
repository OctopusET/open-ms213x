/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "reg_ops.h"
#include "board.h"
#include "cfg.h"
#include "uvc.h"
#include "video.h"
#include "mjpeg.h"
#include "scaler.h"

#define PIXEL_BUDGET            248832000UL
#define PIXEL_BUDGET_210M       360000000UL
#define OTG_WIN_MAX_W           1920U
#define OTG_WIN_MAX_H           1080U
#define OTG_WIN_HI_MAX_W        2560U
#define OTG_WIN_HI_MAX_H        1440U
#define SC_SHRINK_MAX_W         2048U
#define IN_WIN_CUSTOM           0x80U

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
static __xdata uint8_t  sc_predec;
static __xdata uint8_t  sc_fps;
static volatile __xdata uint32_t sc_num32;
static volatile __xdata uint32_t sc_den32;
__xdata uint16_t sc_disp_w;
__xdata uint16_t sc_disp_h;
__xdata uint16_t sc_pad_x;
__xdata uint16_t sc_pad_y;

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

    /* Clear stale H-crop window outside non-standard 4K custom offsets. */
    if (sc_predec == 0U)
        XBYTE[REG_IN_WIN_CTRL] &= (uint8_t)~IN_WIN_CUSTOM;

    scaler_compute_aspect();
    /* Keep frame height for aspect calculation, then pass field height to Stage-A scaler. */
    if ((in_timing.polarity & 1U) == 0U && sc_src_h >= 4U)
        sc_src_h >>= 1;
    scaler_compute_win();

    /* Stage A: Pre-SDRAM downscaler / decimator (0xF601..0xF60F). */
    reg_write_le16(REG_SCALER_IN_W, sc_src_w);
    reg_write_le16(REG_SCALER_IN_H, sc_src_h);
    reg_write_le16(REG_OUT_WIDTH,   sc_win_w);
    reg_write_le16(REG_OUT_HEIGHT,  sc_win_h);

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
    reg_write_le16(REG_HSCALE,      scale_ratio_q12(sc_win_w, sc_disp_w));
    reg_write_le16(REG_VSCALE,      scale_ratio_q12(sc_win_h, sc_disp_h));
    reg_write_le16(REG_SCALE_WIN_W, sc_disp_w);
    reg_write_le16(REG_SCALE_WIN_H, sc_disp_h);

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

void scaler_window_apply(void)
{
    uint8_t sb;
    uint16_t pitch;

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

    sb = video_is_hi_res();
    pitch = (out_timing.hactive > OTG_WIN_MAX_W)
          ? (uint16_t)(out_timing.hactive >> 1)
          : 960U;
    video_frc_win_apply(sb, pitch);

    rx_interlace_set(((in_timing.polarity & 1U) == 0U && cfg_live.deinterlace == 0U) ? 1U : 0U);
    frame_rate_mode(in_vfreq_x100, out_timing.vfreq);
}

static uint16_t compute_htotal_for_div(uint8_t div) MS_SAMEBANK
{
    sc_num32 = 480000000UL / (uint32_t)div;
    sc_den32 = (uint32_t)stream_fps * (uint32_t)out_timing.vtotal;
    if (sc_den32 == 0UL)
        return 0U;
    return (uint16_t)(sc_num32 / sc_den32);
}

void frame_rate_apply(void)
{
    uint8_t idx;
    uint8_t active = (XBYTE[REG_SYS_F004] & 0x01U) ? 1U : 0U;
    uint8_t div;
    uint16_t min_ht;

    if (active != 0U)
        video_capture_pause_hw();

    idx = (cur_frame >= 1U && cur_frame <= UVC_MAX_FRAMES)
        ? uvc_frame_mode_idx[cur_frame - 1U]
        : VIDEO_MODE_1080P_IDX;
    copy_timing_code(&out_timing, &video_modes[idx]);
    vehc_apply_pu(0x0FU, pu_val[0], pu_val[1], pu_val[2], pu_val[3]);
    vehc_range_apply();

    if (stream_fps == 0U)
        stream_fps = 30U;
    if (out_timing.vtotal < out_timing.vactive)
        out_timing.vtotal = (uint16_t)(out_timing.vactive + 45U);
    out_timing.vfreq = (uint16_t)stream_fps * 100U;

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

    if (active != 0U) {
        XBYTE[REG_CAP_HOLD_F050] &= 0xFEU;
        XBYTE[REG_USB_RST_CTL]   |= 0x80U;
        XBYTE[REG_SYS_F00C]      |= 0x01U;
    }

    /* Path mux: bit 1 selects MJPEG encoder vs uncompressed. */
    if (cur_format == UVC_FMT_MJPEG) {
        XBYTE[REG_CAP_PATH_F04C] |= 0x02U;
        if (active != 0U) {
            uint8_t saved_ea = EA ? 1U : 0U;
            EA = 0;
            mjpeg_encoder_setup(out_timing.hactive, out_timing.vactive, uvc_qtab_req);
            if (saved_ea != 0U)
                EA = 1;
        }
    } else {
        XBYTE[REG_CAP_PATH_F04C] &= (uint8_t)~0x02U;
        mjpeg_encoder_disable();
    }
    sharpness_apply();

    if (active != 0U) {
        XBYTE[REG_CAP_PATH_F04C] |= 0x01U;
        XBYTE[REG_CAPTURE_CTL]   |= 0x03U;
        XBYTE[REG_CAP_WIN_F04D]  |= 0x60U;
        XBYTE[REG_SCALER_STROBE] |= 0x01U;
        XBYTE[REG_OTG_STROBE]    |= 0x01U;
    }
}
