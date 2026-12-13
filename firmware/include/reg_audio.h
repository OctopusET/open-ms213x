/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef REG_AUDIO_H
#define REG_AUDIO_H

#include "config.h"

/* Audio serial port (0xD090..0xD0AC) and UAC mute mirror (0xD09D) */
#define REG_ASP_CTRL            0xD090U
#define REG_ASP_MCLK_BY_800     0xD091U
#define REG_ASP_MCLK_RATIO      0xD093U
#define REG_ASP_D095            0xD095U
#define REG_ASP_FORMAT          0xD096U
#define REG_ASP_D09B            0xD09BU
#define REG_ASP_D09C            0xD09CU
#define REG_UAC_MUTE            0xD09DU
#define REG_ASP_D0A7            0xD0A7U
#define REG_ASP_D0A8            0xD0A8U
#define REG_ASP_D0A9            0xD0A9U
#define REG_ASP_D0AA            0xD0AAU
#define REG_ASP_D0AB            0xD0ABU
#define REG_ASP_D0AC            0xD0ACU

#if MS_IS_S_SERIES
/* S-series audio ASRC and 6ch mixer (0xD280..0xD2A7) */
#define REG_ASRC_0_CTL          0xD280U
#define REG_ASRC_1_CTL          0xD281U
#define REG_ASRC_2_CTL          0xD282U
#define REG_AUD_MIX_D284        0xD284U
#define REG_AUD_MIX_D285        0xD285U
#define REG_AUD_MIX_D286        0xD286U
#define REG_AUD_MIX_D287        0xD287U
#define REG_AUD_MIX_D288        0xD288U
#define REG_AUD_MIX_D289        0xD289U
#define REG_AUD_MIX_D28D        0xD28DU
#define REG_AUD_MIX_D28E        0xD28EU
#define REG_AUD_MIX_D292        0xD292U
#define REG_AUD_CH_EN_D2A2      0xD2A2U
#define REG_AUD_CH_EN_D2A4      0xD2A4U
#define REG_AUD_CH_EN_D2A6      0xD2A6U
#endif

/* Audio clock, mixer, and rate shadow registers */
#define REG_AUD_PLL_F00A        0xF00AU
#define REG_AUD_RATE_F025       0xF025U
#define REG_AUD_TRIPLE_0        0xF084U
#define REG_AUD_TRIPLE_1        0xF085U
#define REG_AUD_TRIPLE_2        0xF086U
#define REG_AUD_GATE_F098       0xF098U
#define REG_AUD_MIX1            0xF0A0U
#define REG_AUD_MIX2            0xF0A2U
#define REG_AUD_MIX3            0xF0A4U
#define REG_AUD_MIX_SRC         0xF0A6U
#define REG_AUD_CTRL            0xF0B0U
#define REG_AUD_CLK_F0B1        0xF0B1U
#define REG_AUD_CLK_F0B2        0xF0B2U
#define REG_AUD_CLK_F0B3        0xF0B3U
#define REG_AUD_CLK_F0B4        0xF0B4U
#define REG_AUD_CLK_F0B5        0xF0B5U
#define REG_AUD_CLK_F0B6        0xF0B6U
#define REG_AUD_CLK_F0B8        0xF0B8U
#define REG_AUD_CLK_F0B9        0xF0B9U
#define REG_AUD_CLK_F0BA        0xF0BAU
#define REG_AUD_CLK_F0BB        0xF0BBU

#define REG_AUD_RATE_STS        0xF841U
#define REG_AUD_RATE_HZ         0xF842U
#define REG_AUD_RATE2_HZ        0xF845U

/* Audio PLL / divider block (0xFC00..0xFC3B) */
#define REG_AUPLL_FC00          0xFC00U
#define REG_AUPLL_FC01          0xFC01U
#define REG_AUPLL_FC03          0xFC03U
#define REG_AUPLL_FC05          0xFC05U
#define REG_AUPLL_FC07          0xFC07U
#define REG_AUPLL_FC08          0xFC08U
#define REG_AUPLL_FC0F          0xFC0FU
#define REG_AUPLL_FC10          0xFC10U
#define REG_AUPLL_LOCK          0xFC16U
#define REG_AUPLL_CFG_COEF      0xFC21U
#define REG_AUPLL_UPD_TIMER_L   0xFC22U
#define REG_AUPLL_UPD_TIMER_M   0xFC23U
#define REG_AUPLL_F0_LATCH      0xFC3BU

#endif /* REG_AUDIO_H */
