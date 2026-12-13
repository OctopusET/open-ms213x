/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "irq.h"
#include "dwc3.h"
#if MS_IS_S_SERIES
#include "testgen.h"
#endif

volatile __data uint16_t tick_count = 0;
volatile __data uint16_t uptime_ticks = 0;
volatile __data uint16_t frame_count = 0;
volatile __data uint16_t usb_idle_elapsed = 0;
volatile __data uint16_t usb_idle_timeout = 100U;
volatile __data uint8_t  int1_tick_count = 0;

INTERRUPT(usb_isr, 0)
{
    dwc3_poll_events();
}

INTERRUPT(timer0_isr, 1)
{
    tick_count++;
    uptime_ticks++;
    frame_count++;
    if (usb_idle_timeout != 0U && usb_idle_elapsed < usb_idle_timeout)
        usb_idle_elapsed++;
    XBYTE[REG_TIMER0_PEND_CLR] = 0U;
}

INTERRUPT(int1_isr, 2)
{
    XBYTE[REG_INT1_PEND_CLR] = 0U;
    int1_tick_count++;
    if (++XBYTE[XRAM_TELEMETRY_BASE + 0x1CU] == 0U) {
        if (++XBYTE[XRAM_TELEMETRY_BASE + 0x1DU] == 0U) {
            if (++XBYTE[XRAM_TELEMETRY_BASE + 0x1EU] == 0U)
                XBYTE[XRAM_TELEMETRY_BASE + 0x1FU]++;
        }
    }
#if MS_IS_S_SERIES
    if (avsync_vsync_en != 0U) {
        uint8_t m = avsync_mod;
        if (m == 0U) {
            XBYTE[REG_RX_WIN1_START + 2U] = 0x01U;
            avsync_beep_ms = TESTGEN_AVSYNC_BEEP_MS;
        } else {
            XBYTE[REG_RX_WIN1_START + 2U] = 0x00U;
        }
        m++;
        if (m >= TESTGEN_AVSYNC_PERIOD)
            m = 0U;
        avsync_mod = m;
        avsync_frame_seq++;
    }
#endif
}

INTERRUPT(fps_lock_irq, 3)
{
    TF1 = 0;
    XBYTE[XRAM_TELEMETRY_BASE + 0x1BU] = int1_tick_count;
    int1_tick_count = 0U;
}
