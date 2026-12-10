/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "board.h"
#include "cfg.h"
#include "uvc.h"
#include "video.h"
#include "scaler.h"
#include "mjpeg.h"
#include "hdmi_rx.h"
#include "audio.h"
#if MS_HAS_HDMI_TX
#include "edid_filter.h"
#endif

__xdata struct ms_cfg_body cfg_live;
__xdata uint8_t cfg_source;
volatile __xdata uint8_t cfg_dirty;
volatile __xdata uint8_t cfg_dirty2;

static __xdata uint8_t cfg_boot_valid;
static volatile __xdata uint8_t cfg_pu_dirty;

/* Volatile __code read guarantees MOVC and blocks constant-folding of offline patches. */
static uint8_t cfg_read_blob_byte(uint8_t idx) MS_NONBANKED
{
    const volatile __code uint8_t *p = (const volatile __code uint8_t *)&ms_cfg_default;

    return p[idx];
}

static uint8_t cfg_hard_default_byte(uint8_t idx) MS_NONBANKED
{
    if (idx >= 7U && idx <= 10U)
        return 50U;
    if (idx >= 11U && idx <= 18U)
        return 0xFFU;
    return 0U;
}

static void cfg_sanitize_live(void) MS_NONBANKED
{
    uint8_t i;
    uint8_t valid_serial = 1U;

    if (cfg_live.nosig_mode > 1U)
        cfg_live.nosig_mode = 0U;
    if (cfg_live.raw_bypass_mode > 3U)
        cfg_live.raw_bypass_mode = 0U;
    if (cfg_live.sharpness > 1U)
        cfg_live.sharpness = 0U;
    if (cfg_live.mjpeg_q_default > 4U)
        cfg_live.mjpeg_q_default = 0U;
    if (cfg_live.mjpeg_vehc_mode > 1U)
        cfg_live.mjpeg_vehc_mode = 0U;
#if MS_SPDIF_CAPABLE
    if (cfg_live.spdif_out_mode > 1U)
        cfg_live.spdif_out_mode = 0U;
#else
    cfg_live.spdif_out_mode = 0U;
#endif
    if (cfg_live.edid_mode > 1U)
        cfg_live.edid_mode = 0U;

    for (i = 0U; i < 4U; i++) {
        if (cfg_live.pu_def[i] > 100U)
            cfg_live.pu_def[i] = 50U;
    }

    for (i = 0U; i < 8U; i++) {
        if (cfg_live.serial_override[i] < '0' || cfg_live.serial_override[i] > '9') {
            valid_serial = 0U;
            break;
        }
    }
    if (valid_serial == 0U) {
        for (i = 0U; i < 8U; i++)
            cfg_live.serial_override[i] = 0xFFU;
    }

#if MS_ASPECT_CAPABLE
    if (cfg_live.aspect_mode > 1U)
        cfg_live.aspect_mode = 0U;
#else
    cfg_live.aspect_mode = 0U;
#endif

    for (i = 0U; i < 4U; i++)
        cfg_live.reserved[i] = 0U;
}

static void cfg_load_hard_defaults(void) MS_NONBANKED
{
    __xdata uint8_t *dst = (__xdata uint8_t *)&cfg_live;
    uint8_t i;

    for (i = 0U; i < MS_CFG_BODY_LEN; i++)
        dst[i] = cfg_hard_default_byte(i);
}

static void cfg_load_code_defaults(void) MS_NONBANKED
{
    __xdata uint8_t *dst = (__xdata uint8_t *)&cfg_live;
    uint8_t i;

    for (i = 0U; i < MS_CFG_BODY_LEN; i++)
        dst[i] = cfg_read_blob_byte((uint8_t)(MS_CFG_POLICY_OFS + i));
    cfg_sanitize_live();
}

/* Bitwise CRC-16/CCITT-FALSE (poly 0x1021, init 0xFFFF) over MSCF bytes [0..45]. */
static uint16_t cfg_crc16_blob(void) MS_NONBANKED
{
    uint16_t crc = 0xFFFFU;
    uint8_t i;
    uint8_t bit;

    for (i = 0U; i < 46U; i++) {
        crc ^= ((uint16_t)cfg_read_blob_byte(i) << 8);
        for (bit = 0U; bit < 8U; bit++) {
            if ((crc & 0x8000U) != 0U)
                crc = (uint16_t)((crc << 1) ^ 0x1021U);
            else
                crc = (uint16_t)(crc << 1);
        }
    }
    return crc;
}

void cfg_init(void) MS_NONBANKED
{
    uint16_t stored_crc;
    uint16_t calc_crc;

    cfg_dirty = 0U;
    cfg_dirty2 = 0U;
    cfg_pu_dirty = 0U;
    cfg_boot_valid = 0U;

    if (recovery_mode) {
        cfg_load_hard_defaults();
        cfg_source = MS_CFG_SRC_RECOVERY;
    } else {
        if (cfg_read_blob_byte(0U) == MS_CFG_MAGIC_0
            && cfg_read_blob_byte(1U) == MS_CFG_MAGIC_1
            && cfg_read_blob_byte(2U) == MS_CFG_MAGIC_2
            && cfg_read_blob_byte(3U) == MS_CFG_MAGIC_3
            && cfg_read_blob_byte(4U) == MS_CFG_SCHEMA_VER
            && cfg_read_blob_byte(5U) == MS_CFG_BLOB_LEN
            && cfg_read_blob_byte(11U) == MS_CFG_POLICY_OFS) {
            stored_crc = (uint16_t)cfg_read_blob_byte(46U)
                       | ((uint16_t)cfg_read_blob_byte(47U) << 8);
            calc_crc = cfg_crc16_blob();
            if (stored_crc == calc_crc) {
                cfg_load_code_defaults();
                cfg_boot_valid = 1U;
                cfg_source = MS_CFG_SRC_CODE_DEFAULT;
            }
        }
        if (cfg_boot_valid == 0U) {
            cfg_load_hard_defaults();
            cfg_source = MS_CFG_SRC_HARD_FALLBACK;
        }
    }
    pu_sharpness_def = cfg_live.sharpness;
}

#if MS_ENABLE_UVC_XU
uint8_t cfg_get_default_key(uint8_t key) MS_NONBANKED
{
    uint8_t v;

    if (key >= MS_CFG_BODY_LEN)
        return 0U;
    if (cfg_boot_valid != 0U)
        v = cfg_read_blob_byte((uint8_t)(MS_CFG_POLICY_OFS + key));
    else
        v = cfg_hard_default_byte(key);
    if (key == CFG_KEY_SPDIF_OUT) {
#if MS_SPDIF_CAPABLE
        return (v <= 1U) ? v : 0U;
#else
        return 0U;
#endif
    }
    if (key == CFG_KEY_ASPECT_MODE) {
#if MS_ASPECT_CAPABLE
        return (v <= 1U) ? v : 0U;
#else
        return 0U;
#endif
    }
    if (key == CFG_KEY_RAW_BYPASS)
        return (v <= 3U) ? v : 0U;
    if (key == CFG_KEY_MJPEG_Q)
        return (v <= 4U) ? v : 0U;
    if (key <= CFG_KEY_EDID_MODE)
        return (v <= 1U) ? v : 0U;
    return v;
}
#endif

#if !MS_ENABLE_UVC_XU
static
#endif
uint8_t cfg_set_key_val(uint8_t key, uint8_t val) MS_NONBANKED
{
    __xdata uint8_t *live = (__xdata uint8_t *)&cfg_live;
    uint8_t err = CFG_ERR_OK;
    uint8_t dbit = 0U;

    if (recovery_mode)
        return CFG_ERR_RECOVERY;

    switch (key) {
    case CFG_KEY_NOSIG_MODE:
        if (val > 1U) err = CFG_ERR_RANGE;
        else dbit = CFG_DIRTY_NOSIG;
        break;
    case CFG_KEY_RAW_BYPASS:
        if (val > 3U) err = CFG_ERR_RANGE;
        else dbit = CFG_DIRTY_RAW_BYPASS;
        break;
    case CFG_KEY_SHARPNESS:
        if (val > 1U) err = CFG_ERR_RANGE;
        else dbit = CFG_DIRTY_SHARPNESS;
        break;
    case CFG_KEY_MJPEG_Q:
        if (val > 4U) err = CFG_ERR_RANGE;
        else dbit = CFG_DIRTY_MJPEG_Q;
        break;
    case CFG_KEY_MJPEG_VEHC:
        if (val > 1U) err = CFG_ERR_RANGE;
        else dbit = CFG_DIRTY_MJPEG_VEHC;
        break;
    case CFG_KEY_SPDIF_OUT:
        if (val > 1U) {
            err = CFG_ERR_RANGE;
#if !MS_SPDIF_CAPABLE
        } else if (val == 1U) {
            err = CFG_ERR_UNSUPPORTED;
#endif
        } else {
            dbit = CFG_DIRTY_SPDIF;
        }
        break;
    case CFG_KEY_EDID_MODE:
        if (val > 1U) err = CFG_ERR_RANGE;
        else dbit = CFG_DIRTY_EDID;
        break;
    case CFG_KEY_PU_BRIGHTNESS:
    case CFG_KEY_PU_CONTRAST:
    case CFG_KEY_PU_HUE:
    case CFG_KEY_PU_SATURATION:
        if (val > 100U) err = CFG_ERR_RANGE;
        else dbit = CFG_DIRTY_PU;
        break;
    case CFG_KEY_ASPECT_MODE:
        if (val > 1U) {
            err = CFG_ERR_RANGE;
#if !MS_ASPECT_CAPABLE
        } else if (val != 0U) {
            err = CFG_ERR_UNSUPPORTED;
#endif
        }
        break;
    default:
        err = CFG_ERR_BAD_KEY;
        break;
    }

    if (err != CFG_ERR_OK)
        return err;

    live[key] = val;
    if (key == CFG_KEY_PU_BRIGHTNESS)
        cfg_pu_dirty |= 0x01U;
    else if (key == CFG_KEY_PU_CONTRAST)
        cfg_pu_dirty |= 0x02U;
    else if (key == CFG_KEY_PU_HUE)
        cfg_pu_dirty |= 0x04U;
    else if (key == CFG_KEY_PU_SATURATION)
        cfg_pu_dirty |= 0x08U;
    cfg_source = MS_CFG_SRC_RAM_OVERRIDE;
    if (key == CFG_KEY_ASPECT_MODE)
        cfg_dirty2 |= CFG_DIRTY2_ASPECT;
    else
        cfg_dirty |= dbit;
    return CFG_ERR_OK;
}

/* Called from usb_isr via hid.c: strictly HOME, --nooverlay, 0 SDCC lib helpers, 0 MMIO. */
void cfg_hid_cmd(__xdata uint8_t *buf) MS_NONBANKED
{
    uint8_t sub = buf[1];
    uint8_t ofs;
    uint8_t key;
    uint8_t val;
    uint8_t err;
    uint8_t i;
    __xdata uint8_t *live = (__xdata uint8_t *)&cfg_live;

    if (sub == CFG_SUB_GET_INFO) {
        buf[0] = 0xA0U;
        buf[1] = 0x80U;
        buf[2] = MS_CFG_SCHEMA_VER;
        buf[3] = MS_CFG_TARGET_ID;
        buf[4] = MS_CAP_FLAGS_VAL;
        buf[5] = cfg_source;
        buf[6] = MS_FW_VER_MAJOR;
        buf[7] = MS_FW_VER_MINOR;
        return;
    }

    if (sub == CFG_SUB_GET_LIVE || sub == CFG_SUB_GET_DEFAULT) {
        ofs = buf[2];
        buf[0] = 0xA0U;
        buf[1] = (uint8_t)(sub | 0x80U);
        buf[2] = ofs;
        if (ofs >= MS_CFG_BODY_LEN) {
            buf[3] = 0U;
            buf[4] = 0U;
            buf[5] = 0U;
            buf[6] = 0U;
            buf[7] = CFG_ERR_RANGE;
            return;
        }
        for (i = 0U; i < 4U; i++) {
            uint8_t idx = (uint8_t)(ofs + i);
            if (idx >= MS_CFG_BODY_LEN) {
                buf[3U + i] = 0U;
            } else if (sub == CFG_SUB_GET_LIVE) {
                buf[3U + i] = live[idx];
            } else if (cfg_boot_valid != 0U) {
                buf[3U + i] = cfg_read_blob_byte((uint8_t)(MS_CFG_POLICY_OFS + idx));
            } else {
                buf[3U + i] = cfg_hard_default_byte(idx);
            }
        }
        buf[7] = CFG_ERR_OK;
        return;
    }

    if (sub == CFG_SUB_SET_KEY) {
        key = buf[2];
        val = buf[3];
        buf[0] = 0xA0U;
        buf[1] = 0x83U;
        buf[2] = key;
        buf[4] = 0U;
        buf[5] = 0U;
        buf[6] = 0U;

        err = cfg_set_key_val(key, val);
        if (err != CFG_ERR_OK) {
            buf[3] = 0U;
            buf[7] = err;
            return;
        }

        buf[3] = val;
        buf[7] = CFG_ERR_OK;
        return;
    }

    if (sub == CFG_SUB_RESET_RAM) {
        buf[0] = 0xA0U;
        buf[1] = 0x84U;
        buf[2] = 0U;
        buf[3] = 0U;
        buf[4] = 0U;
        buf[5] = 0U;
        buf[6] = 0U;
        if (recovery_mode) {
            buf[7] = CFG_ERR_RECOVERY;
            return;
        }
        if (cfg_boot_valid != 0U) {
            cfg_load_code_defaults();
            cfg_source = MS_CFG_SRC_CODE_DEFAULT;
        } else {
            cfg_load_hard_defaults();
            cfg_source = MS_CFG_SRC_HARD_FALLBACK;
        }
        cfg_pu_dirty = 0x0FU;
        cfg_dirty = 0xFFU;
        cfg_dirty2 = CFG_DIRTY2_ASPECT;
        buf[7] = CFG_ERR_OK;
        return;
    }

    buf[0] = 0xA0U;
    buf[1] = (uint8_t)(sub | 0x80U);
    buf[2] = 0U;
    buf[3] = 0U;
    buf[4] = 0U;
    buf[5] = 0U;
    buf[6] = 0U;
    buf[7] = CFG_ERR_BAD_KEY;
}

/* Main-loop consumer: atomic EA=0 claim (<= 24 insns), then banked MMIO updates with EA=1. */
void cfg_apply_pending(void) MS_NONBANKED
{
    uint8_t dirty;
#if MS_ASPECT_CAPABLE
    uint8_t dirty2;
#endif
    uint8_t pu_mask;
    uint8_t b, c, h, s;
    uint8_t q_def;
    uint8_t row;

    EA = 0;
    dirty = cfg_dirty;
    cfg_dirty = 0U;
#if MS_ASPECT_CAPABLE
    dirty2 = cfg_dirty2;
#endif
    cfg_dirty2 = 0U;
    pu_mask = cfg_pu_dirty;
    cfg_pu_dirty = 0U;
    EA = 1;

#if MS_ASPECT_CAPABLE
    if (dirty == 0U && dirty2 == 0U)
        return;
#else
    if (dirty == 0U)
        return;
#endif

    if (dirty & CFG_DIRTY_NOSIG)
        nosig_mode = cfg_live.nosig_mode;

    if (dirty & CFG_DIRTY_PU) {
        b = cfg_live.pu_def[0];
        c = cfg_live.pu_def[1];
        h = cfg_live.pu_def[2];
        s = cfg_live.pu_def[3];
        EA = 0;
        if (pu_mask & 0x01U) pu_val[0] = b;
        if (pu_mask & 0x02U) pu_val[1] = c;
        if (pu_mask & 0x04U) pu_val[2] = h;
        if (pu_mask & 0x08U) pu_val[3] = s;
        EA = 1;
    }

    if (dirty & (CFG_DIRTY_PU | CFG_DIRTY_MJPEG_VEHC | CFG_DIRTY_SHARPNESS)) {
        EA = 0;
        b = pu_val[0];
        c = pu_val[1];
        h = pu_val[2];
        s = pu_val[3];
        EA = 1;
    } else {
        b = 50U;
        c = 50U;
        h = 50U;
        s = 50U;
    }

    if (dirty & CFG_DIRTY_RAW_BYPASS) {
        raw_bypass_mode = cfg_live.raw_bypass_mode;
        hdmi_rx_reapply_raw_bypass();
    }

    if (dirty & (CFG_DIRTY_PU | CFG_DIRTY_MJPEG_VEHC)) {
        uint8_t apply_mask = (dirty & CFG_DIRTY_MJPEG_VEHC) ? 0x0FU : pu_mask;
        if (apply_mask != 0U)
            vehc_apply_pu(apply_mask, b, c, h, s);
    }

    if (dirty & (CFG_DIRTY_SHARPNESS | CFG_DIRTY_PU | CFG_DIRTY_MJPEG_VEHC)) {
        vehc_range_apply();
#if MS_IS_S_SERIES
        if ((dirty & CFG_DIRTY_PU) != 0U
            && video_running != 0U
            && cur_format == UVC_FMT_RGB24
            && raw_bypass_mode == 0U) {
            uint8_t eligible = (signal_present != 0U
                                && rx_info.color_space == HDMI_RGB
                                && (in_timing.polarity & 1U) != 0U
                                && in_timing.hactive == out_timing.hactive
                                && in_timing.vactive == out_timing.vactive) ? 1U : 0U;
            uint8_t want_bp = (eligible != 0U
                               && b == 50U && c == 50U && h == 50U && s == 50U) ? 1U : 0U;
            uint8_t in_bp = (XBYTE[XRAM_PATH_MODE] == 0x20U) ? 1U : 0U;
            if (want_bp != in_bp)
                uvc_mark_vs_dirty();
        }
#endif
    }

    if (dirty & CFG_DIRTY_MJPEG_Q) {
        q_def = cfg_live.mjpeg_q_default;
        row = (q_def >= 1U && q_def <= MJPEG_QTAB_ROWS)
            ? (uint8_t)(q_def - 1U)
            : uvc_qtab_req;
        if (row != mjpeg_qtab_row)
            mjpeg_qtab_load(row);
    }

#if MS_SPDIF_CAPABLE
    if (dirty & CFG_DIRTY_SPDIF)
        audio_spdif_i2s_sync();
#endif

#if MS_HAS_HDMI_TX
    if (dirty & CFG_DIRTY_EDID)
        edid_filter_on_mode_change();
#endif

#if MS_ASPECT_CAPABLE
    if (dirty2 & CFG_DIRTY2_ASPECT)
        video_aspect_reapply();
#endif
}
