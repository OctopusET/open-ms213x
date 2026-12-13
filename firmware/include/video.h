/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef VIDEO_H
#define VIDEO_H

#include <stdint.h>

#include "config.h"
#include "hdmi_rx.h"
#include "video_modes_gen.h"

struct video_timing {
    uint8_t  polarity;
    uint16_t htotal;
    uint16_t vtotal;
    uint16_t hactive;
    uint16_t vactive;
    uint16_t pixclk;
    uint16_t vfreq;
    uint16_t hoffset;
    uint16_t voffset;
    uint16_t hsyncwidth;
    uint16_t vsyncwidth;
};

struct frame_size {
    uint16_t width;
    uint16_t height;
};

#define VIDEO_MODE_1080P_IDX    VIDEO_MODE_1920X1080P60

extern const __code struct video_timing video_modes[VIDEO_NUM_MODES];
extern __xdata struct video_timing in_timing;
extern __xdata struct video_timing out_timing;
extern __xdata uint16_t in_vfreq_x100;
extern __xdata uint8_t in_predec_4k;

void video_init(void);
void f5ed_f5cf_enable(uint8_t on);
void video_mute_set(uint8_t on);
void rx_interlace_set(uint8_t interlaced);
void input_colour_format_apply(const __xdata struct hdmi_info *info,
                               const __xdata struct video_timing *meas);
#if MS_IS_S_SERIES
void pixclk_set_s_10k(uint16_t clk_10k);
void s_capture_ctl_apply(void);
#else
void pixclk_set_divider(uint8_t div);
uint8_t video_is_hi_res(void);
void video_frc_win_apply(uint8_t single_buf, uint16_t pitch);
void video_housekeeping_poll(void);
void video_aspect_reapply(void);
#endif
void out_timing_apply(const __xdata struct video_timing *t);
void copy_timing_code(__xdata struct video_timing *dst,
                      const __code struct video_timing *src);
void video_reset_in_timing_1080p(void);
void frame_rate_mode(uint16_t in_vf, uint16_t out_vf);
uint8_t video_restart_begin(__xdata uint8_t *settle_ms);
void video_restart_finish(uint8_t saved_st);
void video_path_stop(void);
void video_capture_pause_hw(void);
uint8_t video_capture_pause(void);
void video_capture_resume(void);
void sharpness_apply(void);
void vehc_range_apply(void);
void vehc_apply_pu(uint8_t dirty_mask, uint8_t brt, uint8_t con, uint8_t hue, uint8_t sat);

#endif /* VIDEO_H */
