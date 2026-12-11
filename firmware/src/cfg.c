/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "board.h"
#include "cfg.h"
#include "uvc.h"
#include "hdmi_rx.h"

__xdata struct ms_cfg_body cfg_live;
__xdata struct ms_cfg_claim cfg_claim;
__xdata uint8_t cfg_source;
volatile __xdata uint8_t cfg_dirty;
volatile __xdata uint8_t cfg_dirty2;

static __xdata uint8_t cfg_boot_valid;
static volatile __xdata uint8_t cfg_pu_dirty;
static volatile __xdata uint8_t edid_cmd_req;
static volatile __xdata uint8_t edid_cmd_hold;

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

    if (cfg_live.deinterlace > 1U)
        cfg_live.deinterlace = 0U;

    for (i = 0U; i < 3U; i++)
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
    edid_cmd_req = 0U;
    edid_cmd_hold = 0U;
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
    if (key <= CFG_KEY_EDID_MODE || key == CFG_KEY_DEINTERLACE)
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
    case CFG_KEY_DEINTERLACE:
        if (val > 1U) err = CFG_ERR_RANGE;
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
    else if (key == CFG_KEY_DEINTERLACE)
        cfg_dirty2 |= CFG_DIRTY2_DEINT;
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

    if (sub == CFG_SUB_GET_INFO2) {
        buf[0] = 0xA0U;
        buf[1] = 0x86U;
        buf[2] = MS_CAP2_FLAGS_VAL;
        buf[3] = MS_FW_VER_PATCH;
        buf[4] = 0U;
        buf[5] = 0U;
        buf[6] = 0U;
        buf[7] = CFG_ERR_OK;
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
        if (edid_runtime_override != 0U) {
            edid_runtime_override = 0U;
            edid_cmd_req = 0U;
            edid_cmd_hold = 0U;
            cfg_dirty2 = CFG_DIRTY2_ASPECT | CFG_DIRTY2_DEINT | CFG_DIRTY2_EDID_CMD;
        } else {
            cfg_dirty2 = CFG_DIRTY2_ASPECT | CFG_DIRTY2_DEINT;
        }
        buf[7] = CFG_ERR_OK;
        return;
    }

    if (sub == CFG_SUB_EDID_CMD) {
        key = buf[2];
        val = buf[3];
        buf[0] = 0xA0U;
        buf[1] = 0x85U;
        buf[2] = key;
        buf[3] = val;
        buf[4] = 0U;
        buf[5] = 0U;
        buf[6] = 0U;
        if (recovery_mode) {
            buf[7] = CFG_ERR_RECOVERY;
            return;
        }
        if (key > 2U) {
            buf[7] = CFG_ERR_RANGE;
            return;
        }
        edid_cmd_req = key;
        edid_cmd_hold = val;
        cfg_dirty2 |= CFG_DIRTY2_EDID_CMD;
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

/* Main-loop consumer: atomic EA=0 claim (<= 30 insns) in HOME, then BANK0 MMIO updates. */
void cfg_apply_pending(void) MS_NONBANKED
{
    EA = 0;
    cfg_claim.dirty = cfg_dirty;
    cfg_dirty = 0U;
    cfg_claim.dirty2 = cfg_dirty2;
    cfg_dirty2 = 0U;
    cfg_claim.pu_mask = cfg_pu_dirty;
    cfg_pu_dirty = 0U;
    cfg_claim.edid_act = edid_cmd_req;
    cfg_claim.edid_hold = edid_cmd_hold;
    EA = 1;

    if (cfg_claim.dirty != 0U || cfg_claim.dirty2 != 0U)
        cfg_apply_claimed();
}
