/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef TESTGEN_H
#define TESTGEN_H

#include <stdint.h>
#include "config.h"

#if MS_IS_S_SERIES

/* Runtime test pattern generator modes (HID 0xA0 0x09). */
enum testgen_mode_id {
    TESTGEN_OFF     = 0,
    TESTGEN_SMPTE   = 1,
    TESTGEN_CHECKER = 2,
    TESTGEN_RAMP    = 3,
    TESTGEN_AVSYNC  = 4,
    TESTGEN_MAX     = 4,
};

#define TESTGEN_FLAG_FORCE      0x01U

/* Live SDRAM OSD actions (HID 0xA0 0x0A). */
enum osd_live_action {
    OSD_LIVE_ACT_STATUS = 0,
    OSD_LIVE_ACT_BEGIN  = 1,
    OSD_LIVE_ACT_COMMIT = 2,
    OSD_LIVE_ACT_CLEAR  = 3,
};

#define OSD_LIVE_LOGO_W         260U
#define OSD_LIVE_LOGO_H         77U
#define OSD_LIVE_ROW_BYTES      130U
#define OSD_LIVE_MAX_LEN        10010U

/* Live SDRAM OSD staging area at top of 8 MiB SDRAM (0x1FE000..0x1FE9C7 words = pages 0x7F8..0x7FA). */
#define OSD_LIVE_WORD_BASE      0x001FE000UL
#define OSD_LIVE_PAGE_LO        0xF8U
#define OSD_LIVE_PAGE_HI        0x87U

/* A/V sync 320x180 dual-buffer canvas (Buf0 = 0x000000 dark+counter, Buf1 = 0x010000 white flash). */
#define TESTGEN_AVSYNC_W        320U
#define TESTGEN_AVSYNC_H        180U
#define TESTGEN_AVSYNC_PERIOD   60U
#define TESTGEN_AVSYNC_BEEP_MS  17U

#define TESTGEN_MAX_CANVAS_W    1920U
#define TESTGEN_MAX_CANVAS_H    1080U
#define TESTGEN_NV12_UV_BASE    0x000A0000UL

/* Shared ISR / main-loop state (XDATA, 0 B BSEG, 0 B DSEG). */
extern volatile __xdata uint8_t  testgen_mode;
extern volatile __xdata uint8_t  testgen_flags;
extern volatile __xdata uint8_t  testgen_dirty;
extern volatile __xdata uint8_t  testgen_active;
extern volatile __xdata uint8_t  testgen_ready;
extern volatile __xdata uint8_t  testgen_audio_active;

extern volatile __xdata uint8_t  avsync_vsync_en;
extern volatile __xdata uint8_t  avsync_mod;
extern volatile __xdata uint8_t  avsync_beep_ms;
extern volatile __xdata uint8_t  avsync_frame_seq;

extern volatile __xdata uint8_t  osd_live_valid;
extern volatile __xdata uint8_t  osd_live_force;
extern volatile __xdata uint8_t  osd_live_dirty;
extern volatile __xdata uint8_t  osd_rx_armed;
extern volatile __xdata uint16_t osd_rx_rem;
extern volatile __xdata uint8_t  osd_sdram_awake;
extern volatile __xdata uint8_t  osd_sdram_wake_req;

/* HOME (--nooverlay, ISR-reachable) helpers in src/testgen_isr.c. */
void testgen_isr_reset(void) MS_NONBANKED;
void testgen_hid_cmd(void) MS_NONBANKED;
void osd_rx_write_chunk(uint8_t skip, uint16_t len) MS_NONBANKED;
void testgen_audio_start_trbs(uint16_t pkt_len) MS_NONBANKED;
uint8_t testgen_audio_on_ep5_inprog(uint8_t status) MS_NONBANKED;

/* BANK1 renderer and lifecycle hooks in src/testgen.c. */
void testgen_init(void);
void testgen_overlay_init(void);
void testgen_overlay_task(uint16_t now_tick);
void testgen_audio_sync(uint8_t enable);
uint8_t testgen_wants_active(void);
void testgen_stream_prepare(void);
void testgen_draw_frame_now(void);
void testgen_exit(void);
void testgen_on_mode_change(uint16_t win_w, uint16_t win_h, uint8_t decim_x2);
void testgen_on_signal_lock(void);
void testgen_task(uint16_t now_tick);

#endif /* MS_IS_S_SERIES */

#endif /* TESTGEN_H */
