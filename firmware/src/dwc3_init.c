/* SPDX-License-Identifier: GPL-2.0-only */
/* Boot-only DWC3 core initialization placed in BANK0 on S-series banked builds
 * (never reachable from usb_isr, frees ~925 B of HOME headroom). */

#include "ms213x.h"
#include "reg_sys.h"
#include "config.h"

#if MS_BANKED

#include "board.h"
#include "dwc3.h"

#define DWC3_DCTL_KEEP_CONNECT          (1UL << 19)
#define DWC3_DCTL_CSFTRST               (1UL << 30)
#define DWC3_DCTL_RUN_STOP              (1UL << 31)
#define DWC3_DSTS_DEVCTRLHLT            (1UL << 22)
#define DWC3_DEVTEN_MASK                0x00000C56UL
#define DWC3_DALEPENA_ALL               0x0000FFFFUL

uint8_t dwc3_init(void)
{
    uint32_t reg;
    uint16_t retries;
    uint8_t i;
    __xdata uint8_t *p = (__xdata uint8_t *)&dwc;

    /* Reset software state (preserve XRAM_REENUM_FLAG untouched). */
    for (i = 0U; i < (uint8_t)sizeof(dwc); i++)
        p[i] = 0U;
    dwc.ep0state = EP0_SETUP_PHASE;

    XBYTE[REG_USB_RST_CTL]  |= 0x03U;
    XBYTE[REG_USB_PHY_F209]  = 0x02U;
    XBYTE[REG_USB_PHY_F221]  = 0x03U;

    reg = dwc3_read32(DWC3_GHWPARAMS3);
    dwc.num_eps = (uint8_t)((reg >> 12) & 0x3FUL);
    if (dwc.num_eps == 0U || dwc.num_eps > DWC3_MAX_EPS)
        dwc.num_eps = DWC3_MAX_EPS;

    /* Clear PHY suspend bits before core soft reset (Synopsys DWC3 databook). */
    dwc3_write32(DWC3_GUSB3PIPECTL0,
                 dwc3_read32(DWC3_GUSB3PIPECTL0) & ~DWC3_GUSB3PIPECTL_SUSPHY);
    dwc3_write32(DWC3_GUSB2PHYCFG0,
                 dwc3_read32(DWC3_GUSB2PHYCFG0) & ~DWC3_GUSB2PHYCFG_SUSPHY);

    reg = dwc3_read32(DWC3_DCTL);
    dwc3_write32(DWC3_DCTL, reg | DWC3_DCTL_CSFTRST);
    for (retries = 1000U; retries > 0U; retries--) {
        if ((dwc3_read32(DWC3_DCTL) & DWC3_DCTL_CSFTRST) == 0UL)
            break;
        delay_units(1U);
    }
    if (retries == 0U)
        return 1U;

    /* Event Buffer 0 at DMA 0xFA00 (256 B = 64 events). */
    dwc3_write32(DWC3_GEVNTADRLO0, (uint32_t)DMA_EVENT_BUF);
    dwc3_write32(DWC3_GEVNTADRHI0, 0UL);
    dwc3_write32(DWC3_GEVNTSIZ0,   (uint32_t)DMA_EVENT_BUF_LEN);
    dwc3_write32(DWC3_GEVNTCOUNT0, 0UL);

    dwc3_write32(DWC3_GUCTL2, dwc3_read32(DWC3_GUCTL2) | 0x00004000UL);
    dwc3_write32(DWC3_GUSB2PHYCFG0, 0x0000140FUL);
    dwc3_write32(DWC3_GUCTL1, dwc3_read32(DWC3_GUCTL1) & ~0x00000002UL);
    reg = (dwc3_read32(DWC3_GCTL) & ~(3UL << 12)) | (2UL << 12);
    dwc3_write32(DWC3_GCTL, reg);

    /* Gadget speed cap: SuperSpeed (4). */
    reg = (dwc3_read32(DWC3_DCFG) & ~7UL) | 4UL;
    dwc3_write32(DWC3_DCFG, reg);

    dwc.eps[0].trb_dma = DMA_EP0_TRB;
    dwc.eps[0].maxpacket = 64U;
    dwc.eps[1].trb_dma = DMA_EP0_TRB;
    dwc.eps[1].maxpacket = 64U;
    dwc.eps[DWC3_EP_HID_IN].trb_dma = DMA_EP9_TRB;
    dwc.eps[DWC3_EP_HID_IN].maxpacket = 64U;
    dwc.eps[DWC3_EP_HID_IN].type = 3U;
    dwc.eps[DWC3_EP_HID_IN].binterval = 10U;

    dwc.speed = USB_SPEED_HIGH;
    reg = (dwc3_read32(DWC3_DCTL) & ~DWC3_DCTL_KEEP_CONNECT) | DWC3_DCTL_RUN_STOP;
    dwc3_write32(DWC3_DCTL, reg);
    for (retries = 5000U; retries > 0U; retries--) {
        if ((dwc3_read32(DWC3_DSTS) & DWC3_DSTS_DEVCTRLHLT) == 0UL)
            break;
    }

    (void)dwc3_send_ep_cmd(0U, DWC3_DEPCMD_DEPSTARTCFG, 0UL, 0UL, 0UL);
    for (i = 0U; i < dwc.num_eps; i++)
        (void)dwc3_send_ep_cmd(i, DWC3_DEPCMD_SETTRANSFRESOURCE, 1UL, 0UL, 0UL);

    dwc3_ep0_set_config(0U, DWC3_DEPCFG_ACTION_INIT);
    dwc3_write32(DWC3_DALEPENA, dwc3_read32(DWC3_DALEPENA) | 1UL);
    dwc3_ep0_set_config(1U, DWC3_DEPCFG_ACTION_INIT);
    dwc3_write32(DWC3_DALEPENA, dwc3_read32(DWC3_DALEPENA) | 2UL);
    dwc3_write32(DWC3_DALEPENA, DWC3_DALEPENA_ALL);

    dwc3_ep0_out_start();
    dwc3_write32(DWC3_DEVTEN, DWC3_DEVTEN_MASK);
    /* S-series sets REQP1P2P3 only (no SUSPHY bit 17). */
    dwc3_write32(DWC3_GUSB3PIPECTL0, dwc3_read32(DWC3_GUSB3PIPECTL0) | 0x01000000UL);

    XBYTE[REG_USB_GLUE_F082]   = 0x00U;
    XBYTE[REG_USB_STARTUP_WIN] = 0x3FU;
    XBYTE[REG_USB_GLUE_F215]   = 0x01U;
    XBYTE[REG_ISO_PKT_SIZE16]  = 0x00U;
    XBYTE[REG_SBLK_F73C]      |= 0x02U;
    XBYTE[REG_SBLK_F73D]      |= 0x03U;

    return 0U;
}

#endif /* MS_BANKED */
