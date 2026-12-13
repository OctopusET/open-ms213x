/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_audio.h"
#include "reg_ops.h"
#include "audio.h"
#include "audio_internal.h"

void audio_rate_publish(uint32_t rate_hz, uint32_t ref_hz)
{
    reg_write_le24(REG_AUD_RATE_HZ, rate_hz);
    reg_write_le24(REG_AUD_RATE2_HZ, ref_hz);
    if (rate_hz == ref_hz) {
        XBYTE[REG_AUD_RATE_STS] |= 0x08U;
    } else {
        XBYTE[REG_AUD_RATE_STS] = (XBYTE[REG_AUD_RATE_STS] & (uint8_t)~0x08U) | 0x01U;
    }
}

static const __code struct reg8_op aud_v2_init_seq[] = {
    REG8_SET(REG_AUD_CLK_F0B1, 0xF3U),
    REG8_W(REG_AUD_CLK_F0B2, 0x0FU),
    REG8_W(REG_AUD_CLK_F0B3, 0x00U),
    REG8_W(REG_AUD_CLK_F0B4, 0xFFU),
    REG8_W(REG_AUD_CLK_F0B5, 0x1FU),
    REG8_W(REG_AUD_CLK_F0B6, 0xDFU),
    REG8_CLR(REG_AUD_CLK_F0B1, 0x02U),
    REG8_W(REG_AUD_CTRL, 0x05U),
    REG8_W(REG_AUD_CLK_F0B8, 0x1FU),
    REG8_W(REG_AUD_MIX1, 0x09U),
    REG8_W(REG_AUD_MIX1 + 1U, 0x80U),
    REG8_W(REG_AUD_MIX2, 0x08U),
    REG8_W(REG_AUD_MIX2 + 1U, 0xFFU),
    REG8_W(REG_AUD_MIX3, 0x08U),
    REG8_W(REG_AUD_MIX3 + 1U, 0x00U),
    REG8_SET(REG_AUD_MIX_SRC, 0x01U),
    REG8_SET(REG_SYS_F00D, 0x0CU),
    REG8_SET(REG_RX_SYS_F061, 0x40U),
    REG8_SET(REG_AUD_GATE_F098, 0x11U),
    REG8_SET(REG_RX_SYS_F065, 0x10U),
    REG8_SET(REG_SYS_GATE, 0x18U),
    REG8_CLR(REG_UNIT_OFF, 0x10U),
    REG8_W(REG_AUD_TRIPLE_0, 0x40U),
    REG8_W(REG_AUD_TRIPLE_1, 0x71U),
    REG8_W(REG_AUD_TRIPLE_2, 0x02U),
};

void audio_hw_init(void) MS_SAMEBANK
{
    reg_apply_seq(aud_v2_init_seq, REG_SEQ_LEN(aud_v2_init_seq));
    audio_rate_publish(48000UL, AUDIO_RATE_REF_HZ);
}
