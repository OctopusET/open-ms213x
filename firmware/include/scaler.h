/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef SCALER_H
#define SCALER_H

#include <stdint.h>
#include "config.h"

#if !MS_IS_S_SERIES
uint16_t scale_ratio_q12(uint16_t a, uint16_t b);
#endif
void scaler_window_apply(void);
void frame_rate_apply(void);

#endif /* SCALER_H */
