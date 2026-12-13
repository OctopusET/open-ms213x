/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_hdmi_rx.h"
#include "board.h"
#include "hdmi_rx.h"
#if MS_HAS_HDMI_TX
#include "edid_filter.h"
#endif

#define EDID_SIZE               256U
#define EDID_GATE_OPEN          0x80U
#define HPD_HOLD_TICKS_BOOT     10U
#define HPD_PIN_BIT             0x08U
#define HDMI_SETUP_HPD_BIT      1UL
#define SCDC_RESET_BIT          2UL

/* Open EDID 1.3 + CTA-861 Rev 3 fallback (256 B in __code, 0 B XRAM).
 * Verified edid-decode 1.32.0 --check PASS (0 Warnings, 0 Failures). */
const __code uint8_t fallback_edid[EDID_SIZE] = {
    /* Block 0: EDID 1.3 Base (checksum 0x7B) */
    0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x3D, 0xB3, 0x31, 0x21, 0x00, 0x00, 0x00, 0x00,
    0x2F, 0x24, 0x01, 0x03, 0x80, 0x40, 0x24, 0x78, 0x0E, 0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26,
    0x0F, 0x50, 0x54, 0x21, 0x08, 0x00, 0x81, 0x80, 0xA9, 0x40, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40, 0x58, 0x2C,
    0x45, 0x00, 0x80, 0x68, 0x21, 0x00, 0x00, 0x1E, 0x00, 0x00, 0x00, 0xFD, 0x00, 0x18, 0x78, 0x0F,
    0x87, 0x1E, 0x00, 0x0A, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x00, 0x00, 0x00, 0xFC, 0x00, 0x4D,
    0x53, 0x32, 0x31, 0x33, 0x31, 0x20, 0x4F, 0x70, 0x65, 0x6E, 0x0A, 0x20, 0x00, 0x00, 0x00, 0x10,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x7B,
    /* Block 1: CTA-861 Rev 3 Extension (checksum 0x44 for 2ch, 0x32 for 6ch) */
    0x02, 0x03, 0x37, 0xF1, 0x53, 0x10, 0x1F, 0x22, 0x20, 0x3F, 0x40, 0x04, 0x13, 0x3E, 0x2F, 0x29,
#if MS_IS_S_SERIES && MS_UAC_6CH
    0x02, 0x11, 0x01, 0x5F, 0x5E, 0x5D, 0x64, 0x62, 0x23, 0x0D, 0x07, 0x07, 0x83, 0x0F, 0x00, 0x00,
#else
    0x02, 0x11, 0x01, 0x5F, 0x5E, 0x5D, 0x64, 0x62, 0x23, 0x09, 0x07, 0x07, 0x83, 0x01, 0x00, 0x00,
#endif
    0x6E, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x00, 0x3C, 0x20, 0x00, 0x80, 0x01, 0x02, 0x03, 0x04, 0xE2,
    0x00, 0xCA, 0xE4, 0x0E, 0x61, 0x60, 0x66, 0x56, 0x5E, 0x00, 0xA0, 0xA0, 0xA0, 0x29, 0x50, 0x30,
    0x20, 0x35, 0x00, 0x80, 0x68, 0x21, 0x00, 0x00, 0x1A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
#if MS_IS_S_SERIES && MS_UAC_6CH
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x32
#else
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x44
#endif
};

__xdata uint8_t edid_runtime_override;
static __xdata uint8_t hpd_hold_ticks;
static __xdata uint8_t src_det_last;

/* HPD control: dropping HPD also pulses SCDC_CONFIG bit 1 to clear stale SCDC state. */
void hdmi_rx_hpd_set(uint8_t ready)
{
    if (ready != 0U) {
        XBYTE[REG_RX_SYS_F063] |= HPD_PIN_BIT;
        hdmi_rx_set_bits32(REG_HDMI_SETUP_CTRL, HDMI_SETUP_HPD_BIT);
    } else {
        XBYTE[REG_RX_SYS_F063] &= (uint8_t)~HPD_PIN_BIT;
        hdmi_rx_clear_bits32(REG_HDMI_SETUP_CTRL, HDMI_SETUP_HPD_BIT);
        hdmi_rx_set_bits32(REG_SCDC_CONFIG, SCDC_RESET_BIT);
        delay_units(10U);
        hdmi_rx_clear_bits32(REG_SCDC_CONFIG, SCDC_RESET_BIT);
    }
}

void edid_load_fallback_ram(void)
{
    const volatile __code uint8_t *src = fallback_edid;
    uint16_t i;
    uint8_t b;

    XBYTE[REG_EDID_GATE] |= EDID_GATE_OPEN;
    for (i = 0U; i < EDID_SIZE; i++) {
        b = src[i];
        XBYTE[REG_EDID_RAM + i] = b;
        XBYTE[XRAM_EDID_SHADOW + i] = b;
    }
    XBYTE[REG_EDID_GATE] &= (uint8_t)~EDID_GATE_OPEN;
}

void edid_sync_src_det(uint8_t src_det)
{
    src_det_last = src_det;
    hpd_hold_ticks = 0U;
}

void edid_init(void)
{
    /* SW_RST already cleared HDMI_SETUP_CTRL[0]; keep HPD pin low while loading EDID RAM. */
    XBYTE[REG_RX_SYS_F063] &= (uint8_t)~HPD_PIN_BIT;
    edid_load_fallback_ram();

    /* Non-blocking 100 ms boot HPD hold avoids stalling USB enumeration. */
    edid_runtime_override = 0U;
    hpd_hold_ticks = HPD_HOLD_TICKS_BOOT;
    src_det_last = 0U;
}

static uint8_t edid_stage_valid(void) MS_SAMEBANK
{
    uint8_t i;
    uint8_t sum;

    if (XBYTE[XRAM_EDID_STAGE] != 0x00U || XBYTE[XRAM_EDID_STAGE + 7U] != 0x00U)
        return 0U;
    for (i = 1U; i < 7U; i++) {
        if (XBYTE[XRAM_EDID_STAGE + i] != 0xFFU)
            return 0U;
    }

    sum = 0U;
    for (i = 0U; i < 128U; i++)
        sum = (uint8_t)(sum + XBYTE[XRAM_EDID_STAGE + i]);
    if (sum != 0U)
        return 0U;

    if (XBYTE[XRAM_EDID_STAGE + 126U] >= 1U) {
        sum = 0U;
        for (i = 0U; i < 128U; i++)
            sum = (uint8_t)(sum + XBYTE[XRAM_EDID_STAGE + 128U + i]);
        if (sum != 0U)
            return 0U;
    } else {
        for (i = 0U; i < 128U; i++)
            XBYTE[XRAM_EDID_STAGE + 128U + i] = 0x00U;
    }
    return 1U;
}

void edid_apply_runtime_cmd(uint8_t action, uint8_t hold_ticks)
{
    uint8_t hold = hold_ticks;
    uint16_t i;
    uint8_t b;

    if (hold == 0U)
        hold = 30U;
    else if (hold < 10U)
        hold = 10U;
    else if (hold > 100U)
        hold = 100U;

    if (action == 1U) {
        if (edid_stage_valid() == 0U)
            return;
        hdmi_rx_hpd_set(0U);
        XBYTE[REG_EDID_GATE] |= EDID_GATE_OPEN;
        for (i = 0U; i < EDID_SIZE; i++) {
            b = XBYTE[XRAM_EDID_STAGE + i];
            XBYTE[REG_EDID_RAM + i] = b;
            XBYTE[XRAM_EDID_SHADOW + i] = b;
        }
        XBYTE[REG_EDID_GATE] &= (uint8_t)~EDID_GATE_OPEN;
        edid_runtime_override = 1U;
    } else if (action == 0U) {
        edid_runtime_override = 0U;
        hdmi_rx_hpd_set(0U);
        edid_load_fallback_ram();
    } else if (action == 2U) {
        hdmi_rx_hpd_set(0U);
    } else {
        return;
    }

#if MS_HAS_HDMI_TX
    edid_filter_on_runtime_cmd(action, hold);
#else
    hpd_hold_ticks = hold;
#endif
}

void edid_poll_hpd(void)
{
    uint8_t src_det = (XBYTE[REG_SRC_DETECT] & 0x01U) ? 1U : 0U;

    if (hpd_hold_ticks > 0U) {
        hpd_hold_ticks--;
        if (hpd_hold_ticks == 0U) {
            src_det_last = src_det;
            if (src_det != 0U || (hdmi_rx_read32(REG_HDMI_SETUP_CTRL) & HDMI_SETUP_HPD_BIT) != 0UL)
                hdmi_rx_hpd_set(src_det);
        }
        return;
    }

    if (src_det != src_det_last) {
        src_det_last = src_det;
        hdmi_rx_hpd_set(src_det);
    }
}
