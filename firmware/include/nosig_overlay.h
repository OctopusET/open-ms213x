/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef NOSIG_OVERLAY_H
#define NOSIG_OVERLAY_H

#include "config.h"
#include "uvc.h"

#define OVERLAY_PIXCLK_CAP_10K      20000UL
#define OVERLAY_HUD_NV12_CAP_10K    25000UL

#if MS_IS_S_SERIES && MS_ENABLE_OSD

#include "osd.h"

#define MS_HAS_OVERLAY 1
#define overlay_active()            (osd_logo_active)
#define overlay_ready()             ((osd_logo_active != 0U && osd_row_idx == OSD_ROW_DONE) ? 1U : 0U)
#define overlay_init()              osd_init()
#define overlay_prepare()           osd_stream_prepare()
#define overlay_draw_now()          osd_draw_frame_now()
#define overlay_exit()              osd_logo_exit()
#define overlay_task(t)             osd_logo_task(t)
#define overlay_on_signal_lock(h)   do { (void)(h); osd_logo_exit(); } while (0)
#define overlay_on_mode_change(w, h, d) osd_on_mode_change((w), (h), (d))
#define overlay_set_canvas(w, h, out_w, dst_h) do { \
    (w) = ((out_w) < OSD_MAX_CANVAS_W) ? (out_w) : OSD_MAX_CANVAS_W; \
    (h) = ((dst_h) < OSD_MAX_CANVAS_H) ? (dst_h) : OSD_MAX_CANVAS_H; \
} while (0)
#define OVERLAY_CAP_PIXCLK_10K(val, fmt) do { \
    if ((fmt) != UVC_FMT_NV12 && (val) > OVERLAY_PIXCLK_CAP_10K) \
        (val) = OVERLAY_PIXCLK_CAP_10K; \
} while (0)

#elif MS_IS_S_SERIES && MS_ENABLE_HUD

#include "hud.h"

#define MS_HAS_OVERLAY 1
#define overlay_active()            (hud_active)
#define overlay_ready()             ((hud_active != 0U && hud_drawn != 0U) ? 1U : 0U)
#define overlay_init()              hud_init()
#define overlay_prepare()           hud_stream_prepare()
#define overlay_draw_now()          hud_draw_frame_now()
#define overlay_exit()              hud_exit()
#define overlay_task(t)             hud_task(t)
#define overlay_on_signal_lock(h)   do { if ((h) == 0U) hud_exit(); } while (0)
#define overlay_on_mode_change(w, h, d) hud_on_mode_change()
#define overlay_set_canvas(w, h, out_w, dst_h) do { \
    (w) = HUD_CANVAS_W; \
    (h) = HUD_CANVAS_H; \
} while (0)
#define OVERLAY_CAP_PIXCLK_10K(val, fmt) do { \
    if ((fmt) == UVC_FMT_NV12) { \
        if ((val) > OVERLAY_HUD_NV12_CAP_10K) \
            (val) = OVERLAY_HUD_NV12_CAP_10K; \
    } else if ((val) > OVERLAY_PIXCLK_CAP_10K) { \
        (val) = OVERLAY_PIXCLK_CAP_10K; \
    } \
} while (0)

#else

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
