/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef REG_HDMI_TX_H
#define REG_HDMI_TX_H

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

#endif /* REG_HDMI_TX_H */
