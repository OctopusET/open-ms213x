/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef HUD_H
#define HUD_H

#include <stdint.h>
#include "config.h"

#if MS_IS_S_SERIES && MS_ENABLE_HUD

/* S-series V3 no-signal real-time diagnostic HUD canvas geometry (HW-upscaled). */
#define HUD_CANVAS_W            320U
#define HUD_CANVAS_H            180U
#define HUD_NV12_UV_WORD_BASE   0x000A0000UL

extern __xdata uint8_t hud_active;
extern __xdata uint8_t hud_drawn;

void hud_init(void);
void hud_stream_prepare(void);
void hud_draw_frame_now(void);
void hud_exit(void);
void hud_on_mode_change(void);
void hud_task(uint16_t now_tick);

#endif /* MS_IS_S_SERIES && MS_ENABLE_HUD */

#endif /* HUD_H */
