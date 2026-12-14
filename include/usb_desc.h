/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef USB_DESC_H
#define USB_DESC_H

#include <stdint.h>
#include "config.h"
#include "usb_desc_gen.h"

extern const __code uint8_t DEV_DESC_SS_INIT[18];
extern const __code uint8_t DEV_DESC_HS_INIT[18];
extern const __code uint8_t DEV_DESC_REC_SS[18];
extern const __code uint8_t DEV_DESC_REC_HS[18];
extern const __code uint8_t BOS_DESC[22];
extern const __code uint8_t DEV_QUAL_DESC[10];
extern const __code uint8_t DEV_QUAL_DESC_REC[10];
#if MS_IS_S_SERIES
extern const __code uint8_t CFG_DESC_M5_SS[CFG_DESC_M5_SS_LEN];
extern const __code uint8_t CFG_DESC_M5_HS[CFG_DESC_M5_HS_LEN];
#else
extern const __code uint8_t CFG_DESC_M3_SS[CFG_DESC_M3_SS_LEN];
extern const __code uint8_t CFG_DESC_M3_HS[CFG_DESC_M3_HS_LEN];
#endif
extern const __code uint8_t CFG_DESC_RECOVERY[CFG_DESC_RECOVERY_LEN];
extern const __code uint8_t HID_REPORT_ALT[HID_REPORT_ALT_LEN];
extern const __code uint8_t HID_REPORT_VS[HID_REPORT_VS_LEN];
extern const __code uint8_t STR_LANGID[STR_LANGID_LEN];
extern const __code uint8_t STR_MFG[STR_MFG_LEN];
extern const __code uint8_t STR_PROD_DEFAULT[STR_PROD_DEFAULT_LEN];
extern const __code uint8_t STR_PROD_RECOVERY[STR_PROD_RECOVERY_LEN];
extern const __code uint8_t STR_SERIAL_FALLBACK[STR_SERIAL_FALLBACK_LEN];
extern const __code uint8_t STR_SERIAL_RECOVERY[STR_SERIAL_RECOVERY_LEN];
extern const __code uint8_t STR_AUDIO_SS_DEFAULT[STR_AUDIO_SS_DEFAULT_LEN];
extern const __code uint8_t STR_AUDIO_HS_DEFAULT[STR_AUDIO_HS_DEFAULT_LEN];

#endif /* USB_DESC_H */
