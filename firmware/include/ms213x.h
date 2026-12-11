/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef MS213X_H
#define MS213X_H

#include <stdint.h>
#include <mcs51/compiler.h>
#include "config.h"

/* Firmware build date stamp written to X:0x1FC0..0x1FC3 */
#define FW_DATE_MARK            0x22U
#define FW_DATE_YY              26U
#define FW_DATE_MM              11U
#define FW_DATE_DD              24U

/* Standard and MS213x-specific 8051 SFRs (never declare write-only bank SFR 0xFF in C) */
SFR(P0,          0x80);
SFR(TCON,        0x88);
SFR(TMOD,        0x89);
SFR(SFR_8E,      0x8E);
SFR(P1,          0x90);
SFR(SCON,        0x98);
SFR(SBUF,        0x99);
SFR(P2,          0xA0);
SFR(P1_CFG,      0xA1);
SFR(SFR_A2,      0xA2);
SFR(IE,          0xA8);
SFR(SFR_AA,      0xAA);
SFR(P3,          0xB0);
SFR(P3_CFG,      0xB1);
SFR(SFR_B2,      0xB2);
SFR(SFR_BA,      0xBA);
SFR(T1_BC,       0xBC);
SFR(T1_BD,       0xBD);
SFR(T1_BE,       0xBE);
SFR(T1_BF,       0xBF);
SFR(SPIM_CFG,    0xC7);
SFR(SPIM_CMD,    0xC8);
SFR(SPIM_DATA,   0xC9);
SFR(SPIM_CTRL,   0xCA);

/* Window A (non-incrementing 32-bit LE DWC3 MMIO port, commits on D3) */
SFR(REGA_D0,     0xD1);
SFR(REGA_D1,     0xD2);
SFR(REGA_D2,     0xD3);
SFR(REGA_D3,     0xD4);
SFR(REGA_ADDR_L, 0xD5);
SFR(REGA_ADDR_H, 0xD6);

/* Window B (auto-incrementing 32-bit LE USB DMA RAM port, commits on D3) */
SFR(REGB_D0,     0xD9);
SFR(REGB_D1,     0xDA);
SFR(REGB_D2,     0xDB);
SFR(REGB_D3,     0xDC);
SFR(REGB_ADDR_L, 0xDD);
SFR(REGB_ADDR_H, 0xDE);

#if MS_IS_S_SERIES
/* S-series core clock and scratch SFRs (0xFA, 0xFC..0xFE) */
SFR(SFR_FA,      0xFA);
SFR(CPU_CLK_SFR, 0xFC);
SFR(SFR_FD,      0xFD);
SFR(SFR_FE,      0xFE);
#endif

/* Bit-addressable SFR bits */
SBIT(IT0,        0x88, 0);
SBIT(IE0,        0x88, 1);
SBIT(IT1,        0x88, 2);
SBIT(IE1,        0x88, 3);
SBIT(TR0,        0x88, 4);
SBIT(TF0,        0x88, 5);
SBIT(TR1,        0x88, 6);
SBIT(TF1,        0x88, 7);

SBIT(P2_0,       0xA0, 0);
SBIT(P2_1,       0xA0, 1);
SBIT(P2_2,       0xA0, 2);

SBIT(EX0,        0xA8, 0);
SBIT(ET0,        0xA8, 1);
SBIT(EX1,        0xA8, 2);
SBIT(ET1,        0xA8, 3);
SBIT(EA,         0xA8, 7);

SBIT(P3_0,       0xB0, 0);
SBIT(P3_1,       0xB0, 1);
SBIT(P3_2,       0xB0, 2);
SBIT(P3_6,       0xB0, 6);
SBIT(P3_7,       0xB0, 7);

SBIT(SPIM_DONE,  0xC8, 7);

/* Space-qualified direct memory accessors (never emit generic pointers) */
#define XBYTE ((volatile __xdata uint8_t *)0)
#define IBYTE ((volatile __idata uint8_t *)0)

/* Fixed XDATA addresses outside linker --xram-size 0x1F00 */
#define XRAM_PATH_MODE          0x1F00U

/* Compact 32-byte LE live telemetry mirror (0x1F20..0x1F3F, 0 B XSEG) */
#define XRAM_TELEMETRY_BASE     0x1F20U
#define XRAM_TELEMETRY_LEN      32U

#define XRAM_FW_DATE_MARK       0x1FC0U
#define XRAM_FW_DATE_YY         0x1FC1U
#define XRAM_FW_DATE_MM         0x1FC2U
#define XRAM_FW_DATE_DD         0x1FC3U

#define XRAM_BOOT_HDR_BASE      0x1FD0U
#define XRAM_BOOT_HDR_VID       0x1FD4U
#define XRAM_BOOT_HDR_PID       0x1FD6U
#define XRAM_BOOT_HDR_VIDEO_STR 0x1FE0U
#define XRAM_BOOT_HDR_AUDIO_STR 0x1FF0U

/* Active 256-byte EDID mirror inside host scan window 0x2000..0x2900 (0 B XSEG) */
#define XRAM_EDID_SHADOW        0x2000U
/* 256-byte host staging buffer for live runtime EDID upload (0x2100..0x21FF, 0 B XSEG) */
#define XRAM_EDID_STAGE         0x2100U

#if MS_IS_S_SERIES
#define XRAM_REENUM_FLAG        0x3F02U
#else
#define XRAM_REENUM_FLAG        0x7F02U
#endif

/* Audio serial port (0xD090..0xD0AC) and UAC mute mirror (0xD09D) */
#define REG_ASP_CTRL            0xD090U
#define REG_ASP_MCLK_BY_800     0xD091U
#define REG_ASP_MCLK_RATIO      0xD093U
#define REG_ASP_FORMAT          0xD096U
#define REG_ASP_D09B            0xD09BU
#define REG_ASP_D09C            0xD09CU
#define REG_UAC_MUTE            0xD09DU
#define REG_ASP_D0A7            0xD0A7U
#define REG_ASP_D0A8            0xD0A8U
#define REG_ASP_D0A9            0xD0A9U
#define REG_ASP_D0AA            0xD0AAU
#define REG_ASP_D0AB            0xD0ABU
#define REG_ASP_D0AC            0xD0ACU

#if MS_IS_S_SERIES
/* S-series 6x fractional-N PLL slots (base 0xD100 + 0x40 * n, n = 0..5, 4 is unpopulated) */
#define REG_SPLL_BASE           0xD100U
#define REG_SPLL_STRIDE         0x0040U
#define SPLL_OFF_CTL            0x00U
#define SPLL_OFF_CTL1           0x01U
#define SPLL_OFF_CTL3           0x03U
#define SPLL_OFF_POSTDIV_SEL    0x05U
#define SPLL_OFF_FRAC_EN        0x07U
#define SPLL_OFF_NINT           0x08U
#define SPLL_OFF_FRAC           0x09U
#define SPLL_OFF_CTL15          0x0FU
#define SPLL_OFF_CTL16          0x10U
#define SPLL_OFF_STATUS         0x16U

/* S-series audio ASRC and 6ch mixer (0xD280..0xD2A7) */
#define REG_ASRC_0_CTL          0xD280U
#define REG_ASRC_1_CTL          0xD281U
#define REG_ASRC_2_CTL          0xD282U
#define REG_AUD_MIX_D284        0xD284U
#define REG_AUD_MIX_D285        0xD285U
#define REG_AUD_MIX_D286        0xD286U
#define REG_AUD_MIX_D287        0xD287U
#define REG_AUD_MIX_D288        0xD288U
#define REG_AUD_MIX_D289        0xD289U
#define REG_AUD_MIX_D28D        0xD28DU
#define REG_AUD_MIX_D28E        0xD28EU
#define REG_AUD_MIX_D292        0xD292U
#define REG_AUD_CH_EN_D2A2      0xD2A2U
#define REG_AUD_CH_EN_D2A4      0xD2A4U
#define REG_AUD_CH_EN_D2A6      0xD2A6U
#else
/* Non-S integer PLL slot 1 (USB/system 250 MHz) */
#define REG_PLL1_CTL            0xD110U
#define REG_PLL1_PREDIV         0xD111U
#define REG_PLL1_FB_LSB         0xD112U
#define REG_PLL1_FB_HI          0xD113U
#define REG_PLL1_POSTDIV        0xD114U
#define REG_PLL1_SEED7          0xD117U
#define REG_PLL1_SEED8          0xD118U
#define REG_PLL1_PROF9          0xD119U
#define REG_PLL1_PROF10         0xD11AU
#define REG_PLL1_LOCK           0xD11BU

/* Non-S integer PLL slot 2 (video 180 MHz) */
#define REG_PLL2_CTL            0xD120U
#define REG_PLL2_PREDIV         0xD121U
#define REG_PLL2_FB_LSB         0xD122U
#define REG_PLL2_FB_HI          0xD123U
#define REG_PLL2_POSTDIV        0xD124U
#define REG_PLL2_SEED7          0xD127U
#define REG_PLL2_SEED8          0xD128U
#define REG_PLL2_PROF9          0xD129U
#define REG_PLL2_PROF10         0xD12AU
#define REG_PLL2_LOCK           0xD12BU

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
#endif

/* System control, clocks, pads, timers, and USB glue XDATA registers */
#define REG_SYS_F003            0xF003U
#define REG_SYS_F004            0xF004U
#define REG_SYS_GATE            0xF005U
#define REG_PIXCLK_DIV          0xF006U
#define REG_CAPTURE_CTL         0xF007U
#define REG_SYS_F008            0xF008U
#define REG_AUD_PLL_F00A        0xF00AU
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
#define REG_AUD_RATE_F025       0xF025U
#define REG_SLOT_PWR1           0xF026U
#define REG_SLOT_PWR2           0xF027U
#define REG_SLOT_HOLD           0xF028U
#define REG_IN_FORMAT_A         0xF030U
#define REG_IN_WIN_CTRL         0xF031U
#define REG_IN_HSYNC            0xF032U
#define REG_IN_HWIN_END         0xF034U
#define REG_IN_HWIN_START       0xF036U
#define REG_IN_COLOUR_CTRL      0xF038U
#define REG_IN_FORMAT_B         0xF039U
#define REG_IN_PIXEL_REP        0xF03AU
#define REG_CSC_CTRL            0xF03CU
#define REG_PIXEL_REP_CTRL      0xF03DU
#define REG_CAP_ACT_F041        0xF041U
#define REG_CAP_PATH_F04C       0xF04CU
#define REG_CAP_WIN_F04D        0xF04DU
#define REG_CAP_HOLD_F050       0xF050U
#define REG_TIMER0_EN           0xF051U
#define REG_TIMER0_RELOAD_L     0xF052U
#define REG_TIMER0_RELOAD_H     0xF053U
#define REG_TIMER0_PEND_CLR     0xF054U
#define REG_INT1_PEND_CLR       0xF055U
#define REG_FRONT_F056          0xF056U
#define REG_WIN_PAGE_LO         0xF057U
#define REG_WIN_PAGE_HI         0xF058U
#define XRAM_SDRAM_WIN_BASE     0x8000U
#define REG_RX_SYS_F060         0xF060U
#define REG_RX_SYS_F061         0xF061U
#define REG_EDID_GATE           0xF062U
#define REG_RX_SYS_F063         0xF063U
#define REG_RX_SYS_F065         0xF065U
#define REG_S_PATH_F06C         0xF06CU
#define REG_S_PATH_F06D         0xF06DU
#define REG_S_PATH_F06E         0xF06EU
#define REG_S_PATH_F06F         0xF06FU
#define REG_FRAME_BYTES         0xF070U
#define REG_USB_GLUE_F082       0xF082U
#define REG_AUD_TRIPLE_0        0xF084U
#define REG_AUD_TRIPLE_1        0xF085U
#define REG_AUD_TRIPLE_2        0xF086U
#define REG_AUD_GATE_F098       0xF098U

/* Audio mixer (0xF0A0..0xF0A6) and audio clock/ASRC block (0xF0B0..0xF0BB) */
#define REG_AUD_MIX1            0xF0A0U
#define REG_AUD_MIX2            0xF0A2U
#define REG_AUD_MIX3            0xF0A4U
#define REG_AUD_MIX_SRC         0xF0A6U
#define REG_AUD_CTRL            0xF0B0U
#define REG_AUD_CLK_F0B1        0xF0B1U
#define REG_AUD_CLK_F0B2        0xF0B2U
#define REG_AUD_CLK_F0B3        0xF0B3U
#define REG_AUD_CLK_F0B4        0xF0B4U
#define REG_AUD_CLK_F0B5        0xF0B5U
#define REG_AUD_CLK_F0B6        0xF0B6U
#define REG_AUD_CLK_F0B8        0xF0B8U
#define REG_AUD_CLK_F0B9        0xF0B9U
#define REG_AUD_CLK_F0BA        0xF0BAU
#define REG_AUD_CLK_F0BB        0xF0BBU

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

#if MS_IS_S_SERIES
/* S-series input capture staging, 32-bit SDRAM solid-fill DMA (0xF120..0xF12A), and MJPEG tick */
#define REG_S_CAP_F119          0xF119U
#define REG_S_CAP_F11B          0xF11BU
#define REG_S_CAP_OUT_W         0xF11CU
#define REG_SDRAM_FILL_CTRL     0xF120U
#define REG_SDRAM_FILL_CNT_0    0xF121U
#define REG_SDRAM_FILL_CNT_1    0xF122U
#define REG_SDRAM_FILL_CNT_2    0xF123U
#define REG_SDRAM_FILL_ADDR_0   0xF124U
#define REG_SDRAM_FILL_ADDR_1   0xF125U
#define REG_SDRAM_FILL_ADDR_2   0xF126U
#define REG_SDRAM_FILL_DATA_0   0xF127U
#define REG_SDRAM_FILL_DATA_1   0xF128U
#define REG_SDRAM_FILL_DATA_2   0xF129U
#define REG_SDRAM_FILL_DATA_3   0xF12AU
#define REG_S_IN_FMT            0xF130U
#define REG_S_IN_WIN            0xF131U
#define REG_S_IN_CSC            0xF135U
#define REG_S_IN_OUT            0xF136U
#define REG_S_MJPEG_TICK_BASE   0xF141U
#define REG_S_MJPEG_TICK_MARGIN 0xF145U
#define REG_S_MJPEG_TICK_ACT    0xF149U
#define REG_S_MJPEG_TICK_MODE   0xF14FU
#define REG_S_MJPEG_TICK_F150   0xF150U
#define REG_S_MJPEG_TICK_F151   0xF151U
#endif

#define REG_USB_PHY_F209        0xF209U
#define REG_USB_PHY_F20E        0xF20EU
#define REG_USB_GLUE_F215       0xF215U
#define REG_USB_STARTUP_WIN     0xF21BU
#define REG_USB_PHY_F221        0xF221U

/* RX/SDRAM front-end registers (main video window 0xF580, plus S windows 0xF860 / 0xFE80) */
#define REG_RX_BLOCK            0xF500U
#define REG_RX_F507             0xF507U
#define REG_RX_F508             0xF508U
#define REG_RX_F510             0xF510U
#define REG_RX_F513             0xF513U
#define REG_RX_F514             0xF514U
#define REG_RX_F581             0xF581U
#define REG_RX_F582             0xF582U
#define REG_RX_F583             0xF583U
#define REG_RX_WIN1_END         0xF584U
#define REG_RX_WIN2_END         0xF587U
#define REG_RX_F58B             0xF58BU
#define REG_RX_F58C             0xF58CU
#define REG_RX_F58E             0xF58EU
#define REG_RX_WIN1_START       0xF591U
#define REG_RX_WIN2_START       0xF594U
#define REG_RX_WIDTH_A          0xF597U
#define REG_RX_WIDTH_B          0xF599U
#define REG_RX_F5A4             0xF5A4U
#define REG_RX_WIN3_START       0xF5A5U
#define REG_RX_WIN3_END         0xF5A8U
#define REG_RX_F5B5             0xF5B5U
#define REG_RX_F5B6             0xF5B6U
#define REG_RX_F5BE             0xF5BEU
#define REG_RX_F5BF             0xF5BFU
#define REG_RX_STREAM_KICK      0xF5C0U
#define REG_RX_EQ_TAP           0xF5C1U
#define REG_RX_F5C2             0xF5C2U
#define REG_RX_F5C3             0xF5C3U
#define REG_RX_F5CF             0xF5CFU
#define REG_RX_F5D6             0xF5D6U
#define REG_RX_F5E0             0xF5E0U
#define REG_RX_F5E5             0xF5E5U
#define REG_RX_F5EA             0xF5EAU
#define REG_RX_F5ED             0xF5EDU

#if MS_IS_S_SERIES
#define REG_S_MJPEG_SDRAM_BASE  0xF860U
#define REG_S_NV12_UV_SDRAM     0xFE80U
#define REG_S_NV12_UV_FE82      0xFE82U
#endif

/* MJPEG encoder MMIO (non-S: 0xF800, S-series: 0xFE00 8-slice) and UAC rate shadow */
#if MS_IS_S_SERIES
#define REG_MJPEG_BASE          0xFE00U
#define REG_MJPEG_SLICE1_BASE   0xFE30U
#else
#define REG_MJPEG_BASE          0xF800U
#endif
#define REG_MJPEG_HEAD          (REG_MJPEG_BASE + 0x00U)
#define REG_MJPEG_FRAME_HEIGHT  (REG_MJPEG_BASE + 0x04U)
#define REG_MJPEG_CFG_A         (REG_MJPEG_BASE + 0x06U)
#define REG_MJPEG_128PX_LAST    (REG_MJPEG_BASE + 0x0AU)
#define REG_MJPEG_FRAME_WIDTH   (REG_MJPEG_BASE + 0x0CU)
#define REG_MJPEG_CFG_B         (REG_MJPEG_BASE + 0x0EU)
#define REG_MJPEG_BLK0          (REG_MJPEG_BASE + 0x12U)
#define REG_MJPEG_BLK1          (REG_MJPEG_BASE + 0x16U)
#define REG_MJPEG_BLK2          (REG_MJPEG_BASE + 0x1AU)
#define REG_MJPEG_CFG_C         (REG_MJPEG_BASE + 0x1EU)
#define REG_MJPEG_CTRL          (REG_MJPEG_BASE + 0x20U)
#define REG_MJPEG_ENC_WIDTH     (REG_MJPEG_BASE + 0x21U)
#define REG_MJPEG_ENC_HEIGHT    (REG_MJPEG_BASE + 0x23U)
#define REG_MJPEG_QTAB_INDEX    (REG_MJPEG_BASE + 0x26U)
#define REG_MJPEG_QTAB_DATA     (REG_MJPEG_BASE + 0x27U)

#define REG_AUD_RATE_STS        0xF841U
#define REG_AUD_RATE_HZ         0xF842U
#define REG_AUD_RATE2_HZ        0xF845U

/* EDID RAM (256..512 B, gated by REG_EDID_GATE bit 7) */
#define REG_EDID_RAM            0xF900U

/* HDMI TX shell (0xFB02..0xFB70) */
#define REG_HD_TX_SHELL_STATUS  0xFB02U
#define REG_HD_TX_SHELL_DVI     0xFB03U
#define REG_HD_TX_SHELL_DC_DBG  0xFB05U
#define REG_HD_TX_SHELL_SWRST   0xFB06U
#define REG_HD_TX_SHELL_AVMUTE  0xFB07U
#define REG_HD_TX_SHELL_MODE    0xFB08U
#define REG_HD_TX_INFO_VER      0xFB09U
#define REG_HD_TX_INFO_TYPE     0xFB0AU
#define REG_HD_TX_INFO_LEN      0xFB0BU
#define REG_HD_TX_INFO_PACK     0xFB0DU
#define REG_HD_TX_SHELL_CTRL    0xFB0EU
#define REG_HD_TX_SHELL_CFG     0xFB0FU
#define REG_HD_TX_AUDIO_CFG     0xFB30U
#define REG_HD_TX_AUDIO_RATE    0xFB31U
#define REG_HD_TX_AUDIO_CH_EN   0xFB32U
#define REG_HD_TX_AUDIO_I2S     0xFB35U
#define REG_HD_TX_VOL_CFG0      0xFB70U

/* Audio PLL / divider block (0xFC00..0xFC3B) */
#define REG_AUPLL_FC00          0xFC00U
#define REG_AUPLL_FC01          0xFC01U
#define REG_AUPLL_FC03          0xFC03U
#define REG_AUPLL_FC05          0xFC05U
#define REG_AUPLL_FC07          0xFC07U
#define REG_AUPLL_FC08          0xFC08U
#define REG_AUPLL_FC0F          0xFC0FU
#define REG_AUPLL_FC10          0xFC10U
#define REG_AUPLL_LOCK          0xFC16U
#define REG_AUPLL_CFG_COEF      0xFC21U
#define REG_AUPLL_UPD_TIMER_L   0xFC22U
#define REG_AUPLL_UPD_TIMER_M   0xFC23U
#define REG_AUPLL_F0_LATCH      0xFC3BU

/* HDMI TX misc, HW DDC master (0xFD80..0xFDA7), and TX PHY serial master (0xFDE0..0xFDEE) */
#define REG_HD_TX_MISC_CLK      0xFD00U
#define REG_HD_TX_MISC_RST      0xFD01U
#define REG_HD_TX_MISC_ACLK     0xFD02U
#define REG_SERM_MODE           0xFD04U
#define REG_HD_TX_FD05          0xFD05U
#define REG_HD_TX_FD06          0xFD06U
#define REG_DDC_STATUS          0xFD17U
#define REG_SERM_STATUS         0xFD1CU
#define REG_SERIAL_STATUS_EN    0xFD1FU
#define REG_SERIAL_STATUS_ACK   0xFD20U
#define REG_DDC_SLAVE           0xFD80U
#define REG_DDC_OFFSET          0xFD81U
#define REG_DDC_DATA            0xFD83U
#define REG_DDC_CMD             0xFD84U
#define REG_DDC_CTRL            0xFD87U
#define REG_DDC_SEG_POINTER     0xFD88U
#define REG_DDC_SEG_INDEX       0xFD8AU
#define REG_DDC_TIMING_A        0xFD8BU
#define REG_DDC_TIMING_B        0xFD8DU
#define REG_DDC_FIFO            0xFDA0U
#define REG_SERM_BASE           0xFDE0U
#define REG_SERM_REG            0xFDE1U
#define REG_SERM_ARG            0xFDE2U
#define REG_SERM_RESULT         0xFDE4U
#define REG_SERM_GO             0xFDE6U
#define REG_SERM_CTRL           0xFDE9U
#define REG_SERM_TIMING_A       0xFDEBU
#define REG_SERM_TIMING_B       0xFDEDU

/* DWC HDMI RX controller & Synopsys PHY Gen3 (32-bit LE MMIO, 0xE000..0xEFFF) */
#define REG_HDMI_SETUP_CTRL     0xE000U
#define REG_HDMI_MODE_RECOVER   0xE080U
#define REG_HDMI_ERROR_PROTECT  0xE084U
#define REG_HDMI_SYNC_CTRL      0xE090U
#define REG_HDMI_CKM_EVLTM      0xE094U
#define REG_HDMI_CKM_F          0xE098U
#define REG_HDMI_CKM_RESULT     0xE09CU
#define REG_HDMI_DCM_CTRL       0xE0A8U
#define REG_HDMI_VM_CFG_CH_0_1  0xE0B0U
#define REG_HDMI_VM_CFG_CH_2    0xE0B4U
#define REG_HDMI_STS            0xE0BCU
#define REG_HDCP_STS            0xE0FCU
#define REG_MD_HCTRL2           0xE144U
#define REG_MD_HT0              0xE148U
#define REG_MD_VAL              0xE168U
#define REG_MD_VTH              0xE16CU
#define REG_MD_VTL              0xE170U
#define REG_MD_IL_CTRL          0xE174U
#define REG_MD_STS              0xE180U
#define REG_MD_VTIMING2         0xE190U
#define REG_MD_VTIMING3         0xE194U
#define REG_MD_HTIMING1_LL      0xE198U
#define REG_MD_HTIMING2_LL      0xE19CU
#define REG_AUD_FIFO_CTRL       0xE240U
#define REG_AUD_MUTE_CTRL       0xE258U
#define REG_AUD_SAO_CTRL        0xE260U
#define REG_AUD_FIFO_STS        0xE27CU
#define REG_SNPS_PHYG3_CTRL     0xE2C0U
#define REG_IREG_INDEX          0xE2C8U
#define REG_IREG_WDATA          0xE2CCU
#define REG_IREG_RDATA          0xE2D0U
#define REG_IREG_CMD            0xE2D4U
#define REG_I2CM_PHYG3_SS_CNTS  0xE2E0U
#define REG_PHY_MODE            0xE2E4U
#define REG_PDEC_ACRM_CTRL      0xE330U
#define REG_PDEC_ERR_FILTER     0xE33CU
#define REG_PDEC_STS            0xE360U
#define REG_PDEC_AUD_STS        0xE364U
#define REG_PDEC_VSI_PAYLOAD0   0xE368U
#define REG_PDEC_GCP_AVMUTE     0xE380U
#define REG_PDEC_ACR_CTS        0xE390U
#define REG_PDEC_ACR_N          0xE394U
#define REG_PDEC_AVI_HB         0xE3A0U
#define REG_PDEC_AVI_PB         0xE3A4U
#define REG_PDEC_AIF_PB0        0xE3C8U
#define REG_CEAVID_CONFIG       0xE400U
#define REG_PDEC_DRM_HB         0xE4C0U
#define REG_PDEC_DRM_PAYLOAD0   0xE4C4U
#define REG_PDEC_DRM_PAYLOAD1   0xE4C8U
#define REG_PDEC_DRM_PAYLOAD2   0xE4CCU
#define REG_PDEC_DRM_PAYLOAD3   0xE4D0U
#define REG_PDEC_DRM_PAYLOAD4   0xE4D4U
#define REG_PDEC_DRM_PAYLOAD5   0xE4D8U
#define REG_PDEC_DRM_PAYLOAD6   0xE4DCU
#define REG_HDMI20_CONTROL      0xE800U
#define REG_SCDC_CONFIG         0xE808U
#define REG_SCDC_REGS1          0xE824U
#define REG_SCDC_REGS2          0xE828U
#define REG_PDEC_ISTS           0xEF80U
#define REG_PDEC_ICLR           0xEF88U
#define PDEC_DRM_RCV_ISTS       (1UL << 30)
#define PDEC_DRM_CKS_CHG_ISTS   (1UL << 31)
#define REG_AFIFO_ISTS          0xEFB0U
#define REG_AFIFO_ICLR          0xEFB8U
#define REG_MD_ISTS             0xEFC8U
#define REG_MD_ICLR             0xEFD0U
#define REG_HDMI_ISTS           0xEFE0U
#define REG_HDMI_ICLR           0xEFE8U
#define REG_SW_RST              0xEFF0U

/* Scaler, OTG, VEHC picture controls, and colorbar test pattern */
#define REG_SCALER_STROBE       0xF600U
#define REG_OTG_STROBE          0xF620U
#define REG_OTG_CTRL            0xF621U

#if MS_IS_S_SERIES
/* S-series 2-stage scaler (0xF604..0xF637) and OTG (0xF638..0xF65D) */
#define REG_S_SC1_DECIM         0xF604U
#define REG_S_SC1_COEF0         0xF605U
#define REG_S_SC1_COEF1         0xF606U
#define REG_S_SC1_IN_W          0xF610U
#define REG_S_SC1_IN_H          0xF612U
#define REG_S_SC1_OUT_W         0xF614U
#define REG_S_SC1_OUT_H         0xF616U
#define REG_S_SC1_FMT           0xF618U
#define REG_S_SC2_IN_W          0xF622U
#define REG_S_SC2_OUT_W         0xF624U
#define REG_S_SC2_IN_H          0xF626U
#define REG_S_SC2_OUT_H         0xF628U
#define REG_S_SC2_HMODE         0xF632U
#define REG_S_SC2_VMODE         0xF633U
#define REG_S_SC2_PACK0         0xF636U
#define REG_S_SC2_PACK1         0xF637U
#define REG_S_OTG_HTOTAL        0xF638U
#define REG_S_OTG_VTOTAL        0xF63AU
#define REG_S_OTG_HSYNC         0xF63CU
#define REG_S_OTG_VSYNC         0xF63EU
#define REG_S_OTG_WIN1          0xF640U
#define REG_S_OTG_WIN2          0xF648U
#define REG_S_OTG_VEND          0xF65AU
#define REG_S_OTG_VBLANK        0xF65CU
#define REG_S_SC_F660           0xF660U
#define REG_S_SC_F664           0xF664U
#define REG_VEHC_BASE           0xFC80U
#else
#define REG_SCALER_HDECIM       0xF601U
#define REG_SCALER_IN_W         0xF604U
#define REG_OUT_WIDTH           0xF606U
#define REG_SCALER_VDECIM       0xF609U
#define REG_SCALER_IN_H         0xF60CU
#define REG_OUT_HEIGHT          0xF60EU
#define REG_OTG_HTOTAL          0xF622U
#define REG_OTG_VTOTAL          0xF624U
#define REG_OTG_HSYNC           0xF626U
#define REG_OTG_VSYNC           0xF628U
#define REG_OTG_WIN1            0xF62EU
#define REG_OTG_WIN2            0xF63AU
#define REG_OTG_WIN3            0xF646U
#define REG_PIC_F65A            0xF65AU
#define REG_HSCALE              0xF65BU
#define REG_VSCALE              0xF65DU
#define REG_PIC_F65F            0xF65FU
#define REG_SCALE_WIN_W         0xF660U
#define REG_SCALE_WIN_H         0xF662U
#define REG_OTG_BORDER_Y        0xF668U
#define REG_OTG_BORDER_CB       0xF669U
#define REG_OTG_BORDER_CR       0xF66AU
#define REG_OTG_BORDER_CTRL     0xF66BU
#define REG_VEHC_BASE           0xF6B0U
#endif

#define REG_SHARPNESS           (REG_VEHC_BASE + 0x00U)
#define REG_PIC_F6B4            (REG_VEHC_BASE + 0x04U)
#define REG_PIC_F6B5            (REG_VEHC_BASE + 0x05U)
#define REG_LUMA_PROC           (REG_VEHC_BASE + 0x0EU)
#define REG_CHROMA_PROC         (REG_VEHC_BASE + 0x0FU)
#define REG_BRIGHTNESS          (REG_VEHC_BASE + 0x10U)
#define REG_CONTRAST            (REG_VEHC_BASE + 0x11U)
#define REG_SATURATION          (REG_VEHC_BASE + 0x12U)
#define REG_HUE                 (REG_VEHC_BASE + 0x13U)
#define REG_VIDEO_MUTE          (REG_VEHC_BASE + 0x39U)
#define REG_TST_PAT_SEL         (REG_VEHC_BASE + 0x3AU)

/* Explicit endian helpers (zero unaligned or endian-punning casts) */
#define get_le16_x(p) ((uint16_t)(p)[0] | ((uint16_t)(p)[1] << 8))
#define get_le32_x(p) ((uint32_t)(p)[0]                 \
                     | ((uint32_t)(p)[1] << 8)          \
                     | ((uint32_t)(p)[2] << 16)         \
                     | ((uint32_t)(p)[3] << 24))
#define get_be16_x(p) (((uint16_t)(p)[0] << 8) | (uint16_t)(p)[1])
#define get_be24_x(p) (((uint32_t)(p)[0] << 16) | ((uint32_t)(p)[1] << 8) | (uint32_t)(p)[2])

#define put_le16_x(p, v) do {           \
    uint16_t _v16 = (v);                \
    (p)[0] = (uint8_t)_v16;             \
    (p)[1] = (uint8_t)(_v16 >> 8);      \
} while (0)

#define put_le32_x(p, v) do {           \
    uint32_t _v32 = (v);                \
    (p)[0] = (uint8_t)_v32;             \
    (p)[1] = (uint8_t)(_v32 >> 8);      \
    (p)[2] = (uint8_t)(_v32 >> 16);     \
    (p)[3] = (uint8_t)(_v32 >> 24);     \
} while (0)

#define put_be32_x(p, v) do {           \
    uint32_t _v32 = (v);                \
    (p)[0] = (uint8_t)(_v32 >> 24);     \
    (p)[1] = (uint8_t)(_v32 >> 16);     \
    (p)[2] = (uint8_t)(_v32 >> 8);      \
    (p)[3] = (uint8_t)_v32;             \
} while (0)

#endif /* MS213X_H */
