/* SPDX-License-Identifier: GPL-2.0-only */
#define USB_DESC_IMPL
#include "config.h"
#include "usb_desc.h"

const __code uint8_t DEV_DESC_SS_INIT[18] = { DEV_DESC_SS_INIT_BYTES };
const __code uint8_t DEV_DESC_HS_INIT[18] = { DEV_DESC_HS_INIT_BYTES };
const __code uint8_t DEV_DESC_REC_SS[18]  = { DEV_DESC_REC_SS_INIT };
const __code uint8_t DEV_DESC_REC_HS[18]  = { DEV_DESC_REC_HS_INIT };
const __code uint8_t BOS_DESC[22]         = { BOS_DESC_INIT };
const __code uint8_t DEV_QUAL_DESC[10]    = { DEV_QUAL_DESC_INIT };
const __code uint8_t DEV_QUAL_DESC_REC[10] = { DEV_QUAL_DESC_REC_INIT };

#if MS_IS_S_SERIES
const __code uint8_t CFG_DESC_M5_SS[CFG_DESC_M5_SS_LEN] = { CFG_DESC_M5_SS_INIT };
const __code uint8_t CFG_DESC_M5_HS[CFG_DESC_M5_HS_LEN] = { CFG_DESC_M5_HS_INIT };
#else
const __code uint8_t CFG_DESC_M3_SS[CFG_DESC_M3_SS_LEN] = { CFG_DESC_M3_SS_INIT };
const __code uint8_t CFG_DESC_M3_HS[CFG_DESC_M3_HS_LEN] = { CFG_DESC_M3_HS_INIT };
#endif

const __code uint8_t CFG_DESC_RECOVERY[CFG_DESC_RECOVERY_LEN] = { CFG_DESC_RECOVERY_INIT };
const __code uint8_t HID_REPORT_ALT[HID_REPORT_ALT_LEN]       = { HID_REPORT_ALT_INIT };
const __code uint8_t HID_REPORT_VS[HID_REPORT_VS_LEN]         = { HID_REPORT_VS_INIT };

const __code uint8_t STR_LANGID[STR_LANGID_LEN]                     = { STR_LANGID_INIT };
const __code uint8_t STR_MFG[STR_MFG_LEN]                           = { STR_MFG_INIT };
const __code uint8_t STR_PROD_DEFAULT[STR_PROD_DEFAULT_LEN]         = { STR_PROD_DEFAULT_INIT };
const __code uint8_t STR_PROD_RECOVERY[STR_PROD_RECOVERY_LEN]       = { STR_PROD_RECOVERY_INIT };
const __code uint8_t STR_SERIAL_FALLBACK[STR_SERIAL_FALLBACK_LEN]   = { STR_SERIAL_FALLBACK_INIT };
const __code uint8_t STR_SERIAL_RECOVERY[STR_SERIAL_RECOVERY_LEN]   = { STR_SERIAL_RECOVERY_INIT };
const __code uint8_t STR_AUDIO_SS_DEFAULT[STR_AUDIO_SS_DEFAULT_LEN] = { STR_AUDIO_SS_DEFAULT_INIT };
const __code uint8_t STR_AUDIO_HS_DEFAULT[STR_AUDIO_HS_DEFAULT_LEN] = { STR_AUDIO_HS_DEFAULT_INIT };
