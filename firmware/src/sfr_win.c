/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "dwc3.h"

/* Window A/B SFR address latches are global state; bracket all accesses with EA=0
 * and always access D0..D3 in ascending order for silicon and emulator parity. */

uint32_t dwc3_read32(uint16_t addr) MS_NONBANKED
{
    uint8_t saved_ea = EA;
    uint8_t d0, d1, d2, d3;

    EA = 0;
    REGA_ADDR_L = (uint8_t)addr;
    REGA_ADDR_H = (uint8_t)(addr >> 8);
    d0 = REGA_D0;
    d1 = REGA_D1;
    d2 = REGA_D2;
    d3 = REGA_D3;
    if (saved_ea)
        EA = 1;

    return (uint32_t)d0
        | ((uint32_t)d1 << 8)
        | ((uint32_t)d2 << 16)
        | ((uint32_t)d3 << 24);
}

void dwc3_write32(uint16_t addr, uint32_t val) MS_NONBANKED
{
    uint8_t saved_ea = EA;

    EA = 0;
    REGA_ADDR_L = (uint8_t)addr;
    REGA_ADDR_H = (uint8_t)(addr >> 8);
    REGA_D0 = (uint8_t)val;
    REGA_D1 = (uint8_t)(val >> 8);
    REGA_D2 = (uint8_t)(val >> 16);
    REGA_D3 = (uint8_t)(val >> 24);
    if (saved_ea)
        EA = 1;
}

uint32_t dma_read32(uint16_t dma_addr) MS_NONBANKED
{
    uint8_t saved_ea = EA;
    uint8_t d0, d1, d2, d3;

    EA = 0;
    REGB_ADDR_L = (uint8_t)dma_addr;
    REGB_ADDR_H = (uint8_t)(dma_addr >> 8);
    d0 = REGB_D0;
    d1 = REGB_D1;
    d2 = REGB_D2;
    d3 = REGB_D3;
    if (saved_ea)
        EA = 1;

    return (uint32_t)d0
        | ((uint32_t)d1 << 8)
        | ((uint32_t)d2 << 16)
        | ((uint32_t)d3 << 24);
}

void dma_write32(uint16_t dma_addr, uint32_t val) MS_NONBANKED
{
    uint8_t saved_ea = EA;

    EA = 0;
    REGB_ADDR_L = (uint8_t)dma_addr;
    REGB_ADDR_H = (uint8_t)(dma_addr >> 8);
    REGB_D0 = (uint8_t)val;
    REGB_D1 = (uint8_t)(val >> 8);
    REGB_D2 = (uint8_t)(val >> 16);
    REGB_D3 = (uint8_t)(val >> 24);
    if (saved_ea)
        EA = 1;
}

void dma_write_trb(uint16_t trb_dma, uint32_t bpl, uint32_t size, uint32_t ctrl) MS_NONBANKED
{
    __bit saved_ea = EA;

    EA = 0;
    REGB_ADDR_L = (uint8_t)trb_dma;
    REGB_ADDR_H = (uint8_t)(trb_dma >> 8);
    REGB_D0 = (uint8_t)bpl;
    REGB_D1 = (uint8_t)(bpl >> 8);
    REGB_D2 = (uint8_t)(bpl >> 16);
    REGB_D3 = (uint8_t)(bpl >> 24);
    REGB_D0 = 0U;
    REGB_D1 = 0U;
    REGB_D2 = 0U;
    REGB_D3 = 0U;
    REGB_D0 = (uint8_t)size;
    REGB_D1 = (uint8_t)(size >> 8);
    REGB_D2 = (uint8_t)(size >> 16);
    REGB_D3 = (uint8_t)(size >> 24);
    REGB_D0 = (uint8_t)ctrl;
    REGB_D1 = (uint8_t)(ctrl >> 8);
    REGB_D2 = (uint8_t)(ctrl >> 16);
    REGB_D3 = (uint8_t)(ctrl >> 24);
    EA = saved_ea;
}

void dma_write_xdata(uint16_t dma_addr, const __xdata uint8_t *src, uint16_t len) MS_NONBANKED
{
    __bit saved_ea = EA;
    uint16_t i;

    EA = 0;
    REGB_ADDR_L = (uint8_t)dma_addr;
    REGB_ADDR_H = (uint8_t)(dma_addr >> 8);
    for (i = 0U; i < len; i += 4U) {
        REGB_D0 = src[i];
        REGB_D1 = (i + 1U < len) ? src[i + 1U] : 0U;
        REGB_D2 = (i + 2U < len) ? src[i + 2U] : 0U;
        REGB_D3 = (i + 3U < len) ? src[i + 3U] : 0U;
    }
    EA = saved_ea;
}

void dma_write_code(uint16_t dma_addr, const __code uint8_t *src, uint16_t len) MS_NONBANKED
{
    __bit saved_ea = EA;
    uint16_t i;

    EA = 0;
    REGB_ADDR_L = (uint8_t)dma_addr;
    REGB_ADDR_H = (uint8_t)(dma_addr >> 8);
    for (i = 0U; i < len; i += 4U) {
        REGB_D0 = src[i];
        REGB_D1 = (i + 1U < len) ? src[i + 1U] : 0U;
        REGB_D2 = (i + 2U < len) ? src[i + 2U] : 0U;
        REGB_D3 = (i + 3U < len) ? src[i + 3U] : 0U;
    }
    EA = saved_ea;
}

void dma_read_xdata(uint16_t dma_addr, __xdata uint8_t *dst, uint16_t len) MS_NONBANKED
{
    __bit saved_ea = EA;
    uint16_t i;
    uint8_t d0, d1, d2, d3;

    EA = 0;
    REGB_ADDR_L = (uint8_t)dma_addr;
    REGB_ADDR_H = (uint8_t)(dma_addr >> 8);
    for (i = 0U; i < len; i += 4U) {
        d0 = REGB_D0;
        d1 = REGB_D1;
        d2 = REGB_D2;
        d3 = REGB_D3;
        dst[i] = d0;
        if (i + 1U < len)
            dst[i + 1U] = d1;
        if (i + 2U < len)
            dst[i + 2U] = d2;
        if (i + 3U < len)
            dst[i + 3U] = d3;
    }
    EA = saved_ea;
}
