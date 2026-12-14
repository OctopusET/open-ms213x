/* SPDX-License-Identifier: GPL-2.0-only */
/* Boot-only DWC3 and USB descriptor initialization placed in BANK1 on S-series
 * banked builds (never reachable from usb_isr, frees ~2 KiB of HOME headroom). */

#include "ms213x.h"
#include "reg_sys.h"
#include "config.h"

#if MS_BANKED

#include "board.h"
#include "cfg.h"
#include "spi.h"
#include "dwc3.h"
#include "usb.h"
#include "usb_desc.h"

#define FLASH_SERIAL_ADDR               0x018040UL

static __xdata uint8_t serial_tmp[32];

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

    /* Clear PHY suspend bits before core soft reset (Linux drivers/usb/dwc3/core.c). */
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

static uint8_t boot_str_valid(uint16_t xaddr) MS_SAMEBANK
{
    uint8_t n = XBYTE[xaddr];
    uint8_t i;
    uint8_t ch;

    if (n < 2U || n > 16U)
        return 0U;
    for (i = 1U; i < n; i++) {
        ch = XBYTE[xaddr + i];
        if (ch < 0x20U || ch > 0x7EU)
            return 0U;
    }
    return n;
}

static void load_utf16_from_boot(uint16_t xaddr, uint8_t n, __xdata uint8_t *dst) MS_SAMEBANK
{
    *dst++ = (uint8_t)(n << 1);
    *dst++ = 0x03U;
    xaddr++;
    while (--n != 0U) {
        *dst++ = XBYTE[xaddr++];
        *dst++ = 0x00U;
    }
}

static uint8_t cfg_has_serial_override(void) MS_SAMEBANK
{
    uint8_t i;

    for (i = 0U; i < 8U; i++) {
        if (cfg_live.serial_override[i] < '0' || cfg_live.serial_override[i] > '9')
            return 0U;
    }
    return 1U;
}

static void copy_code_x(__xdata uint8_t *dst, const __code uint8_t *src, uint8_t n) MS_SAMEBANK
{
    while (n > 0U) {
        *dst++ = *src++;
        n--;
    }
}

#if MS_ENABLE_SPI_UID
static uint8_t spi_read_uid(__xdata uint8_t *dst) MS_SAMEBANK
{
    uint8_t i;
    uint8_t or_acc = 0U;
    uint8_t and_acc = 0xFFU;

    /* Release continuous-read / QPI mode before JEDEC 0x4B. */
    P2_2 = 0;
    for (i = 0U; i < 8U; i++)
        (void)spi_xfer_byte(0xFFU);
    P2_2 = 1;
    NOP();
    NOP();
    NOP();
    NOP();

    P2_2 = 0;
    (void)spi_xfer_byte(0x4BU);
    (void)spi_xfer_byte(0x00U);
    (void)spi_xfer_byte(0x00U);
    (void)spi_xfer_byte(0x00U);
    (void)spi_xfer_byte(0xFFU);
    for (i = 0U; i < 16U; i++) {
        uint8_t b = spi_xfer_byte(0xFFU);
        *dst++ = b;
        or_acc |= b;
        and_acc &= b;
    }
    P2_2 = 1;
    return (or_acc != 0U && and_acc != 0xFFU) ? 1U : 0U;
}
#endif

static void fill_utf16_serial(uint8_t len, uint8_t rev_hs) MS_SAMEBANK
{
    uint8_t i;
    uint8_t o = 2U;
    uint8_t r = len;

    str_serial_ss[0] = (uint8_t)(2U + (len << 1));
    str_serial_ss[1] = 0x03U;
    str_serial_hs[0] = str_serial_ss[0];
    str_serial_hs[1] = 0x03U;
    for (i = 0U; i < len; i++) {
        r--;
        str_serial_ss[o] = serial_tmp[i];
        str_serial_ss[o + 1U] = 0x00U;
        str_serial_hs[o] = serial_tmp[rev_hs ? r : i];
        str_serial_hs[o + 1U] = 0x00U;
        o += 2U;
    }
}

void usb_descriptors_init(void)
{
    uint8_t all_digits;
    uint8_t i;
    uint8_t n;

    if (recovery_mode) {
        /* Recovery mode ignores flash header VID/PID/product and uses fixed strings. */
        copy_code_x(dev_desc_ss, DEV_DESC_REC_SS, 18U);
        copy_code_x(dev_desc_hs, DEV_DESC_REC_HS, 18U);
        copy_code_x(str_product, STR_PROD_RECOVERY, STR_PROD_RECOVERY_LEN);
        copy_code_x(str_serial_ss, STR_SERIAL_RECOVERY, 18U);
        copy_code_x(str_serial_hs, STR_SERIAL_RECOVERY, 18U);
        return;
    }

    copy_code_x(dev_desc_ss, DEV_DESC_SS_INIT, 18U);
    copy_code_x(dev_desc_hs, DEV_DESC_HS_INIT, 18U);

    /* Apply optional BE16 VID/PID overrides from read-only boot header mirror. */
    if (XBYTE[XRAM_BOOT_HDR_VID] != 0xFFU || XBYTE[XRAM_BOOT_HDR_VID + 1U] != 0xFFU) {
        dev_desc_ss[8]  = XBYTE[XRAM_BOOT_HDR_VID + 1U];
        dev_desc_ss[9]  = XBYTE[XRAM_BOOT_HDR_VID];
        dev_desc_hs[8]  = XBYTE[XRAM_BOOT_HDR_VID + 1U];
        dev_desc_hs[9]  = XBYTE[XRAM_BOOT_HDR_VID];
    }
    if (XBYTE[XRAM_BOOT_HDR_PID] != 0xFFU || XBYTE[XRAM_BOOT_HDR_PID + 1U] != 0xFFU) {
        dev_desc_ss[10] = XBYTE[XRAM_BOOT_HDR_PID + 1U];
        dev_desc_ss[11] = XBYTE[XRAM_BOOT_HDR_PID];
        dev_desc_hs[10] = XBYTE[XRAM_BOOT_HDR_PID + 1U];
        dev_desc_hs[11] = XBYTE[XRAM_BOOT_HDR_PID];
    }

    /* Product string from X:0x1FE0 (length byte includes itself, 2..16). */
    n = boot_str_valid(XRAM_BOOT_HDR_VIDEO_STR);
    if (n != 0U)
        load_utf16_from_boot(XRAM_BOOT_HDR_VIDEO_STR, n, str_product);
    else
        copy_code_x(str_product, STR_PROD_DEFAULT, (uint8_t)sizeof(STR_PROD_DEFAULT));

    /* Audio function string from X:0x1FF0, fallback USB3/USB2 Digital Audio. */
    n = boot_str_valid(XRAM_BOOT_HDR_AUDIO_STR);
    if (n != 0U) {
        load_utf16_from_boot(XRAM_BOOT_HDR_AUDIO_STR, n, str_audio_ss);
        load_utf16_from_boot(XRAM_BOOT_HDR_AUDIO_STR, n, str_audio_hs);
    } else {
        copy_code_x(str_audio_ss, STR_AUDIO_SS_DEFAULT, (uint8_t)sizeof(STR_AUDIO_SS_DEFAULT));
        copy_code_x(str_audio_hs, STR_AUDIO_HS_DEFAULT, (uint8_t)sizeof(STR_AUDIO_HS_DEFAULT));
    }

    if (cfg_has_serial_override() != 0U) {
        for (i = 0U; i < 8U; i++)
            serial_tmp[i] = cfg_live.serial_override[i];
        fill_utf16_serial(8U, 0U);
        return;
    }

    /* Read-only 16-byte ASCII decimal serial at 0x018040; fallback if blank/non-digit. */
    spi_read(FLASH_SERIAL_ADDR, 16U, serial_tmp);
    all_digits = 1U;
    for (i = 0U; i < 16U; i++) {
        if (serial_tmp[i] < '0' || serial_tmp[i] > '9') {
            all_digits = 0U;
            break;
        }
    }
    if (all_digits != 0U) {
#if MS_UAC_6CH
        /* Perturb last digit (+1 for 16-bit 6ch, +2 for 24-bit 6ch) to bust Windows cache. */
        {
            uint8_t d = (uint8_t)(serial_tmp[15] + (MS_UAC_6CH_24BIT ? 2U : 1U));
            serial_tmp[15] = (d > '9') ? (uint8_t)(d - 10U) : d;
        }
#endif
        fill_utf16_serial(16U, 0U);
#if MS_ENABLE_SPI_UID
    } else if (spi_read_uid(serial_tmp) != 0U) {
#if MS_UAC_6CH
        /* Perturb last hex nibble (+1 for 16-bit 6ch, +2 for 24-bit 6ch) to bust Windows cache. */
        serial_tmp[15] = (uint8_t)((serial_tmp[15] & 0xF0U)
            | ((serial_tmp[15] + (MS_UAC_6CH_24BIT ? 2U : 1U)) & 0x0FU));
#endif
        i = 32U;
        while (i > 0U) {
            uint8_t c;
            i--;
            c = serial_tmp[i >> 1];
            c = ((i & 1U) == 0U) ? (uint8_t)(c >> 4) : (uint8_t)(c & 0x0FU);
            serial_tmp[i] = (c < 10U) ? (uint8_t)(c + '0') : (uint8_t)(c + ('A' - 10U));
        }
        fill_utf16_serial(32U, 0U);
#endif
    } else {
        copy_code_x(serial_tmp, STR_SERIAL_FALLBACK, 8U);
#if MS_UAC_6CH
        {
            uint8_t d = (uint8_t)(serial_tmp[7] + (MS_UAC_6CH_24BIT ? 2U : 1U));
            serial_tmp[7] = (d > '9') ? (uint8_t)(d - 10U) : d;
        }
#endif
        fill_utf16_serial(8U, 1U);
    }
}

#endif /* MS_BANKED */
