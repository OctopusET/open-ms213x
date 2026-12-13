/* SPDX-License-Identifier: GPL-2.0-only */
/* ISR-reachable HID 0xA0 0x07/0x08 control, live SDRAM OSD bulk writer, and
 * 1.000 kHz A/V sync UAC EP5 PCM beep injector.
 * Compiled into HOME with --nooverlay; 0 BSEG, 0 DSEG, 0 mul/div, 0 BANK calls. */

#include "ms213x.h"
#include "reg_sys.h"
#include "config.h"

#if MS_IS_S_SERIES

#include "board.h"
#include "cfg.h"
#include "dwc3.h"
#include "hid.h"
#include "uvc.h"
#include "uac.h"
#include "testgen.h"

/* 24-sample positive half-wave of 1.000 kHz sine at 48 kHz (peak +64 = -6 dBFS);
 * negative half-wave (24..47) is computed as (0 - tg_sine24[i - 24]) in ASM. */
static const __code uint8_t tg_sine24[24] = {
    0x00U, 0x08U, 0x11U, 0x18U, 0x20U, 0x27U, 0x2DU, 0x33U,
    0x37U, 0x3BU, 0x3EU, 0x3FU, 0x40U, 0x3FU, 0x3EU, 0x3BU,
    0x37U, 0x33U, 0x2DU, 0x27U, 0x20U, 0x18U, 0x11U, 0x08U,
};

volatile __xdata uint8_t  testgen_mode;
volatile __xdata uint8_t  testgen_flags;
volatile __xdata uint8_t  testgen_dirty;
volatile __xdata uint8_t  testgen_active;
volatile __xdata uint8_t  testgen_ready;
volatile __xdata uint8_t  testgen_audio_active;

volatile __xdata uint8_t  avsync_vsync_en;
volatile __xdata uint8_t  avsync_mod;
volatile __xdata uint8_t  avsync_beep_ms;
volatile __xdata uint8_t  avsync_frame_seq;

volatile __xdata uint8_t  osd_live_valid;
volatile __xdata uint8_t  osd_live_force;
volatile __xdata uint8_t  osd_live_dirty;
volatile __xdata uint8_t  osd_rx_armed;
volatile __xdata uint16_t osd_rx_rem;
volatile __xdata uint8_t  osd_sdram_awake;
volatile __xdata uint8_t  osd_sdram_wake_req;

static __xdata uint8_t tg_aud_next_trb;
/* osd_rx_sd: [0..3]=b0..b3, [4]=ofs_lo, [5]=ofs_hi, [6]=page_lo, [7]=page_hi. */
static __xdata uint8_t osd_rx_sd[8];
static __xdata uint8_t osd_rx_wpos;
static __xdata uint8_t osd_rx_c_skip;
static __xdata uint8_t osd_rx_c_cnt;
/* tg_af: [0]=slot, [1]=mode (0=sil,1=2ch16,2=6ch16,3=2ch24_96k,4=6ch24),
 * [2]=pkt_lo, [3]=pkt_hi, [4]=dwords. */
static __xdata uint8_t tg_af[5];

void testgen_isr_reset(void) MS_NONBANKED
{
    osd_rx_armed = 0U;
    osd_rx_rem = 0U;
    osd_rx_wpos = 0U;
}

/* Pure-ASM chunk consumer: reads osd_rx_c_cnt (1..256, 0=256) bytes from
 * spi_buf[osd_rx_c_skip..] into osd_rx_sd[0..3], flushing each 4-byte aligned
 * word to SDRAM (ZERO XRAM while 0xF058[7]==1, EA=0) and zero-padding final word
 * when osd_rx_rem == 0. */
static void osd_rx_chunk_asm(void) __naked MS_NONBANKED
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
        push    b

        mov     dptr, #_osd_rx_c_skip
        movx    a, @dptr
        add     a, #_spi_buf
        mov     r4, a
        clr     a
        addc    a, #(_spi_buf >> 8)
        mov     r5, a
        mov     dptr, #_osd_rx_c_cnt
        movx    a, @dptr
        mov     r7, a

    00010$:
        mov     dpl, r4
        mov     dph, r5
        movx    a, @dptr
        inc     dptr
        mov     r4, dpl
        mov     r5, dph
        mov     r6, a

        mov     dptr, #_osd_rx_wpos
        movx    a, @dptr
        mov     r0, a
        add     a, #_osd_rx_sd
        mov     dpl, a
        clr     a
        addc    a, #(_osd_rx_sd >> 8)
        mov     dph, a
        mov     a, r6
        movx    @dptr, a

        inc     r0
        mov     dptr, #_osd_rx_wpos
        mov     a, r0
        movx    @dptr, a
        cjne    r0, #0x04, 00011$
        lcall   00050$
        mov     dptr, #_osd_rx_wpos
        clr     a
        movx    @dptr, a
    00011$:
        djnz    r7, 00010$

        mov     dptr, #_osd_rx_rem
        movx    a, @dptr
        mov     r6, a
        inc     dptr
        movx    a, @dptr
        orl     a, r6
        jnz     00090$
        mov     dptr, #_osd_rx_wpos
        movx    a, @dptr
        jz      00090$
        mov     r0, a
    00012$:
        mov     a, r0
        add     a, #_osd_rx_sd
        mov     dpl, a
        clr     a
        addc    a, #(_osd_rx_sd >> 8)
        mov     dph, a
        clr     a
        movx    @dptr, a
        inc     r0
        cjne    r0, #0x04, 00012$
        lcall   00050$
        mov     dptr, #_osd_rx_wpos
        clr     a
        movx    @dptr, a

    00090$:
        pop     b
        pop     ar7
        pop     ar6
        pop     ar5
        pop     ar4
        pop     ar3
        pop     ar2
        pop     ar1
        pop     ar0
        ret

    /* Write 4-byte aligned SDRAM word from osd_rx_sd[0..3], advance ofs/page. */
    00050$:
        push    ar4
        push    ar5
        push    ar6
        mov     dptr, #_osd_rx_sd
        movx    a, @dptr
        mov     r0, a
        inc     dptr
        movx    a, @dptr
        mov     r1, a
        inc     dptr
        movx    a, @dptr
        mov     r2, a
        inc     dptr
        movx    a, @dptr
        mov     r3, a
        inc     dptr
        movx    a, @dptr
        anl     a, #0xFC
        mov     r4, a
        inc     dptr
        movx    a, @dptr
        anl     a, #0x0F
        add     a, #0x80
        mov     r5, a
        inc     dptr
        movx    a, @dptr
        mov     r6, a
        inc     dptr
        movx    a, @dptr
        mov     b, a

        mov     c, _EA
        push    psw
        clr     _EA
        mov     dptr, #0xF057
        mov     a, r6
        movx    @dptr, a
        inc     dptr
        mov     a, b
        movx    @dptr, a
        mov     dpl, r4
        mov     dph, r5
        mov     a, r0
        movx    @dptr, a
        inc     dptr
        mov     a, r1
        movx    @dptr, a
        inc     dptr
        mov     a, r2
        movx    @dptr, a
        inc     dptr
        mov     a, r3
        movx    @dptr, a
        inc     dptr
        mov     r4, dpl
        mov     r5, dph
        mov     dptr, #0xF058
        clr     a
        movx    @dptr, a
        pop     psw
        mov     _EA, c

        mov     dptr, #(_osd_rx_sd + 4)
        mov     a, r5
        cjne    a, #0x90, 00051$
        clr     a
        movx    @dptr, a
        inc     dptr
        movx    @dptr, a
        inc     dptr
        movx    a, @dptr
        inc     a
        movx    @dptr, a
        jnz     00052$
        inc     dptr
        movx    a, @dptr
        inc     a
        orl     a, #0x80
        movx    @dptr, a
        sjmp    00052$
    00051$:
        add     a, #0x80
        mov     r5, a
        mov     a, r4
        movx    @dptr, a
        inc     dptr
        mov     a, r5
        movx    @dptr, a
    00052$:
        pop     ar6
        pop     ar5
        pop     ar4
        ret
    __endasm;
}

/* Caller guarantees 1 <= len <= 256 and len <= osd_rx_rem. */
void osd_rx_write_chunk(uint8_t skip, uint16_t len) MS_NONBANKED
{
    osd_rx_rem -= len;
    osd_rx_c_skip = skip;
    osd_rx_c_cnt = (uint8_t)len;
    osd_rx_chunk_asm();
}

/* Pure-ASM HID 0xA0 0x07 (Test Pattern) and 0xA0 0x08 (Live SDRAM OSD) handler.
 * Operates directly on global cmd_buf[0..7]; 0 DSEG, ~220 B HOME. */
void testgen_hid_cmd(void) __naked MS_NONBANKED
{
    __asm
        push    ar5
        push    ar6
        push    ar7

        mov     r7, #0x00               /* err = CFG_ERR_OK */
        mov     dptr, #(_cmd_buf + 1)
        movx    a, @dptr
        cjne    a, #0x07, 00030$

        /* ---- 0xA0 0x07: TESTGEN ---- */
        jnb     _recovery_mode, 00010$
        mov     r7, #0x04               /* CFG_ERR_RECOVERY */
        sjmp    00020$
    00010$:
        inc     dptr                    /* cmd_buf[2] = act */
        movx    a, @dptr
        jz      00020$                  /* act == 0: GET */
        cjne    a, #0x01, 00018$        /* act != 1: RANGE */
        inc     dptr                    /* cmd_buf[3] = mode */
        movx    a, @dptr
        mov     r5, a
        inc     dptr                    /* cmd_buf[4] = flags */
        movx    a, @dptr
        mov     r6, a
        mov     a, r5
        add     a, #(256 - 5)           /* C=1 if mode >= 5 (> TESTGEN_MAX) */
        jc      00018$
        mov     a, r6
        anl     a, #0xFE
        jnz     00018$
        mov     dptr, #_testgen_mode
        mov     a, r5
        movx    @dptr, a
        jnz     00012$
        mov     r6, #0x00               /* force=0 when mode==OFF */
    00012$:
        mov     dptr, #_testgen_flags
        mov     a, r6
        movx    @dptr, a
        mov     dptr, #_testgen_dirty
        mov     a, #0x01
        movx    @dptr, a
        sjmp    00020$
    00018$:
        mov     r7, #0x02               /* CFG_ERR_RANGE */
    00020$:
        mov     dptr, #(_cmd_buf + 1)
        mov     a, #0x87
        movx    @dptr, a
        mov     dptr, #_testgen_mode
        movx    a, @dptr
        mov     dptr, #(_cmd_buf + 2)
        movx    @dptr, a
        mov     dptr, #_testgen_flags
        movx    a, @dptr
        mov     dptr, #(_cmd_buf + 3)
        movx    @dptr, a
        mov     dptr, #_testgen_active
        movx    a, @dptr
        mov     dptr, #(_cmd_buf + 4)
        movx    @dptr, a
        mov     dptr, #_cur_format
        movx    a, @dptr
        mov     dptr, #(_cmd_buf + 5)
        movx    @dptr, a
        ljmp    00090$

        /* ---- 0xA0 0x08: LIVE SDRAM OSD ---- */
    00030$:
        jnb     _recovery_mode, 00031$
        mov     r7, #0x04               /* CFG_ERR_RECOVERY */
        ljmp    00070$
    00031$:
        mov     dptr, #(_cmd_buf + 2)
        movx    a, @dptr                /* act */
        jnz     00032$
        ljmp    00070$                  /* 0: STATUS */
    00032$:
        cjne    a, #0x01, 00040$

        /* act == 1: BEGIN (len = cmd_buf[3..4] BE, 1..=10010 = 0x271A) */
        inc     dptr
        movx    a, @dptr
        mov     r5, a                   /* len_hi */
        inc     dptr
        movx    a, @dptr
        mov     r6, a                   /* len_lo */
        orl     a, r5
        jz      00039$                  /* len == 0 */
        mov     a, r5
        cjne    a, #0x27, 00033$
        mov     a, r6
        add     a, #(256 - 0x1B)        /* C=1 if lo > 0x1A */
        jc      00039$
        sjmp    00034$
    00033$:
        jnc     00039$                  /* hi > 0x27 */
    00034$:
        mov     dptr, #_osd_rx_rem
        mov     a, r6
        movx    @dptr, a
        inc     dptr
        mov     a, r5
        movx    @dptr, a
        mov     dptr, #_osd_rx_wpos
        clr     a
        movx    @dptr, a
        mov     dptr, #(_osd_rx_sd + 4)
        movx    @dptr, a                /* ofs_lo = 0 */
        inc     dptr
        movx    @dptr, a                /* ofs_hi = 0 */
        inc     dptr
        mov     a, #0xF8                /* OSD_LIVE_PAGE_LO */
        movx    @dptr, a
        inc     dptr
        mov     a, #0x87                /* OSD_LIVE_PAGE_HI */
        movx    @dptr, a
        mov     dptr, #_osd_rx_armed
        mov     a, #0x01
        movx    @dptr, a
        mov     dptr, #0xF003           /* REG_SYS_F003 */
        movx    a, @dptr
        anl     a, #0x40
        jnz     00035$
        mov     dptr, #_osd_sdram_wake_req
        sjmp    00036$
    00035$:
        mov     dptr, #_osd_sdram_awake
    00036$:
        mov     a, #0x01
        movx    @dptr, a
        ljmp    00070$
    00039$:
        ljmp    00068$

    00040$:
        cjne    a, #0x02, 00050$
        /* act == 2: COMMIT (flags = cmd_buf[3]) */
        inc     dptr
        movx    a, @dptr
        mov     r5, a
        anl     a, #0xFE
        jnz     00068$
        mov     dptr, #_osd_rx_armed
        movx    a, @dptr
        jz      00068$
        mov     dptr, #_osd_rx_rem
        movx    a, @dptr
        mov     r6, a
        inc     dptr
        movx    a, @dptr
        orl     a, r6
        jnz     00068$
        mov     dptr, #_osd_rx_armed
        clr     a
        movx    @dptr, a
        mov     dptr, #_osd_live_valid
        mov     a, #0x01
        movx    @dptr, a
        mov     dptr, #_osd_live_force
        mov     a, r5
        movx    @dptr, a
        mov     dptr, #_osd_live_dirty
        mov     a, #0x01
        movx    @dptr, a
        sjmp    00070$

    00050$:
        cjne    a, #0x03, 00068$
        /* act == 3: CLEAR */
        lcall   _testgen_isr_reset
        clr     a
        mov     dptr, #_osd_live_valid
        movx    @dptr, a
        mov     dptr, #_osd_live_force
        movx    @dptr, a
        mov     dptr, #_osd_live_dirty
        mov     a, #0x01
        movx    @dptr, a
        sjmp    00070$

    00068$:
        mov     r7, #0x02               /* CFG_ERR_RANGE */

    00070$:
        mov     r6, #0x00               /* state flags */
        mov     dptr, #_osd_live_valid
        movx    a, @dptr
        jz      00071$
        orl     ar6, #0x01
    00071$:
        mov     dptr, #_osd_rx_armed
        movx    a, @dptr
        jz      00072$
        orl     ar6, #0x02
    00072$:
        mov     dptr, #_osd_live_force
        movx    a, @dptr
        jz      00073$
        orl     ar6, #0x04
    00073$:
        mov     dptr, #_stream_live
        movx    a, @dptr
        mov     r5, a
        mov     dptr, #_video_running
        movx    a, @dptr
        orl     a, r5
        jz      00074$
        orl     ar6, #0x08
    00074$:
        mov     dptr, #0xF003
        movx    a, @dptr
        anl     a, #0x40
        jz      00075$
        mov     dptr, #_osd_sdram_wake_req
        movx    a, @dptr
        jnz     00075$
        orl     ar6, #0x10
    00075$:
        mov     dptr, #(_cmd_buf + 1)
        mov     a, #0x88
        movx    @dptr, a
        inc     dptr
        mov     a, r6
        movx    @dptr, a
        mov     dptr, #(_osd_rx_rem + 1)
        movx    a, @dptr
        mov     dptr, #(_cmd_buf + 3)
        movx    @dptr, a
        mov     dptr, #_osd_rx_rem
        movx    a, @dptr
        mov     dptr, #(_cmd_buf + 4)
        movx    @dptr, a
        inc     dptr
        clr     a
        movx    @dptr, a                /* cmd_buf[5] = 0 */

    00090$:
        mov     dptr, #(_cmd_buf + 6)
        clr     a
        movx    @dptr, a                /* cmd_buf[6] = 0 */
        inc     dptr
        mov     a, r7
        movx    @dptr, a                /* cmd_buf[7] = err */

        pop     ar7
        pop     ar6
        pop     ar5
        ret
    __endasm;
}

/* ---- UAC EP 0x82 (phys EP 5) 1.000 kHz A/V Sync Beep Injector ---- */

/* Pure-ASM Window B PCM filler + EP5 TRB writer driven by tg_af[0..4].
 * Modes: 0=silence, 1=48k/16b/2ch, 2=48k/16b/6ch, 3=96k/24b/2ch, 4=48k/24b/6ch. */
static void tg_fill_and_trb_asm(void) __naked MS_NONBANKED
{
    __asm
        push    ar3
        push    ar4
        push    ar5
        push    ar6
        push    ar7
        push    b

        mov     dptr, #_tg_af
        movx    a, @dptr                /* slot (0 or 1) */
        jnz     00002$
        mov     r5, #0xE8               /* DMA_AUD_IN_A >> 8 */
        mov     r3, #0xC0               /* DMA_EP5_TRB & 0xFF */
        sjmp    00003$
    00002$:
        mov     r5, #0xEC               /* DMA_AUD_IN_B >> 8 */
        mov     r3, #0xD0               /* DMA_EP5_TRB1 & 0xFF */
    00003$:
        inc     dptr
        movx    a, @dptr
        mov     r6, a                   /* mode */
        inc     dptr
        movx    a, @dptr
        mov     r4, a                   /* pkt_lo */
        inc     dptr
        movx    a, @dptr
        push    acc                     /* pkt_hi */
        inc     dptr
        movx    a, @dptr
        mov     r7, a                   /* dwords */

        mov     c, _EA
        push    psw
        clr     _EA

        mov     _REGB_ADDR_L, #0x00
        mov     _REGB_ADDR_H, r5

        mov     a, r6
        jnz     00010$
        mov     b, r7
        lcall   00080$
        ljmp    00085$

    00010$:
        mov     dptr, #_tg_sine24
        mov     r7, #0x00
        cjne    r6, #0x03, 00020$
    00011$:
        /* Mode 3: 96 kHz / 24-bit / 2ch (48 pairs x 12 B). */
        lcall   00070$
        mov     _REGB_D0, #0x00
        mov     _REGB_D1, #0x00
        mov     _REGB_D2, a
        mov     _REGB_D3, #0x00
        mov     _REGB_D0, #0x00
        mov     _REGB_D1, a
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, #0x00
        mov     _REGB_D0, a
        mov     _REGB_D1, #0x00
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, a
        inc     r7
        cjne    r7, #48, 00011$
        ljmp    00085$

    00020$:
    __endasm;
#if MS_UAC_6CH_24BIT
    __asm
        cjne    r6, #0x04, 00030$
    00021$:
        /* Mode 4: 48 kHz / 24-bit / 6ch (24 pairs x 36 B). */
        lcall   00070$
        mov     _REGB_D0, #0x00
        mov     _REGB_D1, #0x00
        mov     _REGB_D2, a
        mov     _REGB_D3, #0x00
        mov     _REGB_D0, #0x00
        mov     _REGB_D1, a
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, #0x00
        mov     b, #0x03
        lcall   00080$
        inc     r7
        lcall   00070$
        mov     _REGB_D0, a
        mov     _REGB_D1, #0x00
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, a
        mov     b, #0x03
        lcall   00080$
        inc     r7
        cjne    r7, #48, 00021$
        sjmp    00085$
    __endasm;
#endif
    __asm
    00030$:
        /* Mode 1 (2ch16) and Mode 2 (6ch16): 48 frames x (4 B or 12 B). */
        lcall   00070$
        mov     _REGB_D0, #0x00
        mov     _REGB_D1, a
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, a
        cjne    r6, #0x02, 00031$
        mov     b, #0x02
        lcall   00080$
    00031$:
        inc     r7
        cjne    r7, #48, 00030$

    00085$:
        /* Write 16-byte IOC=1 EP5 TRB at 0xF8C0 / 0xF8D0 while EA=0. */
        mov     _REGB_ADDR_L, r3
        mov     _REGB_ADDR_H, #0xF8
        mov     _REGB_D0, #0x00
        mov     _REGB_D1, r5
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, #0x00
        mov     b, #0x01
        lcall   00080$
        pop     psw                     /* saved EA in C */
        pop     acc                     /* pkt_hi */
        mov     _REGB_D0, r4
        mov     _REGB_D1, a
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, #0x00
        mov     _REGB_D0, #0x61
        mov     _REGB_D1, #0x0C
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, #0x00
        mov     _EA, c
        pop     b
        pop     ar7
        pop     ar6
        pop     ar5
        pop     ar4
        pop     ar3
        ret

    /* Sine lookup for r7 in 0..47 using 24-byte half-wave table. */
    00070$:
        mov     a, r7
        cjne    a, #24, 00071$
    00071$:
        jc      00072$
        clr     c
        subb    a, #24
        movc    a, @a+dptr
        cpl     a
        inc     a
        ret
    00072$:
        movc    a, @a+dptr
        ret

    00080$:
        mov     _REGB_D0, #0x00
        mov     _REGB_D1, #0x00
        mov     _REGB_D2, #0x00
        mov     _REGB_D3, #0x00
        djnz    b, 00080$
        ret
    __endasm;
}

static void tg_rearm_slot(uint8_t slot) MS_NONBANKED
{
    uint16_t pkt_len = dwc.eps[DWC3_EP_AUDIO_IN].maxpacket;

    if (pkt_len == 0U)
        pkt_len = DMA_AUD_IN_PKT_LEN;

    tg_af[0] = slot;
    tg_af[2] = (uint8_t)pkt_len;
    tg_af[3] = (uint8_t)(pkt_len >> 8);
    tg_af[4] = (uint8_t)(pkt_len >> 2);
    if (host_aud_mute != 0U || avsync_beep_ms == 0U) {
        if (avsync_beep_ms != 0U)
            avsync_beep_ms--;
        tg_af[1] = 0U;
    } else {
        avsync_beep_ms--;
        if (pkt_len == 192U)
            tg_af[1] = 1U;
#if MS_UAC_6CH_24BIT
        else if (pkt_len == 864U)
            tg_af[1] = 4U;
#endif
#if !MS_UAC_6CH
        else if (alt_aud == 1U)
            tg_af[1] = 3U;
#endif
        else
            tg_af[1] = 2U;
    }
    tg_fill_and_trb_asm();
}

void testgen_audio_start_trbs(uint16_t pkt_len) MS_NONBANKED
{
    (void)pkt_len;
    XBYTE[REG_AUD_SBLK_CTL] = 0x00U;
    tg_aud_next_trb = 0U;
    dwc3_trb(DMA_EP5_LINK_TRB, DMA_EP5_TRB, 0U, (uint16_t)DWC3_TRB_CTRL_LINK);
    tg_rearm_slot(0U);
    tg_rearm_slot(1U);
}

uint8_t testgen_audio_on_ep5_inprog(uint8_t status) MS_NONBANKED
{
    uint8_t h0;
    uint8_t h1;

    REGB_ADDR_H = (uint8_t)(DMA_EP5_TRB >> 8);
    REGB_ADDR_L = (uint8_t)(DMA_EP5_TRB + 12U);
    h0 = REGB_D0 & 0x01U;
    REGB_ADDR_L = (uint8_t)(DMA_EP5_TRB1 + 12U);
    h1 = REGB_D0 & 0x01U;

    if ((status & 0x08U) != 0U && h0 == 0U && h1 == 0U)
        return 2U;
    if (h0 != 0U && h1 != 0U)
        return 0U;

    if (h0 == 0U && h1 == 0U) {
        tg_rearm_slot(tg_aud_next_trb);
        tg_rearm_slot(tg_aud_next_trb ^ 1U);
        return 1U;
    }
    tg_rearm_slot((h0 == 0U) ? 0U : 1U);
    tg_aud_next_trb = (h0 == 0U) ? 1U : 0U;
    return 1U;
}

#endif /* MS_IS_S_SERIES */
