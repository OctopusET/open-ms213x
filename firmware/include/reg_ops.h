/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef REG_OPS_H
#define REG_OPS_H

#include <stdint.h>
#include "config.h"

/* Compact 4-byte MMIO write/RMW descriptor (clr_mask == 0xFF performs pure write). */
struct reg8_op {
    uint16_t addr;
    uint8_t  clr_mask;
    uint8_t  set_val;
};

#define REG8_W(a, v)        { (a), 0xFFU, (v) }
#define REG8_SET(a, b)      { (a), 0x00U, (b) }
#define REG8_CLR(a, b)      { (a), (b),   0x00U }
#define REG8_RMW(a, c, s)   { (a), (c),   (s) }
#define REG_SEQ_LEN(arr)    ((uint8_t)(sizeof(arr) / sizeof((arr)[0])))

/* Shared 13-op SDRAM/DDR PHY bring-up sequence (V2 video_init & V3 source_scan). */
#define SDRAM_PHY_INIT_OPS \
    REG8_W(REG_PATH_STATE, 0x33U), \
    REG8_SET(REG_SYS_F003, 0x40U), \
    REG8_SET(REG_USB_RST_CTL, 0x40U), \
    REG8_W(REG_PATH_STATE, 0x23U), \
    REG8_CLR(REG_RX_F5EA, 0x06U), \
    REG8_W(REG_RX_F5E5, 0x51U), \
    REG8_CLR(REG_RX_F508, 0x70U), \
    REG8_SET(REG_RX_F507, 0x04U), \
    REG8_RMW(REG_RX_F513, 0x3FU, 0x32U), \
    REG8_RMW(REG_RX_F510, 0x07U, 0x01U), \
    REG8_CLR(REG_RX_F513, 0x0FU), \
    REG8_SET(REG_RX_F510, 0x08U), \
    REG8_CLR(REG_RX_F514, 0x02U)

/* MS_NONBANKED in HOME: preserves CODEBANK so tables in CONST/BANK0_CONST/BANK1_CONST all work.
 * NEVER call from usb_isr (not compiled --nooverlay). */
void reg_apply_seq(const __code struct reg8_op *seq, uint8_t count) MS_NONBANKED;
void reg_write_le16(uint16_t addr, uint16_t val) MS_NONBANKED;
void reg_write_le24(uint16_t addr, uint32_t val) MS_NONBANKED;
void xzero(volatile __xdata uint8_t *dst, uint8_t n) MS_NONBANKED;
void xcopy(volatile __xdata uint8_t *dst, const __xdata uint8_t *src, uint8_t n) MS_NONBANKED;
void xcopy_code(volatile __xdata uint8_t *dst, const __code uint8_t *src, uint8_t n) MS_NONBANKED;

#endif /* REG_OPS_H */
