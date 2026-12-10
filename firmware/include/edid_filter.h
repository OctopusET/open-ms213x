/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef EDID_FILTER_H
#define EDID_FILTER_H

#include <stdint.h>
#include "config.h"

#if MS_HAS_HDMI_TX

/* Non-blocking downstream sink DDC hotplug FSM states */
#define EDID_ST_FALLBACK        0U
#define EDID_ST_READ_SINK       1U
#define EDID_ST_HPD_HOLD        2U
#define EDID_ST_SINK_ACTIVE     3U

extern __xdata uint8_t edid_fsm_state;

void edid_filter_init(void);
void edid_task(void);
void edid_filter_on_mode_change(void);
void edid_filter_on_runtime_cmd(uint8_t action, uint8_t hold_ticks);

#endif /* MS_HAS_HDMI_TX */

#endif /* EDID_FILTER_H */
