/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef SCALER_H
#define SCALER_H

#include <stdint.h>
#include "config.h"

#if !MS_IS_S_SERIES
extern __xdata uint16_t sc_disp_w;
extern __xdata uint16_t sc_disp_h;
extern __xdata uint16_t sc_pad_x;
extern __xdata uint16_t sc_pad_y;

uint16_t scale_ratio_q12(uint16_t a, uint16_t b);
#endif
void scaler_window_apply(void);
void frame_rate_apply(void);
#if MS_IS_S_SERIES && !MS_DEMO_HOOKS
void s_direct_mjpeg_vtotal_adjust(void);
#endif
#if MS_IS_S_SERIES && MS_DEMO_HOOKS
struct demo_scaler_win {
    uint16_t win_w;
    uint16_t win_h;
};
void demo_scaler_params(uint8_t fmt, uint16_t out_w, uint16_t out_h,
                        __xdata struct demo_scaler_win *out);
void scaler_demo_retarget(uint16_t w, uint16_t h);
#endif

#endif /* SCALER_H */
