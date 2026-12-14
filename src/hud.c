/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "reg_audio.h"
#include "config.h"

#if MS_IS_S_SERIES && MS_ENABLE_HUD

#include "irq.h"
#include "board.h"
#include "cfg.h"
#include "dwc3.h"
#include "uvc.h"
#include "video.h"
#include "scaler.h"
#include "audio.h"
#include "hdmi_rx.h"
#include "hud.h"

#define HUD_FILL_POLL_LIMIT     250U
#define HUD_TICKS_PER_SEC       200U /* Timer 0 = 5 ms/tick */
#define HUD_LINE_CHARS          48U
#define HUD_UP_CHARS            12U

#define HUD_YUY2_STRIDE         (HUD_CANVAS_W >> 1)
#define HUD_NV12_STRIDE         (HUD_CANVAS_W >> 2)
#define HUD_NV12_UV_HI          0x0AU               /* 0x0A0000UL >> 16 */

#define HUD_PAL_BG              0U
#define HUD_PAL_BAR             1U
#define HUD_PAL_ALERT           2U
#define HUD_PAL_TEXT            3U
#define HUD_PAL_WARN            4U
#define HUD_PAL_RULE            5U

#define HUD_BANNER_Y            14U
#define HUD_BANNER_H            32U
#define HUD_RULE_Y              52U
#define HUD_RULE_H              2U

#define HUD_LINE1_Y             22U
#define HUD_LINE2_Y             64U
#define HUD_LINE3_Y             88U
#define HUD_LINE4_Y             112U
#define HUD_LINE5_Y             136U

/* BT.709 limited-range YCbCr palette {Y, Cb, Cr}. */
static const __code uint8_t hud_pal[6][3] = {
    {  28U, 134U, 124U }, /* 0: dark slate background */
    {  48U, 152U, 116U }, /* 1: slate-blue normal banner */
    {  72U, 104U, 216U }, /* 2: crimson red HDCP/AVMUTE alert banner */
    { 232U, 128U, 128U }, /* 3: crisp white text */
    { 196U,  64U, 148U }, /* 4: amber warning text */
    {  88U, 144U, 120U }  /* 5: slate divider rule */
};

/*
 * Compact 5x7 column-major ASCII bitmap font (0x20..0x5A, 295 B in BANK0_CONST).
 * Standard 5x7 dot-matrix glyph subset derived from the classic public-domain
 * / BSD-compatible 5x7 GLCD ASCII font table (column-major, LSB = top row);
 * distributed here under this file's GPL-2.0-only license.
 */
static const __code uint8_t hud_font5x7[59][5] = {
    { 0x00U, 0x00U, 0x00U, 0x00U, 0x00U }, /* 0x20 ' ' */
    { 0x00U, 0x00U, 0x5FU, 0x00U, 0x00U }, /* 0x21 '!' */
    { 0x00U, 0x07U, 0x00U, 0x07U, 0x00U }, /* 0x22 '"' */
    { 0x14U, 0x7FU, 0x14U, 0x7FU, 0x14U }, /* 0x23 '#' */
    { 0x24U, 0x2AU, 0x7FU, 0x2AU, 0x12U }, /* 0x24 '$' */
    { 0x23U, 0x13U, 0x08U, 0x64U, 0x62U }, /* 0x25 '%' */
    { 0x36U, 0x49U, 0x55U, 0x22U, 0x50U }, /* 0x26 '&' */
    { 0x00U, 0x05U, 0x03U, 0x00U, 0x00U }, /* 0x27 '\'' */
    { 0x00U, 0x1CU, 0x22U, 0x41U, 0x00U }, /* 0x28 '(' */
    { 0x00U, 0x41U, 0x22U, 0x1CU, 0x00U }, /* 0x29 ')' */
    { 0x14U, 0x08U, 0x3EU, 0x08U, 0x14U }, /* 0x2A '*' */
    { 0x08U, 0x08U, 0x3EU, 0x08U, 0x08U }, /* 0x2B '+' */
    { 0x00U, 0x50U, 0x30U, 0x00U, 0x00U }, /* 0x2C ',' */
    { 0x08U, 0x08U, 0x08U, 0x08U, 0x08U }, /* 0x2D '-' */
    { 0x00U, 0x60U, 0x60U, 0x00U, 0x00U }, /* 0x2E '.' */
    { 0x20U, 0x10U, 0x08U, 0x04U, 0x02U }, /* 0x2F '/' */
    { 0x3EU, 0x51U, 0x49U, 0x45U, 0x3EU }, /* 0x30 '0' */
    { 0x00U, 0x42U, 0x7FU, 0x40U, 0x00U }, /* 0x31 '1' */
    { 0x42U, 0x61U, 0x51U, 0x49U, 0x46U }, /* 0x32 '2' */
    { 0x21U, 0x41U, 0x45U, 0x4BU, 0x31U }, /* 0x33 '3' */
    { 0x18U, 0x14U, 0x12U, 0x7FU, 0x10U }, /* 0x34 '4' */
    { 0x27U, 0x45U, 0x45U, 0x45U, 0x39U }, /* 0x35 '5' */
    { 0x3CU, 0x4AU, 0x49U, 0x49U, 0x30U }, /* 0x36 '6' */
    { 0x01U, 0x71U, 0x09U, 0x05U, 0x03U }, /* 0x37 '7' */
    { 0x36U, 0x49U, 0x49U, 0x49U, 0x36U }, /* 0x38 '8' */
    { 0x06U, 0x49U, 0x49U, 0x29U, 0x1EU }, /* 0x39 '9' */
    { 0x00U, 0x36U, 0x36U, 0x00U, 0x00U }, /* 0x3A ':' */
    { 0x00U, 0x56U, 0x36U, 0x00U, 0x00U }, /* 0x3B ';' */
    { 0x08U, 0x14U, 0x22U, 0x41U, 0x00U }, /* 0x3C '<' */
    { 0x14U, 0x14U, 0x14U, 0x14U, 0x14U }, /* 0x3D '=' */
    { 0x00U, 0x41U, 0x22U, 0x14U, 0x08U }, /* 0x3E '>' */
    { 0x02U, 0x01U, 0x51U, 0x09U, 0x06U }, /* 0x3F '?' */
    { 0x32U, 0x49U, 0x79U, 0x41U, 0x3EU }, /* 0x40 '@' */
    { 0x7EU, 0x11U, 0x11U, 0x11U, 0x7EU }, /* 0x41 'A' */
    { 0x7FU, 0x49U, 0x49U, 0x49U, 0x36U }, /* 0x42 'B' */
    { 0x3EU, 0x41U, 0x41U, 0x41U, 0x22U }, /* 0x43 'C' */
    { 0x7FU, 0x41U, 0x41U, 0x22U, 0x1CU }, /* 0x44 'D' */
    { 0x7FU, 0x49U, 0x49U, 0x49U, 0x41U }, /* 0x45 'E' */
    { 0x7FU, 0x09U, 0x09U, 0x09U, 0x01U }, /* 0x46 'F' */
    { 0x3EU, 0x41U, 0x49U, 0x49U, 0x7AU }, /* 0x47 'G' */
    { 0x7FU, 0x08U, 0x08U, 0x08U, 0x7FU }, /* 0x48 'H' */
    { 0x00U, 0x41U, 0x7FU, 0x41U, 0x00U }, /* 0x49 'I' */
    { 0x20U, 0x40U, 0x41U, 0x3FU, 0x01U }, /* 0x4A 'J' */
    { 0x7FU, 0x08U, 0x14U, 0x22U, 0x41U }, /* 0x4B 'K' */
    { 0x7FU, 0x40U, 0x40U, 0x40U, 0x40U }, /* 0x4C 'L' */
    { 0x7FU, 0x02U, 0x0CU, 0x02U, 0x7FU }, /* 0x4D 'M' */
    { 0x7FU, 0x04U, 0x08U, 0x10U, 0x7FU }, /* 0x4E 'N' */
    { 0x3EU, 0x41U, 0x41U, 0x41U, 0x3EU }, /* 0x4F 'O' */
    { 0x7FU, 0x09U, 0x09U, 0x09U, 0x06U }, /* 0x50 'P' */
    { 0x3EU, 0x41U, 0x51U, 0x21U, 0x5EU }, /* 0x51 'Q' */
    { 0x7FU, 0x09U, 0x19U, 0x29U, 0x46U }, /* 0x52 'R' */
    { 0x46U, 0x49U, 0x49U, 0x49U, 0x31U }, /* 0x53 'S' */
    { 0x01U, 0x01U, 0x7FU, 0x01U, 0x01U }, /* 0x54 'T' */
    { 0x3FU, 0x40U, 0x40U, 0x40U, 0x3FU }, /* 0x55 'U' */
    { 0x1FU, 0x20U, 0x40U, 0x20U, 0x1FU }, /* 0x56 'V' */
    { 0x3FU, 0x40U, 0x38U, 0x40U, 0x3FU }, /* 0x57 'W' */
    { 0x63U, 0x14U, 0x08U, 0x14U, 0x63U }, /* 0x58 'X' */
    { 0x07U, 0x08U, 0x70U, 0x08U, 0x07U }, /* 0x59 'Y' */
    { 0x61U, 0x51U, 0x49U, 0x45U, 0x43U }  /* 0x5A 'Z' */
};

__xdata uint8_t hud_active;
__xdata uint8_t hud_drawn;

static __xdata uint8_t  hud_last_fmt;
static __xdata uint8_t  hud_last_frm;
static __xdata uint8_t  hud_last_alert;
static __xdata uint8_t  hud_last_spd;
static __xdata uint8_t  hud_last_edid;
static __xdata uint8_t  hud_last_aud;
static __xdata uint16_t hud_last_up_tick;
static __xdata uint8_t  hud_up_h;
static __xdata uint8_t  hud_up_m;
static __xdata uint8_t  hud_up_s;
static __xdata uint8_t  hud_sec_dirty;

/* Module-private XRAM scratch keeps DSEG slocs at 0 B. */
static __xdata uint8_t  hud_wb[4];
static __xdata uint8_t  hud_str[50];
static __xdata uint8_t  hud_str_len;
static __xdata uint8_t  hud_fg_y;
static __xdata uint8_t  hud_fg_cb;
static __xdata uint8_t  hud_fg_cr;
static __xdata uint8_t  hud_bg_y;
static __xdata uint8_t  hud_bg_cb;
static __xdata uint8_t  hud_bg_cr;
static __xdata uint16_t hud_waddr0;
static __xdata uint16_t hud_waddr1;
static __xdata uint16_t hud_uvaddr;
static __xdata uint16_t hud_m12;
static __xdata uint8_t  hud_row;
static __xdata uint8_t  hud_ci;
static __xdata uint8_t  hud_k;
static __xdata uint16_t hud_sx;
static __xdata uint8_t  hud_ry;

static uint8_t hud_should_show(void) MS_SAMEBANK
{
    if (nosig_mode != MS_NOSIG_COLORBAR)
        return 0U;
    return (signal_present == 0U || rx_hdcp_status != 0U) ? 1U : 0U;
}

static uint8_t hud_edid_code(void) MS_SAMEBANK
{
    if (edid_runtime_override != 0U)
        return 2U; /* LIVE */
    if (cfg_live.edid_mode != 0U)
        return 1U; /* FALLBACK */
    return 0U;     /* AUTO */
}

static void hud_sdram_fill_16(uint8_t addr_hi, uint16_t addr_lo, uint16_t count) MS_SAMEBANK
{
    uint8_t polls;

    if (count == 0U)
        return;

    XBYTE[REG_SDRAM_FILL_DATA_0] = hud_wb[0];
    XBYTE[REG_SDRAM_FILL_DATA_1] = hud_wb[1];
    XBYTE[REG_SDRAM_FILL_DATA_2] = hud_wb[2];
    XBYTE[REG_SDRAM_FILL_DATA_3] = hud_wb[3];

    XBYTE[REG_SDRAM_FILL_CNT_0]  = (uint8_t)count;
    XBYTE[REG_SDRAM_FILL_CNT_1]  = (uint8_t)(count >> 8);
    XBYTE[REG_SDRAM_FILL_CNT_2]  = 0U;

    XBYTE[REG_SDRAM_FILL_ADDR_0] = (uint8_t)addr_lo;
    XBYTE[REG_SDRAM_FILL_ADDR_1] = (uint8_t)(addr_lo >> 8);
    XBYTE[REG_SDRAM_FILL_ADDR_2] = addr_hi;

    XBYTE[REG_SDRAM_FILL_CTRL]   = 0x03U;
    for (polls = 0U; polls < HUD_FILL_POLL_LIMIT; polls++) {
        if ((XBYTE[REG_SDRAM_FILL_CTRL] & 0x02U) == 0U)
            break;
        spin2(1U);
    }
    XBYTE[REG_SDRAM_FILL_CTRL]   = 0x00U;
}

static void hud_fill_band(uint8_t y0, uint8_t h, uint8_t pal_idx) MS_SAMEBANK
{
    uint8_t py  = hud_pal[pal_idx][0];
    uint8_t pcb = hud_pal[pal_idx][1];
    uint8_t pcr = hud_pal[pal_idx][2];
    uint16_t base;
    uint16_t cnt;

    if (cur_format == UVC_FMT_NV12) {
        hud_wb[0] = py;
        hud_wb[1] = py;
        hud_wb[2] = py;
        hud_wb[3] = py;
        base = (uint16_t)y0 * HUD_NV12_STRIDE;
        cnt  = (uint16_t)h * HUD_NV12_STRIDE;
        hud_sdram_fill_16(0x00U, base, cnt);
        hud_wb[0] = pcb;
        hud_wb[1] = pcr;
        hud_wb[2] = pcb;
        hud_wb[3] = pcr;
        base = (uint16_t)(y0 >> 1) * HUD_NV12_STRIDE;
        cnt  = (uint16_t)(h >> 1) * HUD_NV12_STRIDE;
        hud_sdram_fill_16(HUD_NV12_UV_HI, base, cnt);
    } else {
        hud_wb[0] = py;
        hud_wb[1] = pcb;
        hud_wb[2] = py;
        hud_wb[3] = pcr;
        base = (uint16_t)y0 * HUD_YUY2_STRIDE;
        cnt  = (uint16_t)h * HUD_YUY2_STRIDE;
        hud_sdram_fill_16(0x00U, base, cnt);
    }
}

/* Write 1 aligned 32-bit SDRAM word via 0xF057/0xF058 window.
 * MS2131S silicon law: ZERO XRAM accesses while REG_WIN_PAGE_HI[7] == 1, and
 * EA = 0 so no ISR can touch XRAM while the SDRAM aperture is open. */
static void hud_win_write_word(uint8_t addr_hi, uint16_t addr_lo) MS_SAMEBANK
{
    uint16_t page = (uint16_t)(((uint16_t)addr_hi << 6)
                               | (uint16_t)((uint8_t)(addr_lo >> 8) >> 2));
    __data uint8_t p_lo = (uint8_t)page;
    __data uint8_t p_hi = (uint8_t)(0x80U | ((uint8_t)(page >> 8) & 0x7FU));
    __data uint8_t b0 = hud_wb[0];
    __data uint8_t b1 = hud_wb[1];
    __data uint8_t b2 = hud_wb[2];
    __data uint8_t b3 = hud_wb[3];
    __data uint8_t saved_ea;
    __xdata volatile uint8_t * __data dst =
        (__xdata volatile uint8_t *)(XRAM_SDRAM_WIN_BASE
                                     + (uint16_t)((addr_lo & 0x03FFU) << 2));

    saved_ea = EA ? 1U : 0U;
    EA = 0;
    XBYTE[REG_WIN_PAGE_LO] = p_lo;
    XBYTE[REG_WIN_PAGE_HI] = p_hi;
    dst[0] = b0;
    dst[1] = b1;
    dst[2] = b2;
    dst[3] = b3;
    XBYTE[REG_WIN_PAGE_HI] = 0x00U;
    if (saved_ea != 0U)
        EA = 1;
}

/* Return 6-bit mask for row r (0..6) of glyph ch: bit5..bit1 = 5 glyph px, bit0 = 0 space. */
static uint8_t hud_glyph_row(uint8_t ch, uint8_t r) MS_SAMEBANK
{
    uint8_t idx;
    uint8_t bit = (uint8_t)(1U << r);
    uint8_t m = 0U;
    uint8_t col;

    if (ch < 0x20U || ch > 0x5AU)
        return 0U;
    idx = (uint8_t)(ch - 0x20U);
    for (col = 0U; col < 5U; col++) {
        m <<= 1;
        if ((hud_font5x7[idx][col] & bit) != 0U)
            m |= 1U;
    }
    return (uint8_t)(m << 1);
}

static void hud_emit_pair_nv12(void) MS_SAMEBANK
{
    for (hud_k = 0U; hud_k < 3U; hud_k++) {
        uint8_t nib = (uint8_t)((hud_m12 >> 8) & 0x0FU);
        hud_m12 <<= 4;
        hud_wb[0] = (nib & 0x08U) ? hud_fg_y : hud_bg_y;
        hud_wb[1] = (nib & 0x04U) ? hud_fg_y : hud_bg_y;
        hud_wb[2] = (nib & 0x02U) ? hud_fg_y : hud_bg_y;
        hud_wb[3] = (nib & 0x01U) ? hud_fg_y : hud_bg_y;
        hud_win_write_word(0x00U, hud_waddr0);
        hud_win_write_word(0x00U, hud_waddr1);
        hud_wb[0] = (nib & 0x0CU) ? hud_fg_cb : hud_bg_cb;
        hud_wb[1] = (nib & 0x0CU) ? hud_fg_cr : hud_bg_cr;
        hud_wb[2] = (nib & 0x03U) ? hud_fg_cb : hud_bg_cb;
        hud_wb[3] = (nib & 0x03U) ? hud_fg_cr : hud_bg_cr;
        hud_win_write_word(HUD_NV12_UV_HI, hud_uvaddr);
        hud_waddr0++;
        hud_waddr1++;
        hud_uvaddr++;
    }
}

static void hud_emit_pair_yuy2(void) MS_SAMEBANK
{
    for (hud_k = 0U; hud_k < 6U; hud_k++) {
        uint8_t pair = (uint8_t)((hud_m12 >> 10) & 0x03U);
        hud_m12 <<= 2;
        hud_wb[0] = (pair & 0x02U) ? hud_fg_y : hud_bg_y;
        hud_wb[2] = (pair & 0x01U) ? hud_fg_y : hud_bg_y;
        hud_wb[1] = (pair != 0U) ? hud_fg_cb : hud_bg_cb;
        hud_wb[3] = (pair != 0U) ? hud_fg_cr : hud_bg_cr;
        hud_win_write_word(0x00U, hud_waddr0);
        hud_win_write_word(0x00U, hud_waddr1);
        hud_waddr0++;
        hud_waddr1++;
    }
}

/* Render hud_str[0..hud_str_len) at (start_x, row_y) in 1x6x14 (2x tall) pixels.
 * start_x must be 4-px aligned; row_y must be even so NV12 UV aligns 1:1 with font rows. */
static void hud_render_text(uint8_t row_y, uint16_t start_x,
                            uint8_t fg_pal, uint8_t bg_pal) MS_SAMEBANK
{
    hud_ry    = row_y;
    hud_sx    = start_x;
    hud_fg_y  = hud_pal[fg_pal][0];
    hud_fg_cb = hud_pal[fg_pal][1];
    hud_fg_cr = hud_pal[fg_pal][2];
    hud_bg_y  = hud_pal[bg_pal][0];
    hud_bg_cb = hud_pal[bg_pal][1];
    hud_bg_cr = hud_pal[bg_pal][2];

    for (hud_row = 0U; hud_row < 7U; hud_row++) {
        uint8_t y = (uint8_t)(hud_ry + (uint8_t)(hud_row << 1));

        if (cur_format == UVC_FMT_NV12) {
            hud_waddr0 = (uint16_t)(((uint16_t)y * HUD_NV12_STRIDE) + (hud_sx >> 2));
            hud_waddr1 = (uint16_t)(hud_waddr0 + HUD_NV12_STRIDE);
            hud_uvaddr = (uint16_t)(((uint16_t)(y >> 1) * HUD_NV12_STRIDE) + (hud_sx >> 2));
        } else {
            hud_waddr0 = (uint16_t)(((uint16_t)y * HUD_YUY2_STRIDE) + (hud_sx >> 1));
            hud_waddr1 = (uint16_t)(hud_waddr0 + HUD_YUY2_STRIDE);
        }

        for (hud_ci = 0U; hud_ci < hud_str_len; hud_ci += 2U) {
            uint8_t c0 = hud_str[hud_ci];
            uint8_t c1 = ((uint8_t)(hud_ci + 1U) < hud_str_len)
                       ? hud_str[hud_ci + 1U] : (uint8_t)' ';
            hud_m12 = ((uint16_t)hud_glyph_row(c0, hud_row) << 6)
                    | (uint16_t)hud_glyph_row(c1, hud_row);
            if (cur_format == UVC_FMT_NV12)
                hud_emit_pair_nv12();
            else
                hud_emit_pair_yuy2();
        }
    }
}

static void hud_str_reset(void) MS_SAMEBANK
{
    hud_str_len = 0U;
}

static void hud_str_putc(uint8_t ch) MS_SAMEBANK
{
    if (hud_str_len < HUD_LINE_CHARS)
        hud_str[hud_str_len++] = ch;
}

static void hud_str_puts_code(const __code char *s) MS_SAMEBANK
{
    while (*s != '\0' && hud_str_len < HUD_LINE_CHARS)
        hud_str[hud_str_len++] = (uint8_t)*s++;
}

static void hud_str_put_u8(uint8_t v) MS_SAMEBANK
{
    uint8_t tens;

    if (v >= 100U) {
        hud_str_putc((uint8_t)('0' + (v / 100U)));
        v = (uint8_t)(v % 100U);
        hud_str_putc((uint8_t)('0' + (v / 10U)));
        hud_str_putc((uint8_t)('0' + (v % 10U)));
        return;
    }
    tens = (uint8_t)(v / 10U);
    if (tens != 0U)
        hud_str_putc((uint8_t)('0' + tens));
    hud_str_putc((uint8_t)('0' + (v % 10U)));
}

static void hud_str_put_2d(uint8_t v) MS_SAMEBANK
{
    hud_str_putc((uint8_t)('0' + (v / 10U)));
    hud_str_putc((uint8_t)('0' + (v % 10U)));
}

static void hud_str_pad(uint8_t target_len) MS_SAMEBANK
{
    while (hud_str_len < target_len && hud_str_len < HUD_LINE_CHARS)
        hud_str[hud_str_len++] = (uint8_t)' ';
}

static void hud_draw_banner(void) MS_SAMEBANK
{
    uint8_t alert = (rx_hdcp_status != 0U) ? 1U : 0U;

    hud_last_alert = alert;
    hud_str_reset();
    if (alert != 0U) {
        hud_fill_band(HUD_BANNER_Y, HUD_BANNER_H, HUD_PAL_ALERT);
        hud_str_puts_code("HDCP / AVMUTE DETECTED - DISABLE HDCP ON SOURCE");
        hud_render_text(HUD_LINE1_Y, 16U, HUD_PAL_TEXT, HUD_PAL_ALERT);
    } else {
        hud_fill_band(HUD_BANNER_Y, HUD_BANNER_H, HUD_PAL_BAR);
        hud_str_puts_code("NO SIGNAL");
        hud_render_text(HUD_LINE1_Y, 132U, HUD_PAL_TEXT, HUD_PAL_BAR);
    }
}

static void hud_draw_line_fw(void) MS_SAMEBANK
{
    hud_str_reset();
#if MS_HAS_HDMI_TX
    hud_str_puts_code("MS2131S  FW ");
#else
    hud_str_puts_code("MS2130S  FW ");
#endif
    hud_str_put_u8(MS_FW_VER_MAJOR);
    hud_str_putc('.');
    hud_str_put_u8(MS_FW_VER_MINOR);
    hud_str_putc('.');
    hud_str_put_u8(MS_FW_VER_PATCH);
    hud_str_pad(20U);
    hud_render_text(HUD_LINE2_Y, 20U, HUD_PAL_TEXT, HUD_PAL_BG);
}

static void hud_draw_line_usb(void) MS_SAMEBANK
{
    uint8_t spd = dwc.speed;
    uint8_t fg = HUD_PAL_TEXT;

    hud_last_spd = spd;
    hud_str_reset();
    if (spd == USB_SPEED_SUPER) {
        hud_str_puts_code("USB: 5G SS");
    } else if (spd == USB_SPEED_HIGH) {
        hud_str_puts_code("USB: 480M HS (!)");
        fg = HUD_PAL_WARN;
    } else {
        hud_str_puts_code("USB: 12M FS (!)");
        fg = HUD_PAL_WARN;
    }
    hud_str_pad(18U);
    hud_render_text(HUD_LINE3_Y, 20U, fg, HUD_PAL_BG);
}

static void hud_draw_line_edid_aud(void) MS_SAMEBANK
{
    uint8_t ec = hud_edid_code();
    uint8_t fs = iec958_fs_code;

    hud_last_edid = ec;
    hud_last_aud  = fs;
    hud_str_reset();
    if (ec == 2U)
        hud_str_puts_code("EDID: LIVE      AUD: ");
    else if (ec == 1U)
        hud_str_puts_code("EDID: FALLBACK  AUD: ");
    else
        hud_str_puts_code("EDID: AUTO      AUD: ");

    switch (fs) {
    case IEC958_FS_32000:  hud_str_puts_code("32K");  break;
    case IEC958_FS_44100:  hud_str_puts_code("44K");  break;
    case IEC958_FS_88200:  hud_str_puts_code("88K");  break;
    case IEC958_FS_96000:  hud_str_puts_code("96K");  break;
    case IEC958_FS_176400: hud_str_puts_code("176K"); break;
    case IEC958_FS_192000: hud_str_puts_code("192K"); break;
    default:               hud_str_puts_code("48K");  break;
    }
    hud_str_pad(26U);
    hud_render_text(HUD_LINE4_Y, 20U, HUD_PAL_TEXT, HUD_PAL_BG);
}

static void hud_draw_line_uptime(void) MS_SAMEBANK
{
    hud_sec_dirty = 0U;
    hud_str_reset();
    hud_str_puts_code("UP: ");
    hud_str_put_2d(hud_up_h);
    hud_str_putc(':');
    hud_str_put_2d(hud_up_m);
    hud_str_putc(':');
    hud_str_put_2d(hud_up_s);
    hud_str_pad(HUD_UP_CHARS);
    hud_render_text(HUD_LINE5_Y, 20U, HUD_PAL_TEXT, HUD_PAL_BG);
}

static void hud_uptime_poll(void) MS_SAMEBANK
{
    uint16_t now_up;

    EA = 0;
    now_up = uptime_ticks;
    EA = 1;

    while ((uint16_t)(now_up - hud_last_up_tick) >= HUD_TICKS_PER_SEC) {
        hud_last_up_tick += HUD_TICKS_PER_SEC;
        hud_sec_dirty = 1U;
        hud_up_s++;
        if (hud_up_s >= 60U) {
            hud_up_s = 0U;
            hud_up_m++;
            if (hud_up_m >= 60U) {
                hud_up_m = 0U;
                hud_up_h++;
                if (hud_up_h >= 100U)
                    hud_up_h = 0U;
            }
        }
    }
}

void hud_init(void)
{
    hud_active = 0U;
    hud_drawn = 0U;
    hud_last_fmt = 0U;
    hud_last_frm = 0U;
    hud_last_alert = 0xFFU;
    hud_last_spd = 0xFFU;
    hud_last_edid = 0xFFU;
    hud_last_aud = 0xFFU;
    hud_up_h = 0U;
    hud_up_m = 0U;
    hud_up_s = 0U;
    hud_sec_dirty = 0U;
    EA = 0;
    hud_last_up_tick = uptime_ticks;
    EA = 1;
}

static void hud_activate_regs(void) MS_SAMEBANK
{
    hud_active = 1U;
    hud_drawn = 0U;
    hud_last_fmt = cur_format;
    hud_last_frm = cur_frame;
    XBYTE[REG_TST_PAT_SEL]    &= (uint8_t)~0x1FU;
    video_mute_set(1U);
    audio_mute_update();
    XBYTE[REG_AUD_CTRL]       |= 0x04U;
    XBYTE[REG_RX_F582]        |= 0x08U;
    XBYTE[REG_S_NV12_UV_FE82] |= 0x08U;
}

void hud_stream_prepare(void)
{
    if (hud_should_show() == 0U)
        return;
    hud_activate_regs();
}

void hud_on_mode_change(void)
{
    hud_drawn = 0U;
    hud_last_fmt = cur_format;
    hud_last_frm = cur_frame;
    XBYTE[REG_TST_PAT_SEL]    &= (uint8_t)~0x1FU;
    video_mute_set(1U);
    XBYTE[REG_RX_F582]        |= 0x08U;
    XBYTE[REG_S_NV12_UV_FE82] |= 0x08U;
}

void hud_exit(void)
{
    if (hud_active == 0U)
        return;
    hud_active = 0U;
    hud_drawn = 0U;
    XBYTE[REG_WIN_PAGE_HI]     = 0x00U;
    XBYTE[REG_RX_F582]        &= (uint8_t)~0x08U;
    XBYTE[REG_S_NV12_UV_FE82] &= (uint8_t)~0x08U;
    XBYTE[REG_RX_F510]        |= 0x08U;
    audio_mute_update();
}

void hud_draw_frame_now(void)
{
    if (hud_active == 0U || (XBYTE[REG_SYS_F003] & 0x40U) == 0U)
        return;
    hud_uptime_poll();
    XBYTE[REG_TST_PAT_SEL] &= (uint8_t)~0x1FU;
    video_mute_set(1U);
    hud_fill_band(0U, HUD_CANVAS_H, HUD_PAL_BG);
    hud_draw_banner();
    hud_fill_band(HUD_RULE_Y, HUD_RULE_H, HUD_PAL_RULE);
    hud_draw_line_fw();
    hud_draw_line_usb();
    hud_draw_line_edid_aud();
    hud_draw_line_uptime();
    hud_drawn = 1U;
    video_mute_set(0U);
}

void hud_task(uint16_t now_tick)
{
    uint8_t alert;
    uint8_t ec;

    (void)now_tick;
    hud_uptime_poll();

    if (hud_should_show() == 0U) {
        if (hud_active != 0U) {
            hud_exit();
            if (video_running != 0U) {
                frame_rate_apply();
                video_mute_set((signal_present == 0U || av_muted != 0U) ? 1U : 0U);
            } else if (signal_present == 0U) {
                video_mute_set(1U);
            }
        }
        return;
    }

    if (stream_live == 0U || video_running == 0U) {
        if (hud_active != 0U)
            hud_exit();
        return;
    }

    if (hud_active == 0U) {
        hud_activate_regs();
        frame_rate_apply();
        return;
    }

    if (cur_format != hud_last_fmt || cur_frame != hud_last_frm) {
        hud_last_fmt = cur_format;
        hud_last_frm = cur_frame;
        hud_drawn = 0U;
        video_mute_set(1U);
        frame_rate_apply();
        return;
    }

    if ((XBYTE[REG_SYS_F003] & 0x40U) == 0U)
        return;

    if (hud_drawn == 0U) {
        hud_draw_frame_now();
        return;
    }

    alert = (rx_hdcp_status != 0U) ? 1U : 0U;
    if (alert != hud_last_alert)
        hud_draw_banner();
    if (dwc.speed != hud_last_spd)
        hud_draw_line_usb();
    ec = hud_edid_code();
    if (ec != hud_last_edid || iec958_fs_code != hud_last_aud)
        hud_draw_line_edid_aud();
    if (hud_sec_dirty != 0U)
        hud_draw_line_uptime();
}

#endif /* MS_IS_S_SERIES && MS_ENABLE_HUD */
