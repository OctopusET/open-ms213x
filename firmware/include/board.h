/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef BOARD_H
#define BOARD_H

#include <stdint.h>
#include "config.h"

extern __data uint8_t cpu_mhz;
extern __bit hid_only;
extern __bit reenum_pending;
extern __bit recovery_mode;
#if MS_IS_S_SERIES
extern volatile __xdata uint8_t cold_reset_pending;
#endif

void delay_units(uint8_t n) MS_NONBANKED;
void spin2(uint8_t n) MS_NONBANKED;
void board_init_clocks_timers(void) MS_NONBANKED;
void board_init_gpio_strap(void) MS_NONBANKED;
void board_init_usb_pll(void) MS_NONBANKED;

#if MS_IS_S_SERIES
void pll_s_enable(uint8_t inst, uint8_t on);
void pll_s_program(uint8_t inst, uint16_t clk_10k);
void pll_s_fixed_5(void);
#endif

#endif /* BOARD_H */
