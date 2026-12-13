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

void audio_init(void);
void audio_mute_update(void);
#if MS_IS_S_SERIES
void audio_s_apply_alt(void);
#else
void audio_rate_publish(uint32_t rate_hz, uint32_t ref_hz);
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

#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
extern volatile __xdata uint8_t codec_i2c_busy;
void audio_codec_init(void);
void audio_codec_poll(void);
#endif

#endif /* AUDIO_H */
