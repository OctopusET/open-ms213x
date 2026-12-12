/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef AUDIO_H
#define AUDIO_H

#include <stdint.h>
#include "config.h"

/* IEC 60958-3 channel status byte 3 sampling frequency codes */
#define IEC958_FS_44100         0x00U
#define IEC958_FS_48000         0x02U
#define IEC958_FS_32000         0x03U
#define IEC958_FS_88200         0x08U
#define IEC958_FS_96000         0x0AU
#define IEC958_FS_176400        0x0CU
#define IEC958_FS_192000        0x0EU

extern __xdata uint8_t iec958_fs_code;
extern __xdata uint32_t cur_audio_rate_hz;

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
