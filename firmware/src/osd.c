/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "config.h"

#if MS_IS_S_SERIES && MS_ENABLE_OSD

#include "board.h"
#include "spi.h"
#include "uvc.h"
#include "video.h"
#include "scaler.h"
#include "audio.h"
#include "osd.h"

#define OSD_FILL_POLL_LIMIT      250U
#define OSD_SPI_CHUNK_BYTES      16U
#define OSD_DEBOUNCE_TICKS       4U
#define OSD_UHD_VACTIVE          2160U

#define OSD_YUY2_FILL_WORDS      0x00100000UL
#define OSD_NV12_Y_FILL_WORDS    0x000A0000UL
#define OSD_NV12_UV_FILL_WORDS   0x00040000UL

#define OSD_FILL_YUY2_BLACK      0x80008000UL
#define OSD_FILL_NV12_BLACK_Y    0x00000000UL
#define OSD_FILL_NV12_NEUTRAL_UV 0x80808080UL

#define OSD_FLASH_UNPROBED       0U
#define OSD_FLASH_PRESENT        1U
#define OSD_FLASH_BLANK          2U

/* Exact 4bpp nibble -> video-range luma: (((n << 4) | n) * 0xF3U) / 0xFFU. */
static const __code uint8_t osd_luma_lut[16] = {
    0x00U, 0x10U, 0x20U, 0x30U,
    0x40U, 0x51U, 0x61U, 0x71U,
    0x81U, 0x91U, 0xA2U, 0xB2U,
    0xC2U, 0xD2U, 0xE2U, 0xF3U
};

static const __code uint16_t osd_probe_offsets[4] = {
    0U, 2500U, 5000U, 7500U
};

__xdata uint8_t  osd_logo_active;
__xdata uint8_t  osd_nosig_ready;
__xdata uint16_t osd_row_idx;
__xdata uint16_t osd_area_w;
__xdata uint16_t osd_area_h;
__xdata uint8_t  osd_decim_x2;

static __xdata uint8_t  osd_flash_state;
static __xdata uint8_t  osd_debounce_armed;
static __xdata uint16_t osd_debounce_start;
static __xdata uint8_t  osd_last_fmt;
static __xdata uint8_t  osd_last_frm;
static __xdata uint8_t  osd_line_buf[OSD_ROW_BYTES];

/* Module-private XRAM scratch keeps DSEG sloc usage at 0 B. */
static volatile __xdata uint32_t osd_spi_addr;
static __xdata uint16_t osd_spi_rem;
static __xdata uint8_t  osd_spi_ofs;
static __xdata uint8_t  osd_spi_chunk;
static __xdata uint8_t  osd_spi_ex0;
static volatile __xdata uint32_t osd_row_px;
static volatile __xdata uint32_t osd_y_addr;
static volatile __xdata uint32_t osd_uv_addr;
static __xdata uint16_t osd_blit_x;
static __xdata uint16_t osd_blit_y;
static __xdata uint16_t osd_blit_w;
static __xdata uint8_t  osd_blit_col;
static __xdata uint8_t  osd_blit_lim;
static __xdata uint8_t  osd_blit_even;
static __xdata uint8_t  osd_wb[4];

static void osd_spi_step(void)
{
    osd_spi_ex0 = EX0 ? 1U : 0U;
    EX0 = 0;
    spi_read(osd_spi_addr, (uint16_t)osd_spi_chunk, &osd_line_buf[osd_spi_ofs]);
    EX0 = osd_spi_ex0;
}

static void osd_spi_advance(void)
{
    uint32_t a = osd_spi_addr;
    uint8_t c = osd_spi_chunk;

    osd_spi_addr = a + (uint32_t)c;
    osd_spi_ofs = (uint8_t)(osd_spi_ofs + c);
    osd_spi_rem -= (uint16_t)c;
}

/* Mask only EX0 (USB INT0) around small SPI reads so usb_isr HID 0xF4/0xF5/0xF7
 * never races on P2.2 CS or SPIM SFRs while EA stays 1 (T0/T1 live, max_EA0 intact). */
static void osd_spi_read_buf(void)
{
    osd_spi_ofs = 0U;
    while (osd_spi_rem > 0U) {
        osd_spi_chunk = (osd_spi_rem > OSD_SPI_CHUNK_BYTES)
                      ? OSD_SPI_CHUNK_BYTES
                      : (uint8_t)osd_spi_rem;
        osd_spi_step();
        osd_spi_advance();
    }
}

static void osd_probe_flash(void)
{
    uint8_t s;
    uint8_t i;

    for (s = 0U; s < 4U; s++) {
        osd_spi_addr = OSD_FLASH_ADDR + (uint32_t)osd_probe_offsets[s];
        osd_spi_rem = OSD_SPI_CHUNK_BYTES;
        osd_spi_read_buf();
        for (i = 0U; i < OSD_SPI_CHUNK_BYTES; i++) {
            if (osd_line_buf[i] != 0xFFU) {
                osd_flash_state = OSD_FLASH_PRESENT;
                return;
            }
        }
    }
    osd_flash_state = OSD_FLASH_BLANK;
}

/* Explicit byte writes avoid Keil-vs-SDCC 32-bit endianness mismatch in SDRAM window. */
static void osd_win_write_wb(uint32_t word_addr)
{
    uint16_t page = (uint16_t)(word_addr >> 10);
    uint16_t ofs = (uint16_t)((word_addr & 0x03FFUL) << 2);

    XBYTE[REG_WIN_PAGE_LO] = (uint8_t)page;
    XBYTE[REG_WIN_PAGE_HI] = (uint8_t)(0x80U | ((uint8_t)(page >> 8) & 0x7FU));
    XBYTE[XRAM_SDRAM_WIN_BASE + ofs]      = osd_wb[0];
    XBYTE[XRAM_SDRAM_WIN_BASE + ofs + 1U] = osd_wb[1];
    XBYTE[XRAM_SDRAM_WIN_BASE + ofs + 2U] = osd_wb[2];
    XBYTE[XRAM_SDRAM_WIN_BASE + ofs + 3U] = osd_wb[3];
    XBYTE[REG_WIN_PAGE_HI] = 0x00U;
}

static void osd_draw_nv12_row(void)
{
    uint8_t idx;
    uint8_t p0;
    uint8_t p1;

    osd_row_px = (uint32_t)osd_area_w * (uint32_t)osd_blit_y;
    osd_y_addr = (osd_row_px + (uint32_t)osd_blit_x) >> 2;
    osd_uv_addr = (((osd_row_px >> 1) + (uint32_t)osd_blit_x) >> 2) + OSD_NV12_UV_WORD_BASE;
    osd_blit_lim = (uint8_t)(osd_blit_w >> 2);
    osd_blit_even = ((osd_blit_y & 1U) == 0U) ? 1U : 0U;

    for (osd_blit_col = 0U; osd_blit_col < osd_blit_lim; osd_blit_col++) {
        idx = (uint8_t)(osd_blit_col << 1);
        p0 = osd_line_buf[idx];
        p1 = osd_line_buf[idx + 1U];
        if ((p0 | p1) != 0U) {
            osd_wb[0] = osd_luma_lut[p0 >> 4];
            osd_wb[1] = osd_luma_lut[p0 & 0x0FU];
            osd_wb[2] = osd_luma_lut[p1 >> 4];
            osd_wb[3] = osd_luma_lut[p1 & 0x0FU];
            osd_win_write_wb(osd_y_addr);
            if (osd_blit_even != 0U) {
                osd_wb[0] = 0x80U;
                osd_wb[1] = 0x80U;
                osd_wb[2] = 0x80U;
                osd_wb[3] = 0x80U;
                osd_win_write_wb(osd_uv_addr);
            }
        }
        osd_y_addr++;
        osd_uv_addr++;
    }
}

static void osd_draw_yuy2_row(void)
{
    uint8_t px_pair;

    osd_y_addr = ((uint32_t)osd_area_w * (uint32_t)osd_blit_y + (uint32_t)osd_blit_x) >> 1;
    osd_blit_lim = (uint8_t)(osd_blit_w >> 1);
    osd_wb[1] = 0x80U;
    osd_wb[3] = 0x80U;

    for (osd_blit_col = 0U; osd_blit_col < osd_blit_lim; osd_blit_col++) {
        px_pair = osd_line_buf[osd_blit_col];
        if (px_pair != 0U) {
            osd_wb[0] = osd_luma_lut[px_pair >> 4];
            osd_wb[2] = osd_luma_lut[px_pair & 0x0FU];
            osd_win_write_wb(osd_y_addr);
        }
        osd_y_addr++;
    }
}

uint8_t osd_sdram_fill(uint32_t base_addr, uint32_t count, uint32_t fill_word)
{
    uint8_t polls;
    uint8_t c0 = (uint8_t)count;
    uint8_t c1 = (uint8_t)(count >> 8);
    uint8_t c2 = (uint8_t)(count >> 16);

    if ((uint8_t)(c0 | c1 | c2) == 0U)
        return 1U;

    XBYTE[REG_SDRAM_FILL_DATA_0] = (uint8_t)fill_word;
    XBYTE[REG_SDRAM_FILL_DATA_1] = (uint8_t)(fill_word >> 8);
    XBYTE[REG_SDRAM_FILL_DATA_2] = (uint8_t)(fill_word >> 16);
    XBYTE[REG_SDRAM_FILL_DATA_3] = (uint8_t)(fill_word >> 24);

    XBYTE[REG_SDRAM_FILL_CNT_0]  = c0;
    XBYTE[REG_SDRAM_FILL_CNT_1]  = c1;
    XBYTE[REG_SDRAM_FILL_CNT_2]  = c2;

    XBYTE[REG_SDRAM_FILL_ADDR_0] = (uint8_t)base_addr;
    XBYTE[REG_SDRAM_FILL_ADDR_1] = (uint8_t)(base_addr >> 8);
    XBYTE[REG_SDRAM_FILL_ADDR_2] = (uint8_t)(base_addr >> 16);

    XBYTE[REG_SDRAM_FILL_CTRL]   = 0x03U;
    for (polls = 0U; polls < OSD_FILL_POLL_LIMIT; polls++) {
        if ((XBYTE[REG_SDRAM_FILL_CTRL] & 0x02U) == 0U)
            break;
        spin2(1U);
    }
    XBYTE[REG_SDRAM_FILL_CTRL]   = 0x00U;
    return (polls >= OSD_FILL_POLL_LIMIT) ? 2U : 0U;
}

void osd_init(void)
{
    osd_logo_active = 0U;
    osd_nosig_ready = 0U;
    osd_row_idx = 0U;
    osd_area_w = OSD_MAX_CANVAS_W;
    osd_area_h = OSD_MAX_CANVAS_H;
    osd_decim_x2 = 0U;
    osd_flash_state = OSD_FLASH_UNPROBED;
    osd_debounce_armed = 0U;
    osd_debounce_start = 0U;
    osd_last_fmt = 0U;
    osd_last_frm = 0U;
}

void osd_on_mode_change(uint16_t win_w, uint16_t win_h, uint8_t decim_x2)
{
    if (win_w > OSD_MAX_CANVAS_W)
        win_w = OSD_MAX_CANVAS_W;
    if (win_h > OSD_MAX_CANVAS_H)
        win_h = OSD_MAX_CANVAS_H;
    osd_area_w = win_w;
    osd_area_h = win_h;
    osd_decim_x2 = decim_x2;
    osd_row_idx = 0U;
    osd_last_fmt = cur_format;
    osd_last_frm = cur_frame;
    XBYTE[REG_TST_PAT_SEL]    &= (uint8_t)~0x1FU;
    video_mute_set(1U);
    XBYTE[REG_RX_F582]        |= 0x08U;
    XBYTE[REG_S_NV12_UV_FE82] |= 0x08U;
}

static void osd_activate_regs(void)
{
    osd_logo_active = 1U;
    osd_row_idx = 0U;
    osd_last_fmt = cur_format;
    osd_last_frm = cur_frame;
    XBYTE[REG_TST_PAT_SEL]    &= (uint8_t)~0x1FU;
    video_mute_set(1U);
    audio_mute_update();
    XBYTE[REG_AUD_CTRL]       |= 0x04U;
    XBYTE[REG_RX_F582]        |= 0x08U;
    XBYTE[REG_S_NV12_UV_FE82] |= 0x08U;
}

void osd_stream_prepare(void)
{
    if (osd_nosig_ready == 0U || signal_present != 0U
        || nosig_mode != MS_NOSIG_COLORBAR)
        return;
    if (osd_flash_state == OSD_FLASH_UNPROBED)
        osd_probe_flash();
    if (osd_flash_state != OSD_FLASH_PRESENT)
        return;
    osd_activate_regs();
}

void osd_logo_enter(void)
{
    osd_activate_regs();
    frame_rate_apply();
}

void osd_logo_exit(void)
{
    if (signal_present != 0U || nosig_mode != MS_NOSIG_COLORBAR) {
        osd_debounce_armed = 0U;
        osd_nosig_ready = 0U;
    }
    if (osd_logo_active == 0U)
        return;
    osd_logo_active = 0U;
    osd_row_idx = 0U;
    XBYTE[REG_WIN_PAGE_HI]     = 0x00U;
    XBYTE[REG_RX_F582]        &= (uint8_t)~0x08U;
    XBYTE[REG_S_NV12_UV_FE82] &= (uint8_t)~0x08U;
    XBYTE[REG_RX_F510]        |= 0x08U;
    audio_mute_update();
}

static void osd_logo_draw_step(void)
{
    uint16_t row;
    uint8_t j;
    uint8_t half_w;

    if (osd_row_idx == OSD_ROW_DONE)
        return;

    if (osd_row_idx == 0U) {
        XBYTE[REG_TST_PAT_SEL] &= (uint8_t)~0x1FU;
        video_mute_set(1U);
        if (cur_format == UVC_FMT_NV12) {
            (void)osd_sdram_fill(0x000000UL, OSD_NV12_Y_FILL_WORDS, OSD_FILL_NV12_BLACK_Y);
            (void)osd_sdram_fill(OSD_NV12_UV_WORD_BASE, OSD_NV12_UV_FILL_WORDS, OSD_FILL_NV12_NEUTRAL_UV);
        } else {
            (void)osd_sdram_fill(0x000000UL, OSD_YUY2_FILL_WORDS, OSD_FILL_YUY2_BLACK);
        }
        /* Match z6 SPI clock boost (div=2, mode=0) while keeping PIN_MUX[4]=1 and SPIM_CFG[7:4]=0xD0. */
        osd_spi_ex0 = EX0 ? 1U : 0U;
        EX0 = 0;
        XBYTE[REG_PIN_MUX] = (XBYTE[REG_PIN_MUX] | 0x10U) & (uint8_t)~0x80U;
        SPIM_CTRL &= (uint8_t)~0x03U;
        SPIM_CFG = (SPIM_CFG & 0xF0U) | 0x02U | 0xD0U;
        EX0 = osd_spi_ex0;
        osd_row_idx = 1U;
        return;
    }

    if (osd_row_idx <= OSD_LOGO_H) {
        if (osd_area_w < OSD_LOGO_W || osd_area_h < OSD_LOGO_H) {
            video_mute_set(0U);
            osd_row_idx = OSD_ROW_DONE;
            return;
        }
        row = osd_row_idx - 1U;
        osd_spi_addr = OSD_FLASH_ADDR + (uint32_t)row * (uint32_t)OSD_ROW_BYTES;
        osd_spi_rem = OSD_ROW_BYTES;
        osd_spi_read_buf();
        osd_blit_w = OSD_LOGO_W;
        osd_blit_x = (osd_area_w - OSD_LOGO_W) >> 1;
        osd_blit_y = ((osd_area_h - OSD_LOGO_H) >> 1) + row;
        if (osd_decim_x2 != 0U && out_timing.vactive < OSD_UHD_VACTIVE) {
            osd_blit_x += osd_blit_w >> 2;
            osd_blit_w >>= 1;
            half_w = (uint8_t)(osd_blit_w >> 1);
            for (j = 0U; j < half_w; j++) {
                osd_line_buf[j] = (uint8_t)((osd_line_buf[j << 1] & 0xF0U)
                                            | ((osd_line_buf[(j << 1) + 1U] >> 4) & 0x0FU));
            }
        }
        if (cur_format == UVC_FMT_NV12)
            osd_draw_nv12_row();
        else
            osd_draw_yuy2_row();
        osd_row_idx++;
        return;
    }

    video_mute_set(0U);
    osd_row_idx = OSD_ROW_DONE;
}

void osd_draw_frame_now(void)
{
    if ((XBYTE[REG_SYS_F003] & 0x40U) == 0U)
        return;
    while (osd_logo_active != 0U && osd_row_idx != OSD_ROW_DONE) {
        if (stream_live == 0U || uvc_want_stream() == 0U
            || vs_dirty != 0U || reenum_pending || recovery_mode
            || signal_present != 0U || nosig_mode != MS_NOSIG_COLORBAR) {
            XBYTE[REG_WIN_PAGE_HI] = 0x00U;
            return;
        }
        osd_logo_draw_step();
    }
}

void osd_logo_task(uint16_t now_tick)
{
    if (signal_present != 0U || nosig_mode != MS_NOSIG_COLORBAR) {
        osd_debounce_armed = 0U;
        osd_nosig_ready = 0U;
        if (osd_logo_active != 0U) {
            osd_logo_exit();
            if (signal_present == 0U)
                video_mute_set(1U);
        }
        return;
    }

    /* Track no-signal stability without touching SPI while idle so consecutive
     * no-signal stream starts enter OSD before capture unparks. */
    if (osd_nosig_ready == 0U) {
        if (osd_debounce_armed == 0U) {
            osd_debounce_start = now_tick;
            osd_debounce_armed = 1U;
            return;
        }
        if ((uint16_t)(now_tick - osd_debounce_start) < OSD_DEBOUNCE_TICKS)
            return;
        osd_debounce_armed = 0U;
        osd_nosig_ready = 1U;
    }

    if (stream_live == 0U || video_running == 0U) {
        if (osd_logo_active != 0U)
            osd_logo_exit();
        return;
    }

    if (osd_logo_active == 0U) {
        if (osd_flash_state == OSD_FLASH_UNPROBED)
            osd_probe_flash();
        if (osd_flash_state != OSD_FLASH_PRESENT)
            return;
        osd_logo_enter();
        return;
    }

    if (cur_format != osd_last_fmt || cur_frame != osd_last_frm) {
        osd_last_fmt = cur_format;
        osd_last_frm = cur_frame;
        osd_row_idx = 0U;
        video_mute_set(1U);
        frame_rate_apply();
        return;
    }

    if ((XBYTE[REG_SYS_F003] & 0x40U) != 0U)
        osd_logo_draw_step();
}

#endif /* MS_IS_S_SERIES && MS_ENABLE_OSD */
