/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef AUDIO_INTERNAL_H
#define AUDIO_INTERNAL_H

#include <stdint.h>
#include "ms213x.h"
#include "config.h"

#define AUDIO_RATE_REF_HZ       192000UL

/* BANK1-internal hooks shared between audio_common.c, audio_v2/v3.c, and codec drivers. */
void audio_hw_init(void) MS_SAMEBANK;

#if MS_HAS_EXT_CODEC
void audio_codec_hw_init(void) MS_SAMEBANK;
#endif

#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
void audio_s_in_route(uint8_t sel) MS_SAMEBANK;
void audio_mixer_apply_route(void) MS_SAMEBANK;
#endif

#endif /* AUDIO_INTERNAL_H */
