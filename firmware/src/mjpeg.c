/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "config.h"
#include "cfg.h"
#include "mjpeg.h"

/* ITU-T T.81 Annex K tables K.1 (luma) and K.2 (chroma), IJG quality scaling. */
#define QS(q)      ((q) < 50 ? (5000 / (q)) : (200 - 2 * (q)))
#define QV(v, q)   (((v) * QS(q) + 50) / 100)
#define Q(v, q)    ((uint8_t)(QV(v, q) < 1 ? 1 : (QV(v, q) > 255 ? 255 : QV(v, q))))

#if MS_MJPEG_QTAB_ZIGZAG
/* Zigzag layout (MS2130/MS2131/MS2131S): { luma[64], 0x01, chroma[0..62] }. */
#define LUMA(q) \
    Q(16,q), Q(11,q), Q(12,q), Q(14,q), Q(12,q), Q(10,q), Q(16,q), Q(14,q), \
    Q(13,q), Q(14,q), Q(18,q), Q(17,q), Q(16,q), Q(19,q), Q(24,q), Q(40,q), \
    Q(26,q), Q(24,q), Q(22,q), Q(22,q), Q(24,q), Q(49,q), Q(35,q), Q(37,q), \
    Q(29,q), Q(40,q), Q(58,q), Q(51,q), Q(61,q), Q(60,q), Q(57,q), Q(51,q), \
    Q(56,q), Q(55,q), Q(64,q), Q(72,q), Q(92,q), Q(78,q), Q(64,q), Q(68,q), \
    Q(87,q), Q(69,q), Q(55,q), Q(56,q), Q(80,q), Q(109,q), Q(81,q), Q(87,q), \
    Q(95,q), Q(98,q), Q(103,q), Q(104,q), Q(103,q), Q(62,q), Q(77,q), Q(113,q), \
    Q(121,q), Q(112,q), Q(100,q), Q(120,q), Q(92,q), Q(101,q), Q(103,q), Q(99,q)

#define CHROMA63(q) \
    Q(17,q), Q(18,q), Q(18,q), Q(24,q), Q(21,q), Q(24,q), Q(47,q), Q(26,q), \
    Q(26,q), Q(47,q), Q(99,q), Q(66,q), Q(56,q), Q(66,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q)

#define QROW(q) { LUMA(q), 0x01U, CHROMA63(q) }

const __code uint8_t mjpeg_qtab[MJPEG_QTAB_ROWS][MJPEG_QTAB_LEN] = {
    QROW(75), QROW(55), QROW(35), QROW(25)
};
#else
/* Raster 64+64 layout (MS2130S silicon, NO 0x01 separator byte). */
#define LUMA_ROW0 \
     8U,  5U,  5U,  6U,  5U,  6U,  7U,  7U, \
     7U,  7U,  7U,  7U,  9U,  8U,  9U,  9U, \
     9U,  9U,  9U,  9U,  9U,  9U,  9U,  9U, \
     9U, 10U, 10U, 10U, 11U, 11U, 11U, 10U, \
    10U, 10U,  9U,  9U, 10U, 10U, 11U, 11U, \
    11U, 11U, 12U, 13U, 12U, 12U, 12U, 11U, \
    12U, 13U, 13U, 13U, 13U, 13U, 16U, 16U, \
    16U, 16U, 19U, 19U, 20U, 24U, 24U, 29U

#define LUMA_RASTER(q) \
    Q(16,q), Q(11,q), Q(10,q), Q(16,q), Q(24,q), Q(40,q), Q(51,q), Q(61,q), \
    Q(12,q), Q(12,q), Q(14,q), Q(19,q), Q(26,q), Q(58,q), Q(60,q), Q(55,q), \
    Q(14,q), Q(13,q), Q(16,q), Q(24,q), Q(40,q), Q(57,q), Q(69,q), Q(56,q), \
    Q(14,q), Q(17,q), Q(22,q), Q(29,q), Q(51,q), Q(87,q), Q(80,q), Q(62,q), \
    Q(18,q), Q(22,q), Q(37,q), Q(56,q), Q(68,q), Q(109,q), Q(103,q), Q(77,q), \
    Q(24,q), Q(35,q), Q(55,q), Q(64,q), Q(81,q), Q(104,q), Q(113,q), Q(92,q), \
    Q(49,q), Q(64,q), Q(78,q), Q(87,q), Q(103,q), Q(121,q), Q(120,q), Q(101,q), \
    Q(72,q), Q(92,q), Q(95,q), Q(98,q), Q(112,q), Q(100,q), Q(103,q), Q(99,q)

#define CHROMA_RASTER(q) \
    Q(17,q), Q(18,q), Q(24,q), Q(47,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(18,q), Q(21,q), Q(26,q), Q(66,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(24,q), Q(26,q), Q(56,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(47,q), Q(66,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), \
    Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q), Q(99,q)

#define QROW(q) { LUMA_RASTER(q), CHROMA_RASTER(q) }

const __code uint8_t mjpeg_qtab[MJPEG_QTAB_ROWS][MJPEG_QTAB_LEN] = {
    { LUMA_ROW0, CHROMA_RASTER(80) },
    QROW(80),
    QROW(65),
    QROW(50)
};
#endif

__xdata uint8_t mjpeg_qtab_row;
volatile __xdata uint8_t mjpeg_enabled;

void mjpeg_qtab_load(uint8_t row)
{
    const __code uint8_t *src;
    uint8_t i;

    if (row >= MJPEG_QTAB_ROWS)
        row = 0U;
    src = mjpeg_qtab[row];
    XBYTE[REG_MJPEG_QTAB_INDEX] = 0x00U;
    for (i = 0U; i < MJPEG_QTAB_LEN; i++)
        XBYTE[REG_MJPEG_QTAB_DATA] = src[i];
    mjpeg_qtab_row = row;
}

void mjpeg_init(void)
{
    uint8_t row = (cfg_live.mjpeg_q_default >= 1U
                   && cfg_live.mjpeg_q_default <= MJPEG_QTAB_ROWS)
                ? (uint8_t)(cfg_live.mjpeg_q_default - 1U)
                : 0U;

    mjpeg_qtab_row = 0xFFU;
    mjpeg_enabled = 0U;
    mjpeg_qtab_load(row);
}

void mjpeg_encoder_disable(void)
{
    uint8_t was_en;
    uint8_t saved_ea = EA ? 1U : 0U;

    EA = 0;
    was_en = mjpeg_enabled;
    mjpeg_enabled = 0U;
    if (saved_ea != 0U)
        EA = 1;
    if (was_en == 0U)
        return;
    XBYTE[REG_MJPEG_HEAD]      = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 1U] = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 2U] = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 3U] = 0x00U;
    XBYTE[REG_MJPEG_CTRL]      = 0x00U;
}

void mjpeg_encoder_setup(uint16_t w, uint16_t h, uint8_t qrow)
{
#if MS_IS_S_SERIES
    uint16_t cols;
    uint16_t rows;
    uint16_t base_cols;
    uint16_t blk_base;
    uint16_t blk_plus1;
    uint16_t last_mcu;
    uint16_t sbase;
    uint8_t rem;
    uint8_t s;
#else
    uint16_t mcu_last;
#endif

    if (w < 16U || h < 8U)
        return;

    if (cfg_live.mjpeg_q_default >= 1U && cfg_live.mjpeg_q_default <= MJPEG_QTAB_ROWS)
        qrow = (uint8_t)(cfg_live.mjpeg_q_default - 1U);
    if (qrow >= MJPEG_QTAB_ROWS)
        qrow = 0U;

    /* 1. Reset pulse (8 NOP hold) and enable (S bits [7:6] = 00 -> 8 slices). */
    XBYTE[REG_MJPEG_CTRL] = 0x02U;
    NOP(); NOP(); NOP(); NOP();
    NOP(); NOP(); NOP(); NOP();
    XBYTE[REG_MJPEG_CTRL] = 0x00U;
    XBYTE[REG_MJPEG_CTRL] = 0x01U;

    /* 2. Disarm encoder head. */
    XBYTE[REG_MJPEG_HEAD]      = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 1U] = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 2U] = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 3U] = 0x00U;

#if MS_IS_S_SERIES
    /* 3..5. 8-slice 4:2:2 (16x8 MCU) distribution across bank 0 (0xFE04) & banks 1..7 (0xFE30..67). */
    cols      = w >> 4;
    rows      = h >> 3;
    base_cols = cols >> 3;
    rem       = (uint8_t)(cols & 7U);
    blk_base  = (base_cols > 0U) ? (uint16_t)(base_cols * rows - 1U) : 0U;
    blk_plus1 = (uint16_t)((base_cols + 1U) * rows - 1U);

    for (s = 0U; s < 8U; s++) {
        sbase = (s == 0U) ? REG_MJPEG_FRAME_HEIGHT
                          : (uint16_t)(REG_MJPEG_SLICE1_BASE + ((uint16_t)(s - 1U) << 3));
        last_mcu = (s < rem) ? blk_plus1 : blk_base;
        XBYTE[sbase]      = (uint8_t)(h >> 8);
        XBYTE[sbase + 1U] = (uint8_t)h;
        XBYTE[sbase + 2U] = 0x01U;
        XBYTE[sbase + 3U] = 0xE6U;
        XBYTE[sbase + 4U] = 0x00U;
        XBYTE[sbase + 5U] = 0x00U;
        XBYTE[sbase + 6U] = (uint8_t)(last_mcu >> 8);
        XBYTE[sbase + 7U] = (uint8_t)last_mcu;
    }

    /* 6..7. Frame width (BE16) and S CFG_B = 00 00 00 00. */
    XBYTE[REG_MJPEG_FRAME_WIDTH]      = (uint8_t)(w >> 8);
    XBYTE[REG_MJPEG_FRAME_WIDTH + 1U] = (uint8_t)w;

    XBYTE[REG_MJPEG_CFG_B]      = 0x00U;
    XBYTE[REG_MJPEG_CFG_B + 1U] = 0x00U;
    XBYTE[REG_MJPEG_CFG_B + 2U] = 0x00U;
    XBYTE[REG_MJPEG_CFG_B + 3U] = 0x00U;
#else
    /* 16x8 4:2:2 MCU count minus 1 (guard w >= 16 && h >= 8 prevents underflow). */
    mcu_last = (uint16_t)((((uint32_t)w * (uint32_t)h) >> 7) - 1UL);

    /* 3..7. Frame height (BE16), CFG_A (01 E2), MCU count-1, frame width (BE16), CFG_B. */
    XBYTE[REG_MJPEG_FRAME_HEIGHT]      = (uint8_t)(h >> 8);
    XBYTE[REG_MJPEG_FRAME_HEIGHT + 1U] = (uint8_t)h;

    XBYTE[REG_MJPEG_CFG_A]      = 0x01U;
    XBYTE[REG_MJPEG_CFG_A + 1U] = 0xE2U;
    XBYTE[REG_MJPEG_CFG_A + 2U] = 0x00U;
    XBYTE[REG_MJPEG_CFG_A + 3U] = 0x00U;

    XBYTE[REG_MJPEG_128PX_LAST]      = (uint8_t)(mcu_last >> 8);
    XBYTE[REG_MJPEG_128PX_LAST + 1U] = (uint8_t)mcu_last;

    XBYTE[REG_MJPEG_FRAME_WIDTH]      = (uint8_t)(w >> 8);
    XBYTE[REG_MJPEG_FRAME_WIDTH + 1U] = (uint8_t)w;

    XBYTE[REG_MJPEG_CFG_B]      = 0x00U;
    XBYTE[REG_MJPEG_CFG_B + 1U] = 0x01U;
    XBYTE[REG_MJPEG_CFG_B + 2U] = 0x00U;
    XBYTE[REG_MJPEG_CFG_B + 3U] = 0x00U;
#endif

    /* 8..11. Fixed 4:2:2 SOF/component blocks. */
    XBYTE[REG_MJPEG_BLK0]      = 0x21U;
    XBYTE[REG_MJPEG_BLK0 + 1U] = 0x10U;
    XBYTE[REG_MJPEG_BLK0 + 2U] = 0x00U;
    XBYTE[REG_MJPEG_BLK0 + 3U] = 0x00U;

    XBYTE[REG_MJPEG_BLK1]      = 0x11U;
    XBYTE[REG_MJPEG_BLK1 + 1U] = 0x07U;
    XBYTE[REG_MJPEG_BLK1 + 2U] = 0x00U;
    XBYTE[REG_MJPEG_BLK1 + 3U] = 0x00U;

    XBYTE[REG_MJPEG_BLK2]      = 0x11U;
    XBYTE[REG_MJPEG_BLK2 + 1U] = 0x07U;
    XBYTE[REG_MJPEG_BLK2 + 2U] = 0x00U;
    XBYTE[REG_MJPEG_BLK2 + 3U] = 0x00U;

    XBYTE[REG_MJPEG_CFG_C]      = 0x00U;
    XBYTE[REG_MJPEG_CFG_C + 1U] = 0x01U;

    /* Load Q-table unconditionally after reset pulse with encoder clocks active. */
    mjpeg_qtab_load(qrow);

    /* 12..13. Encoder mirror width/height (LE16, unlike BE16 above). */
    XBYTE[REG_MJPEG_ENC_WIDTH]      = (uint8_t)w;
    XBYTE[REG_MJPEG_ENC_WIDTH + 1U] = (uint8_t)(w >> 8);
    XBYTE[REG_MJPEG_ENC_HEIGHT]      = (uint8_t)h;
    XBYTE[REG_MJPEG_ENC_HEIGHT + 1U] = (uint8_t)(h >> 8);

    /* 14. Arm encoder head. */
    XBYTE[REG_MJPEG_HEAD]      = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 1U] = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 2U] = 0x00U;
    XBYTE[REG_MJPEG_HEAD + 3U] = 0x01U;
    mjpeg_enabled = 1U;
}
