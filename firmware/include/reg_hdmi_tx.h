/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef REG_HDMI_TX_H
#define REG_HDMI_TX_H

/* HDMI TX output shell (0xFB02..0xFB70) */
#define REG_TX_STATUS           0xFB02U
#define REG_TX_DVI_MODE         0xFB03U
#define REG_TX_DC_CTRL          0xFB05U
#define REG_TX_SW_RST           0xFB06U
#define REG_TX_AVMUTE           0xFB07U
#define REG_TX_VID_FMT          0xFB08U
#define REG_TX_PKT_VER          0xFB09U
#define REG_TX_PKT_TYPE         0xFB0AU
#define REG_TX_PKT_LEN          0xFB0BU
#define REG_TX_PKT_DATA         0xFB0DU
#define REG_TX_PKT_CTRL         0xFB0EU
#define REG_TX_PKT_CFG          0xFB0FU
#define REG_TX_BLANK_R          0xFB10U
#define REG_TX_BLANK_G          0xFB11U
#define REG_TX_BLANK_B          0xFB12U
#define REG_TX_BLANK_CTRL       0xFB13U
#define REG_TX_AUD_CFG          0xFB30U
#define REG_TX_AUD_RATE         0xFB31U
#define REG_TX_AUD_CH_MASK      0xFB32U
#define REG_TX_AUD_I2S          0xFB35U
#define REG_TX_AUD_MAP0         0xFB37U
#define REG_TX_TMDS_CFG         0xFB70U
#define REG_TX_VOL_CTRL         0xFB70U /* bit 0 = BYPASSVOL (1 = 0 dB passthrough) */
#define REG_TX_VOL_CH0          0xFB71U
#define REG_TX_VOL_CH1          0xFB72U
#define REG_TX_VOL_CH2          0xFB73U
#define REG_TX_VOL_CH3          0xFB74U
#define REG_TX_VOL_CH4          0xFB75U

/* HDMI TX clock/reset, HW DDC master (0xFD80..0xFDA7), and TX PHY serial master (0xFDE0..0xFDEE) */
#define REG_TX_CLK_EN           0xFD00U
#define REG_TX_RST_CTRL         0xFD01U
#define REG_TX_AUD_CLK          0xFD02U
#define REG_SERM_MODE           0xFD04U
#define REG_TX_FD05             0xFD05U
#define REG_TX_FD06             0xFD06U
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

#endif /* REG_HDMI_TX_H */
