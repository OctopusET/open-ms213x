/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "board.h"
#include "cfg.h"
#include "spi.h"
#include "dwc3.h"
#include "usb.h"
#include "usb_desc.h"
#include "hid.h"
#include "uvc.h"
#include "uac.h"

enum usb_std_req {
    USB_REQ_GET_STATUS        = 0x00,
    USB_REQ_CLEAR_FEATURE     = 0x01,
    USB_REQ_SET_FEATURE       = 0x03,
    USB_REQ_SET_ADDRESS       = 0x05,
    USB_REQ_GET_DESCRIPTOR    = 0x06,
    USB_REQ_GET_CONFIGURATION = 0x08,
    USB_REQ_SET_CONFIGURATION = 0x09,
    USB_REQ_GET_INTERFACE     = 0x0A,
    USB_REQ_SET_INTERFACE     = 0x0B,
    USB_REQ_SET_SEL           = 0x30,
    USB_REQ_SET_ISOCH_DELAY   = 0x31,
};

enum usb_desc_type {
    USB_DT_DEVICE             = 0x01,
    USB_DT_CONFIG             = 0x02,
    USB_DT_STRING             = 0x03,
    USB_DT_DEVICE_QUALIFIER   = 0x06,
    USB_DT_OTHER_SPEED_CONFIG = 0x07,
    USB_DT_BOS                = 0x0F,
    HID_DT_HID                = 0x21,
    HID_DT_REPORT             = 0x22,
};

#if MS_IS_S_SERIES
#define FLASH_SERIAL_ADDR           0x018040UL
#else
#define FLASH_SERIAL_ADDR           0x00FC40UL
#endif

__xdata struct usb_setup_pkt setup;

__xdata uint8_t dev_desc_ss[18];
__xdata uint8_t dev_desc_hs[18];
__xdata uint8_t str_product[36];
__xdata uint8_t str_serial_ss[USB_SERIAL_DESC_CAP];
__xdata uint8_t str_serial_hs[USB_SERIAL_DESC_CAP];
__xdata uint8_t str_audio_ss[38];
__xdata uint8_t str_audio_hs[38];
static __xdata uint8_t ep0_scratch[32];
#if !MS_BANKED
#if MS_ENABLE_SPI_UID
static __xdata uint8_t serial_tmp[32];
#else
static __xdata uint8_t serial_tmp[16];
#endif
#endif

uint8_t usb_active_hid_if(void) MS_NONBANKED
{
#if MS_IS_S_SERIES && MS_UAC_OUT
    return recovery_mode ? 0U : 5U;
#else
    return recovery_mode ? 0U : 4U;
#endif
}

uint8_t usb_active_num_if(void) MS_NONBANKED
{
#if MS_IS_S_SERIES && MS_UAC_OUT
    return recovery_mode ? 1U : 6U;
#else
    return recovery_mode ? 1U : 5U;
#endif
}

uint8_t usb_disconnecting(void) MS_NONBANKED
{
    if (reenum_pending)
        return 1U;
    if (cold_reset_pending != 0U)
        return 1U;
    return 0U;
}

static uint8_t usb_ep_to_slot(uint8_t ep_addr) MS_NONBANKED
{
    uint8_t num = ep_addr & 0x0FU;
    uint8_t dir = (ep_addr & 0x80U) ? 1U : 0U;

    return (uint8_t)((num << 1) | dir);
}

static void ep0_send_code(const __code uint8_t *src, uint16_t max_len) MS_NONBANKED
{
    if (setup.wLength > max_len)
        setup.wLength = max_len;
    dma_write_code(DMA_EP0_IN_BUF, src, setup.wLength);
}

static void ep0_send_xdata(const __xdata uint8_t *src, uint16_t max_len) MS_NONBANKED
{
    if (setup.wLength > max_len)
        setup.wLength = max_len;
    dma_write_xdata(DMA_EP0_IN_BUF, src, setup.wLength);
}

#if !MS_BANKED
static uint8_t boot_str_valid(uint16_t xaddr) MS_NONBANKED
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

static void load_utf16_from_boot(uint16_t xaddr, uint8_t n, __xdata uint8_t *dst) MS_NONBANKED
{
    *dst++ = (uint8_t)(n << 1);
    *dst++ = 0x03U;
    xaddr++;
    while (--n != 0U) {
        *dst++ = XBYTE[xaddr++];
        *dst++ = 0x00U;
    }
}

static uint8_t cfg_has_serial_override(void) MS_NONBANKED
{
    uint8_t i;

    for (i = 0U; i < 8U; i++) {
        if (cfg_live.serial_override[i] < '0' || cfg_live.serial_override[i] > '9')
            return 0U;
    }
    return 1U;
}

static void copy_code_x(__xdata uint8_t *dst, const __code uint8_t *src, uint8_t n) MS_NONBANKED
{
    while (n > 0U) {
        *dst++ = *src++;
        n--;
    }
}

static void fill_utf16_serial(uint8_t len, uint8_t rev_hs) MS_NONBANKED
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
#if MS_IS_S_SERIES
    uint8_t all_digits;
#endif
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
#if MS_IS_S_SERIES
        fill_utf16_serial(8U, 0U);
#else
        fill_utf16_serial(8U, 1U);
#endif
        return;
    }

#if MS_IS_S_SERIES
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
#else
    /* Read-only 8-byte serial at 0x00FC40; fallback to SPI UID (when enabled), then fixed string. */
    spi_read(FLASH_SERIAL_ADDR, 8U, serial_tmp);
    if (serial_tmp[0] != 0xFFU) {
        for (i = 0U; i < 8U; i++)
            serial_tmp[i] = (uint8_t)((serial_tmp[i] % 10U) + '0');
        fill_utf16_serial(8U, 1U);
#if MS_ENABLE_SPI_UID
    } else if (spi_read_uid(serial_tmp) != 0U) {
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
        fill_utf16_serial(8U, 1U);
    }
#endif
}
#endif /* !MS_BANKED */

static void handle_get_status(void) MS_NONBANKED
{
    uint8_t st = 0U;
    uint8_t slot;

    if (setup.wValue != 0U || setup.wLength == 0U) {
        dwc.ep0_stall = 1U;
        return;
    }

    if (setup.bmRequestType == 0x80U && setup.wIndex == 0U) {
        if (dwc.speed == USB_SPEED_SUPER) {
            if (dwc.lpm_u1 != 0U)
                st |= 0x04U;
            if (dwc.lpm_u2 != 0U)
                st |= 0x08U;
        }
    } else if (setup.bmRequestType == 0x81U
               && setup.wIndex_hi == 0U
               && setup.wIndex_lo < usb_active_num_if()) {
        st = 0U;
    } else if (setup.bmRequestType == 0x82U && setup.wIndex_hi == 0U) {
        slot = usb_ep_to_slot(setup.wIndex_lo);
        if (slot >= dwc.num_eps || !(dwc.eps[slot].flags & DWC3_EP_ENABLED)) {
            dwc.ep0_stall = 1U;
            return;
        }
        if (dwc.eps[slot].flags & DWC3_EP_STALL)
            st = 0x01U;
    } else {
        dwc.ep0_stall = 1U;
        return;
    }

    ep0_scratch[0] = st;
    ep0_scratch[1] = 0U;
    ep0_send_xdata(ep0_scratch, 2U);
}

static void handle_feature(uint8_t set) MS_NONBANKED
{
    uint8_t slot;

    if (setup.wLength != 0U) {
        dwc.ep0_stall = 1U;
        return;
    }

    if (setup.bmRequestType == 0x00U) {
        if (setup.wValue == 1U) {
            return;
        } else if (setup.wValue == 48U || setup.wValue == 49U) {
            if (dwc.usb_state != USB_STATE_CONFIGURED || dwc.speed != USB_SPEED_SUPER) {
                dwc.ep0_stall = 1U;
                return;
            }
            /* Track U1/U2 software bits without arming DCTL INITU1ENA/INITU2ENA. */
            if (setup.wValue == 48U)
                dwc.lpm_u1 = set;
            else
                dwc.lpm_u2 = set;
            return;
        } else if (setup.wValue == 2U && set != 0U
                   && setup.wIndex_lo == 0U
                   && setup.wIndex_hi >= 1U && setup.wIndex_hi <= 5U) {
            dwc.test_mode = 1U;
            dwc.test_mode_nr = setup.wIndex_hi;
            return;
        }
    } else if (setup.bmRequestType == 0x01U) {
        if (setup.wValue == 0U && setup.wIndex_lo < usb_active_num_if())
            return;
    } else if (setup.bmRequestType == 0x02U && setup.wValue == 0U && setup.wIndex_hi == 0U) {
        slot = usb_ep_to_slot(setup.wIndex_lo);
        if (slot < 2U) {
            if (set != 0U)
                dwc.ep0_stall = 1U;
            return;
        }
        if (slot < dwc.num_eps && (dwc.eps[slot].flags & DWC3_EP_ENABLED)
            && dwc.eps[slot].type != 1U) {
            if (set == 0U && slot == DWC3_EP_VIDEO_IN && !recovery_mode) {
                if (usb_disconnecting() != 0U) {
                    dwc.ep0_stall = 1U;
                    return;
                }
                uvc_on_ep7_clear_halt();
            } else {
                dwc3_ep_set_halt(slot, set);
            }
            return;
        }
    }

    dwc.ep0_stall = 1U;
}

static void handle_set_address(void) MS_NONBANKED
{
    uint32_t reg;

    if (setup.bmRequestType != 0x00U || setup.wValue >= 0x80U
        || setup.wIndex != 0U || setup.wLength != 0U) {
        dwc.ep0_stall = 1U;
        return;
    }

    reg = dwc3_read32(DWC3_DCFG);
    reg &= ~(0x7FUL << 3);
    reg |= ((uint32_t)setup.wValue_lo << 3);
    dwc3_write32(DWC3_DCFG, reg);
    (void)dwc3_read32(DWC3_DCFG);

    dwc.usb_state = (setup.wValue_lo == 0U) ? USB_STATE_DEFAULT : USB_STATE_ADDRESS;
}

static void handle_get_descriptor(void) MS_NONBANKED
{
    const __code uint8_t *src;
    uint16_t len;

    if (setup.bmRequestType == 0x80U) {
        switch (setup.wValue_hi) {
        case USB_DT_DEVICE:
            if (setup.wValue_lo != 0U)
                goto stall;
            ep0_send_xdata((dwc.speed == USB_SPEED_SUPER) ? dev_desc_ss : dev_desc_hs, 18U);
            return;

        case USB_DT_CONFIG:
            if (setup.wValue_lo != 0U)
                goto stall;
            if (recovery_mode)
                ep0_send_code(CFG_DESC_RECOVERY, CFG_DESC_RECOVERY_LEN);
#if MS_IS_S_SERIES
            else if (dwc.speed == USB_SPEED_SUPER)
                ep0_send_code(CFG_DESC_M5_SS, CFG_DESC_M5_SS_LEN);
            else
                ep0_send_code(CFG_DESC_M5_HS, CFG_DESC_M5_HS_LEN);
#else
            else if (dwc.speed == USB_SPEED_SUPER)
                ep0_send_code(CFG_DESC_M3_SS, CFG_DESC_M3_SS_LEN);
            else
                ep0_send_code(CFG_DESC_M3_HS, CFG_DESC_M3_HS_LEN);
#endif
            return;

        case USB_DT_STRING:
            if (setup.wValue_lo == 0U) {
                ep0_send_code(STR_LANGID, sizeof(STR_LANGID));
                return;
            }
            if (setup.wIndex == 0U)
                goto stall;
            if (setup.wValue_lo == 1U) {
                ep0_send_code(STR_MFG, sizeof(STR_MFG));
                return;
            }
            if (setup.wValue_lo == 2U || setup.wValue_lo == 5U) {
                ep0_send_xdata(str_product, str_product[0]);
                return;
            }
            if (setup.wValue_lo == 3U || setup.wValue_lo == 7U) {
                if (dwc.speed == USB_SPEED_SUPER)
                    ep0_send_xdata(str_serial_ss, str_serial_ss[0]);
                else
                    ep0_send_xdata(str_serial_hs, str_serial_hs[0]);
                return;
            }
            if (setup.wValue_lo == 4U && !recovery_mode) {
                if (dwc.speed == USB_SPEED_SUPER)
                    ep0_send_xdata(str_audio_ss, str_audio_ss[0]);
                else
                    ep0_send_xdata(str_audio_hs, str_audio_hs[0]);
                return;
            }
            goto stall;

        case USB_DT_DEVICE_QUALIFIER:
            if (setup.wValue_lo != 0U || dwc.speed == USB_SPEED_SUPER)
                goto stall;
            if (recovery_mode)
                ep0_send_code(DEV_QUAL_DESC_REC, sizeof(DEV_QUAL_DESC_REC));
            else
                ep0_send_code(DEV_QUAL_DESC, sizeof(DEV_QUAL_DESC));
            return;

        case USB_DT_OTHER_SPEED_CONFIG:
            if (setup.wValue_lo != 0U || dwc.speed == USB_SPEED_SUPER)
                goto stall;
            /* Stream directly from __code into DMA and patch bDescriptorType in place. */
            if (recovery_mode) {
                src = CFG_DESC_RECOVERY;
                len = CFG_DESC_RECOVERY_LEN;
            } else {
#if MS_IS_S_SERIES
                src = CFG_DESC_M5_HS;
                len = CFG_DESC_M5_HS_LEN;
#else
                src = CFG_DESC_M3_HS;
                len = CFG_DESC_M3_HS_LEN;
#endif
            }
            if (setup.wLength > len)
                setup.wLength = len;
            dma_write_code(DMA_EP0_IN_BUF, src, setup.wLength);
            if (setup.wLength >= 2U) {
                ep0_scratch[0] = src[0];
                ep0_scratch[1] = USB_DT_OTHER_SPEED_CONFIG;
                ep0_scratch[2] = src[2];
                ep0_scratch[3] = src[3];
                dma_write_xdata(DMA_EP0_IN_BUF, ep0_scratch, 4U);
            }
            return;

        case USB_DT_BOS:
            if (setup.wValue_lo != 0U || dwc.speed != USB_SPEED_SUPER)
                goto stall;
            ep0_send_code(BOS_DESC, sizeof(BOS_DESC));
            return;

        default:
            goto stall;
        }
    }

    if (setup.bmRequestType == 0x81U) {
        if (setup.wIndex_hi != 0U || setup.wIndex_lo != usb_active_hid_if()
            || setup.wValue_lo != 0U)
            goto stall;
        if (setup.wValue_hi == HID_DT_HID) {
            if (recovery_mode)
                ep0_send_code(&CFG_DESC_RECOVERY[18], 9U);
#if MS_IS_S_SERIES
            else
                ep0_send_code(&CFG_DESC_M5_SS[CFG_DESC_M5_SS_HID_OFS], 9U);
#else
            else
                ep0_send_code(&CFG_DESC_M3_SS[CFG_DESC_M3_SS_HID_OFS], 9U);
#endif
            return;
        }
        if (setup.wValue_hi == HID_DT_REPORT) {
#if MS_IS_S_SERIES
            /* Unified 54 B numbered Report ID 1 across SS, HS, FS, and recovery. */
            ep0_send_code(HID_REPORT_VS, HID_REPORT_VS_LEN);
#else
            if (recovery_mode)
                ep0_send_code(HID_REPORT_VS, HID_REPORT_VS_LEN);
            else
                ep0_send_code(HID_REPORT_ALT, HID_REPORT_ALT_LEN);
#endif
            return;
        }
    }

stall:
    dwc.ep0_stall = 1U;
}

static void handle_set_configuration(void) MS_NONBANKED
{
    uint32_t reg;

    if (setup.bmRequestType != 0x00U || setup.wIndex != 0U || setup.wLength != 0U
        || dwc.usb_state == USB_STATE_DEFAULT || setup.wValue > 1U) {
        dwc.ep0_stall = 1U;
        return;
    }

    dwc.lpm_u1 = 0U;
    dwc.lpm_u2 = 0U;

    if (setup.wValue == 0U) {
#if MS_IS_S_SERIES && MS_UAC_OUT
        dwc3_audio_out_disable();
#endif
        dwc3_audio_in_disable();
        dwc3_video_in_disable();
        dwc3_hid_in_disable();
        hid_reset_xfer();
        if (!recovery_mode) {
            uac_on_set_config(0U);
            uvc_on_set_config(0U);
        }
        dwc.usb_state = USB_STATE_ADDRESS;
    } else {
        if (usb_disconnecting() != 0U) {
            dwc.ep0_stall = 1U;
            return;
        }
        reg = dwc3_read32(DWC3_DCTL);
        reg &= ~((1UL << 9) | (1UL << 10) | (1UL << 11) | (1UL << 12));
        dwc3_dctl_write_safe(reg);
        dwc.usb_state = USB_STATE_CONFIGURED;
        dwc3_video_in_enable();
        if (!(dwc.eps[DWC3_EP_AUDIO_IN].flags & DWC3_EP_ENABLED))
            dwc3_audio_in_enable();
#if MS_IS_S_SERIES && MS_UAC_OUT
        if (!(dwc.eps[DWC3_EP_AUDIO_OUT].flags & DWC3_EP_ENABLED))
            dwc3_audio_out_enable();
#endif
        if (!recovery_mode) {
            uac_on_set_config(1U);
            uvc_on_set_config(1U);
        }
        dwc3_hid_in_enable();
    }
}

void usb_setup_dispatch(void) MS_NONBANKED
{
    uint8_t req_type = setup.bmRequestType & 0x60U;

    if (req_type == 0x00U) {
        switch (setup.bRequest) {
        case USB_REQ_GET_STATUS:
            handle_get_status();
            return;
        case USB_REQ_CLEAR_FEATURE:
            handle_feature(0U);
            return;
        case USB_REQ_SET_FEATURE:
            handle_feature(1U);
            return;
        case USB_REQ_SET_ADDRESS:
            handle_set_address();
            return;
        case USB_REQ_GET_DESCRIPTOR:
            handle_get_descriptor();
            return;
        case USB_REQ_GET_CONFIGURATION:
            if (setup.bmRequestType != 0x80U || setup.wValue != 0U || setup.wIndex != 0U
                || setup.wLength == 0U || dwc.usb_state == USB_STATE_DEFAULT)
                goto stall;
            ep0_scratch[0] = (dwc.usb_state == USB_STATE_CONFIGURED) ? 1U : 0U;
            ep0_send_xdata(ep0_scratch, 1U);
            return;
        case USB_REQ_SET_CONFIGURATION:
            handle_set_configuration();
            return;
        case USB_REQ_GET_INTERFACE:
            if (setup.bmRequestType != 0x81U || dwc.usb_state != USB_STATE_CONFIGURED
                || setup.wValue != 0U || setup.wIndex_hi != 0U
                || setup.wIndex_lo >= usb_active_num_if() || setup.wLength == 0U)
                goto stall;
            if (!recovery_mode && setup.wIndex_lo == UAC_IF_AS)
                ep0_scratch[0] = alt_aud;
#if MS_IS_S_SERIES && MS_UAC_OUT
            else if (!recovery_mode && setup.wIndex_lo == UAC_IF_AS_OUT)
                ep0_scratch[0] = alt_aud_out;
#endif
            else
                ep0_scratch[0] = 0U;
            ep0_send_xdata(ep0_scratch, 1U);
            return;
        case USB_REQ_SET_INTERFACE:
            if (setup.bmRequestType != 0x01U || dwc.usb_state != USB_STATE_CONFIGURED
                || setup.wIndex_hi != 0U || setup.wIndex_lo >= usb_active_num_if()
                || setup.wLength != 0U)
                goto stall;
            if (!recovery_mode && setup.wIndex_lo == UAC_IF_AS) {
                if (setup.wValue_hi != 0U || usb_disconnecting() != 0U)
                    goto stall;
                uac_on_set_interface(setup.wValue_lo);
                return;
            }
#if MS_IS_S_SERIES && MS_UAC_OUT
            if (!recovery_mode && setup.wIndex_lo == UAC_IF_AS_OUT) {
                if (setup.wValue_hi != 0U || usb_disconnecting() != 0U)
                    goto stall;
                uac_on_set_interface_out(setup.wValue_lo);
                return;
            }
#endif
            if (setup.wValue != 0U)
                goto stall;
            return;
        case USB_REQ_SET_SEL:
            if (setup.bmRequestType != 0x00U || setup.wValue != 0U
                || setup.wIndex != 0U || setup.wLength != 6U)
                goto stall;
            return;
        case USB_REQ_SET_ISOCH_DELAY:
            if (setup.bmRequestType != 0x00U || setup.wIndex != 0U || setup.wLength != 0U)
                goto stall;
            return;
        default:
            goto stall;
        }
    }

    if (req_type == 0x20U && (setup.bmRequestType & 0x1FU) == 0x01U) {
        if (!recovery_mode && setup.wIndex_lo == UVC_IF_VC) {
            uvc_vc_setup();
            return;
        }
        if (!recovery_mode && setup.wIndex_lo == UVC_IF_VS) {
            uvc_vs_setup();
            return;
        }
        if (!recovery_mode && setup.wIndex_lo == UAC_IF_AC) {
            uac_ac_setup();
            return;
        }
        if (setup.wIndex_hi == 0U && setup.wIndex_lo == usb_active_hid_if()) {
            hid_class_setup();
            return;
        }
    }

stall:
    dwc.ep0_stall = 1U;
}

void usb_ep0_out_complete(void) MS_NONBANKED
{
    uint8_t req_type = setup.bmRequestType & 0x60U;

    if (req_type == 0x00U && setup.bRequest == USB_REQ_SET_SEL) {
        dma_read_xdata(DMA_EP0_OUT_BUF, ep0_scratch, 6U);
        return;
    }

    if (req_type == 0x20U && (setup.bmRequestType & 0x1FU) == 0x01U) {
        if (!recovery_mode && setup.wIndex_lo == UVC_IF_VC) {
            uvc_vc_out_complete();
            return;
        }
        if (!recovery_mode && setup.wIndex_lo == UVC_IF_VS) {
            uvc_vs_out_complete();
            return;
        }
        if (!recovery_mode && setup.wIndex_lo == UAC_IF_AC) {
            uac_ac_out_complete();
            return;
        }
        if (setup.wIndex_hi == 0U && setup.wIndex_lo == usb_active_hid_if()) {
            hid_class_out_complete();
            return;
        }
    }

    dwc.ep0_stall = 1U;
}
