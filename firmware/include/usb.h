/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef USB_H
#define USB_H

#include <stdint.h>
#include "config.h"

/* Explicit byte fields keep wire endianness independent of compiler layout. */
struct usb_setup_pkt {
    uint8_t  bmRequestType;
    uint8_t  bRequest;
    uint8_t  wValue_lo;
    uint8_t  wValue_hi;
    uint8_t  wIndex_lo;
    uint8_t  wIndex_hi;
    uint16_t wValue;
    uint16_t wIndex;
    uint16_t wLength;
};

extern __xdata struct usb_setup_pkt setup;

void usb_descriptors_init(void) MS_NONBANKED;
void usb_setup_dispatch(void) MS_NONBANKED;
void usb_ep0_out_complete(void) MS_NONBANKED;
uint8_t usb_active_hid_if(void) MS_NONBANKED;
uint8_t usb_active_num_if(void) MS_NONBANKED;
uint8_t usb_disconnecting(void) MS_NONBANKED;

#endif /* USB_H */
