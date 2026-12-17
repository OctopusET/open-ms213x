/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_ops.h"

void reg_apply_seq(const __code struct reg8_op *seq, uint8_t count) MS_NONBANKED
{
    const __code uint8_t *p = (const __code uint8_t *)seq;
    volatile __xdata uint8_t *reg;
    uint8_t lo;
    uint8_t hi;
    uint8_t mask;
    uint8_t val;

    while (count-- != 0U) {
        lo = *p++;
        hi = *p++;
        mask = *p++;
        val = *p++;
        reg = (volatile __xdata uint8_t *)(((uint16_t)hi << 8) | lo);
        if (mask == 0xFFU)
            *reg = val;
        else
            *reg = (uint8_t)((*reg & (uint8_t)~mask) | val);
    }
}

void reg_write_le16(uint16_t addr, uint16_t val) MS_NONBANKED
{
    volatile __xdata uint8_t *p = &XBYTE[addr];

    *p++ = (uint8_t)val;
    *p   = (uint8_t)(val >> 8);
}

void reg_write_le24(uint16_t addr, uint32_t val) MS_NONBANKED
{
    volatile __xdata uint8_t *p = &XBYTE[addr];

    *p++ = (uint8_t)val;
    *p++ = (uint8_t)(val >> 8);
    *p   = (uint8_t)(val >> 16);
}

void xzero(volatile __xdata uint8_t *dst, uint8_t n) MS_NONBANKED
{
    while (n-- != 0U)
        *dst++ = 0U;
}

void xcopy(volatile __xdata uint8_t *dst, const __xdata uint8_t *src, uint8_t n) MS_NONBANKED
{
    while (n-- != 0U)
        *dst++ = *src++;
}

void xcopy_code(volatile __xdata uint8_t *dst, const __code uint8_t *src, uint8_t n) MS_NONBANKED
{
    while (n-- != 0U)
        *dst++ = *src++;
}
