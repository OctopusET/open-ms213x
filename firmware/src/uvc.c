/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "irq.h"
#include "board.h"
#include "cfg.h"
#include "dwc3.h"
#include "usb.h"
#include "mjpeg.h"
#include "uvc.h"

#define UVC_PU_MIN              0U
#define UVC_PU_MAX              100U
#define UVC_PU_RES              1U
#define UVC_PU_DEF              50U

/* bHeaderLength=12, bmHeaderInfo=EOH|SCR|PTS (ERR=0 avoids V4L2_BUF_FLAG_ERROR on frame 0). */
#define UVC_HDR_ACTIVE          0x00008C0CUL
#define UVC_HDR_HALTED          0x00008C0CUL
#define UVC_VIDEO_TRB_LEN       12UL

#if MS_IS_S_SERIES
#define IV_240FPS               41666UL
#define IV_144FPS               69444UL
#define IV_120FPS               83333UL
#endif
#define IV_60FPS                166666UL
#define IV_50FPS                200000UL
#define IV_30FPS                333333UL
#define IV_25FPS                400000UL
#define IV_10FPS                1000000UL
#define IV_5FPS                 2000000UL

/* Precomputed dwMaxVideoFrameSize (zero mul in usb_isr). */
#if MS_IS_S_SERIES
static const __code uint32_t vs_frame_size_tbl[UVC_MAX_FRAMES] = {
    4147200UL,  /* 1: 1920x1080 (16 bpp) */
    1843200UL,  /* 2: 1280x720  */
    614400UL,   /* 3: 640x480   */
    3840000UL,  /* 4: 1600x1200 */
    960000UL,   /* 5: 800x600   */
    7372800UL,  /* 6: 2560x1440 */
    16588800UL, /* 7: 3840x2160 */
    17694720UL  /* 8: 4096x2160 */
};

static const __code uint32_t vs_frame_size_nv12[UVC_SS_FRAMES_NV12] = {
    3110400UL,  /* 1: 1920x1080 (12 bpp) */
    1382400UL,  /* 2: 1280x720  */
    460800UL,   /* 3: 640x480   */
    2880000UL,  /* 4: 1600x1200 */
    720000UL,   /* 5: 800x600   */
    5529600UL,  /* 6: 2560x1440 */
    12441600UL  /* 7: 3840x2160 */
};

static const __code uint32_t vs_frame_size_rgb24[UVC_SS_FRAMES_RGB24] = {
    6220800UL, /* 1: 1920x1080 (24 bpp) */
    2764800UL, /* 2: 1280x720  */
    921600UL,  /* 3: 640x480   */
    5760000UL, /* 4: 1600x1200 */
    1440000UL  /* 5: 800x600   */
};
#else
static const __code uint32_t vs_frame_size_tbl[UVC_MAX_FRAMES] = {
    4147200UL, /* 1: 1920x1080 (16 bpp) */
    1843200UL, /* 2: 1280x720  */
    614400UL,  /* 3: 640x480   */
    3840000UL, /* 4: 1600x1200 */
    960000UL,  /* 5: 800x600   */
    7372800UL  /* 6: 2560x1440 */
};
#endif

#if MS_ENABLE_UVC_XU
static const __code uint8_t xu_key_tbl[UVC_XU_NUM_CONTROLS] = {
    CFG_KEY_NOSIG_MODE,
    CFG_KEY_RAW_BYPASS,
    CFG_KEY_SHARPNESS,
    CFG_KEY_MJPEG_Q,
    CFG_KEY_SPDIF_OUT,
    CFG_KEY_EDID_MODE,
    CFG_KEY_ASPECT_MODE,
    CFG_KEY_DEINTERLACE
};

static const __code uint8_t xu_max_tbl[UVC_XU_NUM_CONTROLS] = {
    1U,
    3U,
    1U,
    4U,
#if MS_SPDIF_CAPABLE
    1U,
#else
    0U,
#endif
    1U,
#if MS_ASPECT_CAPABLE
    1U,
#else
    0U,
#endif
    1U
};
#endif

volatile __xdata uint8_t nosig_mode;
volatile __xdata uint8_t signal_present;
volatile __xdata uint8_t stream_live;
volatile __xdata uint8_t pu_dirty;
volatile __xdata uint8_t vs_dirty;
__xdata uint8_t video_running;
#if MS_IS_S_SERIES
volatile __xdata uint8_t video_stop_pending;
#endif
__xdata uint8_t cur_format;
__xdata uint8_t cur_frame;
__xdata uint8_t stream_fps;
__xdata uint8_t uvc_qtab_req;
__xdata uint8_t pu_val[4];
__xdata uint8_t pu_sharpness_def;

static __xdata uint8_t vs_probe[UVC_PROBE_LEN];
static __xdata uint8_t vs_commit[UVC_PROBE_LEN];
static __xdata uint8_t uvc_reply[UVC_PROBE_LEN];
static __xdata uint32_t vs_iv_tmp;
static __xdata uint16_t vs_qual_tmp;
static __xdata uint8_t vs_fmt_tmp;
static __xdata uint8_t vs_frm_tmp;
static __xdata uint8_t vc_error;
static __xdata uint8_t vs_error;

static void uvc_send_reply(uint16_t max_len) MS_NONBANKED
{
    if (setup.wLength > max_len)
        setup.wLength = max_len;
    dma_write_xdata(DMA_EP0_IN_BUF, uvc_reply, setup.wLength);
}

static uint8_t vs_max_frame(uint8_t speed, uint8_t fmt) MS_NONBANKED
{
#if MS_IS_S_SERIES
    if (speed == USB_SPEED_SUPER) {
        if (fmt == UVC_FMT_MJPEG)
            return UVC_SS_FRAMES_MJPEG;
        if (fmt == UVC_FMT_YUY2)
            return UVC_SS_FRAMES_YUY2;
        if (fmt == UVC_FMT_NV12)
            return UVC_SS_FRAMES_NV12;
    }
#else
    if (speed == USB_SPEED_SUPER && fmt == UVC_FMT_YUY2)
        return UVC_SS_FRAMES_YUY2;
#endif
    return UVC_NUM_FRAMES;
}

static uint32_t vs_frame_bytes(uint8_t fmt, uint8_t frame) MS_NONBANKED
{
#if MS_IS_S_SERIES
    if (fmt == UVC_FMT_NV12) {
        if (frame < 1U || frame > UVC_SS_FRAMES_NV12)
            frame = 1U;
        return vs_frame_size_nv12[frame - 1U];
    }
    if (fmt == UVC_FMT_RGB24) {
        if (frame < 1U || frame > UVC_SS_FRAMES_RGB24)
            frame = 1U;
        return vs_frame_size_rgb24[frame - 1U];
    }
    if (frame < 1U || frame > UVC_MAX_FRAMES)
        frame = 1U;
#else
    (void)fmt;
    if (frame < 1U || frame > UVC_MAX_FRAMES)
        frame = 1U;
#endif
    return vs_frame_size_tbl[frame - 1U];
}

/* Bytes 1..2 of the snapped LE32 intervals uniquely identify 240/144/120/60/50/30/25/10/5 fps. */
static uint8_t vs_interval_to_fps(uint8_t iv_b1, uint8_t iv_b2) MS_NONBANKED
{
    switch (iv_b2) {
#if MS_IS_S_SERIES
    case 0x00U: return 240U;
    case 0x01U: return (iv_b1 < 0x20U) ? 144U : 120U;
#endif
    case 0x02U: return 60U;
    case 0x03U: return 50U;
    case 0x05U: return 30U;
    case 0x06U: return 25U;
    case 0x0FU: return 10U;
    case 0x1EU: return 5U;
    default:
        (void)iv_b1;
        return 30U;
    }
}

static uint8_t vs_quality_to_qrow(uint16_t q) MS_NONBANKED
{
    if (q == 0U || q >= 6500U)
        return 0U;
    if (q >= 4500U)
        return 1U;
    if (q >= 3000U)
        return 2U;
    return 3U;
}

static uint32_t vs_default_interval(uint8_t speed, uint8_t fmt, uint8_t frame) MS_NONBANKED
{
#if MS_IS_S_SERIES
    if (speed == USB_SPEED_SUPER) {
        if (fmt == UVC_FMT_YUY2) {
            if (frame == 6U) return IV_50FPS;
            if (frame == 7U) return IV_30FPS;
        } else if (fmt == UVC_FMT_NV12 && frame == 7U) {
            return IV_30FPS;
        }
        return (fmt != UVC_FMT_MJPEG && frame == 1U) ? IV_30FPS : IV_60FPS;
    }
    if (fmt == UVC_FMT_MJPEG)
        return IV_60FPS;
#else
    if (speed == USB_SPEED_SUPER || fmt == UVC_FMT_MJPEG) {
        if (fmt != UVC_FMT_MJPEG && (frame == 1U || frame == 6U))
            return IV_30FPS;
        return IV_60FPS;
    }
#endif
    if (frame == 1U || frame == 4U)
        return IV_5FPS;
    if (frame == 2U)
        return IV_10FPS;
    return IV_30FPS;
}

static uint32_t vs_min_interval(uint8_t speed, uint8_t fmt, uint8_t frame) MS_NONBANKED
{
#if MS_IS_S_SERIES
    if (speed == USB_SPEED_SUPER) {
        if (fmt == UVC_FMT_YUY2) {
            if (frame == 6U) return IV_50FPS;
            if (frame == 7U) return IV_30FPS;
            return IV_60FPS;
        }
        if (fmt == UVC_FMT_MJPEG) {
            if (frame == 1U) return IV_240FPS;
            if (frame == 6U) return IV_144FPS;
            return IV_60FPS;
        }
        if (fmt == UVC_FMT_NV12) {
            if (frame == 1U) return IV_120FPS;
            if (frame == 7U) return IV_30FPS;
            return IV_60FPS;
        }
        return IV_60FPS;
    }
    if (fmt == UVC_FMT_MJPEG)
        return IV_60FPS;
#else
    if (speed == USB_SPEED_SUPER || fmt == UVC_FMT_MJPEG) {
        if (fmt == UVC_FMT_YUY2 && frame == 6U)
            return IV_30FPS;
        return IV_60FPS;
    }
#endif
    if (frame == 1U || frame == 4U)
        return IV_5FPS;
    if (frame == 2U)
        return IV_10FPS;
    return IV_30FPS;
}

static uint32_t vs_max_interval(uint8_t speed, uint8_t fmt, uint8_t frame) MS_NONBANKED
{
#if MS_IS_S_SERIES
    if (speed == USB_SPEED_SUPER) {
        if (fmt == UVC_FMT_YUY2 && frame == 7U)
            return IV_25FPS;
        return IV_30FPS;
    }
    if (fmt == UVC_FMT_MJPEG)
        return IV_30FPS;
#else
    if (speed == USB_SPEED_SUPER || fmt == UVC_FMT_MJPEG)
        return IV_30FPS;
#endif
    if (frame == 3U || frame == 5U)
        return IV_10FPS;
    return IV_5FPS;
}

static const __code uint32_t vs_iv_tbl[] = {
#if MS_IS_S_SERIES
    IV_240FPS,
    IV_144FPS,
    IV_120FPS,
#endif
    IV_60FPS,
    IV_50FPS,
    IV_30FPS,
    IV_25FPS,
    IV_10FPS,
    IV_5FPS
};

#if MS_IS_S_SERIES
#define IV_IDX_240              0U
#define IV_IDX_144              1U
#define IV_IDX_120              2U
#define IV_IDX_60               3U
#define IV_IDX_50               4U
#define IV_IDX_30               5U
#define IV_IDX_25               6U
#define IV_IDX_10               7U
#define IV_IDX_5                8U
#else
#define IV_IDX_60               0U
#define IV_IDX_50               1U
#define IV_IDX_30               2U
#define IV_IDX_25               3U
#define IV_IDX_10               4U
#define IV_IDX_5                5U
#endif

/* Snap vs_iv_tmp to nearest legal discrete interval (ties prefer >= req). */
static void vs_snap_interval_tmp(uint8_t speed, uint8_t fmt, uint8_t frame) MS_NONBANKED
{
    uint16_t iv32;
    uint8_t idx;

    if (vs_iv_tmp == 0UL) {
        vs_iv_tmp = vs_default_interval(speed, fmt, frame);
        return;
    }
    iv32 = (vs_iv_tmp >= 0x200000UL) ? 0xFFFFU : (uint16_t)(vs_iv_tmp >> 5);

#if MS_IS_S_SERIES
    if (speed == USB_SPEED_SUPER) {
        if (fmt == UVC_FMT_YUY2) {
            if (frame == 6U) {
                idx = (iv32 <= 8333U) ? IV_IDX_50 : IV_IDX_30;
                goto done;
            }
            if (frame == 7U) {
                idx = (iv32 <= 11458U) ? IV_IDX_30 : IV_IDX_25;
                goto done;
            }
        } else if (fmt == UVC_FMT_MJPEG) {
            if (frame == 1U) {
                if (iv32 < 1736U)      { idx = IV_IDX_240; goto done; }
                if (iv32 < 2387U)      { idx = IV_IDX_144; goto done; }
                if (iv32 < 3906U)      { idx = IV_IDX_120; goto done; }
            } else if (frame == 6U) {
                if (iv32 < 3689U)      idx = IV_IDX_144;
                else if (iv32 < 7812U) idx = IV_IDX_60;
                else                   idx = IV_IDX_30;
                goto done;
            } else if (frame >= 7U) {
                idx = (iv32 < 7812U) ? IV_IDX_60 : IV_IDX_30;
                goto done;
            }
        } else if (fmt == UVC_FMT_NV12) {
            if (frame == 1U) {
                if (iv32 < 3906U)      { idx = IV_IDX_120; goto done; }
            } else if (frame == 6U) {
                idx = (iv32 < 7812U) ? IV_IDX_60 : IV_IDX_30;
                goto done;
            } else if (frame == 7U) {
                idx = IV_IDX_30;
                goto done;
            }
        }
        goto snap_60_50_30;
    }
    if (fmt == UVC_FMT_MJPEG)
        goto snap_60_50_30;
#else
    if (speed == USB_SPEED_SUPER && fmt == UVC_FMT_YUY2 && frame == 6U) {
        idx = IV_IDX_30;
        goto done;
    }
    if (speed == USB_SPEED_SUPER || fmt == UVC_FMT_MJPEG)
        goto snap_60_50_30;
#endif
    if (frame == 1U || frame == 4U) {
        idx = IV_IDX_5;
    } else if (frame == 2U) {
        idx = (iv32 < 46875U) ? IV_IDX_10 : IV_IDX_5;
    } else if (iv32 <= 11458U) {
        idx = IV_IDX_30;
    } else if (iv32 < 21875U) {
        idx = IV_IDX_25;
    } else {
        idx = IV_IDX_10;
    }
    goto done;

snap_60_50_30:
    if (iv32 < 5729U)
        idx = IV_IDX_60;
    else if (iv32 <= 8333U)
        idx = IV_IDX_50;
    else
        idx = IV_IDX_30;

done:
    vs_iv_tmp = vs_iv_tbl[idx];
}

static void vs_build_record_tmp(__xdata uint8_t *dst) MS_NONBANKED
{
    uint8_t i;

    for (i = 0U; i < UVC_PROBE_LEN; i++)
        dst[i] = 0U;
    dst[2] = vs_fmt_tmp;
    dst[3] = vs_frm_tmp;
    put_le32_x(&dst[4], vs_iv_tmp);
    if (vs_fmt_tmp == UVC_FMT_MJPEG && vs_qual_tmp != 0U) {
        if (vs_qual_tmp > 10000U)
            vs_qual_tmp = 10000U;
        put_le16_x(&dst[14], vs_qual_tmp);
    }
    put_le32_x(&dst[18], vs_frame_bytes(vs_fmt_tmp, vs_frm_tmp));
    put_le32_x(&dst[22], UVC_BULK_MAX_PAYLOAD);
}

static void vs_normalize(__xdata uint8_t *buf) MS_NONBANKED
{
    uint8_t max_frm;

    vs_fmt_tmp = buf[2];
    vs_frm_tmp = buf[3];
    vs_iv_tmp = get_le32_x(&buf[4]);
    vs_qual_tmp = get_le16_x(&buf[14]);

    if (vs_fmt_tmp < 1U || vs_fmt_tmp > UVC_NUM_FORMATS)
        vs_fmt_tmp = UVC_FMT_YUY2;
    max_frm = vs_max_frame(dwc.speed, vs_fmt_tmp);
    if (vs_frm_tmp < 1U || vs_frm_tmp > max_frm)
        vs_frm_tmp = 1U;

    vs_snap_interval_tmp(dwc.speed, vs_fmt_tmp, vs_frm_tmp);
    vs_build_record_tmp(buf);
}

static void vs_load_defaults(uint8_t speed) MS_NONBANKED
{
    uint8_t i;

    vs_fmt_tmp = UVC_FMT_YUY2;
    vs_frm_tmp = 1U;
    vs_iv_tmp = vs_default_interval(speed, UVC_FMT_YUY2, 1U);
    vs_qual_tmp = 0U;
    vs_build_record_tmp(vs_probe);
    for (i = 0U; i < UVC_PROBE_LEN; i++)
        vs_commit[i] = vs_probe[i];
    cur_format = UVC_FMT_YUY2;
    cur_frame = 1U;
    stream_fps = vs_interval_to_fps(vs_commit[5], vs_commit[6]);
    uvc_qtab_req = 0U;
    vs_dirty = 1U;
}

static int8_t pu_selector_index(uint8_t cs) MS_NONBANKED
{
    switch (cs) {
    case UVC_PU_BRIGHTNESS_CONTROL: return 0;
    case UVC_PU_CONTRAST_CONTROL:   return 1;
    case UVC_PU_HUE_CONTROL:        return 2;
    case UVC_PU_SATURATION_CONTROL: return 3;
    case UVC_PU_SHARPNESS_CONTROL:  return 4;
    default:                        return -1;
    }
}

uint8_t uvc_want_stream(void) MS_NONBANKED
{
    return (nosig_mode == MS_NOSIG_COLORBAR || signal_present != 0U) ? 1U : 0U;
}

void uvc_init(void) MS_NONBANKED
{
    nosig_mode = cfg_live.nosig_mode;
    signal_present = 0U;
    stream_live = 0U;
    video_running = 0U;
#if MS_IS_S_SERIES
    video_stop_pending = 0U;
#endif
    vc_error = UVC_ERR_NO_ERROR;
    vs_error = UVC_ERR_NO_ERROR;
    pu_dirty = 0U;

    pu_val[0] = cfg_live.pu_def[0];
    pu_val[1] = cfg_live.pu_def[1];
    pu_val[2] = cfg_live.pu_def[2];
    pu_val[3] = cfg_live.pu_def[3];

    vs_load_defaults(USB_SPEED_SUPER);
}

void uvc_on_connect(void) MS_NONBANKED
{
    vs_load_defaults(dwc.speed);
}

void uvc_on_reset(void) MS_NONBANKED
{
    stream_live = 0U;
}

void uvc_on_set_config(uint8_t cfg) MS_NONBANKED
{
    if (cfg == 0U) {
        stream_live = 0U;
        return;
    }
    if (uvc_want_stream() != 0U) {
        uvc_stream_start(0U);
    } else {
        XBYTE[REG_ISO_PKT_SIZE16] = 0x80U;
        XBYTE[REG_ISO_CTL] = 0x80U;
        stream_live = 0U;
    }
}

void uvc_stream_start(uint8_t halted_hdr) MS_NONBANKED
{
    uint32_t hdr = (halted_hdr != 0U) ? UVC_HDR_HALTED : UVC_HDR_ACTIVE;

    if (!(dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_ENABLED))
        return;

    XBYTE[REG_SBLK_EVBUF_L] = (uint8_t)DMA_EVENT_BUF;
    XBYTE[REG_SBLK_EVBUF_H] = (uint8_t)(DMA_EVENT_BUF >> 8);
    stream_live = 0U;

    /* Program bulk double-buffer streamer (non-S: 0xF120 2x15K; S: 0xF720 2x16K). */
    XBYTE[REG_ISO_CTL]          = 0x80U;
    XBYTE[REG_ISO_DMA_ADDR]     = 0x00U;
    XBYTE[REG_ISO_DMA_ADDR + 1] = 0x00U;
#if MS_IS_S_SERIES
    XBYTE[REG_ISO_WINDOW]       = 0x00U;
    XBYTE[REG_ISO_WINDOW + 1]   = 0x80U;
    XBYTE[REG_ISO_BYTES]        = 0x00U;
    XBYTE[REG_ISO_BYTES + 1]    = 0x40U;
#else
    XBYTE[REG_ISO_WINDOW]       = 0x00U;
    XBYTE[REG_ISO_WINDOW + 1]   = 0x78U;
    XBYTE[REG_ISO_BYTES]        = 0x00U;
    XBYTE[REG_ISO_BYTES + 1]    = 0x3CU;
#endif
    XBYTE[REG_ISO_BUF_ADDR]     = (uint8_t)DMA_EP7_TRB;
    XBYTE[REG_ISO_BUF_ADDR + 1] = (uint8_t)(DMA_EP7_TRB >> 8);

    dma_write32(DMA_VIDEO_A, hdr);
    dma_write32(DMA_VIDEO_B, hdr);

    dma_write_trb(DMA_EP7_LINK_TRB, (uint32_t)DMA_EP7_TRB, 0UL, DWC3_TRB_CTRL_LINK);
    dma_write_trb(DMA_EP7_TRB,  (uint32_t)DMA_VIDEO_A, UVC_VIDEO_TRB_LEN,
                  DWC3_TRB_CTRL_NORMAL_NOIOC);
    dma_write_trb(DMA_EP7_TRB1, (uint32_t)DMA_VIDEO_B, UVC_VIDEO_TRB_LEN,
                  DWC3_TRB_CTRL_NORMAL);
    dwc3_video_kick();
    XBYTE[REG_ISO_PKT_SIZE16] = 0x00U;
}

void uvc_stream_arm(void) MS_NONBANKED
{
    if (uvc_want_stream() == 0U)
        return;

    stream_live = 1U;
    dma_write_trb(DMA_EP7_TRB,  (uint32_t)DMA_VIDEO_A, UVC_VIDEO_TRB_LEN,
                  DWC3_TRB_CTRL_NORMAL_NOIOC);
    dma_write_trb(DMA_EP7_TRB1, (uint32_t)DMA_VIDEO_B, UVC_VIDEO_TRB_LEN,
                  DWC3_TRB_CTRL_NORMAL_NOIOC);
    dwc3_video_kick();
    XBYTE[REG_ISO_CTL] = 0x89U;
}

void uvc_stream_stop_ep7(void) MS_NONBANKED
{
    uint32_t cmd;
    uint16_t t;

    if (dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_TRANSFER_STARTED) {
        cmd = DWC3_DEPCMD_ENDTRANSFER | DWC3_DEPCMD_HIPRI_FORCERM
            | DWC3_DEPCMD_PARAM(dwc.eps[DWC3_EP_VIDEO_IN].resource_index);
        (void)dwc3_send_ep_cmd(DWC3_EP_VIDEO_IN, cmd, 0UL, 0UL, 0UL);
        /* Silicon rule: flush SBLK FIFO while ISO_CTL is still active, then park ISO_CTL=0x80.
         * Writing ISO_PKT_SIZE16=0x80 after ISO_CTL=0x80 leaves f0/f1 stuck full. */
        XBYTE[REG_ISO_PKT_SIZE16] = 0x80U;
        XBYTE[REG_ISO_CTL] = 0x80U;
        /* DWC3 6.3.2.5.7: >= 100 us settle after ENDTRANSFER (CMDIOC=0); ISR-local loop. */
        t = (MS_CPU_MHZ == 48U) ? 800U : 400U;
        do {
            NOP();
            NOP();
        } while (--t != 0U);
    } else {
        XBYTE[REG_ISO_PKT_SIZE16] = 0x80U;
        XBYTE[REG_ISO_CTL] = 0x80U;
    }
    stream_live = 0U;
    dwc.eps[DWC3_EP_VIDEO_IN].resource_index = 0U;
    dwc.eps[DWC3_EP_VIDEO_IN].flags &=
        (uint8_t)~(DWC3_EP_TRANSFER_STARTED | DWC3_EP_END_TRANSFER_PENDING);
}

#if MS_IS_S_SERIES
/* Non-banked S-series capture park for usb_isr CLEAR_FEATURE(HALT). */
static void uvc_s_video_park_isr(void) MS_NONBANKED
{
    XBYTE[REG_VIDEO_MUTE]    |= 0x01U;
    XBYTE[REG_CAP_WIN_F04D]  &= 0x9FU;
    XBYTE[REG_CAPTURE_CTL]   &= 0x0CU;
    XBYTE[REG_CAP_PATH_F04C] &= 0xF8U;
    XBYTE[REG_SYS_F008]      &= (uint8_t)~0x04U;
    if (mjpeg_enabled != 0U) {
        XBYTE[REG_MJPEG_HEAD]      = 0x00U;
        XBYTE[REG_MJPEG_HEAD + 1U] = 0x00U;
        XBYTE[REG_MJPEG_HEAD + 2U] = 0x00U;
        XBYTE[REG_MJPEG_HEAD + 3U] = 0x00U;
        XBYTE[REG_MJPEG_CTRL]      = 0x00U;
        mjpeg_enabled = 0U;
    }
    /* Disarm 0xF860 direct-MJPEG SDRAM ring before gating clocks off. */
    XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x01U] &= (uint8_t)~0x2BU;
    XBYTE[REG_S_MJPEG_SDRAM_BASE + 0x0BU] &= (uint8_t)~0xA0U;
    XBYTE[REG_CAP_HOLD_F050] |= 0x01U;
    XBYTE[REG_RX_SYS_F065]   &= (uint8_t)~0x01U;
    XBYTE[REG_S_PATH_F06C]    = (XBYTE[REG_S_PATH_F06C] & (uint8_t)~0x01U) | 0x06U;
    XBYTE[REG_S_PATH_F06D]   |= 0x20U;
    XBYTE[REG_S_PATH_F06E]   &= 0xF8U;
    XBYTE[REG_S_PATH_F06F]   &= 0xF0U;
    XBYTE[REG_S_IN_OUT]      &= 0xF3U;
    XBYTE[REG_S_SC_F660]     &= (uint8_t)~0x01U;
    XBYTE[REG_USB_RST_CTL]   &= 0x07U;
    XBYTE[REG_SYS_F00C]      &= 0xA0U;
    XBYTE[REG_SYS_F003]      &= 0x07U;
    XBYTE[REG_SYS_F004]      &= 0xA0U;
    video_running = 0U;
    video_stop_pending = 1U;
    vs_dirty = 1U;
}
#endif

void uvc_on_ep7_clear_halt(void) MS_NONBANKED
{
    if ((dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_TRANSFER_STARTED) != 0U) {
#if MS_IS_S_SERIES
        uint8_t park = (stream_live != 0U || video_running != 0U) ? 1U : 0U;
#endif
        uvc_stream_stop_ep7();
#if MS_IS_S_SERIES
        if (park != 0U)
            uvc_s_video_park_isr();
#endif
    }
    dwc3_ep_set_halt(DWC3_EP_VIDEO_IN, 0U);
    if (uvc_want_stream() != 0U) {
        uvc_stream_start(1U);
        int1_tick_count = 0U;
    }
}

void uvc_on_ep7_end_complete(void) MS_NONBANKED
{
    stream_live = 0U;
    dwc.eps[DWC3_EP_VIDEO_IN].resource_index = 0U;
    dwc.eps[DWC3_EP_VIDEO_IN].flags &=
        (uint8_t)~(DWC3_EP_END_TRANSFER_PENDING | DWC3_EP_TRANSFER_STARTED);
}

void uvc_vc_setup(void) MS_NONBANKED
{
    uint8_t entity = setup.wIndex_hi;
    uint8_t cs = setup.wValue_hi;
    uint8_t req = setup.bRequest;
    int8_t idx;
    uint16_t val16;

    if (req == UVC_SET_CUR) {
        if (setup.bmRequestType != 0x21U) {
            vc_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }
    } else if (req >= UVC_GET_CUR && req <= UVC_GET_DEF) {
        if (setup.bmRequestType != 0xA1U) {
            vc_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }
    } else {
        vc_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    if (entity > UVC_VC_ENTITY_MAX) {
        vc_error = UVC_ERR_INVALID_UNIT;
        dwc.ep0_stall = 1U;
        return;
    }

    if (setup.wValue_lo != 0U) {
        vc_error = UVC_ERR_INVALID_CONTROL;
        dwc.ep0_stall = 1U;
        return;
    }

    if (entity == UVC_VC_ENTITY_IF) {
        if (cs == UVC_VC_REQUEST_ERROR_CODE_CONTROL) {
            if (req == UVC_GET_CUR && setup.wLength >= 1U) {
                uvc_reply[0] = vc_error;
                vc_error = UVC_ERR_NO_ERROR;
                uvc_send_reply(1U);
                return;
            }
            if (req == UVC_GET_INFO && setup.wLength >= 1U) {
                uvc_reply[0] = 0x01U;
                uvc_send_reply(1U);
                return;
            }
            vc_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }
        if (cs == UVC_VC_VIDEO_POWER_MODE_CONTROL) {
            if ((req == UVC_GET_CUR || req == UVC_GET_DEF) && setup.wLength >= 1U) {
                uvc_reply[0] = 0x00U;
                vc_error = UVC_ERR_NO_ERROR;
                uvc_send_reply(1U);
                return;
            }
            if (req == UVC_GET_INFO && setup.wLength >= 1U) {
                uvc_reply[0] = 0x01U;
                vc_error = UVC_ERR_NO_ERROR;
                uvc_send_reply(1U);
                return;
            }
            vc_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }
        vc_error = UVC_ERR_INVALID_CONTROL;
        dwc.ep0_stall = 1U;
        return;
    }

#if MS_ENABLE_UVC_XU
    if (entity == UVC_VC_ENTITY_XU) {
        uint8_t xu_idx;
        uint8_t key;
        uint8_t val8;
        const __xdata uint8_t *live;

        if (cs < 1U || cs > UVC_XU_NUM_CONTROLS) {
            vc_error = UVC_ERR_INVALID_CONTROL;
            dwc.ep0_stall = 1U;
            return;
        }
        xu_idx = (uint8_t)(cs - 1U);
        key = xu_key_tbl[xu_idx];

        if (req == UVC_SET_CUR) {
            if (recovery_mode) {
                vc_error = UVC_ERR_INVALID_REQUEST;
                dwc.ep0_stall = 1U;
                return;
            }
            if (setup.wLength != 1U) {
                vc_error = UVC_ERR_OUT_OF_RANGE;
                dwc.ep0_stall = 1U;
            }
            return;
        }

        if (setup.wLength == 0U) {
            vc_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }

        if (req == UVC_GET_LEN) {
            if (setup.wLength < 2U) {
                vc_error = UVC_ERR_INVALID_REQUEST;
                dwc.ep0_stall = 1U;
                return;
            }
            put_le16_x(uvc_reply, 1U);
            vc_error = UVC_ERR_NO_ERROR;
            uvc_send_reply(2U);
            return;
        }

        switch (req) {
        case UVC_GET_INFO:
            val8 = 0x03U;
            break;
        case UVC_GET_MIN:
            val8 = 0U;
            break;
        case UVC_GET_MAX:
            val8 = xu_max_tbl[xu_idx];
            break;
        case UVC_GET_RES:
            val8 = 1U;
            break;
        case UVC_GET_DEF:
            val8 = cfg_get_default_key(key);
            break;
        case UVC_GET_CUR:
            live = (const __xdata uint8_t *)&cfg_live;
            val8 = live[key];
            break;
        default:
            vc_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }

        uvc_reply[0] = val8;
        vc_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(1U);
        return;
    }
#endif

    if (entity != UVC_VC_ENTITY_PU) {
        vc_error = UVC_ERR_INVALID_CONTROL;
        dwc.ep0_stall = 1U;
        return;
    }

    idx = pu_selector_index(cs);
    if (idx < 0) {
        vc_error = UVC_ERR_INVALID_CONTROL;
        dwc.ep0_stall = 1U;
        return;
    }

    if (req == UVC_SET_CUR) {
        if (setup.wLength != 2U) {
            vc_error = UVC_ERR_OUT_OF_RANGE;
            dwc.ep0_stall = 1U;
        }
        return;
    }

    if (setup.wLength == 0U) {
        vc_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    if (req == UVC_GET_INFO) {
        uvc_reply[0] = 0x03U;
        vc_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(1U);
        return;
    }

    switch (req) {
    case UVC_GET_CUR:
        val16 = (idx == 4) ? cfg_live.sharpness : pu_val[(uint8_t)idx];
        break;
    case UVC_GET_MIN:
        val16 = UVC_PU_MIN;
        break;
    case UVC_GET_MAX:
        val16 = (idx == 4) ? 1U : UVC_PU_MAX;
        break;
    case UVC_GET_RES:
        val16 = UVC_PU_RES;
        break;
    case UVC_GET_DEF:
        val16 = (idx == 4) ? pu_sharpness_def : cfg_live.pu_def[(uint8_t)idx];
        break;
    case UVC_GET_LEN:
        val16 = 2U;
        break;
    default:
        vc_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    put_le16_x(uvc_reply, val16);
    vc_error = UVC_ERR_NO_ERROR;
    uvc_send_reply(2U);
}

void uvc_vc_out_complete(void) MS_NONBANKED
{
    __xdata uint8_t buf[2];
    int8_t idx;
    uint16_t val;

#if MS_ENABLE_UVC_XU
    if (setup.bRequest == UVC_SET_CUR && setup.wIndex_hi == UVC_VC_ENTITY_XU) {
        uint8_t cs = setup.wValue_hi;
        uint8_t err;

        if (setup.wValue_lo != 0U || cs < 1U || cs > UVC_XU_NUM_CONTROLS) {
            vc_error = UVC_ERR_INVALID_CONTROL;
            dwc.ep0_stall = 1U;
            return;
        }
        if (setup.wLength != 1U) {
            vc_error = UVC_ERR_OUT_OF_RANGE;
            dwc.ep0_stall = 1U;
            return;
        }
        dma_read_xdata(DMA_EP0_OUT_BUF, buf, 1U);
        err = cfg_set_key_val(xu_key_tbl[(uint8_t)(cs - 1U)], buf[0]);
        if (err != CFG_ERR_OK) {
            vc_error = (err == CFG_ERR_RECOVERY) ? UVC_ERR_INVALID_REQUEST : UVC_ERR_OUT_OF_RANGE;
            dwc.ep0_stall = 1U;
            return;
        }
        vc_error = UVC_ERR_NO_ERROR;
        return;
    }
#endif

    if (setup.bRequest != UVC_SET_CUR || setup.wIndex_hi != UVC_VC_ENTITY_PU
        || setup.wLength != 2U) {
        vc_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    idx = pu_selector_index(setup.wValue_hi);
    if (idx < 0) {
        vc_error = UVC_ERR_INVALID_CONTROL;
        dwc.ep0_stall = 1U;
        return;
    }

    dma_read_xdata(DMA_EP0_OUT_BUF, buf, 2U);
    val = get_le16_x(buf);
    if (val > ((idx == 4) ? 1U : UVC_PU_MAX)) {
        vc_error = UVC_ERR_OUT_OF_RANGE;
        dwc.ep0_stall = 1U;
        return;
    }

    if (idx == 4) {
        cfg_live.sharpness = (uint8_t)val;
        cfg_dirty |= CFG_DIRTY_SHARPNESS;
    } else {
        pu_val[(uint8_t)idx] = (uint8_t)val;
        pu_dirty |= (uint8_t)(1U << (uint8_t)idx);
    }
    vc_error = UVC_ERR_NO_ERROR;
}

void uvc_vs_setup(void) MS_NONBANKED
{
    uint8_t cs = setup.wValue_hi;
    uint8_t req = setup.bRequest;
    uint8_t i;
    uint8_t fmt;
    uint8_t frame;

    if (req == UVC_SET_CUR) {
        if (setup.bmRequestType != 0x21U) {
            vs_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }
    } else if (req >= UVC_GET_CUR && req <= UVC_GET_DEF) {
        if (setup.bmRequestType != 0xA1U) {
            vs_error = UVC_ERR_INVALID_REQUEST;
            dwc.ep0_stall = 1U;
            return;
        }
    } else {
        vs_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    if (setup.wIndex_hi != 0U || setup.wValue_lo != 0U) {
        vs_error = UVC_ERR_INVALID_CONTROL;
        dwc.ep0_stall = 1U;
        return;
    }

    if (cs == UVC_VS_STREAM_ERROR_CODE_CONTROL) {
        if (req == UVC_GET_CUR && setup.wLength >= 1U) {
            uvc_reply[0] = vs_error;
            vs_error = UVC_ERR_NO_ERROR;
            uvc_send_reply(1U);
            return;
        }
        if (req == UVC_GET_INFO && setup.wLength >= 1U) {
            uvc_reply[0] = 0x01U;
            uvc_send_reply(1U);
            return;
        }
        vs_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    if (cs != UVC_VS_PROBE_CONTROL && cs != UVC_VS_COMMIT_CONTROL) {
        vs_error = UVC_ERR_INVALID_CONTROL;
        dwc.ep0_stall = 1U;
        return;
    }

    if (req == UVC_SET_CUR) {
        if (setup.wLength < UVC_PROBE_LEN || setup.wLength > UVC_PROBE_MAX_LEN) {
            vs_error = UVC_ERR_OUT_OF_RANGE;
            dwc.ep0_stall = 1U;
        }
        return;
    }

    if (setup.wLength == 0U) {
        vs_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    if (req == UVC_GET_LEN) {
        put_le16_x(uvc_reply, UVC_PROBE_LEN);
        vs_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(2U);
        return;
    }

    if (req == UVC_GET_INFO) {
        uvc_reply[0] = 0x03U;
        vs_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(1U);
        return;
    }

    if (req == UVC_GET_CUR) {
        if (cs == UVC_VS_COMMIT_CONTROL) {
            for (i = 0U; i < UVC_PROBE_LEN; i++)
                uvc_reply[i] = vs_commit[i];
        } else {
            for (i = 0U; i < UVC_PROBE_LEN; i++)
                uvc_reply[i] = vs_probe[i];
        }
        vs_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(UVC_PROBE_LEN);
        return;
    }

    /* Serve GET_MIN/GET_MAX/GET_DEF for both VS_PROBE and VS_COMMIT (host compatibility). */
    fmt = vs_probe[2];
    if (fmt < 1U || fmt > UVC_NUM_FORMATS)
        fmt = UVC_FMT_YUY2;
    frame = vs_probe[3];
    if (frame < 1U || frame > vs_max_frame(dwc.speed, fmt))
        frame = 1U;

    if (req == UVC_GET_MIN) {
        for (i = 0U; i < UVC_PROBE_LEN; i++)
            uvc_reply[i] = vs_probe[i];
        put_le32_x(&uvc_reply[4], vs_min_interval(dwc.speed, fmt, frame));
        vs_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(UVC_PROBE_LEN);
        return;
    }

    if (req == UVC_GET_MAX) {
        for (i = 0U; i < UVC_PROBE_LEN; i++)
            uvc_reply[i] = vs_probe[i];
        put_le32_x(&uvc_reply[4], vs_max_interval(dwc.speed, fmt, frame));
        vs_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(UVC_PROBE_LEN);
        return;
    }

    if (req == UVC_GET_DEF) {
        vs_fmt_tmp = UVC_FMT_YUY2;
        vs_frm_tmp = 1U;
        vs_iv_tmp = vs_default_interval(dwc.speed, UVC_FMT_YUY2, 1U);
        vs_qual_tmp = 0U;
        vs_build_record_tmp(uvc_reply);
        vs_error = UVC_ERR_NO_ERROR;
        uvc_send_reply(UVC_PROBE_LEN);
        return;
    }

    vs_error = UVC_ERR_INVALID_REQUEST;
    dwc.ep0_stall = 1U;
}

void uvc_vs_out_complete(void) MS_NONBANKED
{
    uint8_t i;
    uint16_t qual;

    if (setup.bRequest != UVC_SET_CUR
        || setup.wLength < UVC_PROBE_LEN || setup.wLength > UVC_PROBE_MAX_LEN
        || (setup.wValue_hi != UVC_VS_PROBE_CONTROL
            && setup.wValue_hi != UVC_VS_COMMIT_CONTROL)) {
        vs_error = UVC_ERR_INVALID_REQUEST;
        dwc.ep0_stall = 1U;
        return;
    }

    dma_read_xdata(DMA_EP0_OUT_BUF, uvc_reply, UVC_PROBE_LEN);
    vs_normalize(uvc_reply);
    for (i = 0U; i < UVC_PROBE_LEN; i++)
        vs_probe[i] = uvc_reply[i];

    if (setup.wValue_hi == UVC_VS_COMMIT_CONTROL) {
        for (i = 0U; i < UVC_PROBE_LEN; i++)
            vs_commit[i] = vs_probe[i];
        cur_format = vs_commit[2];
        cur_frame = vs_commit[3];
        stream_fps = vs_interval_to_fps(vs_commit[5], vs_commit[6]);
        if (cur_format == UVC_FMT_MJPEG) {
            qual = get_le16_x(&vs_commit[14]);
            uvc_qtab_req = vs_quality_to_qrow(qual);
        }
        vs_dirty = 1U;

        if (uvc_want_stream() != 0U
            && (dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_ENABLED)
            && !(dwc.eps[DWC3_EP_VIDEO_IN].flags & DWC3_EP_TRANSFER_STARTED)) {
            uvc_stream_start(0U);
        }
    }

    vs_error = UVC_ERR_NO_ERROR;
}

void uvc_mark_vs_dirty(void) MS_NONBANKED
{
    EA = 0;
    vs_dirty = 1U;
    EA = 1;
}
