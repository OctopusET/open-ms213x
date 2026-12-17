/* SPDX-License-Identifier: GPL-2.0-only */
#define USB_DESC_IMPL
#include "config.h"
#include "usb_desc.h"

const __code uint8_t DEV_DESC_SS_INIT[18] = { DEV_DESC_SS_INIT_BYTES };
const __code uint8_t DEV_DESC_HS_INIT[18] = { DEV_DESC_HS_INIT_BYTES };
const __code uint8_t CFG_DESC_LZ[CFG_DESC_LZ_LEN] = { CFG_DESC_LZ_INIT };
__xdata uint8_t cfg_desc_buf[CFG_DESC_BUF_LEN];
