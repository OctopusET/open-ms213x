/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef UVC_H
#define UVC_H

#include <stdint.h>
#include "config.h"

/* No-signal streaming policy when signal_present == 0 */
#define MS_NOSIG_COLORBAR       0U
#define MS_NOSIG_HOLD_STREAM    1U

#if !defined(MS_NOSIG_MODE_DEFAULT) && defined(MS_NOSIG_DEFAULT)
#define MS_NOSIG_MODE_DEFAULT   MS_NOSIG_DEFAULT
#endif
#ifndef MS_NOSIG_MODE_DEFAULT
#define MS_NOSIG_MODE_DEFAULT   MS_NOSIG_COLORBAR
#endif

/* UVC 1.0 interface numbers in normal mode */
#define UVC_IF_VC               0U
#define UVC_IF_VS               1U

/* UVC 1.0 VideoControl entity IDs */
#define UVC_VC_ENTITY_IF        0U
#define UVC_VC_ENTITY_IT        1U
#define UVC_VC_ENTITY_PU        2U
#define UVC_VC_ENTITY_OT        3U
#if MS_ENABLE_UVC_XU
#define UVC_VC_ENTITY_XU        4U
#define UVC_VC_ENTITY_MAX       UVC_VC_ENTITY_XU

/* Optional Extension Unit control selectors (1:1 with 1-byte MSCF keys). */
#define UVC_XU_CS_NOSIG_MODE        1U
#define UVC_XU_CS_RAW_BYPASS_MODE   2U
#define UVC_XU_CS_SHARPNESS         3U
#define UVC_XU_CS_MJPEG_Q_DEFAULT   4U
#define UVC_XU_CS_SPDIF_OUT_MODE    5U
#define UVC_XU_CS_EDID_MODE         6U
#define UVC_XU_CS_ASPECT_MODE       7U
#define UVC_XU_CS_DEINTERLACE       8U
#define UVC_XU_NUM_CONTROLS         8U
#else
#define UVC_VC_ENTITY_MAX       UVC_VC_ENTITY_OT
#endif

/* UVC 1.0 class-specific request codes */
#define UVC_SET_CUR             0x01U
#define UVC_GET_CUR             0x81U
#define UVC_GET_MIN             0x82U
#define UVC_GET_MAX             0x83U
#define UVC_GET_RES             0x84U
#define UVC_GET_LEN             0x85U
#define UVC_GET_INFO            0x86U
#define UVC_GET_DEF             0x87U

/* UVC 1.0 VideoControl selectors */
#define UVC_VC_VIDEO_POWER_MODE_CONTROL     0x01U
#define UVC_VC_REQUEST_ERROR_CODE_CONTROL   0x02U

/* UVC 1.0 Processing Unit selectors */
#define UVC_PU_BRIGHTNESS_CONTROL           0x02U
#define UVC_PU_CONTRAST_CONTROL             0x03U
#define UVC_PU_HUE_CONTROL                  0x06U
#define UVC_PU_SATURATION_CONTROL           0x07U
#define UVC_PU_SHARPNESS_CONTROL            0x08U

/* UVC 1.0 VideoStreaming selectors */
#define UVC_VS_PROBE_CONTROL                0x01U
#define UVC_VS_COMMIT_CONTROL               0x02U
#define UVC_VS_STREAM_ERROR_CODE_CONTROL    0x06U

/* UVC 1.0 request error codes (Table 4-4) */
#define UVC_ERR_NO_ERROR                    0x00U
#define UVC_ERR_OUT_OF_RANGE                0x04U
#define UVC_ERR_INVALID_UNIT                0x05U
#define UVC_ERR_INVALID_CONTROL             0x06U
#define UVC_ERR_INVALID_REQUEST             0x07U

/* UVC 1.0 format & frame indices (strictly ascending per UVC 1.0 3.9.2.3) */
#define UVC_FMT_YUY2                        1U
#define UVC_FMT_MJPEG                       2U
#if MS_IS_S_SERIES
#define UVC_FMT_NV12                        3U
#define UVC_FMT_RGB24                       4U
#define UVC_NUM_FORMATS                     4U
#define UVC_BULK_MAX_PAYLOAD                0x00004000UL
#define UVC_MAX_FRAMES                      8U
#define UVC_SS_FRAMES_YUY2                  7U
#define UVC_SS_FRAMES_MJPEG                 8U
#define UVC_SS_FRAMES_NV12                  7U
#define UVC_SS_FRAMES_RGB24                 5U
#else
#define UVC_NUM_FORMATS                     2U
#define UVC_BULK_MAX_PAYLOAD                0x00003C00UL
#define UVC_MAX_FRAMES                      6U
#define UVC_SS_FRAMES_YUY2                  6U
#endif
#define UVC_NUM_FRAMES                      5U
#define UVC_PROBE_LEN                       26U
#define UVC_PROBE_MAX_LEN                   48U

/* Exported runtime state (accessible by video.c and test harnesses) */
extern volatile __xdata uint8_t nosig_mode;
extern volatile __xdata uint8_t signal_present;
extern volatile __xdata uint8_t stream_live;
extern volatile __xdata uint8_t pu_dirty;
extern volatile __xdata uint8_t vs_dirty;
extern __xdata uint8_t video_running;
#if MS_IS_S_SERIES
extern volatile __xdata uint8_t video_stop_pending;
#endif
extern __xdata uint8_t cur_format;
extern __xdata uint8_t cur_frame;
extern __xdata uint8_t stream_fps;
extern __xdata uint8_t uvc_qtab_req;
extern __xdata uint8_t pu_val[4];
extern __xdata uint8_t pu_sharpness_def;

void uvc_init(void) MS_NONBANKED;
void uvc_on_connect(void) MS_NONBANKED;
void uvc_on_reset(void) MS_NONBANKED;
void uvc_on_set_config(uint8_t cfg) MS_NONBANKED;
uint8_t uvc_want_stream(void) MS_NONBANKED;

void uvc_vc_setup(void) MS_NONBANKED;
void uvc_vc_out_complete(void) MS_NONBANKED;
void uvc_vs_setup(void) MS_NONBANKED;
void uvc_vs_out_complete(void) MS_NONBANKED;

void uvc_stream_start(uint8_t halted_hdr) MS_NONBANKED;
void uvc_stream_arm(void) MS_NONBANKED;
void uvc_stream_stop_ep7(void) MS_NONBANKED;
void uvc_on_ep7_clear_halt(void) MS_NONBANKED;
void uvc_on_ep7_end_complete(void) MS_NONBANKED;

void uvc_mark_vs_dirty(void) MS_NONBANKED;
void stream_state_sync(void);

#endif /* UVC_H */
