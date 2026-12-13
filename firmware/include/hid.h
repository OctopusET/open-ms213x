/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef HID_H
#define HID_H

#include <stdint.h>
#include "config.h"

extern __bit erase_pending;
extern __xdata uint8_t cmd_buf[8];
extern __xdata uint8_t spi_buf[256];

void hid_init(void) MS_NONBANKED;
void hid_reset_xfer(void) MS_NONBANKED;
void hid_class_setup(void) MS_NONBANKED;
void hid_class_out_complete(void) MS_NONBANKED;

#endif /* HID_H */
