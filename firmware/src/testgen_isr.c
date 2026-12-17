/* SPDX-License-Identifier: GPL-2.0-only */
/* ISR-reachable HID 0xA0 0x09/0x0A control, live SDRAM OSD bulk writer, and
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

/* Assembly routines in src/testgen_isr_asm.asm (HOME CSEG, MS_NONBANKED). */
extern void osd_rx_chunk_asm(void) MS_NONBANKED;
extern void tg_fill_and_trb_asm(void) MS_NONBANKED;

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
__xdata uint8_t osd_rx_sd[8];
__xdata uint8_t osd_rx_wpos;
__xdata uint8_t osd_rx_c_skip;
__xdata uint8_t osd_rx_c_cnt;
/* tg_af: [0]=slot, [1]=mode (0=sil,1=2ch16,2=6ch16,3=2ch24_96k,4=6ch24),
 * [2]=pkt_lo, [3]=pkt_hi, [4]=dwords. */
__xdata uint8_t tg_af[5];

void testgen_isr_reset(void) MS_NONBANKED
{
    osd_rx_armed = 0U;
    osd_rx_rem = 0U;
    osd_rx_wpos = 0U;
}

/* Caller guarantees 1 <= len <= 256 and len <= osd_rx_rem. */
void osd_rx_write_chunk(uint8_t skip, uint16_t len) MS_NONBANKED
{
    osd_rx_rem -= len;
    osd_rx_c_skip = skip;
    osd_rx_c_cnt = (uint8_t)len;
    osd_rx_chunk_asm();
}

/* ---- UAC EP 0x82 (phys EP 5) 1.000 kHz A/V Sync Beep Injector ---- */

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
        else if (pkt_len == 288U)
            tg_af[1] = 5U;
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
