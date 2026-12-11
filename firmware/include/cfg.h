/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef CFG_H
#define CFG_H

#include <stdint.h>
#include "config.h"

/* Canonical 48-byte MSCF __code default block constants (all LE, zero padding). */
#define MS_CFG_MAGIC_0          'M'
#define MS_CFG_MAGIC_1          'S'
#define MS_CFG_MAGIC_2          'C'
#define MS_CFG_MAGIC_3          'F'
#define MS_CFG_SCHEMA_VER       1U
#define MS_CFG_BLOB_LEN         48U
#define MS_CFG_POLICY_OFS       22U
#define MS_CFG_BODY_LEN         24U

/* Target IDs (match USB PID low byte). */
#define MS_TARGET_MS2130        0x30U
#define MS_TARGET_MS2131        0x31U
#define MS_TARGET_MS2130S       0x32U
#define MS_TARGET_MS2131S       0x33U

#if MS_IS_S_SERIES
#if MS_HAS_HDMI_TX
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

/* Capability bitmask (read-only metadata describing compiled-in features). */
#define MS_CAP_HDMI_TX          0x01U
#define MS_CAP_SPDIF_OUT        0x02U
#define MS_CAP_EXT_CODEC        0x04U
#define MS_CAP_UVC_XU           0x08U
#define MS_CAP_FLASH_SAVE       0x10U
#define MS_CAP_S_SERIES         0x20U
#define MS_CAP_OSD              0x40U
#define MS_CAP_ASPECT_MODE      0x80U

#define MS_CAP_FLAGS_VAL ( \
    (MS_HAS_HDMI_TX                    ? MS_CAP_HDMI_TX     : 0U) | \
    (MS_SPDIF_CAPABLE                  ? MS_CAP_SPDIF_OUT   : 0U) | \
    (MS_HAS_EXT_CODEC                  ? MS_CAP_EXT_CODEC   : 0U) | \
    (MS_ENABLE_UVC_XU                  ? MS_CAP_UVC_XU      : 0U) | \
    (MS_IS_S_SERIES                    ? MS_CAP_S_SERIES    : 0U) | \
    ((MS_IS_S_SERIES && MS_ENABLE_OSD) ? MS_CAP_OSD         : 0U) | \
    (MS_ASPECT_CAPABLE                 ? MS_CAP_ASPECT_MODE : 0U)   \
)

/* Extended capability bitmask reported by HID 0xA0 0x06 GET_INFO2. */
#define MS_CAP2_COLD_RESET          0x01U
#define MS_CAP2_FLAGS_VAL           (MS_IS_S_SERIES ? MS_CAP2_COLD_RESET : 0U)

/* Active config source reported by HID 0xA0 0x00 GET_INFO. */
#define MS_CFG_SRC_CODE_DEFAULT     0U
#define MS_CFG_SRC_RAM_OVERRIDE     1U
#define MS_CFG_SRC_HARD_FALLBACK    2U
#define MS_CFG_SRC_RECOVERY         3U

/* HID 0xA0 sub-commands and error codes. */
#define CFG_SUB_GET_INFO            0x00U
#define CFG_SUB_GET_LIVE            0x01U
#define CFG_SUB_GET_DEFAULT         0x02U
#define CFG_SUB_SET_KEY             0x03U
#define CFG_SUB_RESET_RAM           0x04U
#define CFG_SUB_EDID_CMD            0x05U
#define CFG_SUB_GET_INFO2           0x06U

#define CFG_ERR_OK                  0U
#define CFG_ERR_BAD_KEY             1U
#define CFG_ERR_RANGE               2U
#define CFG_ERR_UNSUPPORTED         3U
#define CFG_ERR_RECOVERY            4U

/* Policy key IDs (matching byte offsets 0..10 and 19..20 in struct ms_cfg_body). */
#define CFG_KEY_NOSIG_MODE          0U
#define CFG_KEY_RAW_BYPASS          1U
#define CFG_KEY_SHARPNESS           2U
#define CFG_KEY_MJPEG_Q             3U
#define CFG_KEY_MJPEG_VEHC          4U
#define CFG_KEY_SPDIF_OUT           5U
#define CFG_KEY_EDID_MODE           6U
#define CFG_KEY_PU_BRIGHTNESS       7U
#define CFG_KEY_PU_CONTRAST         8U
#define CFG_KEY_PU_HUE              9U
#define CFG_KEY_PU_SATURATION       10U
#define CFG_KEY_ASPECT_MODE         19U
#define CFG_KEY_DEINTERLACE         20U

/* Dirty handoff bits (set in usb_isr, consumed in main loop). */
#define CFG_DIRTY_NOSIG             0x01U
#define CFG_DIRTY_RAW_BYPASS        0x02U
#define CFG_DIRTY_SHARPNESS         0x04U
#define CFG_DIRTY_MJPEG_Q           0x08U
#define CFG_DIRTY_MJPEG_VEHC        0x10U
#define CFG_DIRTY_SPDIF             0x20U
#define CFG_DIRTY_EDID              0x40U
#define CFG_DIRTY_PU                0x80U
#define CFG_DIRTY2_ASPECT           0x01U
#define CFG_DIRTY2_DEINT            0x02U
#define CFG_DIRTY2_EDID_CMD         0x04U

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
    uint8_t reserved[3];         /* 0x00 */
};

/* Discoverable 48-byte __code default block (defined in dedicated src/cfg_blob.c). */
struct ms_cfg_blob {
    uint8_t  magic[4];           /* "MSCF" */
    uint8_t  schema_ver;         /* 1 */
    uint8_t  struct_len;         /* 48 */
    uint8_t  target_id;          /* MS_CFG_TARGET_ID */
    uint8_t  cap_flags;          /* MS_CAP_FLAGS_VAL */
    uint8_t  fw_ver[3];          /* {major, minor, patch} */
    uint8_t  policy_offset;      /* 22 */
    uint16_t edid_code_addr;     /* LE16 CODE addr of fallback_edid (stamped by ms213x-fwtool) */
    uint16_t edid_len;           /* LE16 256 */
    uint8_t  meta_reserved[6];   /* 0x00 */
    struct ms_cfg_body body;     /* 24 bytes at [22..45] */
    uint16_t crc16;              /* LE16 CRC-16/CCITT-FALSE over [0..45] (stamped by ms213x-fwtool) */
};

/* Defined in isolated TU src/cfg_blob.c; read ONLY via volatile __code pointer in cfg.c. */
extern const __code struct ms_cfg_blob ms_cfg_default;

/* Atomic main-loop claim snapshot handed from cfg.c (HOME) to video.c (BANK0). */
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
extern volatile __xdata uint8_t cfg_dirty;
extern volatile __xdata uint8_t cfg_dirty2;

void cfg_init(void) MS_NONBANKED;
void cfg_hid_cmd(__xdata uint8_t *buf) MS_NONBANKED;
void cfg_apply_pending(void) MS_NONBANKED;
void cfg_apply_claimed(void);
#if MS_ENABLE_UVC_XU
uint8_t cfg_get_default_key(uint8_t key) MS_NONBANKED;
uint8_t cfg_set_key_val(uint8_t key, uint8_t val) MS_NONBANKED;
#endif

#endif /* CFG_H */
