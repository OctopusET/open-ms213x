/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "board.h"
#include "cfg.h"
#include "uvc.h"
#include "uac.h"
#include "audio.h"
#include "hdmi_rx.h"
#if MS_IS_S_SERIES && !MS_DEMO_HOOKS
#include "testgen.h"
#endif

__xdata struct ms_cfg_body cfg_live;
__xdata struct ms_cfg_claim cfg_claim;
__xdata uint8_t cfg_source;
volatile __xdata uint8_t cfg_dirty;
volatile __xdata uint8_t cfg_dirty2;
#if MS_AUDIO_MIXER_CAPABLE
__xdata struct audio_mixer_state mixer_state;
volatile __xdata uint8_t mixer_dirty;
#endif

static __xdata uint8_t cfg_boot_valid;
static volatile __xdata uint8_t cfg_pu_dirty;
static volatile __xdata uint8_t edid_cmd_req;
static volatile __xdata uint8_t edid_cmd_hold;

enum cfg_key_flag {
    CFG_KF_DIRTY2 = 0x01,
    CFG_KF_PU     = 0x02,
    CFG_KF_UNSUP  = 0x04,
};

/* 4-byte power-of-2 descriptor (shift-indexed, 0 SDCC lib helpers in usb_isr). */
struct cfg_key_desc {
    uint8_t key;
    uint8_t max_val;
    uint8_t dirty_mask;
    uint8_t flags;
};

#if MS_SPDIF_CAPABLE
#define CFG_SPDIF_FLAGS         0U
#else
#define CFG_SPDIF_FLAGS         CFG_KF_UNSUP
#endif
#if MS_ASPECT_CAPABLE
#define CFG_ASPECT_FLAGS        CFG_KF_DIRTY2
#else
#define CFG_ASPECT_FLAGS        (CFG_KF_DIRTY2 | CFG_KF_UNSUP)
#endif

static const __code struct cfg_key_desc cfg_key_tbl[13] = {
    { CFG_KEY_NOSIG_MODE,    1U,   CFG_DIRTY_NOSIG,      0U               },
    { CFG_KEY_RAW_BYPASS,    3U,   CFG_DIRTY_RAW_BYPASS, 0U               },
    { CFG_KEY_SHARPNESS,     1U,   CFG_DIRTY_SHARPNESS,  0U               },
    { CFG_KEY_MJPEG_Q,       4U,   CFG_DIRTY_MJPEG_Q,    0U               },
    { CFG_KEY_MJPEG_VEHC,    1U,   CFG_DIRTY_MJPEG_VEHC, 0U               },
    { CFG_KEY_SPDIF_OUT,     1U,   CFG_DIRTY_SPDIF,      CFG_SPDIF_FLAGS  },
    { CFG_KEY_EDID_MODE,     1U,   CFG_DIRTY_EDID,       0U               },
    { CFG_KEY_PU_BRIGHTNESS, 100U, CFG_DIRTY_PU,         CFG_KF_PU        },
    { CFG_KEY_PU_CONTRAST,   100U, CFG_DIRTY_PU,         CFG_KF_PU        },
    { CFG_KEY_PU_HUE,        100U, CFG_DIRTY_PU,         CFG_KF_PU        },
    { CFG_KEY_PU_SATURATION, 100U, CFG_DIRTY_PU,         CFG_KF_PU        },
    { CFG_KEY_ASPECT_MODE,   1U,   CFG_DIRTY2_ASPECT,    CFG_ASPECT_FLAGS },
    { CFG_KEY_DEINTERLACE,   1U,   CFG_DIRTY2_DEINT,     CFG_KF_DIRTY2    },
};

static const __code struct cfg_key_desc *cfg_find_key(uint8_t key) MS_NONBANKED
{
    uint8_t i;

    for (i = 0U; i < 13U; i++) {
        if (cfg_key_tbl[i].key == key)
            return &cfg_key_tbl[i];
    }
    return 0;
}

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
    __xdata uint8_t *live = (__xdata uint8_t *)&cfg_live;
    uint8_t i;
    uint8_t valid_serial = 1U;

    for (i = 0U; i < 13U; i++) {
        uint8_t k = cfg_key_tbl[i].key;
        uint8_t f = cfg_key_tbl[i].flags;
        if ((f & CFG_KF_UNSUP) != 0U)
            live[k] = 0U;
        else if (live[k] > cfg_key_tbl[i].max_val)
            live[k] = ((f & CFG_KF_PU) != 0U) ? 50U : 0U;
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

#if MS_AUDIO_MIXER_CAPABLE
static const __code uint8_t mixer_def_vals[9] = {
    MIXER_CAP_AUTO,
    MIXER_MON_HDMI,
    MIXER_DEF_BALANCE,
    MIXER_DEF_MIC_GAIN,
    0U,
    MIXER_DEF_ADC_VOL,
    MIXER_DEF_HP_VOL,
    0U,
    0U,
};

static const __code uint8_t mixer_param_max[8] = {
    MIXER_CAP_MIX,
    MIXER_MON_MIX_USB,
    255U,
    63U,
    1U,
    255U,
    255U,
    1U,
};

static const __code uint8_t mixer_param_dirty[8] = {
    MIXER_DIRTY_ROUTE | MIXER_DIRTY_MIC,
#if MS_UAC_OUT
    MIXER_DIRTY_ROUTE | MIXER_DIRTY_HP,
#else
    MIXER_DIRTY_ROUTE,
#endif
    MIXER_DIRTY_ROUTE,
    MIXER_DIRTY_MIC,
    MIXER_DIRTY_MIC,
    MIXER_DIRTY_MIC,
    MIXER_DIRTY_HP,
    MIXER_DIRTY_HP,
};

static void cfg_mixer_load_defaults(void) MS_NONBANKED
{
    __xdata uint8_t *dst = (__xdata uint8_t *)&mixer_state;
    uint8_t i;

    for (i = 0U; i < 9U; i++)
        dst[i] = mixer_def_vals[i];
}
#endif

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
#if MS_AUDIO_MIXER_CAPABLE
    cfg_mixer_load_defaults();
    mixer_dirty = 0U;
#endif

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
#if MS_ASPECT_CAPABLE
    pu_aspect_def = cfg_live.aspect_mode;
#endif
}

#if MS_ENABLE_UVC_XU
uint8_t cfg_get_default_key(uint8_t key) MS_NONBANKED
{
    const __code struct cfg_key_desc *d;
    uint8_t v;

    if (key >= MS_CFG_BODY_LEN)
        return 0U;
    if (cfg_boot_valid != 0U)
        v = cfg_read_blob_byte((uint8_t)(MS_CFG_POLICY_OFS + key));
    else
        v = cfg_hard_default_byte(key);
    d = cfg_find_key(key);
    if (d == 0)
        return v;
    if ((d->flags & CFG_KF_UNSUP) != 0U)
        return 0U;
    if (v <= d->max_val)
        return v;
    return ((d->flags & CFG_KF_PU) != 0U) ? 50U : 0U;
}
#endif

#if !MS_ENABLE_UVC_XU
static
#endif
uint8_t cfg_set_key_val(uint8_t key, uint8_t val) MS_NONBANKED
{
    __xdata uint8_t *live = (__xdata uint8_t *)&cfg_live;
    const __code struct cfg_key_desc *d;

    if (recovery_mode)
        return CFG_ERR_RECOVERY;

    d = cfg_find_key(key);
    if (d == 0)
        return CFG_ERR_BAD_KEY;
    if (val > d->max_val)
        return CFG_ERR_RANGE;
    if ((d->flags & CFG_KF_UNSUP) != 0U && val != 0U)
        return CFG_ERR_UNSUPPORTED;

    live[key] = val;
    if ((d->flags & CFG_KF_PU) != 0U)
        cfg_pu_dirty |= (uint8_t)(1U << (key - CFG_KEY_PU_BRIGHTNESS));
    cfg_source = MS_CFG_SRC_RAM_OVERRIDE;
    if ((d->flags & CFG_KF_DIRTY2) != 0U)
        cfg_dirty2 |= d->dirty_mask;
    else
        cfg_dirty |= d->dirty_mask;
    return CFG_ERR_OK;
}

/* Called from usb_isr via hid.c: strictly HOME, --nooverlay, 0 SDCC lib helpers, 0 MMIO. */
void cfg_hid_cmd(__xdata uint8_t *buf) MS_NONBANKED
{
    uint8_t sub = buf[1];
    uint8_t arg0 = buf[2];
    uint8_t arg1 = buf[3];
    uint8_t err;
    uint8_t i;
    __xdata uint8_t *live = (__xdata uint8_t *)&cfg_live;

#if MS_DEMO_HOOKS && MS_DEMO_HID_CMD
    if (demo_hid_cmd(buf) != 0U)
        return;
#endif

    buf[0] = 0xA0U;
    buf[1] = (uint8_t)(sub | 0x80U);
    for (i = 2U; i < 8U; i++)
        buf[i] = 0U;

    if (sub == CFG_SUB_GET_INFO) {
        buf[2] = MS_CFG_SCHEMA_VER;
        buf[3] = MS_CFG_TARGET_ID;
        buf[4] = MS_CAP_FLAGS_VAL;
        buf[5] = cfg_source;
        buf[6] = MS_FW_VER_MAJOR;
        buf[7] = MS_FW_VER_MINOR;
        return;
    }

    if (sub == CFG_SUB_GET_INFO2) {
        buf[2] = MS_CAP2_FLAGS_VAL;
        buf[3] = MS_FW_VER_PATCH;
        return;
    }

    if (sub == CFG_SUB_GET_LIVE || sub == CFG_SUB_GET_DEFAULT) {
        buf[2] = arg0;
        if (arg0 >= MS_CFG_BODY_LEN) {
            buf[7] = CFG_ERR_RANGE;
            return;
        }
        for (i = 0U; i < 4U; i++) {
            uint8_t idx = (uint8_t)(arg0 + i);
            uint8_t val = 0U;
            if (idx < MS_CFG_BODY_LEN) {
                if (sub == CFG_SUB_GET_LIVE)
                    val = live[idx];
                else if (cfg_boot_valid != 0U)
                    val = cfg_read_blob_byte((uint8_t)(MS_CFG_POLICY_OFS + idx));
                else
                    val = cfg_hard_default_byte(idx);
            }
            buf[3U + i] = val;
        }
        return;
    }

    if (sub == CFG_SUB_SET_KEY) {
        buf[2] = arg0;
        err = cfg_set_key_val(arg0, arg1);
        if (err != CFG_ERR_OK) {
            buf[7] = err;
            return;
        }
        buf[3] = arg1;
        return;
    }

    if (sub == CFG_SUB_RESET_RAM) {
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
#if MS_IS_S_SERIES && !MS_DEMO_HOOKS
        if (testgen_mode != TESTGEN_OFF) {
            testgen_mode = TESTGEN_OFF;
            testgen_flags = 0U;
            testgen_dirty = 1U;
        }
#endif
        return;
    }

    if (sub == CFG_SUB_EDID_CMD) {
        buf[2] = arg0;
        buf[3] = arg1;
        if (recovery_mode) {
            buf[7] = CFG_ERR_RECOVERY;
            return;
        }
        if (arg0 > 2U) {
            buf[7] = CFG_ERR_RANGE;
            return;
        }
        edid_cmd_req = arg0;
        edid_cmd_hold = arg1;
        cfg_dirty2 |= CFG_DIRTY2_EDID_CMD;
        return;
    }

    if (sub == CFG_SUB_MIXER_GET) {
        buf[2] = arg0;
#if MS_AUDIO_MIXER_CAPABLE
        if (arg0 == 0U) {
            uint8_t flags = 0U;
            if (mixer_state.mic_mute != 0U)
                flags |= 0x01U;
            if (mixer_state.hp_mute != 0U)
                flags |= 0x02U;
            if (mic_plugged != 0U)
                flags |= 0x04U;
            if (codec_inited != 0U)
                flags |= 0x08U;
#if MS_UAC_OUT
            if (alt_aud_out != 0U)
                flags |= 0x10U;
#endif
            buf[3] = mixer_state.capture_src;
            buf[4] = mixer_state.monitor_src;
            buf[5] = mixer_state.balance;
            buf[6] = flags;
        } else if (arg0 == 1U) {
            buf[3] = mixer_state.mic_gain;
            buf[4] = mixer_state.adc_vol;
            buf[5] = mixer_state.hp_vol;
        } else {
            buf[7] = CFG_ERR_RANGE;
        }
#else
        buf[7] = CFG_ERR_UNSUPPORTED;
#endif
        return;
    }

    if (sub == CFG_SUB_MIXER_SET) {
        buf[2] = arg0;
#if MS_AUDIO_MIXER_CAPABLE
        if (recovery_mode) {
            buf[7] = CFG_ERR_RECOVERY;
            return;
        }
        if (arg0 == MIXER_PARAM_RESET) {
            if (arg1 != 0U) {
                buf[7] = CFG_ERR_RANGE;
                return;
            }
            cfg_mixer_load_defaults();
            mixer_dirty |= (MIXER_DIRTY_ROUTE | MIXER_DIRTY_MIC | MIXER_DIRTY_HP);
            return;
        }
        if (arg0 >= 8U) {
            buf[7] = CFG_ERR_BAD_KEY;
            return;
        }
        if (arg1 > mixer_param_max[arg0]) {
            buf[7] = CFG_ERR_RANGE;
            return;
        }
#if !MS_UAC_OUT_CAPABLE
        if (arg0 == MIXER_PARAM_MONITOR && arg1 >= MIXER_MON_USB_OUT) {
            buf[7] = CFG_ERR_UNSUPPORTED;
            return;
        }
#endif
        ((__xdata uint8_t *)&mixer_state)[arg0] = arg1;
        if (arg0 == MIXER_PARAM_MONITOR)
            mixer_state.monitor_user_set = 1U;
        mixer_dirty |= mixer_param_dirty[arg0];
        buf[3] = arg1;
#else
        buf[7] = CFG_ERR_UNSUPPORTED;
#endif
        return;
    }

#if !MS_IS_S_SERIES
    if (sub == CFG_SUB_TESTGEN || sub == CFG_SUB_OSD_CMD) {
        buf[7] = CFG_ERR_UNSUPPORTED;
        return;
    }
#endif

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
