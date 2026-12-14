/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef REG_SYS_H
#define REG_SYS_H

#include "config.h"

#if MS_IS_S_SERIES
/* S-series 6x fractional-N PLL slots (base 0xD100 + 0x40 * n, n = 0..5, 4 is unpopulated) */
#define REG_SPLL_BASE           0xD100U
#define REG_SPLL_STRIDE         0x0040U

enum spll_off {
    SPLL_OFF_CTL         = 0x00,
    SPLL_OFF_CTL1        = 0x01,
    SPLL_OFF_CTL3        = 0x03,
    SPLL_OFF_POSTDIV_SEL = 0x05,
    SPLL_OFF_FRAC_EN     = 0x07,
    SPLL_OFF_NINT        = 0x08,
    SPLL_OFF_FRAC        = 0x09,
    SPLL_OFF_CTL15       = 0x0F,
    SPLL_OFF_CTL16       = 0x10,
    SPLL_OFF_STATUS      = 0x16,
};
#else
/* Non-S integer PLL slots: slot 1 (USB/system 250 MHz) and slot 2 (video 180/210 MHz) */
#define REG_PLL1_BASE           0xD110U
#define REG_PLL2_BASE           0xD120U

enum pll_off {
    PLL_OFF_CTL     = 0x00,
    PLL_OFF_PREDIV  = 0x01,
    PLL_OFF_FB_LSB  = 0x02,
    PLL_OFF_FB_HI   = 0x03,
    PLL_OFF_POSTDIV = 0x04,
    PLL_OFF_SEED7   = 0x07,
    PLL_OFF_SEED8   = 0x08,
    PLL_OFF_PROF9   = 0x09,
    PLL_OFF_PROF10  = 0x0A,
    PLL_OFF_LOCK    = 0x0B,
};

/* Non-S fractional-N pixel clock PLL (slot 4) */
#define REG_FRACPLL_CTL         0xD140U
#define REG_FRACPLL_CTL1        0xD141U
#define REG_FRACPLL_CTL3        0xD143U
#define REG_FRACPLL_POSTDIV_SEL 0xD145U
#define REG_FRACPLL_FRAC_EN     0xD147U
#define REG_FRACPLL_NINT        0xD148U
#define REG_FRACPLL_FRAC        0xD149U
#define REG_FRACPLL_CTL15       0xD14FU
#define REG_FRACPLL_CTL16       0xD150U
#define REG_FRACPLL_STATUS      0xD156U

/* Non-S V2 boot remap, CPU clock select, and MCU reset registers (0xFF11..0xFFFF) */
#define REG_V2_BOOT_REMAP       0xFF11U
#define REG_V2_RST_CTL          0xFF12U
#define REG_V2_CPU_CLK_SEL      0xFF13U
#define REG_V2_MCU_RESET        0xFFFFU
#endif

/* System control, clocks, pads, timers, paged SDRAM window, and EDID gate */
#define REG_SYS_F003            0xF003U
#define REG_SYS_F004            0xF004U
#define REG_SYS_GATE            0xF005U
#define REG_PIXCLK_DIV          0xF006U
#define REG_CAPTURE_CTL         0xF007U
#define REG_SYS_F008            0xF008U
#define REG_USB_RST_CTL         0xF00BU
#define REG_SYS_F00C            0xF00CU
#define REG_SYS_F00D            0xF00DU
#define REG_CLK_GATE            0xF00EU
#define REG_PAD_F010            0xF010U
#define REG_PAD_F011            0xF011U
#define REG_PAD_F012            0xF012U
#define REG_PAD_F013            0xF013U
#define REG_PATH_STATE          0xF014U
#define REG_UNIT_OFF            0xF015U
#define REG_DDC_PAD_F016        0xF016U
#define REG_PAD_F017            0xF017U
#define REG_PAD_F018            0xF018U
#define REG_PAD_F019            0xF019U
#define REG_PAD_F01A            0xF01AU
#define REG_PAD_F01B            0xF01BU
#define REG_PAD_F01C            0xF01CU
#define REG_PAD_F01D            0xF01DU
#define REG_PIN_MUX             0xF01FU
#define REG_SRC_DETECT          0xF024U
#define REG_SLOT_PWR1           0xF026U
#define REG_SLOT_PWR2           0xF027U
#define REG_SLOT_HOLD           0xF028U
#define REG_TIMER0_EN           0xF051U
#define REG_TIMER0_RELOAD_L     0xF052U
#define REG_TIMER0_RELOAD_H     0xF053U
#define REG_TIMER0_PEND_CLR     0xF054U
#define REG_INT1_PEND_CLR       0xF055U
#define REG_WIN_PAGE_LO         0xF057U
#define REG_WIN_PAGE_HI         0xF058U
#define XRAM_SDRAM_WIN_BASE     0x8000U
#define REG_RX_SYS_F060         0xF060U
#define REG_RX_SYS_F061         0xF061U
#define REG_EDID_GATE           0xF062U
#define REG_RX_SYS_F063         0xF063U
#define REG_RX_SYS_F065         0xF065U
#define REG_USB_GLUE_F082       0xF082U

/* USB audio/video hardware streamers (non-S: 0xF100, S-series: 0xF700) */
#if MS_IS_S_SERIES
#define REG_USB_STRM_BASE       0xF700U
#define REG_SBLK_F73C           0xF73CU
#define REG_SBLK_F73D           0xF73DU
#else
#define REG_USB_STRM_BASE       0xF100U
#endif
#define REG_AUD_SBLK_CTL        (REG_USB_STRM_BASE + 0x00U)
#define REG_AUD_SBLK_BUF        (REG_USB_STRM_BASE + 0x02U)
#define REG_AUD_SBLK_LEN        (REG_USB_STRM_BASE + 0x04U)
#define REG_AUD_SBLK_XFER       (REG_USB_STRM_BASE + 0x06U)
#define REG_AUD_SBLK_TRB        (REG_USB_STRM_BASE + 0x08U)
#define REG_SBLK_EVBUF_L        (REG_USB_STRM_BASE + 0x0CU)
#define REG_SBLK_EVBUF_H        (REG_USB_STRM_BASE + 0x0DU)
#define REG_ISO_CTL             (REG_USB_STRM_BASE + 0x20U)
#define REG_ISO_DMA_ADDR        (REG_USB_STRM_BASE + 0x22U)
#define REG_ISO_WINDOW          (REG_USB_STRM_BASE + 0x24U)
#define REG_ISO_BYTES           (REG_USB_STRM_BASE + 0x26U)
#define REG_ISO_BUF_ADDR        (REG_USB_STRM_BASE + 0x28U)
#define REG_ISO_PKT_SIZE16      (REG_USB_STRM_BASE + 0x2AU)
#if MS_IS_S_SERIES && MS_UAC_OUT
#define REG_AUD_OUT_SBLK_CTL    (REG_USB_STRM_BASE + 0x40U)
#define REG_AUD_OUT_SBLK_BUF    (REG_USB_STRM_BASE + 0x42U)
#define REG_AUD_OUT_SBLK_LEN    (REG_USB_STRM_BASE + 0x44U)
#define REG_AUD_OUT_SBLK_XFER   (REG_USB_STRM_BASE + 0x46U)
#define REG_AUD_OUT_SBLK_TRB    (REG_USB_STRM_BASE + 0x48U)
#define REG_AUD_OUT_SBLK_AUX    (REG_USB_STRM_BASE + 0x4BU)
#endif

/* USB PHY / startup glue */
#define REG_USB_PHY_F209        0xF209U
#define REG_USB_PHY_F20E        0xF20EU
#define REG_USB_GLUE_F215       0xF215U
#define REG_USB_STARTUP_WIN     0xF21BU
#define REG_USB_PHY_F221        0xF221U

/* EDID RAM (256..512 B, gated by REG_EDID_GATE bit 7) */
#define REG_EDID_RAM            0xF900U

#endif /* REG_SYS_H */
