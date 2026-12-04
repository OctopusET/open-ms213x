/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OSD_H
#define OSD_H

#include <stdint.h>
#include "config.h"

#if MS_IS_S_SERIES && MS_ENABLE_OSD

/* S-series V3b no-signal OSD splash geometry and SPI flash slot 0 layout */
#define OSD_LOGO_W              260U
#define OSD_LOGO_H              77U
#define OSD_ROW_BYTES           130U
#define OSD_ROW_DONE            0xFFFFU
#define OSD_FLASH_ADDR          0x0001A000UL
#define OSD_NV12_UV_WORD_BASE   0x000A0000UL
#define OSD_MAX_CANVAS_W        1920U
#define OSD_MAX_CANVAS_H        1080U

/* Exported runtime state (accessible by audio.c, scaler.c, video.c, and tests) */
extern __xdata uint8_t  osd_logo_active;
extern __xdata uint8_t  osd_nosig_ready;
extern __xdata uint16_t osd_row_idx;
extern __xdata uint16_t osd_area_w;
extern __xdata uint16_t osd_area_h;
extern __xdata uint8_t  osd_decim_x2;

void osd_init(void);
uint8_t osd_sdram_fill(uint32_t base_addr, uint32_t count, uint32_t fill_word);
void osd_stream_prepare(void);
void osd_draw_frame_now(void);
void osd_logo_enter(void);
void osd_logo_exit(void);
void osd_on_mode_change(uint16_t win_w, uint16_t win_h, uint8_t decim_x2);
void osd_logo_task(uint16_t now_tick);

#endif /* MS_IS_S_SERIES && MS_ENABLE_OSD */

#endif /* OSD_H */
