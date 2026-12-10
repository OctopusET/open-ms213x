/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef USB_DESC_H
#define USB_DESC_H

#include <stdint.h>
#include "config.h"

#if MS_ENABLE_UVC_XU
#define UVC_XU_DESC_LEN             26U
#else
#define UVC_XU_DESC_LEN             0U
#endif

#if MS_IS_S_SERIES
#if MS_UAC_6CH
#define UAC_6CH_SS_TRIM             98U
#define UAC_6CH_HS_TRIM             86U
#else
#define UAC_6CH_SS_TRIM             0U
#define UAC_6CH_HS_TRIM             0U
#endif
#define CFG_DESC_M5_SS_LEN          (1494U - UAC_6CH_SS_TRIM + UVC_XU_DESC_LEN)
#define CFG_DESC_M5_HS_LEN          (1150U - UAC_6CH_HS_TRIM + UVC_XU_DESC_LEN)
#define CFG_DESC_M5_SS_HID_OFS      (1472U - UAC_6CH_SS_TRIM + UVC_XU_DESC_LEN)
#define CFG_DESC_M5_HS_HID_OFS      (1134U - UAC_6CH_HS_TRIM + UVC_XU_DESC_LEN)
#define STR_PROD_DEFAULT_LEN        32U
#define STR_PROD_RECOVERY_LEN       34U
#else
#define CFG_DESC_M3_SS_LEN          (690U + UVC_XU_DESC_LEN)
#define CFG_DESC_M3_HS_LEN          (652U + UVC_XU_DESC_LEN)
#define CFG_DESC_M3_SS_HID_OFS      (668U + UVC_XU_DESC_LEN)
#define CFG_DESC_M3_HS_HID_OFS      (636U + UVC_XU_DESC_LEN)
#define STR_PROD_DEFAULT_LEN        30U
#define STR_PROD_RECOVERY_LEN       32U
#endif

#define CFG_DESC_RECOVERY_LEN       27U
#define HID_REPORT_ALT_LEN          23U
#define HID_REPORT_VS_LEN           54U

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
extern const __code uint8_t STR_LANGID[4];
extern const __code uint8_t STR_MFG[24];
extern const __code uint8_t STR_PROD_DEFAULT[STR_PROD_DEFAULT_LEN];
extern const __code uint8_t STR_PROD_RECOVERY[STR_PROD_RECOVERY_LEN];
extern const __code uint8_t STR_SERIAL_FALLBACK[8];
extern const __code uint8_t STR_SERIAL_RECOVERY[18];
extern const __code uint8_t STR_AUDIO_SS_DEFAULT[38];
extern const __code uint8_t STR_AUDIO_HS_DEFAULT[38];

#endif /* USB_DESC_H */
