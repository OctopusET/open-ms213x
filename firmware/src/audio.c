/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "board.h"
#include "config.h"
#include "cfg.h"
#include "dwc3.h"
#include "hdmi_rx.h"
#include "uac.h"
#include "audio.h"
#if MS_HAS_HDMI_TX
#include "hdmi_tx.h"
#endif
#if MS_IS_S_SERIES && MS_ENABLE_OSD
#include "osd.h"
#endif
#if MS_IS_S_SERIES && MS_ENABLE_HUD
#include "hud.h"
#endif

#define AUDIO_RATE_MIN          400U
#define AUDIO_RATE_MAX          34000U
#define AUDIO_RATE_FALLBACK     4800U
#define AUDIO_RATE_REF_HZ       192000UL
#define AUPLL_UNLOCK_LIMIT      50U

#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
SBIT(P0_6, 0x80, 6);
SBIT(P2_3, 0xA0, 3);
SBIT(P2_4, 0xA0, 4);
SBIT(P3_3, 0xB0, 3);
SBIT(P3_4, 0xB0, 4);

#define REG_AUD_MCLK_D2A1       0xD2A1U
#define CJC8988_I2C_ADDR        0x34U
#define CJC8988_VOL_TARGET      0xE8U
#define CJC8988_VOL_STEP        0x08U
#define I2C_HALF_UNITS          6U
#define I2C_ACK_POLLS           4U
#define I2C_SCL_STRETCH_POLLS   8U
#define MIC_PLUG_DEBOUNCE       20U
#define CODEC_RETRY_POLLS       50U
#define CODEC_RETRY_MAX         4U
#endif

__xdata uint8_t iec958_fs_code;
__xdata uint32_t cur_audio_rate_hz;
static __xdata uint16_t locked_audio_fs_100hz;
static __xdata uint32_t aud_acr_cts;
static __xdata uint32_t aud_acr_n;
static __xdata uint16_t aud_fs_100hz;
static __xdata uint8_t aupll_unlock_cnt;
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
volatile __xdata uint8_t codec_i2c_busy;
static __xdata uint8_t mic_low_cnt;
static __xdata uint8_t mic_plugged;
static __xdata uint8_t codec_inited;
static __xdata uint8_t codec_retry_ticks;
static __xdata uint8_t codec_retry_left;
#endif

void audio_mute_update(void)
{
    uint8_t muted = (host_aud_mute != 0U || alt_aud == 0U || av_muted != 0U
                     || dwc.dev_asleep != 0U
#if MS_IS_S_SERIES && MS_ENABLE_OSD
                     || osd_logo_active != 0U
#elif MS_IS_S_SERIES && MS_ENABLE_HUD
                     || hud_active != 0U
#endif
                    ) ? 1U : 0U;

    if (muted != 0U)
        XBYTE[REG_AUD_CTRL] |= 0x04U;
    else
        XBYTE[REG_AUD_CTRL] &= (uint8_t)~0x04U;
    XBYTE[REG_UAC_MUTE] = muted;
}

#if MS_IS_S_SERIES
static void audio_s_rate_set(uint32_t rate_hz) MS_SAMEBANK
{
    uint8_t r0 = 0x40U;
    uint8_t r1 = 0x71U;
    uint8_t r2 = 0x02U;

    if (rate_hz == 96000UL) {
        r0 = 0x80U;
    } else if (rate_hz == 192000UL) {
        r0 = 0xFFU;
        r1 = 0x6FU;
        XBYTE[REG_AUD_PLL_F00A] |= 0x02U;
    }

    XBYTE[REG_SYS_F00D]     &= (uint8_t)~0x04U;
    XBYTE[REG_AUD_RATE_F025] = r0;
    XBYTE[REG_SLOT_PWR1]     = r1;
    XBYTE[REG_SLOT_PWR2]     = r2;
    XBYTE[REG_AUD_TRIPLE_0]  = r0;
    XBYTE[REG_AUD_TRIPLE_1]  = r1;
    XBYTE[REG_AUD_TRIPLE_2]  = r2;
    XBYTE[REG_SYS_F00D]     |= 0x04U;
}

#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
static void audio_s_in_route(uint8_t sel) MS_SAMEBANK;
#endif

void audio_s_apply_alt(void)
{
    uint8_t alt = alt_aud;

    if (alt == 0U) {
        XBYTE[REG_AUD_CTRL] &= (uint8_t)~0x01U;
        return;
    }

#if MS_UAC_6CH
    /* 6ch-only build: Alt 1 = 48 kHz / 16-bit (0x49) or 24-bit (0x59) / 6 ch (HDMI RX direct). */
    audio_s_rate_set(48000UL);
#if MS_UAC_6CH_24BIT
    XBYTE[REG_AUD_CTRL] = (XBYTE[REG_AUD_CTRL] & 0x0FU) | 0x50U;
#else
    XBYTE[REG_AUD_CTRL] = (XBYTE[REG_AUD_CTRL] & 0x0FU) | 0x40U;
#endif
    XBYTE[REG_AUD_CH_EN_D2A2] = 0x00U;
    XBYTE[REG_AUD_CH_EN_D2A4] = 0x00U;
    XBYTE[REG_AUD_CH_EN_D2A6] = 0x00U;
    XBYTE[REG_AUD_MIX_D28E] = (XBYTE[REG_AUD_MIX_D28E] & (uint8_t)~0x03U) | 0x02U;
#else
    if (alt == 1U) {
        /* Alt 1: 96 kHz / 24-bit / 2 ch */
        audio_s_rate_set(96000UL);
        XBYTE[REG_AUD_CTRL] = (XBYTE[REG_AUD_CTRL] & 0x0FU) | 0x10U;
        XBYTE[REG_AUD_CH_EN_D2A2] = 0x09U;
        XBYTE[REG_AUD_CH_EN_D2A4] = 0x09U;
        XBYTE[REG_AUD_CH_EN_D2A6] = 0x09U;
#if MS_HAS_EXT_CODEC
        audio_s_in_route((mic_plugged != 0U) ? 11U : 6U);
#endif
    } else if (alt == 2U) {
        /* Alt 2: 48 kHz / 16-bit / 2 ch */
        audio_s_rate_set(48000UL);
        XBYTE[REG_AUD_CTRL] &= 0x0FU;
        XBYTE[REG_AUD_CH_EN_D2A2] = 0x09U;
        XBYTE[REG_AUD_CH_EN_D2A4] = 0x09U;
        XBYTE[REG_AUD_CH_EN_D2A6] = 0x09U;
#if MS_HAS_EXT_CODEC
        audio_s_in_route((mic_plugged != 0U) ? 11U : 6U);
#endif
    } else {
        /* Alt 3: 48 kHz / 16-bit / 6 ch (bypass 2ch MIX2 -> MUX4 = HDMI RX direct). */
        audio_s_rate_set(48000UL);
        XBYTE[REG_AUD_CTRL] = (XBYTE[REG_AUD_CTRL] & 0x0FU) | 0x40U;
        XBYTE[REG_AUD_CH_EN_D2A2] = 0x00U;
        XBYTE[REG_AUD_CH_EN_D2A4] = 0x00U;
        XBYTE[REG_AUD_CH_EN_D2A6] = 0x00U;
        XBYTE[REG_AUD_MIX_D28E] = (XBYTE[REG_AUD_MIX_D28E] & (uint8_t)~0x03U) | 0x02U;
    }
#endif

    XBYTE[REG_AUD_CLK_F0B1] |= 0x02U;
    XBYTE[REG_AUD_CLK_F0B1] &= (uint8_t)~0x02U;
    XBYTE[REG_AUD_CTRL]     |= 0x09U;
}
#else
void audio_rate_publish(uint32_t rate_hz, uint32_t ref_hz)
{
    XBYTE[REG_AUD_RATE_HZ]       = (uint8_t)rate_hz;
    XBYTE[REG_AUD_RATE_HZ + 1U]  = (uint8_t)(rate_hz >> 8);
    XBYTE[REG_AUD_RATE_HZ + 2U]  = (uint8_t)(rate_hz >> 16);
    XBYTE[REG_AUD_RATE2_HZ]      = (uint8_t)ref_hz;
    XBYTE[REG_AUD_RATE2_HZ + 1U] = (uint8_t)(ref_hz >> 8);
    XBYTE[REG_AUD_RATE2_HZ + 2U] = (uint8_t)(ref_hz >> 16);
    if (rate_hz == ref_hz) {
        XBYTE[REG_AUD_RATE_STS] |= 0x08U;
    } else {
        XBYTE[REG_AUD_RATE_STS] = (XBYTE[REG_AUD_RATE_STS] & (uint8_t)~0x08U) | 0x01U;
    }
}
#endif

/* Fixed stock bugs:
 * 1) n16 kept 16-bit so 400 <= rate <= 781 never wraps 256..500 mod 256.
 * 2) pkt_size clamped <= 0x100 with initialized burst_sel = 6 (never uninitialized at 0x200). */
void audio_clk_div_config(uint16_t rate, uint8_t x2)
{
    uint16_t n16;
    uint16_t pkt_size;
    uint8_t n;
    uint8_t fifo_sel;
    uint8_t burst_sel;

    if (rate < AUDIO_RATE_MIN || rate > AUDIO_RATE_MAX)
        return;

    n16 = (uint16_t)(200000UL / (uint32_t)rate);
    if (n16 >= 0x80U)      { n = 0x80U; fifo_sel = 6U; }
    else if (n16 >= 0x40U) { n = 0x40U; fifo_sel = 5U; }
    else                   { n = 0x20U; fifo_sel = 4U; }

    pkt_size = (uint16_t)n * (x2 ? 2U : 4U);
    if (pkt_size >= 0x100U)     { pkt_size = 0x100U; burst_sel = 6U; }
    else if (pkt_size >= 0x80U) { pkt_size = 0x80U;  burst_sel = 3U; }
    else                        { pkt_size = 0x40U;  burst_sel = 1U; }

    XBYTE[REG_AUPLL_FC01] &= (uint8_t)~0x50U;
    XBYTE[REG_AUPLL_FC00] |= 0x07U;
    XBYTE[REG_RX_SYS_F063] &= (uint8_t)~0x04U;
    XBYTE[REG_AUPLL_FC01] &= (uint8_t)~0x02U;
    XBYTE[REG_AUPLL_FC08]  = (uint8_t)pkt_size;
    XBYTE[REG_AUPLL_FC00]  = (XBYTE[REG_AUPLL_FC00] & 0x0FU) | (uint8_t)(burst_sel << 4);
    XBYTE[REG_AUPLL_FC03]  = 0x20U;
    XBYTE[REG_AUPLL_FC05]  = fifo_sel;
#if MS_IS_S_SERIES
    XBYTE[REG_AUPLL_FC07] &= (uint8_t)~0x20U;
#endif
    XBYTE[REG_AUPLL_FC0F]  = 0x00U;
    XBYTE[REG_AUPLL_FC00] &= (uint8_t)~0x07U;
    delay_units(10U);
    XBYTE[REG_RX_SYS_F063] |= 0x14U;
    XBYTE[REG_AUPLL_FC01]  |= 0x02U;
    XBYTE[REG_AUPLL_FC10]   = 0x01U;
}

void hdmi_rx_audio_fifo_reset(uint8_t hold)
{
    hdmi_rx_modify_bool32(REG_AUD_FIFO_CTRL, 1UL, hold);
    if (hold != 0U)
        XBYTE[REG_AUPLL_F0_LATCH] &= (uint8_t)~0x01U;
    else
        XBYTE[REG_AUPLL_F0_LATCH] |= 0x01U;
}

#if MS_SPDIF_CAPABLE
struct asp_rate_entry {
    uint8_t  iec_fs;
    uint8_t  ratio_reg;
    uint16_t count_800hz;
};

/* Corrected 7-rate table (fixes vendor 44.1k MCLK 400 Hz typo -> 45158400 Hz). */
static const __code struct asp_rate_entry asp_rates[7] = {
    { IEC958_FS_32000,  0x21U, 0x5000U }, /* 32 kHz * 256 * 2 / 800 */
    { IEC958_FS_44100,  0x20U, 0x3720U }, /* 44.1 kHz * 256 / 800 */
    { IEC958_FS_48000,  0x20U, 0x3C00U }, /* 48 kHz * 256 / 800 */
    { IEC958_FS_88200,  0x10U, 0x3720U }, /* 88.2 kHz * 128 / 800 */
    { IEC958_FS_96000,  0x10U, 0x3C00U }, /* 96 kHz * 128 / 800 */
    { IEC958_FS_176400, 0x00U, 0x3720U }, /* 176.4 kHz * 64 / 800 */
    { IEC958_FS_192000, 0x00U, 0x3C00U }  /* 192 kHz * 64 / 800 */
};

void audio_spdif_i2s_apply(uint8_t iec_fs)
{
    uint8_t i;
    uint8_t saved_ea;
    uint8_t ratio_reg = 0x20U;
    uint16_t cnt = 0x3C00U;

    for (i = 0U; i < 7U; i++) {
        if (asp_rates[i].iec_fs == iec_fs) {
            ratio_reg = asp_rates[i].ratio_reg;
            cnt = asp_rates[i].count_800hz;
            break;
        }
    }

    /* Keep S/PDIF ([4:1]) and I2S ([10:5]) enabled in DWC HDMI RX AUD_SAO_CTRL. */
    hdmi_rx_clear_bits32(REG_AUD_SAO_CTRL, 0x000007FEUL);

    /* 0xD090..0xD0AC serial port bring-up;
     * leave 0xD097..0xD09A at silicon reset 10 32 54 76. */
    XBYTE[REG_ASP_D0AB]   = 0x03U;
    XBYTE[REG_ASP_D0AC]   = 0x00U;
    XBYTE[REG_ASP_D0AA]   = 0x01U;
    XBYTE[REG_ASP_D09B]   = 0xFFU;
    XBYTE[REG_ASP_D0A8]   = 0x30U;
    XBYTE[REG_ASP_D0A9]   = 0x20U;
    XBYTE[REG_ASP_D0A7]   = (XBYTE[REG_ASP_D0A7] & 0x0FU) | 0xB0U;

    /* Reset pulse on 0xF00C[5] around 0xF004[5] and ASP_CTRL (reset 0x01 -> active 0x02).
     * Bracket REG_SYS_F00C/F004 RMWs with EA=0 so usb_isr uvc_s_video_park_isr() never races. */
    saved_ea = EA ? 1U : 0U;
    EA = 0;
    XBYTE[REG_SYS_F00C]  &= (uint8_t)~0x20U;
    XBYTE[REG_SYS_F004]  |= 0x20U;
    XBYTE[REG_SYS_GATE]  |= 0x10U;
    XBYTE[REG_UNIT_OFF]  &= (uint8_t)~0x14U;
    XBYTE[REG_ASP_CTRL]  |= 0x02U;
    XBYTE[REG_ASP_CTRL]  &= (uint8_t)~0x01U;

    XBYTE[REG_ASP_MCLK_BY_800]      = (uint8_t)cnt;
    XBYTE[REG_ASP_MCLK_BY_800 + 1U] = (uint8_t)(cnt >> 8);
    XBYTE[REG_ASP_MCLK_RATIO]       = ratio_reg;
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
    XBYTE[REG_ASP_FORMAT]           = 0x21U; /* 2ch 24-bit I2S for CJC8988 */
#else
    XBYTE[REG_ASP_FORMAT]           = 0x11U; /* 2ch 16-bit */
#endif
    XBYTE[REG_SYS_F00C]            |= 0x20U;
    XBYTE[REG_ASP_D09C]            |= 0x08U;
    if (saved_ea != 0U)
        EA = 1;

    XBYTE[REG_PIN_MUX] = (XBYTE[REG_PIN_MUX] & (uint8_t)~MS_SPDIF_PINMUX_CLR_MASK) | 0x10U;
#if MS_SPDIF_PAD_MASK != 0
    if (cfg_live.spdif_out_mode != 0U) {
        XBYTE[MS_SPDIF_PAD_ADDR] = (XBYTE[MS_SPDIF_PAD_ADDR] & (uint8_t)~MS_SPDIF_PAD_MASK)
                                 | (MS_SPDIF_PAD_VAL & MS_SPDIF_PAD_MASK);
    } else {
        XBYTE[MS_SPDIF_PAD_ADDR] = (XBYTE[MS_SPDIF_PAD_ADDR] & (uint8_t)~MS_SPDIF_PAD_MASK)
                                 | (0x02U & MS_SPDIF_PAD_MASK);
    }
#endif
}

void audio_spdif_i2s_disable(void)
{
#if !(MS_IS_S_SERIES && MS_HAS_EXT_CODEC)
    XBYTE[REG_ASP_CTRL] = (XBYTE[REG_ASP_CTRL] & (uint8_t)~0x02U) | 0x01U;
    XBYTE[REG_ASP_D09C] &= (uint8_t)~0x08U;
    XBYTE[REG_ASP_D0AA]  = 0x00U;
#endif
#if MS_SPDIF_PAD_MASK != 0
    XBYTE[MS_SPDIF_PAD_ADDR] = (XBYTE[MS_SPDIF_PAD_ADDR] & (uint8_t)~MS_SPDIF_PAD_MASK)
                             | (0x02U & MS_SPDIF_PAD_MASK);
#endif
}

void audio_spdif_i2s_sync(void)
{
    if (cfg_live.spdif_out_mode != 0U)
        audio_spdif_i2s_apply(iec958_fs_code);
    else
        audio_spdif_i2s_disable();
}
#endif

#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
/* CJC8988 (I2C 0x34) reset + 29-pair MS2131S bring-up table (7-bit reg in byte0[7:1], data[8] in byte0[0]). */
static const __code uint8_t cjc8988_init_table[30][2] = {
    { 0x1EU, 0x00U }, /* R15: software reset */
    { 0x01U, 0x23U }, /* R0:  LINVOL +9 dB, unmuted */
    { 0x03U, 0x23U }, /* R1:  RINVOL +9 dB, unmuted */
    { 0x05U, 0x7FU }, /* R2:  LOUT1V +6 dB */
    { 0x07U, 0x7FU }, /* R3:  ROUT1V +6 dB */
    { 0x0AU, 0x00U }, /* R5:  ADCDACCTL DAC unmute */
    { 0x0EU, 0x0AU }, /* R7:  I2S 24-bit slave */
    { 0x10U, 0x00U }, /* R8:  SRATE normal 256fs */
    { 0x15U, 0x00U }, /* R10: LDAC mute before volume ramp */
    { 0x17U, 0x00U }, /* R11: RDAC mute before volume ramp */
    { 0x18U, 0x0FU }, /* R12: BASS linear */
    { 0x1AU, 0x0FU }, /* R13: TREBLE linear */
    { 0x20U, 0x00U }, /* R16: 3D off */
    { 0x2BU, 0xC3U }, /* R21: LADC 0 dB */
    { 0x2DU, 0xC3U }, /* R22: RADC 0 dB */
    { 0x2EU, 0x00U }, /* R23: ADD1 default */
    { 0x30U, 0x00U }, /* R24: ADD2 ADCDAT driven */
    { 0x36U, 0x00U }, /* R27: ADD3 default */
    { 0x3EU, 0x00U }, /* R31: ADC stereo input */
    { 0x40U, 0x50U }, /* R32: LINPUT2 +13 dB mic boost */
    { 0x42U, 0x50U }, /* R33: RINPUT2 +13 dB mic boost */
    { 0x45U, 0x52U }, /* R34: LOUTM1 DAC-only */
    { 0x46U, 0x50U }, /* R35: LOUTM2 analog bypass off */
    { 0x48U, 0x52U }, /* R36: ROUTM1 analog bypass off */
    { 0x4BU, 0x50U }, /* R37: ROUTM2 DAC-only */
    { 0x51U, 0x79U }, /* R40: LOUT2V 0 dB */
    { 0x53U, 0x79U }, /* R41: ROUT2V 0 dB */
    { 0x86U, 0x00U }, /* R67: extended control */
    { 0x33U, 0x7CU }, /* R25: PWR1 VREF/AIN/ADC on */
    { 0x35U, 0xF8U }  /* R26: PWR2 DAC/LOUT1/LOUT2 on */
};

static void i2c_sda_high(void) MS_SAMEBANK
{
    P3_3 = 1;
    P2_3 = 1;
}

static void i2c_sda_low(void) MS_SAMEBANK
{
    P2_3 = 0;
    P3_3 = 0;
}

static void i2c_scl_high(void) MS_SAMEBANK
{
    uint8_t polls;

    P3_4 = 1;
    P2_4 = 1;
    for (polls = 0U; polls < I2C_SCL_STRETCH_POLLS; polls++) {
        if (P2_4 != 0)
            break;
        delay_units(1U);
    }
}

static void i2c_scl_low(void) MS_SAMEBANK
{
    P2_4 = 0;
    P3_4 = 0;
}

static void i2c_start(void) MS_SAMEBANK
{
    i2c_sda_high();
    delay_units(I2C_HALF_UNITS);
    i2c_scl_high();
    delay_units(I2C_HALF_UNITS);
    i2c_sda_low();
    delay_units(I2C_HALF_UNITS);
    i2c_scl_low();
    delay_units(I2C_HALF_UNITS);
}

static void i2c_stop(void) MS_SAMEBANK
{
    i2c_sda_low();
    delay_units(I2C_HALF_UNITS);
    i2c_scl_high();
    delay_units(I2C_HALF_UNITS);
    i2c_sda_high();
    delay_units(I2C_HALF_UNITS);
}

static void i2c_bus_clear(void) MS_SAMEBANK
{
    uint8_t i;

    i2c_scl_high();
    i2c_sda_high();
    delay_units(I2C_HALF_UNITS);
    i2c_start();
    i2c_sda_high();
    delay_units(I2C_HALF_UNITS);
    for (i = 0U; i < 9U; i++) {
        i2c_scl_high();
        delay_units(I2C_HALF_UNITS);
        i2c_scl_low();
        delay_units(I2C_HALF_UNITS);
    }
    i2c_start();
    i2c_stop();
}

static uint8_t i2c_write_byte(uint8_t byte) MS_SAMEBANK
{
    uint8_t i;
    uint8_t polls;
    uint8_t ack = 0U;

    for (i = 0U; i < 8U; i++) {
        if ((byte & 0x80U) != 0U)
            i2c_sda_high();
        else
            i2c_sda_low();
        delay_units(I2C_HALF_UNITS);
        i2c_scl_high();
        delay_units(I2C_HALF_UNITS);
        i2c_scl_low();
        delay_units(I2C_HALF_UNITS);
        byte <<= 1;
    }
    i2c_sda_high();
    delay_units(I2C_HALF_UNITS);
    i2c_scl_high();
    delay_units(I2C_HALF_UNITS);
    for (polls = 0U; polls < I2C_ACK_POLLS; polls++) {
        if (P2_3 == 0) {
            ack = 1U;
            break;
        }
        delay_units(1U);
    }
    i2c_scl_low();
    delay_units(I2C_HALF_UNITS);
    return ack;
}

static uint8_t i2c_read_byte(uint8_t nack) MS_SAMEBANK
{
    uint8_t i;
    uint8_t val = 0U;

    i2c_sda_high();
    for (i = 0U; i < 8U; i++) {
        val <<= 1;
        delay_units(I2C_HALF_UNITS);
        i2c_scl_high();
        delay_units(I2C_HALF_UNITS);
        if (P2_3 != 0)
            val |= 1U;
        i2c_scl_low();
        delay_units(I2C_HALF_UNITS);
    }
    if (nack != 0U)
        i2c_sda_high();
    else
        i2c_sda_low();
    delay_units(I2C_HALF_UNITS);
    i2c_scl_high();
    delay_units(I2C_HALF_UNITS);
    i2c_scl_low();
    i2c_sda_high();
    delay_units(I2C_HALF_UNITS);
    return val;
}

static uint8_t i2c_write_reg(uint8_t dev, uint8_t reg, uint8_t val) MS_SAMEBANK
{
    uint8_t ok = 0U;

    i2c_start();
    if (i2c_write_byte(dev) && i2c_write_byte(reg) && i2c_write_byte(val))
        ok = 1U;
    i2c_stop();
    return ok;
}

static uint8_t i2c_read_reg(uint8_t dev, uint8_t reg) MS_SAMEBANK
{
    uint8_t val = 0U;

    i2c_start();
    if (i2c_write_byte(dev) && i2c_write_byte(reg)) {
        i2c_start();
        if (i2c_write_byte((uint8_t)(dev | 0x01U)))
            val = i2c_read_byte(1U);
    }
    i2c_stop();
    return val;
}

void audio_codec_init(void)
{
    uint8_t saved_mux;
    uint8_t saved_ea;
    uint8_t i;
    uint8_t acks = 0U;
    uint8_t vol;

    XBYTE[REG_AUD_MCLK_D2A1] &= (uint8_t)~0x04U;

    /* Release SPI/ALT mux (PIN_MUX bits 4 and 7) for GPIO I2C on P2.3/P2.4.
     * Caller must have run spi_init() first so SPI CS# (P2.2) is driven high.
     * Publish codec_i2c_busy atomically so usb_isr HID SPI ops never clobber PIN_MUX. */
    saved_ea = EA ? 1U : 0U;
    EA = 0;
    codec_i2c_busy = 1U;
    saved_mux = XBYTE[REG_PIN_MUX];
    XBYTE[REG_PIN_MUX] = saved_mux & (uint8_t)~0x90U;
    if (saved_ea != 0U)
        EA = 1;

    i2c_sda_high();
    i2c_scl_high();
    delay_units(I2C_HALF_UNITS);

    i2c_bus_clear();
    for (i = 0U; i < 30U; i++) {
        if (i2c_write_reg(CJC8988_I2C_ADDR, cjc8988_init_table[i][0], cjc8988_init_table[i][1]))
            acks++;
        if (i == 0U) {
            if (acks == 0U)
                break;
            delay_units(250U);
        }
    }

    if (acks != 0U) {
        codec_inited = 1U;
        codec_retry_left = 0U;
        vol = i2c_read_reg(CJC8988_I2C_ADDR, 0x14U);
        if (vol >= CJC8988_VOL_TARGET)
            vol = 0U;
        while (vol < CJC8988_VOL_TARGET) {
            if ((uint8_t)(CJC8988_VOL_TARGET - vol) <= CJC8988_VOL_STEP)
                vol = CJC8988_VOL_TARGET;
            else
                vol = (uint8_t)(vol + CJC8988_VOL_STEP);
            (void)i2c_write_reg(CJC8988_I2C_ADDR, 0x15U, vol);
            (void)i2c_write_reg(CJC8988_I2C_ADDR, 0x17U, vol);
            delay_units(1U);
        }
    }

    saved_ea = EA ? 1U : 0U;
    EA = 0;
    XBYTE[REG_PIN_MUX] = saved_mux;
    codec_i2c_busy = 0U;
    if (saved_ea != 0U)
        EA = 1;
}

static void audio_s_in_route(uint8_t sel) MS_SAMEBANK
{
    if (sel == 11U) {
        /* Route 11: I2SIN2 (MUX2=SD1) + I2SIN1 mic (MUX3=SD0) + HDMI -> MIX1=SUM, MIX2=SUM. */
        XBYTE[REG_AUD_MIX_D28D] = (XBYTE[REG_AUD_MIX_D28D] & (uint8_t)~0x78U) | 0x08U;
        XBYTE[REG_AUD_MIX_D28E] = (XBYTE[REG_AUD_MIX_D28E] & (uint8_t)~0x03U) | 0x01U;
        XBYTE[REG_AUD_MIX_D284] = 0x09U;
        XBYTE[REG_AUD_MIX_D286] = 0x09U;
    } else {
        /* Route 6: I2SIN2 (MUX2=SD1) + HDMI -> MIX1=PASS_A, MIX2=SUM. */
        XBYTE[REG_AUD_MIX_D28D] = (XBYTE[REG_AUD_MIX_D28D] & (uint8_t)~0x18U) | 0x08U;
        XBYTE[REG_AUD_MIX_D28E] = (XBYTE[REG_AUD_MIX_D28E] & (uint8_t)~0x03U) | 0x01U;
        XBYTE[REG_AUD_MIX_D284] = 0x08U;
        XBYTE[REG_AUD_MIX_D285] = 0x00U;
        XBYTE[REG_AUD_MIX_D286] = 0x09U;
    }
    XBYTE[REG_SYS_F00D] |= 0x20U;
}

void audio_codec_poll(void)
{
    if (codec_inited == 0U && codec_retry_left != 0U) {
        codec_retry_ticks++;
        if (codec_retry_ticks >= CODEC_RETRY_POLLS) {
            codec_retry_ticks = 0U;
            codec_retry_left--;
            audio_codec_init();
        }
    }

    if (P0_6 == 0) {
        if (mic_plugged == 0U) {
            mic_low_cnt++;
            if (mic_low_cnt >= MIC_PLUG_DEBOUNCE) {
                mic_plugged = 1U;
#if MS_UAC_6CH
                if (alt_aud == 0U)
                    audio_s_in_route(11U);
#else
                if (alt_aud != 3U)
                    audio_s_in_route(11U);
#endif
            }
        }
    } else {
        mic_low_cnt = 0U;
        if (mic_plugged != 0U) {
            mic_plugged = 0U;
#if MS_UAC_6CH
            if (alt_aud == 0U)
                audio_s_in_route(6U);
#else
            if (alt_aud != 3U)
                audio_s_in_route(6U);
#endif
        }
    }
}
#endif

void audio_init(void)
{
#if MS_IS_S_SERIES
    /* 1. S-series audio clock gates and rate triplets (0xF025..27 and 0xF084..86) */
    XBYTE[REG_RX_SYS_F061] |= 0x50U;
    audio_s_rate_set(48000UL);
    XBYTE[REG_RX_SYS_F061]  = (XBYTE[REG_RX_SYS_F061] & 0xCFU) | 0x20U;

    /* 2. Audio clock / slot block (0xF0B0..0xF0BB) and default 2ch packing (0xD2A2/A4/A6 = 9).
     * Crossbar 10 23 54 swaps CTA-861 LFE/FC into SMPTE 5.1 (FL,FR,FC,LFE,BL,BR) for 0x003F. */
    XBYTE[REG_AUD_CLK_F0B9]  = 0x10U;
    XBYTE[REG_AUD_CLK_F0BA]  = 0x23U;
    XBYTE[REG_AUD_CLK_F0BB]  = 0x54U;
    XBYTE[REG_AUD_CLK_F0B1] |= 0xF3U;
    XBYTE[REG_AUD_CLK_F0B2]  = 0x0FU;
    XBYTE[REG_AUD_CLK_F0B3]  = 0x00U;
    XBYTE[REG_AUD_CLK_F0B4]  = 0xFFU;
    XBYTE[REG_AUD_CLK_F0B5]  = 0x1FU;
    XBYTE[REG_AUD_CLK_F0B6]  = 0xDFU;
    XBYTE[REG_AUD_CLK_F0B1] &= (uint8_t)~0x02U;
    XBYTE[REG_AUD_CTRL]      = 0x18U;
    XBYTE[REG_AUD_CLK_F0B8]  = 0x1FU;

    XBYTE[REG_AUD_CH_EN_D2A2] = 0x09U;
    XBYTE[REG_AUD_CH_EN_D2A4] = 0x09U;
    XBYTE[REG_AUD_CH_EN_D2A6] = 0x09U;

    /* 3. S-series ASRC / mixer routing (MS2130S uses HDMI RX direct, 0 TX/ASP writes) */
#if MS_HAS_HDMI_TX || MS_HAS_EXT_CODEC
    XBYTE[REG_UNIT_OFF]      &= (uint8_t)~0x10U;
    XBYTE[REG_SYS_GATE]      |= 0x18U;
    XBYTE[REG_AUD_PLL_F00A]  |= 0x08U;
    XBYTE[REG_SYS_F00D]      |= 0x08U;
    XBYTE[REG_ASRC_0_CTL]    |= 0x01U;
    XBYTE[REG_ASRC_1_CTL]    |= 0x01U;
    XBYTE[REG_ASRC_2_CTL]    |= 0x01U;
    XBYTE[REG_AUD_MIX_D292]   = 0xFFU;
    XBYTE[REG_AUD_MIX_D284]   = 0x08U;
    XBYTE[REG_AUD_MIX_D285]   = 0x00U;
    XBYTE[REG_AUD_MIX_D286]   = 0x09U;
    XBYTE[REG_AUD_MIX_D287]   = 0x00U;
    XBYTE[REG_AUD_MIX_D288]   = 0x08U;
    XBYTE[REG_AUD_MIX_D289]   = 0x00U;
    XBYTE[REG_AUD_MIX_D28D]   = 0x08U;
#if MS_HAS_EXT_CODEC
    XBYTE[REG_PAD_F018]      &= 0x0FU;
    XBYTE[REG_PAD_F01A]      &= 0xF0U;
    /* MUX4 = 1 (MIX2), MUX5 = 0 (HD RX direct -> I2S out), HD TX = 2 (HDMI RX); route 6 default. */
    XBYTE[REG_AUD_MIX_D28E]   = 0x21U;
    XBYTE[REG_RX_SYS_F065]   |= 0x08U;
    audio_s_in_route(6U);
    codec_i2c_busy = 0U;
    mic_low_cnt = 0U;
    mic_plugged = 0U;
    codec_inited = 0U;
    codec_retry_ticks = 0U;
    /* CJC8988 power/POR can lag cold USB plug-in (stock waits 500 ms before init). */
    codec_retry_left = CODEC_RETRY_MAX;
    /* Bring up ASP I2S MCLK/BCLK/LRCK; audio_codec_init() runs in main() after spi_init(). */
    audio_spdif_i2s_apply(IEC958_FS_48000);
    XBYTE[REG_AUD_MCLK_D2A1] &= (uint8_t)~0x04U;
#else
    /* MUX4 = 2 (HDMI RX direct to USB IN), MUX5 = 0 (HDMI RX), HD TX = 2 (HDMI RX). */
    XBYTE[REG_AUD_MIX_D28E]   = 0x22U;
    XBYTE[REG_RX_SYS_F065]   |= 0x08U;
#if MS_SPDIF_CAPABLE
    if (cfg_live.spdif_out_mode != 0U)
        audio_spdif_i2s_apply(IEC958_FS_48000);
#endif
#endif
#else
    /* MS2130S: HDMI RX direct to USB IN (0xD28E[1:0] = 2), 0 writes to 0xD090..0xD0AC. */
    XBYTE[REG_AUD_MIX_D28E]   = (XBYTE[REG_AUD_MIX_D28E] & (uint8_t)~0x03U) | 0x02U;
#endif

    /* 4. Fallback AUPLL divider and initial muted state */
    audio_clk_div_config(AUDIO_RATE_FALLBACK, 1U);
    iec958_fs_code = IEC958_FS_48000;
    cur_audio_rate_hz = 48000UL;
    locked_audio_fs_100hz = 0U;
    aupll_unlock_cnt = 0U;
    audio_mute_update();
#else
    /* 1. Audio clock / ASRC block (0xF0B0..0xF0B8) */
    XBYTE[REG_AUD_CLK_F0B1] |= 0xF3U;
    XBYTE[REG_AUD_CLK_F0B2]  = 0x0FU;
    XBYTE[REG_AUD_CLK_F0B3]  = 0x00U;
    XBYTE[REG_AUD_CLK_F0B4]  = 0xFFU;
    XBYTE[REG_AUD_CLK_F0B5]  = 0x1FU;
    XBYTE[REG_AUD_CLK_F0B6]  = 0xDFU;
    XBYTE[REG_AUD_CLK_F0B1] &= (uint8_t)~0x02U;
    XBYTE[REG_AUD_CTRL]      = 0x05U;
    XBYTE[REG_AUD_CLK_F0B8]  = 0x1FU;

    /* 2. Audio mixer (0xF0A0..0xF0A6): HDMI RX direct, zero external codec required */
    XBYTE[REG_AUD_MIX1]      = 0x09U;
    XBYTE[REG_AUD_MIX1 + 1U] = 0x80U;
    XBYTE[REG_AUD_MIX2]      = 0x08U;
    XBYTE[REG_AUD_MIX2 + 1U] = 0xFFU;
    XBYTE[REG_AUD_MIX3]      = 0x08U;
    XBYTE[REG_AUD_MIX3 + 1U] = 0x00U;
    XBYTE[REG_AUD_MIX_SRC]  |= 0x01U;

    /* 3. System audio clock and reset gates */
    XBYTE[REG_SYS_F00D]     |= 0x0CU;
    XBYTE[REG_RX_SYS_F061]  |= 0x40U;
    XBYTE[REG_AUD_GATE_F098]|= 0x11U;
    XBYTE[REG_RX_SYS_F065]  |= 0x10U;
    XBYTE[REG_SYS_GATE]     |= 0x18U;
    XBYTE[REG_UNIT_OFF]     &= (uint8_t)~0x10U;

    /* 4. Rate triplet and initial 48 kHz UAC shadow */
    XBYTE[REG_AUD_TRIPLE_0]  = 0x40U;
    XBYTE[REG_AUD_TRIPLE_1]  = 0x71U;
    XBYTE[REG_AUD_TRIPLE_2]  = 0x02U;
    audio_rate_publish(48000UL, AUDIO_RATE_REF_HZ);

    /* 5. Fallback AUPLL divider and initial muted state */
    audio_clk_div_config(AUDIO_RATE_FALLBACK, 1U);
    iec958_fs_code = IEC958_FS_48000;
    cur_audio_rate_hz = 48000UL;
    locked_audio_fs_100hz = 0U;
    aupll_unlock_cnt = 0U;
    audio_mute_update();
#if MS_SPDIF_CAPABLE
    if (cfg_live.spdif_out_mode != 0U)
        audio_spdif_i2s_apply(IEC958_FS_48000);
#endif
#endif
}

static uint8_t acr_within_hysteresis(uint16_t cur, uint16_t ref) MS_SAMEBANK
{
    uint16_t diff;

    if (cur == ref)
        return 1U;
    if (ref == 0U || cur == 0U)
        return 0U;
    diff = (cur >= ref) ? (uint16_t)(cur - ref) : (uint16_t)(ref - cur);
    return (diff <= (uint16_t)(ref / 50U)) ? 1U : 0U;
}

uint8_t hdmi_rx_audio_config(uint16_t tmds_10khz, uint8_t force)
{
    uint32_t fs_calc;
    uint16_t rate;
    uint8_t wide;
    uint8_t acr_valid;

    /* Require live audio packet or FIFO activity before trusting ACR (guards stale ACR). */
    acr_valid = ((hdmi_rx_read32(REG_PDEC_AUD_STS) & 0x80UL) != 0UL
                 || (hdmi_rx_read32(REG_AUD_FIFO_STS) & 0x1FUL) != 0UL) ? 1U : 0U;
    aud_acr_cts = hdmi_rx_read32(REG_PDEC_ACR_CTS) & 0x000FFFFFUL;
    aud_acr_n   = hdmi_rx_read32(REG_PDEC_ACR_N)   & 0x000FFFFFUL;

    if (acr_valid == 0U || aud_acr_cts == 0UL || aud_acr_n == 0UL || tmds_10khz == 0U) {
        aud_fs_100hz = 0U;
    } else {
        fs_calc = ((((uint32_t)tmds_10khz * 100UL) >> 7) * aud_acr_n) / aud_acr_cts;
        aud_fs_100hz = (fs_calc > 0xFFFFUL) ? 0xFFFFU : (uint16_t)fs_calc;
    }

    /* 2% ACR CTS hysteresis when N is unchanged; keep anchor unshifted while suppressed. */
    if (force == 0U && acr_within_hysteresis(aud_fs_100hz, locked_audio_fs_100hz) != 0U)
        return 0U;

    hdmi_rx_audio_fifo_reset(1U);

    if (aud_fs_100hz == 0U) {
        XBYTE[REG_AUPLL_FC01] &= (uint8_t)~0x10U;
        audio_clk_div_config(AUDIO_RATE_FALLBACK, 1U);
        locked_audio_fs_100hz = 0U;
        aud_fs_100hz = 480U;
    } else {
        wide = ((((aud_acr_n / 100UL) + aud_acr_n) << 1) < aud_acr_cts) ? 1U : 0U;
        /* Update 0xF062[4] = !wide while strictly preserving bit 7 (EDID_GATE). */
        if (wide == 0U)
            XBYTE[REG_EDID_GATE] |= 0x10U;
        else
            XBYTE[REG_EDID_GATE] &= (uint8_t)~0x10U;

        rate = (uint16_t)(((uint32_t)aud_fs_100hz << 8) / 100UL);
        /* Keep 0xFC01[4] clear (0x06 live); setting bit 4 unlocks AUPLL (0xFC16=0x01). */
        audio_clk_div_config(rate, wide);
        locked_audio_fs_100hz = aud_fs_100hz;
    }

    delay_units(100U);
    hdmi_rx_audio_fifo_reset(0U);

    if (aud_fs_100hz < 376U) {
        iec958_fs_code = IEC958_FS_32000;
        cur_audio_rate_hz = 32000UL;
    } else if (aud_fs_100hz < 460U) {
        iec958_fs_code = IEC958_FS_44100;
        cur_audio_rate_hz = 44100UL;
    } else if (aud_fs_100hz < 622U) {
        iec958_fs_code = IEC958_FS_48000;
        cur_audio_rate_hz = 48000UL;
    } else if (aud_fs_100hz < 919U) {
        iec958_fs_code = IEC958_FS_88200;
        cur_audio_rate_hz = 88200UL;
    } else if (aud_fs_100hz < 1243U) {
        iec958_fs_code = IEC958_FS_96000;
        cur_audio_rate_hz = 96000UL;
    } else if (aud_fs_100hz < 1839U) {
        iec958_fs_code = IEC958_FS_176400;
        cur_audio_rate_hz = 176400UL;
    } else {
        iec958_fs_code = IEC958_FS_192000;
        cur_audio_rate_hz = 192000UL;
    }

#if !MS_IS_S_SERIES
    audio_rate_publish(cur_audio_rate_hz, AUDIO_RATE_REF_HZ);
#endif
#if MS_HAS_HDMI_TX
    if (tx_active != 0U)
        hdmi_tx_set_audio_rate(iec958_fs_code);
#endif
#if MS_SPDIF_CAPABLE
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
    audio_spdif_i2s_apply(iec958_fs_code);
#else
    if (cfg_live.spdif_out_mode != 0U)
        audio_spdif_i2s_apply(iec958_fs_code);
#endif
#endif
    return 1U;
}

void audio_watchdog_reset(void)
{
    locked_audio_fs_100hz = 0U;
    aupll_unlock_cnt = 0U;
}

void audio_watchdog_poll(void)
{
    if ((XBYTE[REG_AUPLL_LOCK] & 0x03U) != 0x03U) {
        aupll_unlock_cnt++;
        if (aupll_unlock_cnt >= AUPLL_UNLOCK_LIMIT) {
            XBYTE[REG_RX_SYS_F063] &= (uint8_t)~0x10U;
            delay_units(10U);
            XBYTE[REG_RX_SYS_F063] |= 0x10U;
            aupll_unlock_cnt = 0U;
        }
    } else {
        aupll_unlock_cnt = 0U;
    }
}
