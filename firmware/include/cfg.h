/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef CFG_H
#define CFG_H

#include <stdint.h>
#include "config.h"

#define MS_CFG_MAGIC_0          'M'
#define MS_CFG_MAGIC_1          'S'
#define MS_CFG_MAGIC_2          'C'
#define MS_CFG_MAGIC_3          'F'

enum ms_cfg_layout {
    MS_CFG_SCHEMA_VER = 1,
    MS_CFG_BLOB_LEN   = 48,
    MS_CFG_POLICY_OFS = 22,
    MS_CFG_BODY_LEN   = 24,
};

/* Target IDs (match USB PID low byte). */
enum ms_target_id {
    MS_TARGET_MS2130  = 0x30,
    MS_TARGET_MS2131  = 0x31,
    MS_TARGET_MS2130S = 0x32,
    MS_TARGET_MS2131S = 0x33,
};

#if MS_IS_S_SERIES
#if MS_HAS_HDMI_TX || (MS_DEMO_HOOKS && (MS_CPU_MHZ >= 48U))
#define MS_CFG_TARGET_ID        MS_TARGET_MS2131S
#else
#define MS_CFG_TARGET_ID        MS_TARGET_MS2130S
#endif
#else
#if MS_HAS_HDMI_TX
#define MS_CFG_TARGET_ID        MS_TARGET_MS2131
#else
#define MS_CFG_TARGET_ID        MS_TARGET_MS2130
#endif
#endif

/* Compile-time SPDIF/I2S output capability gate (LQFP-100 MS2131/MS2131S pin 73 only). */
#define MS_SPDIF_CAPABLE        (MS_ENABLE_SPDIF_I2S_OUT && MS_HAS_HDMI_TX)

/* Compile-time hardware aspect-ratio (pillarbox/letterbox) capability gate. */
#define MS_ASPECT_CAPABLE       (!MS_IS_S_SERIES)

/* Compile-time S-series hardware audio mixer + CJC8988 codec control gate. */
#define MS_AUDIO_MIXER_CAPABLE  (MS_IS_S_SERIES && MS_HAS_EXT_CODEC)

/* Compile-time S-series UAC 1.0 Audio OUT (EP 0x02) capability gate. */
#define MS_UAC_OUT_CAPABLE      (MS_IS_S_SERIES && MS_HAS_EXT_CODEC && MS_UAC_OUT)

enum ms_cap_flag {
    MS_CAP_HDMI_TX     = 0x01,
    MS_CAP_SPDIF_OUT   = 0x02,
    MS_CAP_EXT_CODEC   = 0x04,
    MS_CAP_UVC_XU      = 0x08,
    MS_CAP_FLASH_SAVE  = 0x10,
    MS_CAP_S_SERIES    = 0x20,
    MS_CAP_OSD         = 0x40,
    MS_CAP_ASPECT_MODE = 0x80,
};

#define MS_CAP_FLAGS_VAL ( \
    MS_CAP_FLASH_SAVE | \
    (MS_HAS_HDMI_TX                    ? MS_CAP_HDMI_TX     : 0U) | \
    (MS_SPDIF_CAPABLE                  ? MS_CAP_SPDIF_OUT   : 0U) | \
    (MS_HAS_EXT_CODEC                  ? MS_CAP_EXT_CODEC   : 0U) | \
    (MS_ENABLE_UVC_XU                  ? MS_CAP_UVC_XU      : 0U) | \
    (MS_IS_S_SERIES                    ? MS_CAP_S_SERIES    : 0U) | \
    ((MS_IS_S_SERIES && MS_ENABLE_OSD) ? MS_CAP_OSD         : 0U) | \
    (MS_ASPECT_CAPABLE                 ? MS_CAP_ASPECT_MODE : 0U)   \
)

/* Extended capability bitmask reported by HID 0xA0 0x06 GET_INFO2. */
enum ms_cap2_flag {
    MS_CAP2_COLD_RESET  = 0x01,
    MS_CAP2_AUDIO_MIXER = 0x02,
    MS_CAP2_UAC_OUT     = 0x04,
    MS_CAP2_TESTGEN     = 0x08,
    MS_CAP2_LIVE_OSD    = 0x10,
};

#if MS_DEMO_HOOKS
#define MS_CAP2_FLAGS_VAL ( \
    MS_CAP2_COLD_RESET | \
    (MS_AUDIO_MIXER_CAPABLE ? MS_CAP2_AUDIO_MIXER : 0U) | \
    (MS_UAC_OUT_CAPABLE     ? MS_CAP2_UAC_OUT     : 0U)   \
)
#else
#define MS_CAP2_FLAGS_VAL ( \
    MS_CAP2_COLD_RESET | \
    (MS_IS_S_SERIES         ? (MS_CAP2_TESTGEN | MS_CAP2_LIVE_OSD) : 0U) | \
    (MS_AUDIO_MIXER_CAPABLE ? MS_CAP2_AUDIO_MIXER : 0U) | \
    (MS_UAC_OUT_CAPABLE     ? MS_CAP2_UAC_OUT     : 0U)   \
)
#endif

enum ms_cfg_source {
    MS_CFG_SRC_CODE_DEFAULT  = 0,
    MS_CFG_SRC_RAM_OVERRIDE  = 1,
    MS_CFG_SRC_HARD_FALLBACK = 2,
    MS_CFG_SRC_RECOVERY      = 3,
    MS_CFG_SRC_FLASH_NVS     = 4,
};

enum cfg_subcmd {
    CFG_SUB_GET_INFO    = 0x00,
    CFG_SUB_GET_LIVE    = 0x01,
    CFG_SUB_GET_DEFAULT = 0x02,
    CFG_SUB_SET_KEY     = 0x03,
    CFG_SUB_RESET_RAM   = 0x04,
    CFG_SUB_EDID_CMD    = 0x05,
    CFG_SUB_GET_INFO2   = 0x06,
    CFG_SUB_MIXER_GET   = 0x07,
    CFG_SUB_MIXER_SET   = 0x08,
    CFG_SUB_TESTGEN     = 0x09,
    CFG_SUB_OSD_CMD     = 0x0A,
    CFG_SUB_NVS_CMD     = 0x0B,
};

enum nvs_action {
    NVS_ACT_STATUS = 0,
    NVS_ACT_SAVE   = 1,
    NVS_ACT_RESET  = 2,
};

enum nvs_state_id {
    NVS_STATE_IDLE    = 0,
    NVS_STATE_PENDING = 1,
    NVS_STATE_BUSY    = 2,
};

enum nvs_err_code {
    NVS_ERR_OK         = 0,
    NVS_ERR_RECOVERY   = 1,
    NVS_ERR_FLASH_SIZE = 2,
    NVS_ERR_CODEC_BUSY = 3,
    NVS_ERR_SPI_FAIL   = 4,
    NVS_ERR_BAD_ARG    = 5,
};

enum nvs_status_flag {
    NVS_STAT_HAS_SAVED   = 0x01,
    NVS_STAT_FLASH_OK    = 0x02,
    NVS_STAT_ACTIVE_SEC  = 0x04,
    NVS_STAT_MIXER_SAVED = 0x08,
};

enum cfg_err {
    CFG_ERR_OK          = 0,
    CFG_ERR_BAD_KEY     = 1,
    CFG_ERR_RANGE       = 2,
    CFG_ERR_UNSUPPORTED = 3,
    CFG_ERR_RECOVERY    = 4,
};

/* Policy key IDs (matching byte offsets 0..10 and 19..20 in struct ms_cfg_body). */
enum cfg_key {
    CFG_KEY_NOSIG_MODE    = 0,
    CFG_KEY_RAW_BYPASS    = 1,
    CFG_KEY_SHARPNESS     = 2,
    CFG_KEY_MJPEG_Q       = 3,
    CFG_KEY_MJPEG_VEHC    = 4,
    CFG_KEY_SPDIF_OUT     = 5,
    CFG_KEY_EDID_MODE     = 6,
    CFG_KEY_PU_BRIGHTNESS = 7,
    CFG_KEY_PU_CONTRAST   = 8,
    CFG_KEY_PU_HUE        = 9,
    CFG_KEY_PU_SATURATION = 10,
    CFG_KEY_ASPECT_MODE   = 19,
    CFG_KEY_DEINTERLACE   = 20,
    CFG_KEY_RGB_LIMIT     = 21,
    CFG_KEY_LOW_LATENCY   = 22,
};

#define MS_CFG_POLICY_COUNT     15U

/* Dirty handoff bits (set in usb_isr, consumed in main loop). */
enum cfg_dirty_flag {
    CFG_DIRTY_NOSIG       = 0x01,
    CFG_DIRTY_RAW_BYPASS  = 0x02,
    CFG_DIRTY_SHARPNESS   = 0x04,
    CFG_DIRTY_MJPEG_Q     = 0x08,
    CFG_DIRTY_MJPEG_VEHC  = 0x10,
    CFG_DIRTY_SPDIF       = 0x20,
    CFG_DIRTY_EDID        = 0x40,
    CFG_DIRTY_PU          = 0x80,
};

enum cfg_dirty2_flag {
    CFG_DIRTY2_ASPECT    = 0x01,
    CFG_DIRTY2_DEINT     = 0x02,
    CFG_DIRTY2_EDID_CMD    = 0x04,
    CFG_DIRTY2_RGB_LIMIT   = 0x08,
    CFG_DIRTY2_LOW_LATENCY = 0x10,
};

/* Mutable 24-byte policy body (mirrored in __xdata cfg_live). */
struct ms_cfg_body {
    uint8_t nosig_mode;          /* 0=colorbar, 1=hold_stream */
    uint8_t raw_bypass_mode;     /* 0..3: bit0 VEHC/1:1 bypass, bit1 raw 4:2:2/RGB24 */
    uint8_t sharpness;           /* 0=off, 1=stock peaking */
    uint8_t mjpeg_q_default;     /* 0=auto, 1..4=fixed Q0..Q3 */
    uint8_t mjpeg_vehc_mode;     /* 0=neutral desktop, 1=stock midpoint */
    uint8_t spdif_out_mode;      /* 0=off, 1=enable if MS_CAP_SPDIF_OUT */
    uint8_t edid_mode;           /* 0=auto DDC filter on TX chips, 1=force fallback EDID */
    uint8_t pu_def[4];           /* 0..100 Brightness/Contrast/Hue/Saturation defaults */
    uint8_t serial_override[8];  /* 8 ASCII digits '0'..'9', or 0xFF x 8 = flash/fallback */
    uint8_t aspect_mode;         /* 0=stretch, 1=aspect (pillarbox/letterbox if supported) */
    uint8_t deinterlace;         /* 0=auto hw deinterlacer, 1=bypass */
    uint8_t rgb_limit;           /* 0=auto, 1=off (full-range YUV), 2=on (force limited) */
    uint8_t low_latency;         /* 0=auto (hi-res only), 1=genlock */
    uint8_t reserved;            /* 0x00 */
};

struct ms_cfg_blob {
    uint8_t  magic[4];
    uint8_t  schema_ver;
    uint8_t  struct_len;
    uint8_t  target_id;
    uint8_t  cap_flags;
    uint8_t  fw_ver[3];
    uint8_t  policy_offset;
    uint16_t edid_code_addr;     /* LE16 CODE addr of fallback_edid (stamped by mkimage) */
    uint16_t edid_len;
    uint8_t  meta_reserved[6];
    struct ms_cfg_body body;
    uint16_t crc16;              /* LE16 CRC-16/CCITT-FALSE over [0..45] (stamped by mkimage) */
};

/* Defined in isolated TU src/cfg_blob.c; read ONLY via volatile __code pointer in cfg.c. */
extern const __code struct ms_cfg_blob ms_cfg_default;

/* Atomic main-loop claim snapshot handed from cfg.c (HOME) to video_common.c (BANK0). */
struct ms_cfg_claim {
    uint8_t dirty;
    uint8_t dirty2;
    uint8_t pu_mask;
    uint8_t edid_act;
    uint8_t edid_hold;
};

extern __xdata struct ms_cfg_body cfg_live;
extern __xdata struct ms_cfg_claim cfg_claim;
extern __xdata uint8_t cfg_source;
extern __xdata uint8_t cfg_boot_valid;
extern volatile __xdata uint8_t cfg_dirty;
extern volatile __xdata uint8_t cfg_dirty2;
extern volatile __xdata uint8_t cfg_pu_dirty;
extern volatile __xdata uint8_t edid_cmd_req;
extern volatile __xdata uint8_t edid_cmd_hold;

extern const __code uint8_t cfg_policy_max[MS_CFG_POLICY_COUNT];

extern volatile __xdata uint8_t nvs_state;
extern volatile __xdata uint8_t nvs_pending_op;
extern __xdata uint8_t nvs_last_err;
extern __xdata uint8_t nvs_flash_ok;
extern __xdata uint8_t nvs_active_sec;
extern __xdata uint8_t nvs_active_slot;
extern __xdata uint8_t nvs_mixer_saved;
extern __xdata uint8_t nvs_cur_seq[4];

void cfg_init(void);
void cfg_reload_defaults(void) MS_NONBANKED;
void cfg_reset_ram_live(void) MS_NONBANKED;
#if MS_AUDIO_MIXER_CAPABLE
void cfg_mixer_load_defaults(void) MS_NONBANKED;
#endif
void cfg_hid_cmd(__xdata uint8_t *buf) MS_NONBANKED;
void cfg_apply_pending(void) MS_NONBANKED;
void cfg_apply_claimed(void);
void nvs_boot_load(void);
void nvs_poll(uint16_t now_tick);
#if MS_ENABLE_UVC_XU
uint8_t cfg_get_default_key(uint8_t key) MS_NONBANKED;
uint8_t cfg_set_key_val(uint8_t key, uint8_t val) MS_NONBANKED;
#endif

#endif /* CFG_H */
