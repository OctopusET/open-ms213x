/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef NOSIG_OVERLAY_H
#define NOSIG_OVERLAY_H

#include "config.h"
#include "uvc.h"

#define OVERLAY_PIXCLK_CAP_10K      20000UL
#define OVERLAY_HUD_NV12_CAP_10K    25000UL

#if MS_IS_S_SERIES && !MS_DEMO_HOOKS

#include "testgen.h"

#define MS_HAS_OVERLAY 1

#if MS_ENABLE_OSD

#include "osd.h"

#define overlay_active()            ((testgen_active != 0U || osd_logo_active != 0U) ? 1U : 0U)
#define overlay_ready()             ((testgen_active != 0U) \
                                     ? testgen_ready \
                                     : ((osd_logo_active != 0U && osd_row_idx == OSD_ROW_DONE) ? 1U : 0U))
#define overlay_init()              testgen_overlay_init()
#define overlay_prepare()           do { \
    if (testgen_wants_active() != 0U) { osd_logo_exit(); testgen_stream_prepare(); } \
    else { osd_stream_prepare(); } \
} while (0)
#define overlay_draw_now()          do { \
    if (testgen_active != 0U) testgen_draw_frame_now(); \
    else osd_draw_frame_now(); \
} while (0)
#define overlay_exit()              do { testgen_exit(); osd_logo_exit(); } while (0)
#define overlay_task(t)             testgen_overlay_task(t)
#define overlay_on_signal_lock(h)   do { (void)(h); testgen_on_signal_lock(); osd_logo_exit(); } while (0)
#define overlay_on_mode_change(w, h, d) do { \
    if (testgen_active != 0U) testgen_on_mode_change((w), (h), (d)); \
    else osd_on_mode_change((w), (h), (d)); \
} while (0)
#define overlay_set_canvas(w, h, out_w, dst_h) do { \
    if (testgen_active != 0U && testgen_mode == TESTGEN_AVSYNC) { \
        (w) = TESTGEN_AVSYNC_W; \
        (h) = TESTGEN_AVSYNC_H; \
    } else { \
        (w) = ((out_w) < OSD_MAX_CANVAS_W) ? (out_w) : OSD_MAX_CANVAS_W; \
        (h) = ((dst_h) < OSD_MAX_CANVAS_H) ? (dst_h) : OSD_MAX_CANVAS_H; \
    } \
} while (0)
#define OVERLAY_CAP_PIXCLK_10K(val, fmt) do { \
    if (testgen_active != 0U && testgen_mode == TESTGEN_AVSYNC && (fmt) == UVC_FMT_NV12) { \
        if ((val) > OVERLAY_HUD_NV12_CAP_10K) (val) = OVERLAY_HUD_NV12_CAP_10K; \
    } else if ((fmt) != UVC_FMT_NV12 && (val) > OVERLAY_PIXCLK_CAP_10K) { \
        (val) = OVERLAY_PIXCLK_CAP_10K; \
    } \
} while (0)

#elif MS_ENABLE_HUD

#include "hud.h"

#define overlay_active()            ((testgen_active != 0U || hud_active != 0U) ? 1U : 0U)
#define overlay_ready()             ((testgen_active != 0U) \
                                     ? testgen_ready \
                                     : ((hud_active != 0U && hud_drawn != 0U) ? 1U : 0U))
#define overlay_init()              testgen_overlay_init()
#define overlay_prepare()           do { \
    if (testgen_wants_active() != 0U) { hud_exit(); testgen_stream_prepare(); } \
    else { hud_stream_prepare(); } \
} while (0)
#define overlay_draw_now()          do { \
    if (testgen_active != 0U) testgen_draw_frame_now(); \
    else hud_draw_frame_now(); \
} while (0)
#define overlay_exit()              do { testgen_exit(); hud_exit(); } while (0)
#define overlay_task(t)             testgen_overlay_task(t)
#define overlay_on_signal_lock(h)   do { \
    testgen_on_signal_lock(); \
    if ((h) == 0U) hud_exit(); \
} while (0)
#define overlay_on_mode_change(w, h, d) do { \
    if (testgen_active != 0U) testgen_on_mode_change((w), (h), (d)); \
    else hud_on_mode_change(); \
} while (0)
#define overlay_set_canvas(w, h, out_w, dst_h) do { \
    if (testgen_active != 0U) { \
        if (testgen_mode == TESTGEN_AVSYNC) { \
            (w) = TESTGEN_AVSYNC_W; \
            (h) = TESTGEN_AVSYNC_H; \
        } else { \
            (w) = ((out_w) < TESTGEN_MAX_CANVAS_W) ? (out_w) : TESTGEN_MAX_CANVAS_W; \
            (h) = ((dst_h) < TESTGEN_MAX_CANVAS_H) ? (dst_h) : TESTGEN_MAX_CANVAS_H; \
        } \
    } else { \
        (w) = HUD_CANVAS_W; \
        (h) = HUD_CANVAS_H; \
    } \
} while (0)
#define OVERLAY_CAP_PIXCLK_10K(val, fmt) do { \
    if ((fmt) == UVC_FMT_NV12) { \
        if ((testgen_active == 0U || testgen_mode == TESTGEN_AVSYNC) \
            && (val) > OVERLAY_HUD_NV12_CAP_10K) \
            (val) = OVERLAY_HUD_NV12_CAP_10K; \
    } else if ((val) > OVERLAY_PIXCLK_CAP_10K) { \
        (val) = OVERLAY_PIXCLK_CAP_10K; \
    } \
} while (0)

#else /* Base S-series V3 (testgen + live SDRAM OSD only) */

#define overlay_active()            (testgen_active)
#define overlay_ready()             ((testgen_active != 0U && testgen_ready != 0U) ? 1U : 0U)
#define overlay_init()              testgen_init()
#define overlay_prepare()           testgen_stream_prepare()
#define overlay_draw_now()          testgen_draw_frame_now()
#define overlay_exit()              testgen_exit()
#define overlay_task(t)             testgen_task(t)
#define overlay_on_signal_lock(h)   do { (void)(h); testgen_on_signal_lock(); } while (0)
#define overlay_on_mode_change(w, h, d) testgen_on_mode_change((w), (h), (d))
#define overlay_set_canvas(w, h, out_w, dst_h) do { \
    if (testgen_mode == TESTGEN_AVSYNC) { \
        (w) = TESTGEN_AVSYNC_W; \
        (h) = TESTGEN_AVSYNC_H; \
    } else { \
        (w) = ((out_w) < TESTGEN_MAX_CANVAS_W) ? (out_w) : TESTGEN_MAX_CANVAS_W; \
        (h) = ((dst_h) < TESTGEN_MAX_CANVAS_H) ? (dst_h) : TESTGEN_MAX_CANVAS_H; \
    } \
} while (0)
#define OVERLAY_CAP_PIXCLK_10K(val, fmt) do { \
    if (testgen_mode == TESTGEN_AVSYNC && (fmt) == UVC_FMT_NV12) { \
        if ((val) > OVERLAY_HUD_NV12_CAP_10K) (val) = OVERLAY_HUD_NV12_CAP_10K; \
    } else if ((fmt) != UVC_FMT_NV12 && (val) > OVERLAY_PIXCLK_CAP_10K) { \
        (val) = OVERLAY_PIXCLK_CAP_10K; \
    } \
} while (0)

#endif

#else /* Non-S V2 builds */

#define MS_HAS_OVERLAY 0
#define overlay_active()            0U
#define overlay_ready()             0U
#define overlay_init()              do { } while (0)
#define overlay_prepare()           do { } while (0)
#define overlay_draw_now()          do { } while (0)
#define overlay_exit()              do { } while (0)
#define overlay_task(t)             do { } while (0)
#define overlay_on_signal_lock(h)   do { } while (0)
#define overlay_on_mode_change(w, h, d) do { } while (0)
#define overlay_set_canvas(w, h, out_w, dst_h) do { } while (0)
#define OVERLAY_CAP_PIXCLK_10K(val, fmt) do { } while (0)

#endif

/* SDCC --Werror-safe guards (avoid warning 110/126 when MS_HAS_OVERLAY == 0). */
#if MS_HAS_OVERLAY
#define OVERLAY_OR_ACTIVE(expr)     ((expr) || overlay_active() != 0U)
#define OVERLAY_AND_INACTIVE(expr)  ((expr) && overlay_active() == 0U)
#else
#define OVERLAY_OR_ACTIVE(expr)     (expr)
#define OVERLAY_AND_INACTIVE(expr)  (expr)
#endif

#endif /* NOSIG_OVERLAY_H */
