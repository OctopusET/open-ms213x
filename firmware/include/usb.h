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

#if MS_ENABLE_SPI_UID
#define USB_SERIAL_DESC_CAP     66U
#elif MS_IS_S_SERIES
#define USB_SERIAL_DESC_CAP     34U
#else
#define USB_SERIAL_DESC_CAP     18U
#endif

extern __xdata struct usb_setup_pkt setup;
extern __xdata uint8_t dev_desc_ss[18];
extern __xdata uint8_t dev_desc_hs[18];
extern __xdata uint8_t str_product[36];
extern __xdata uint8_t str_serial_ss[USB_SERIAL_DESC_CAP];
extern __xdata uint8_t str_serial_hs[USB_SERIAL_DESC_CAP];
extern __xdata uint8_t str_audio_ss[38];
extern __xdata uint8_t str_audio_hs[38];

void usb_descriptors_init(void);
void usb_desc_unpack(void) MS_NONBANKED;
void usb_setup_dispatch(void) MS_NONBANKED;
void usb_ep0_out_complete(void) MS_NONBANKED;
uint8_t usb_active_hid_if(void) MS_NONBANKED;
uint8_t usb_active_num_if(void) MS_NONBANKED;
uint8_t usb_disconnecting(void) MS_NONBANKED;

#endif /* USB_H */
