/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef MJPEG_H
#define MJPEG_H

#include <stdint.h>

#define MJPEG_QTAB_ROWS         4U
#define MJPEG_QTAB_LEN          128U

extern const __code uint8_t mjpeg_qtab[MJPEG_QTAB_ROWS][MJPEG_QTAB_LEN];
extern __xdata uint8_t mjpeg_qtab_row;
extern volatile __xdata uint8_t mjpeg_enabled;

void mjpeg_init(void);
void mjpeg_qtab_load(uint8_t row);
void mjpeg_encoder_setup(uint16_t w, uint16_t h, uint8_t qrow);
void mjpeg_encoder_disable(void);

#endif /* MJPEG_H */
