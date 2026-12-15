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

__xdata uint8_t cfg_boot_valid;
volatile __xdata uint8_t cfg_pu_dirty;
volatile __xdata uint8_t edid_cmd_req;
volatile __xdata uint8_t edid_cmd_hold;

enum cfg_key_flag {
    CFG_KF_DIRTY2 = 0x01,
    CFG_KF_PU     = 0x02,
    CFG_KF_UNSUP  = 0x04,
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
#if !MS_IS_S_SERIES
#define CFG_RGB_LIMIT_FLAGS     CFG_KF_DIRTY2
#else
#define CFG_RGB_LIMIT_FLAGS     (CFG_KF_DIRTY2 | CFG_KF_UNSUP)
#endif

const __code uint8_t cfg_policy_max[MS_CFG_POLICY_COUNT] = {
    1U,   /* 0x08: nosig_mode */
    3U,   /* 0x09: raw_bypass_mode */
    1U,   /* 0x0A: sharpness */
    4U,   /* 0x0B: mjpeg_q_default */
    1U,   /* 0x0C: mjpeg_vehc_mode */
    1U,   /* 0x0D: spdif_out_mode */
    1U,   /* 0x0E: edid_mode */
    100U, /* 0x0F: pu_def[0] */
    100U, /* 0x10: pu_def[1] */
    100U, /* 0x11: pu_def[2] */
    100U, /* 0x12: pu_def[3] */
    1U,   /* 0x13: aspect_mode */
    1U,   /* 0x14: deinterlace */
    2U,   /* 0x15: rgb_limit (V2 only) */
};

static const __code uint8_t cfg_policy_dirty[MS_CFG_POLICY_COUNT] = {
    CFG_DIRTY_NOSIG,
    CFG_DIRTY_RAW_BYPASS,
    CFG_DIRTY_SHARPNESS,
    CFG_DIRTY_MJPEG_Q,
    CFG_DIRTY_MJPEG_VEHC,
    CFG_DIRTY_SPDIF,
    CFG_DIRTY_EDID,
    CFG_DIRTY_PU,
    CFG_DIRTY_PU,
    CFG_DIRTY_PU,
    CFG_DIRTY_PU,
    CFG_DIRTY2_ASPECT,
    CFG_DIRTY2_DEINT,
    CFG_DIRTY2_RGB_LIMIT,
};

static const __code uint8_t cfg_policy_flags[MS_CFG_POLICY_COUNT] = {
    0U,
    0U,
    0U,
    0U,
    0U,
    CFG_SPDIF_FLAGS,
    0U,
    CFG_KF_PU,
    CFG_KF_PU,
    CFG_KF_PU,
    CFG_KF_PU,
    CFG_ASPECT_FLAGS,
    CFG_KF_DIRTY2,
    CFG_RGB_LIMIT_FLAGS,
};

static uint8_t cfg_key_idx(uint8_t key) MS_NONBANKED
{
    if (key <= 10U)
        return key;
    if (key >= CFG_KEY_ASPECT_MODE && key <= CFG_KEY_RGB_LIMIT)
        return (uint8_t)(key - 8U);
    return 0xFFU;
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

static uint8_t cfg_raw_default_byte(uint8_t idx) MS_NONBANKED
{
    if (cfg_boot_valid != 0U)
        return cfg_read_blob_byte((uint8_t)(MS_CFG_POLICY_OFS + idx));
    return cfg_hard_default_byte(idx);
}

static void cfg_sanitize_live(void) MS_NONBANKED
{
    uint8_t i;

    for (i = 0U; i < MS_CFG_POLICY_COUNT; i++) {
        uint8_t k = (i < 11U) ? i : (uint8_t)(i + 8U);
        uint8_t f = cfg_policy_flags[i];
        if ((f & CFG_KF_UNSUP) != 0U)
            ((__xdata uint8_t *)&cfg_live)[k] = 0U;
        else if (((__xdata uint8_t *)&cfg_live)[k] > cfg_policy_max[i])
            ((__xdata uint8_t *)&cfg_live)[k] = ((f & CFG_KF_PU) != 0U) ? 50U : 0U;
    }

    for (i = 0U; i < 8U; i++) {
        if ((uint8_t)(cfg_live.serial_override[i] - '0') > 9U)
            break;
    }
    if (i < 8U) {
        for (i = 0U; i < 8U; i++)
            cfg_live.serial_override[i] = 0xFFU;
    }

    cfg_live.reserved[0] = 0U;
    cfg_live.reserved[1] = 0U;
}

static void cfg_reload_defaults(void) MS_NONBANKED
{
    uint8_t i;

    for (i = 0U; i < MS_CFG_BODY_LEN; i++)
        ((__xdata uint8_t *)&cfg_live)[i] = cfg_raw_default_byte(i);
    if (cfg_boot_valid != 0U) {
        cfg_sanitize_live();
        cfg_source = MS_CFG_SRC_CODE_DEFAULT;
    } else {
        cfg_source = MS_CFG_SRC_HARD_FALLBACK;
    }
}

/* Bitwise CRC-16/CCITT-FALSE (poly 0x1021, init 0xFFFF) over MSCF bytes [0..45]. */
static uint16_t cfg_crc16_blob(void) MS_NONBANKED
{
    uint16_t crc = 0xFFFFU;
    uint8_t i;
    uint8_t bit;

    for (i = 0U; i < 46U; i++) {
        crc ^= ((uint16_t)cfg_read_blob_byte(i) << 8);
        bit = 8U;
        do {
            if ((crc & 0x8000U) != 0U)
                crc = (uint16_t)((crc << 1) ^ 0x1021U);
            else
                crc = (uint16_t)(crc << 1);
        } while (--bit != 0U);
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

void cfg_mixer_load_defaults(void) MS_NONBANKED
{
    __xdata uint8_t *dst = (__xdata uint8_t *)&mixer_state;
    uint8_t i;

    for (i = 0U; i < MIXER_STATE_LEN; i++)
        dst[i] = mixer_def_vals[i];
}
#endif

void cfg_reset_ram_live(void) MS_NONBANKED
{
    cfg_reload_defaults();
    pu_sharpness_def = cfg_live.sharpness;
#if MS_ASPECT_CAPABLE
    pu_aspect_def = cfg_live.aspect_mode;
#endif
    cfg_pu_dirty = 0x0FU;
    cfg_dirty = 0xFFU;
    if (edid_runtime_override != 0U) {
        edid_runtime_override = 0U;
        edid_cmd_req = 0U;
        edid_cmd_hold = 0U;
        cfg_dirty2 = CFG_DIRTY2_ASPECT | CFG_DIRTY2_DEINT | CFG_DIRTY2_RGB_LIMIT
                   | CFG_DIRTY2_EDID_CMD;
    } else {
        cfg_dirty2 = CFG_DIRTY2_ASPECT | CFG_DIRTY2_DEINT | CFG_DIRTY2_RGB_LIMIT;
    }
#if MS_IS_S_SERIES && !MS_DEMO_HOOKS
    if (testgen_mode != TESTGEN_OFF) {
        testgen_mode = TESTGEN_OFF;
        testgen_flags = 0U;
        testgen_dirty = 1U;
    }
#endif
}

static __xdata uint8_t cfg_rep[8];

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
    nvs_state = NVS_STATE_IDLE;
    nvs_pending_op = 0U;
    nvs_last_err = NVS_ERR_OK;
#if MS_AUDIO_MIXER_CAPABLE
    cfg_mixer_load_defaults();
    mixer_dirty = 0U;
#endif

    if (!recovery_mode) {
        const volatile __code uint8_t *p = (const volatile __code uint8_t *)&ms_cfg_default;
        if (p[0] == MS_CFG_MAGIC_0 && p[1] == MS_CFG_MAGIC_1
            && p[2] == MS_CFG_MAGIC_2 && p[3] == MS_CFG_MAGIC_3
            && p[4] == MS_CFG_SCHEMA_VER && p[5] == MS_CFG_BLOB_LEN
            && p[11] == MS_CFG_POLICY_OFS) {
            stored_crc = (uint16_t)p[46] | ((uint16_t)p[47] << 8);
            calc_crc = cfg_crc16_blob();
            if (stored_crc == calc_crc)
                cfg_boot_valid = 1U;
        }
    }
    cfg_reload_defaults();
    if (recovery_mode)
        cfg_source = MS_CFG_SRC_RECOVERY;
    pu_sharpness_def = cfg_live.sharpness;
#if MS_ASPECT_CAPABLE
    pu_aspect_def = cfg_live.aspect_mode;
#endif
}

#if MS_ENABLE_UVC_XU
uint8_t cfg_get_default_key(uint8_t key) MS_NONBANKED
{
    uint8_t idx;
    uint8_t v;

    if (key >= MS_CFG_BODY_LEN)
        return 0U;
    v = cfg_raw_default_byte(key);
    idx = cfg_key_idx(key);
    if (idx == 0xFFU)
        return v;
    if ((cfg_policy_flags[idx] & CFG_KF_UNSUP) != 0U)
        return 0U;
    if (v <= cfg_policy_max[idx])
        return v;
    return ((cfg_policy_flags[idx] & CFG_KF_PU) != 0U) ? 50U : 0U;
}
#endif

static const __code uint8_t cfg_pu_bit[4] = { 1U, 2U, 4U, 8U };

#if !MS_ENABLE_UVC_XU
static
#endif
uint8_t cfg_set_key_val(uint8_t key, uint8_t val) MS_NONBANKED
{
    uint8_t idx;
    uint8_t f;

    if (recovery_mode)
        return CFG_ERR_RECOVERY;

    idx = cfg_key_idx(key);
    if (idx == 0xFFU)
        return CFG_ERR_BAD_KEY;
    if (val > cfg_policy_max[idx])
        return CFG_ERR_RANGE;
    f = cfg_policy_flags[idx];
    if ((f & CFG_KF_UNSUP) != 0U && val != 0U)
        return CFG_ERR_UNSUPPORTED;

    ((__xdata uint8_t *)&cfg_live)[key] = val;
    if ((f & CFG_KF_PU) != 0U)
        cfg_pu_dirty |= cfg_pu_bit[(uint8_t)(key - CFG_KEY_PU_BRIGHTNESS)];
    cfg_source = MS_CFG_SRC_RAM_OVERRIDE;
    if ((f & CFG_KF_DIRTY2) != 0U)
        cfg_dirty2 |= cfg_policy_dirty[idx];
    else
        cfg_dirty |= cfg_policy_dirty[idx];
    return CFG_ERR_OK;
}

/* Called from usb_isr via hid.c: strictly HOME, --nooverlay, 0 SDCC lib helpers, 0 MMIO. */
static uint8_t cfg_hid_exec(uint8_t sub, uint8_t arg0, uint8_t arg1) MS_NONBANKED
{
    uint8_t err;
    uint8_t i;

    if (sub == CFG_SUB_GET_INFO) {
        cfg_rep[2] = MS_CFG_SCHEMA_VER;
        cfg_rep[3] = MS_CFG_TARGET_ID;
        cfg_rep[4] = MS_CAP_FLAGS_VAL;
        cfg_rep[5] = cfg_source;
        cfg_rep[6] = MS_FW_VER_MAJOR;
        return MS_FW_VER_MINOR;
    }

    if (sub == CFG_SUB_GET_INFO2) {
        cfg_rep[2] = MS_CAP2_FLAGS_VAL;
        cfg_rep[3] = MS_FW_VER_PATCH;
        return CFG_ERR_OK;
    }

    if (sub == CFG_SUB_GET_LIVE || sub == CFG_SUB_GET_DEFAULT) {
        cfg_rep[2] = arg0;
        if (arg0 >= MS_CFG_BODY_LEN)
            return CFG_ERR_RANGE;
        for (i = 3U; i < 7U; i++, arg0++) {
            if (arg0 >= MS_CFG_BODY_LEN)
                break;
            cfg_rep[i] = (sub == CFG_SUB_GET_LIVE)
                         ? ((const __xdata uint8_t *)&cfg_live)[arg0]
                         : cfg_raw_default_byte(arg0);
        }
        return CFG_ERR_OK;
    }

    if (sub == CFG_SUB_SET_KEY) {
        cfg_rep[2] = arg0;
        err = cfg_set_key_val(arg0, arg1);
        if (err == CFG_ERR_OK)
            cfg_rep[3] = arg1;
        return err;
    }

    if (sub == CFG_SUB_RESET_RAM) {
        if (recovery_mode)
            return CFG_ERR_RECOVERY;
        cfg_reset_ram_live();
        return CFG_ERR_OK;
    }

    if (sub == CFG_SUB_EDID_CMD) {
        cfg_rep[2] = arg0;
        cfg_rep[3] = arg1;
        if (recovery_mode)
            return CFG_ERR_RECOVERY;
        if (arg0 > 2U)
            return CFG_ERR_RANGE;
        edid_cmd_req = arg0;
        edid_cmd_hold = arg1;
        cfg_dirty2 |= CFG_DIRTY2_EDID_CMD;
        return CFG_ERR_OK;
    }

#if !MS_AUDIO_MIXER_CAPABLE
    if (sub == CFG_SUB_MIXER_GET || sub == CFG_SUB_MIXER_SET) {
        cfg_rep[2] = arg0;
        return CFG_ERR_UNSUPPORTED;
    }
#else
    if (sub == CFG_SUB_MIXER_GET) {
        cfg_rep[2] = arg0;
        if (arg0 == 0U) {
            i = 0U;
            if (mixer_state.mic_mute != 0U)
                i |= 0x01U;
            if (mixer_state.hp_mute != 0U)
                i |= 0x02U;
            if (mic_plugged != 0U)
                i |= 0x04U;
            if (codec_inited != 0U)
                i |= 0x08U;
#if MS_UAC_OUT
            if (alt_aud_out != 0U)
                i |= 0x10U;
#endif
            cfg_rep[3] = mixer_state.capture_src;
            cfg_rep[4] = mixer_state.monitor_src;
            cfg_rep[5] = mixer_state.balance;
            cfg_rep[6] = i;
            return CFG_ERR_OK;
        }
        if (arg0 == 1U) {
            cfg_rep[3] = mixer_state.mic_gain;
            cfg_rep[4] = mixer_state.adc_vol;
            cfg_rep[5] = mixer_state.hp_vol;
            return CFG_ERR_OK;
        }
        return CFG_ERR_RANGE;
    }

    if (sub == CFG_SUB_MIXER_SET) {
        cfg_rep[2] = arg0;
        if (recovery_mode)
            return CFG_ERR_RECOVERY;
        if (arg0 == MIXER_PARAM_RESET) {
            if (arg1 != 0U)
                return CFG_ERR_RANGE;
            cfg_mixer_load_defaults();
            mixer_dirty |= (MIXER_DIRTY_ROUTE | MIXER_DIRTY_MIC | MIXER_DIRTY_HP);
            return CFG_ERR_OK;
        }
        if (arg0 >= 8U)
            return CFG_ERR_BAD_KEY;
        if (arg1 > mixer_param_max[arg0])
            return CFG_ERR_RANGE;
#if !MS_UAC_OUT_CAPABLE
        if (arg0 == MIXER_PARAM_MONITOR && arg1 >= MIXER_MON_USB_OUT)
            return CFG_ERR_UNSUPPORTED;
#endif
        ((__xdata uint8_t *)&mixer_state)[arg0] = arg1;
        if (arg0 == MIXER_PARAM_MONITOR)
            mixer_state.monitor_user_set = 1U;
        mixer_dirty |= mixer_param_dirty[arg0];
        cfg_rep[3] = arg1;
        return CFG_ERR_OK;
    }
#endif

    if (sub == CFG_SUB_NVS_CMD) {
        if (arg0 == NVS_ACT_STATUS) {
            i = 0U;
            if (nvs_active_sec <= 1U)
                i = (uint8_t)(NVS_STAT_HAS_SAVED | (uint8_t)(nvs_active_sec << 2));
            if (nvs_flash_ok != 0U)
                i |= NVS_STAT_FLASH_OK;
#if MS_AUDIO_MIXER_CAPABLE
            if (nvs_mixer_saved != 0U)
                i |= NVS_STAT_MIXER_SAVED;
#endif
            cfg_rep[2] = nvs_state;
            cfg_rep[3] = nvs_last_err;
            cfg_rep[4] = i;
            cfg_rep[5] = nvs_active_slot;
            cfg_rep[6] = nvs_cur_seq[0];
            return CFG_ERR_OK;
        }
        if (arg0 > NVS_ACT_RESET) {
            cfg_rep[3] = NVS_ERR_BAD_ARG;
            return CFG_ERR_BAD_KEY;
        }
        if (recovery_mode)
            return CFG_ERR_RECOVERY;
        if (nvs_flash_ok == 0U) {
            cfg_rep[3] = NVS_ERR_FLASH_SIZE;
            return CFG_ERR_UNSUPPORTED;
        }
        if (nvs_pending_op != 0U) {
            cfg_rep[2] = nvs_state;
            return CFG_ERR_RANGE;
        }
        nvs_last_err = NVS_ERR_OK;
        nvs_state = NVS_STATE_PENDING;
        nvs_pending_op = arg0;
        cfg_rep[2] = NVS_STATE_PENDING;
        return CFG_ERR_OK;
    }

#if !MS_IS_S_SERIES
    if (sub == CFG_SUB_TESTGEN || sub == CFG_SUB_OSD_CMD)
        return CFG_ERR_UNSUPPORTED;
#endif

    return CFG_ERR_BAD_KEY;
}

void cfg_hid_cmd(__xdata uint8_t *buf) MS_NONBANKED
{
    uint8_t sub = buf[1];
    uint8_t i;

#if MS_DEMO_HOOKS && MS_DEMO_HID_CMD
    if (demo_hid_cmd(buf) != 0U)
        return;
#endif

    cfg_rep[0] = 0xA0U;
    cfg_rep[1] = (uint8_t)(sub | 0x80U);
    for (i = 2U; i < 8U; i++)
        cfg_rep[i] = 0U;

    cfg_rep[7] = cfg_hid_exec(sub, buf[2], buf[3]);
    for (i = 0U; i < 8U; i++)
        *buf++ = cfg_rep[i];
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
