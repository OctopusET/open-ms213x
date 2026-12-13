/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_audio.h"
#include "board.h"
#include "config.h"
#include "uac.h"
#include "audio.h"
#include "audio_internal.h"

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

volatile __xdata uint8_t codec_i2c_busy;
__xdata uint8_t mic_plugged;
static __xdata uint8_t mic_low_cnt;
static __xdata uint8_t codec_inited;
static __xdata uint8_t codec_retry_ticks;
static __xdata uint8_t codec_retry_left;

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

void audio_s_in_route(uint8_t sel) MS_SAMEBANK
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

void audio_codec_hw_init(void) MS_SAMEBANK
{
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
