/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "dwc3.h"
#include "usb.h"
#include "uac.h"

/* ISR-reachable UAC 1.0 handler (compiled --nooverlay, zero mul/div). */

volatile __xdata uint8_t alt_aud;
volatile __xdata uint8_t host_aud_mute;
volatile __xdata uint8_t aud_mute_dirty;
#if MS_IS_S_SERIES
volatile __xdata uint8_t aud_cfg_dirty;
/* Avoid stock S if_ac2==2 collision with AudioControl IF 2 when UAC OUT is absent. */
__xdata uint8_t uac_if_ac2;
#endif

static __xdata uint8_t uac_reply[2];

uint16_t uac_alt_pkt_len(uint8_t alt) MS_NONBANKED
{
#if MS_IS_S_SERIES
#if MS_UAC_6CH_24BIT
    (void)alt;
    return 864U;
#elif MS_UAC_6CH
    (void)alt;
    return 576U;
#else
    /* Alt 1: 96k/24b/2ch (576 B), Alt 2: 48k/16b/2ch (192 B), Alt 3: 48k/16b/6ch (576 B). */
    if (alt == 1U || alt == 3U)
        return 576U;
    return 192U;
#endif
#else
    (void)alt;
    return DMA_AUD_IN_PKT_LEN;
#endif
}

void uac_init(void) MS_NONBANKED
{
    alt_aud = 0U;
    host_aud_mute = 0U;
    aud_mute_dirty = 1U;
#if MS_IS_S_SERIES
    aud_cfg_dirty = 1U;
    uac_if_ac2 = UAC_IF_AC2_NONE;
#endif
}

void uac_on_reset(void) MS_NONBANKED
{
    alt_aud = 0U;
    host_aud_mute = 0U;
    aud_mute_dirty = 1U;
#if MS_IS_S_SERIES
    aud_cfg_dirty = 1U;
#endif
}

void uac_on_set_config(uint8_t cfg) MS_NONBANKED
{
    if (cfg != 0U)
        dwc3_audio_in_stop();
    alt_aud = 0U;
    aud_mute_dirty = 1U;
#if MS_IS_S_SERIES
    aud_cfg_dirty = 1U;
#endif
}

void uac_on_set_interface(uint8_t alt) MS_NONBANKED
{
#if MS_IS_S_SERIES
#if MS_UAC_6CH
    if (alt > 1U) {
        dwc.ep0_stall = 1U;
        return;
    }
#else
    if (alt > 3U) {
        dwc.ep0_stall = 1U;
        return;
    }
#endif
    if (alt == 0U) {
        alt_aud = 0U;
        dwc3_audio_in_stop();
    } else {
        alt_aud = alt;
        dwc3_audio_in_enable();
    }
    aud_cfg_dirty = 1U;
    aud_mute_dirty = 1U;
#else
    if (alt > 1U) {
        dwc.ep0_stall = 1U;
        return;
    }
    if (alt == 0U) {
        alt_aud = 0U;
        dwc3_audio_in_stop();
    } else {
        alt_aud = 1U;
        dwc3_audio_in_enable();
    }
    aud_mute_dirty = 1U;
#endif
}

void uac_ac_setup(void) MS_NONBANKED
{
    uint8_t req = setup.bRequest;
    uint8_t val = 0U;

    /* Strict UAC 1.0 check: only FU ID 2, Mute control (0x01), Master channel (0x00). */
    if (setup.wIndex_hi != UAC_ENTITY_FU
        || setup.wValue_hi != UAC_FU_MUTE_CONTROL
        || setup.wValue_lo != 0U) {
        dwc.ep0_stall = 1U;
        return;
    }

    if (req == UAC_SET_CUR) {
        if (setup.bmRequestType != 0x21U || setup.wLength != 1U)
            dwc.ep0_stall = 1U;
        return;
    }

    if (setup.bmRequestType != 0xA1U || setup.wLength == 0U) {
        dwc.ep0_stall = 1U;
        return;
    }

    switch (req) {
    case UAC_GET_CUR: val = host_aud_mute; break;
    case UAC_GET_MIN: val = 0x00U; break;
    case UAC_GET_MAX: val = 0x01U; break;
    case UAC_GET_RES: val = 0x01U; break;
    default:
        dwc.ep0_stall = 1U;
        return;
    }

    uac_reply[0] = val;
    setup.wLength = 1U;
    dma_write_xdata(DMA_EP0_IN_BUF, uac_reply, 1U);
}

void uac_ac_out_complete(void) MS_NONBANKED
{
    if (setup.bRequest != UAC_SET_CUR
        || setup.wIndex_hi != UAC_ENTITY_FU
        || setup.wValue_hi != UAC_FU_MUTE_CONTROL
        || setup.wValue_lo != 0U
        || setup.wLength != 1U) {
        dwc.ep0_stall = 1U;
        return;
    }

    dma_read_xdata(DMA_EP0_OUT_BUF, uac_reply, 1U);
    host_aud_mute = (uac_reply[0] != 0U) ? 1U : 0U;
    aud_mute_dirty = 1U;
}
