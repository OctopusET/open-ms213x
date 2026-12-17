/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef AUDIO_H
#define AUDIO_H

#include <stdint.h>
#include "config.h"

/* IEC 60958-3 channel status byte 3 sampling frequency codes */
enum iec958_fs {
    IEC958_FS_44100  = 0x00,
    IEC958_FS_48000  = 0x02,
    IEC958_FS_32000  = 0x03,
    IEC958_FS_88200  = 0x08,
    IEC958_FS_96000  = 0x0A,
    IEC958_FS_176400 = 0x0C,
    IEC958_FS_192000 = 0x0E,
};

struct audio_rate_entry {
    uint16_t max_fs_100hz;
    uint32_t rate_hz;
    uint8_t  iec_fs;
    uint8_t  asp_ratio;
    uint16_t asp_cnt;
    uint8_t  tx_sel;
};

enum { AUDIO_RATE_COUNT = 7 };
extern const __code struct audio_rate_entry audio_rate_tbl[AUDIO_RATE_COUNT];

extern __xdata uint8_t iec958_fs_code;
extern __xdata uint32_t cur_audio_rate_hz;
extern __xdata uint32_t aud_acr_cts;
extern __xdata uint32_t aud_acr_n;
extern __xdata uint8_t aud_acr_valid;
extern __xdata uint8_t aud_non_pcm;

void audio_init(void);
void audio_mute_update(void);
#if MS_IS_S_SERIES
void audio_s_apply_alt(void);
#else
void audio_rate_publish(uint32_t rate_hz, uint32_t ref_hz);
void audio_v2_servo_poll(uint16_t now_tick);
#endif
void audio_clk_div_config(uint16_t rate, uint8_t x2);
void hdmi_rx_audio_fifo_reset(uint8_t hold);
uint8_t hdmi_rx_audio_config(uint16_t tmds_10khz, uint8_t force);
void audio_watchdog_reset(void);
void audio_watchdog_poll(void);

#if MS_ENABLE_SPDIF_I2S_OUT && MS_HAS_HDMI_TX
void audio_spdif_i2s_apply(uint8_t iec_fs);
void audio_spdif_i2s_disable(void);
void audio_spdif_i2s_sync(void);
#endif

#if MS_HAS_EXT_CODEC
extern __xdata uint8_t mic_plugged;
extern __xdata uint8_t codec_inited;
extern volatile __xdata uint8_t codec_i2c_busy;

void audio_codec_init(void);
void audio_codec_poll(void);
#endif

#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
enum mixer_capture_src {
    MIXER_CAP_AUTO = 0,
    MIXER_CAP_HDMI = 1,
    MIXER_CAP_MIC  = 2,
    MIXER_CAP_MIX  = 3,
};

enum mixer_monitor_src {
    MIXER_MON_HDMI    = 0,
    MIXER_MON_MIX     = 1,
    MIXER_MON_USB_OUT = 2,
    MIXER_MON_MIX_USB = 3,
};

enum mixer_param_id {
    MIXER_PARAM_CAPTURE  = 0,
    MIXER_PARAM_MONITOR  = 1,
    MIXER_PARAM_BALANCE  = 2,
    MIXER_PARAM_MIC_GAIN = 3,
    MIXER_PARAM_MIC_MUTE = 4,
    MIXER_PARAM_ADC_VOL  = 5,
    MIXER_PARAM_HP_VOL   = 6,
    MIXER_PARAM_HP_MUTE  = 7,
    MIXER_PARAM_RESET    = 0xFF,
};

enum mixer_dirty_flag {
    MIXER_DIRTY_ROUTE = 0x01,
    MIXER_DIRTY_MIC   = 0x02,
    MIXER_DIRTY_HP    = 0x04,
};

#define MIXER_DEF_BALANCE       128U
#define MIXER_DEF_MIC_GAIN      0x23U   /* CJC8988 R0/R1: +9.00 dB PGA */
#define MIXER_DEF_ADC_VOL       0xC3U   /* CJC8988 R21/R22: 0.0 dB ADC */
#define MIXER_DEF_HP_VOL        0xE8U   /* CJC8988 R10/R11: -11.5 dB DAC */
#define MIXER_STATE_LEN         9U

struct audio_mixer_state {
    uint8_t capture_src;
    uint8_t monitor_src;
    uint8_t balance;
    uint8_t mic_gain;
    uint8_t mic_mute;
    uint8_t adc_vol;
    uint8_t hp_vol;
    uint8_t hp_mute;
    uint8_t monitor_user_set;
};

extern __xdata struct audio_mixer_state mixer_state;
extern volatile __xdata uint8_t mixer_dirty;

void audio_mixer_sync(void);
#endif

#if MS_IS_S_SERIES && MS_UAC_OUT
void audio_s_apply_out_alt(void);
#endif

#endif /* AUDIO_H */
