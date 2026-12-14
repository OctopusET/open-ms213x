/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "dwc3.h"

/* Window A/B SFR address latches are global state; bracket all accesses with EA=0
 * and always access D0..D3 in ascending order for silicon and emulator parity. */

union u32_bytes {
    uint32_t v;
    uint8_t  b[4];
};

uint32_t dwc3_read32(uint16_t addr) MS_NONBANKED
{
    uint8_t saved_ea = EA;
    union u32_bytes u;

    EA = 0;
    REGA_ADDR_L = (uint8_t)addr;
    REGA_ADDR_H = (uint8_t)(addr >> 8);
    u.b[0] = REGA_D0;
    u.b[1] = REGA_D1;
    u.b[2] = REGA_D2;
    u.b[3] = REGA_D3;
    if (saved_ea)
        EA = 1;

    return u.v;
}

/* Read DWC3_DSTS.SOFFN (bits [16:3], 14-bit 125 us microframe counter). */
uint16_t dwc3_soffn(void) MS_NONBANKED
{
    return (uint16_t)(dwc3_read32(DWC3_DSTS) >> 3) & 0x3FFFU;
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
    union u32_bytes u;

    EA = 0;
    REGB_ADDR_L = (uint8_t)dma_addr;
    REGB_ADDR_H = (uint8_t)(dma_addr >> 8);
    u.b[0] = REGB_D0;
    u.b[1] = REGB_D1;
    u.b[2] = REGB_D2;
    u.b[3] = REGB_D3;
    if (saved_ea)
        EA = 1;

    return u.v;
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

#if MS_IS_S_SERIES && MS_DEMO_HOOKS && (MS_DEMO_SDRAM_WIN || MS_DEMO_PLL_BOOST)
#include "reg_sys.h"
#include "video.h"

/*
 * 144 MHz-safe paged SDRAM window primitives (HOME, --nooverlay, MS_NONBANKED).
 * Silicon laws enforced on every 32-bit word:
 *   - ZERO XRAM accesses while REG_WIN_PAGE_HI (0xF058)[7] == 1 (stage in IDATA)
 *   - Per-word EA=0 + SFR_8E=2 (CKCON=2) bracket (< 0.3 us EA=0)
 *   - Close 0xF058 = 0x00 after every 32-bit word (always before 0xF057 / page bump)
 *   - Double-prime @+0 (P1=16, P2=10) on reads
 */
static __idata uint8_t  demo_sd_buf[16];
static __idata uint8_t  demo_sd_pg_lo;
static __idata uint8_t  demo_sd_pg_hi;
static __xdata uint16_t demo_sd_src;
static __xdata uint16_t demo_sd_dst;
static __xdata uint8_t  demo_sd_cnt;

static void demo_sd_read1_asm(void) __naked MS_NONBANKED
{
    __asm
        push    ar0
        push    ar1
        push    ar4
        push    ar5
        push    ar6

        mov     dptr, #_demo_sd_dst
        movx    a, @dptr
        mov     r4, a
        inc     dptr
        movx    a, @dptr
        mov     r5, a

        mov     c, _EA
        clr     _EA
        push    0x8E
        mov     0x8E, #2
        mov     r1, #_demo_sd_pg_lo
        mov     a, @r1
        mov     dptr, #0xF057
        movx    @dptr, a
        mov     r1, #_demo_sd_pg_hi
        mov     a, @r1
        mov     dptr, #0xF058
        movx    @dptr, a

        mov     dpl, r4
        mov     dph, r5
        movx    a, @dptr
        mov     r6, #16
    00011$:
        djnz    r6, 00011$
        movx    a, @dptr
        mov     r6, #10
    00012$:
        djnz    r6, 00012$

        mov     r0, #_demo_sd_buf
        movx    a, @dptr
        inc     dptr
        mov     @r0, a
        inc     r0
        movx    a, @dptr
        inc     dptr
        mov     @r0, a
        inc     r0
        movx    a, @dptr
        inc     dptr
        mov     @r0, a
        inc     r0
        movx    a, @dptr
        mov     @r0, a

        mov     dptr, #0xF058
        clr     a
        movx    @dptr, a
        pop     0x8E
        mov     _EA, c

        pop     ar6
        pop     ar5
        pop     ar4
        pop     ar1
        pop     ar0
        ret
    __endasm;
}

static void demo_sd_blit16_asm(void) __naked MS_NONBANKED
{
    __asm
        push    ar0
        push    ar1
        push    ar2
        push    ar3
        push    ar4
        push    ar5
        push    ar6
        push    ar7

        mov     dptr, #_demo_sd_src
        movx    a, @dptr
        mov     r2, a
        inc     dptr
        movx    a, @dptr
        mov     r3, a
        mov     dptr, #_demo_sd_dst
        movx    a, @dptr
        mov     r4, a
        inc     dptr
        movx    a, @dptr
        mov     r5, a
        mov     dptr, #_demo_sd_cnt
        movx    a, @dptr
        mov     r6, a

    00021$:
        mov     dpl, r2
        mov     dph, r3
        mov     r0, #_demo_sd_buf
        mov     r7, #16
    00022$:
        movx    a, @dptr
        inc     dptr
        mov     @r0, a
        inc     r0
        djnz    r7, 00022$
        mov     r2, dpl
        mov     r3, dph

        mov     r0, #_demo_sd_buf
        mov     r7, #4
    00023$:
        mov     c, _EA
        clr     _EA
        push    0x8E
        mov     0x8E, #2
        mov     r1, #_demo_sd_pg_lo
        mov     a, @r1
        mov     dptr, #0xF057
        movx    @dptr, a
        mov     r1, #_demo_sd_pg_hi
        mov     a, @r1
        mov     dptr, #0xF058
        movx    @dptr, a

        mov     dpl, r4
        mov     dph, r5
        mov     a, @r0
        inc     r0
        movx    @dptr, a
        inc     dptr
        mov     a, @r0
        inc     r0
        movx    @dptr, a
        inc     dptr
        mov     a, @r0
        inc     r0
        movx    @dptr, a
        inc     dptr
        mov     a, @r0
        inc     r0
        movx    @dptr, a
        inc     dptr
        mov     r4, dpl
        mov     r5, dph

        mov     dptr, #0xF058
        clr     a
        movx    @dptr, a
        pop     0x8E
        mov     _EA, c

        mov     a, r5
        cjne    a, #0x90, 00024$
        mov     r5, #0x80
        mov     r1, #_demo_sd_pg_lo
        mov     a, @r1
        inc     a
        mov     @r1, a
        jnz     00024$
        mov     r1, #_demo_sd_pg_hi
        mov     a, @r1
        inc     a
        mov     @r1, a
    00024$:
        djnz    r7, 00023$
        djnz    r6, 00021$

        pop     ar7
        pop     ar6
        pop     ar5
        pop     ar4
        pop     ar3
        pop     ar2
        pop     ar1
        pop     ar0
        ret
    __endasm;
}

static void demo_sd_fill_asm(void) __naked MS_NONBANKED
{
    __asm
        push    ar0
        push    ar1
        push    ar4
        push    ar5
        push    ar6

        mov     dptr, #_demo_sd_dst
        movx    a, @dptr
        mov     r4, a
        inc     dptr
        movx    a, @dptr
        mov     r5, a
        mov     dptr, #_demo_sd_cnt
        movx    a, @dptr
        mov     r6, a

    00031$:
        mov     r0, #_demo_sd_buf
        mov     c, _EA
        clr     _EA
        push    0x8E
        mov     0x8E, #2
        mov     r1, #_demo_sd_pg_lo
        mov     a, @r1
        mov     dptr, #0xF057
        movx    @dptr, a
        mov     r1, #_demo_sd_pg_hi
        mov     a, @r1
        mov     dptr, #0xF058
        movx    @dptr, a

        mov     dpl, r4
        mov     dph, r5
        mov     a, @r0
        inc     r0
        movx    @dptr, a
        inc     dptr
        mov     a, @r0
        inc     r0
        movx    @dptr, a
        inc     dptr
        mov     a, @r0
        inc     r0
        movx    @dptr, a
        inc     dptr
        mov     a, @r0
        movx    @dptr, a
        inc     dptr
        mov     r4, dpl
        mov     r5, dph

        mov     dptr, #0xF058
        clr     a
        movx    @dptr, a
        pop     0x8E
        mov     _EA, c

        mov     a, r5
        cjne    a, #0x90, 00032$
        mov     r5, #0x80
        mov     r1, #_demo_sd_pg_lo
        mov     a, @r1
        inc     a
        mov     @r1, a
        jnz     00032$
        mov     r1, #_demo_sd_pg_hi
        mov     a, @r1
        inc     a
        mov     @r1, a
    00032$:
        djnz    r6, 00031$

        mov     dptr, #_demo_sd_dst
        mov     a, r4
        movx    @dptr, a
        inc     dptr
        mov     a, r5
        movx    @dptr, a

        pop     ar6
        pop     ar5
        pop     ar4
        pop     ar1
        pop     ar0
        ret
    __endasm;
}

void demo_sdram_write_word(uint16_t page, uint16_t byte_ofs, uint32_t word) MS_NONBANKED
{
    demo_sd_buf[0] = (uint8_t)word;
    demo_sd_buf[1] = (uint8_t)(word >> 8);
    demo_sd_buf[2] = (uint8_t)(word >> 16);
    demo_sd_buf[3] = (uint8_t)(word >> 24);
    demo_sd_pg_lo = (uint8_t)page;
    demo_sd_pg_hi = (uint8_t)(0x80U | ((uint8_t)(page >> 8) & 0x07U));
    demo_sd_dst = (uint16_t)(XRAM_SDRAM_WIN_BASE + (byte_ofs & 0x0FFCU));
    demo_sd_cnt = 1U;
    demo_sd_fill_asm();
}

uint32_t demo_sdram_read_word(uint16_t page, uint16_t byte_ofs) MS_NONBANKED
{
    demo_sd_pg_lo = (uint8_t)page;
    demo_sd_pg_hi = (uint8_t)(0x80U | ((uint8_t)(page >> 8) & 0x07U));
    demo_sd_dst = (uint16_t)(XRAM_SDRAM_WIN_BASE + (byte_ofs & 0x0FFCU));
    demo_sd_read1_asm();
    return (uint32_t)demo_sd_buf[0]
        | ((uint32_t)demo_sd_buf[1] << 8)
        | ((uint32_t)demo_sd_buf[2] << 16)
        | ((uint32_t)demo_sd_buf[3] << 24);
}

void demo_sdram_blit_16b(uint16_t page, uint16_t byte_ofs,
                         const __xdata uint8_t *src, uint8_t chunks_16b) MS_NONBANKED
{
    if (chunks_16b == 0U)
        return;
    demo_sd_pg_lo = (uint8_t)page;
    demo_sd_pg_hi = (uint8_t)(0x80U | ((uint8_t)(page >> 8) & 0x07U));
    demo_sd_dst = (uint16_t)(XRAM_SDRAM_WIN_BASE + (byte_ofs & 0x0FFCU));
    demo_sd_src = (uint16_t)src;
    demo_sd_cnt = chunks_16b;
    demo_sd_blit16_asm();
}

void demo_sdram_fill_words(uint16_t page, uint16_t byte_ofs,
                           uint32_t word, uint16_t n_words) MS_NONBANKED
{
    if (n_words == 0U)
        return;
    demo_sd_buf[0] = (uint8_t)word;
    demo_sd_buf[1] = (uint8_t)(word >> 8);
    demo_sd_buf[2] = (uint8_t)(word >> 16);
    demo_sd_buf[3] = (uint8_t)(word >> 24);
    demo_sd_pg_lo = (uint8_t)page;
    demo_sd_pg_hi = (uint8_t)(0x80U | ((uint8_t)(page >> 8) & 0x07U));
    demo_sd_dst = (uint16_t)(XRAM_SDRAM_WIN_BASE + (byte_ofs & 0x0FFCU));
    while (n_words > 0U) {
        uint8_t step = (n_words > 255U) ? 255U : (uint8_t)n_words;
        demo_sd_cnt = step;
        demo_sd_fill_asm();
        n_words -= (uint16_t)step;
    }
}
#endif
