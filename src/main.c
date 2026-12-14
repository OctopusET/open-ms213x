/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "reg_ops.h"
#include "irq.h"
#include "board.h"
#include "cfg.h"
#include "spi.h"
#include "dwc3.h"
#include "usb.h"
#include "hid.h"
#include "uvc.h"
#include "uac.h"
#include "audio.h"
#include "video.h"
#include "hdmi_rx.h"
#include "nosig_overlay.h"

#if MS_IS_S_SERIES
#define REG_USB_REENUM_F21E     0xF21EU
#endif

/* Compile date string recognized by ms213x inspect. */
const __code char fw_compile_date[] = __DATE__;

#define BOOT_GUARD_M0           0x42U   /* 'B' */
#define BOOT_GUARD_M1           0x47U   /* 'G' */
#define BOOT_GUARD_M2           0x52U   /* 'R' */
#define BOOT_GUARD_M3           0x44U   /* 'D' */
#define BOOT_GUARD_CHK_XOR      0xA5U
#define BOOT_GUARD_STRIKE_LIMIT 2U
#define BOOT_GUARD_HEALTHY_TICK 400U    /* 400 * 5 ms = 2.0 s healthy uptime */

static __xdata uint8_t boot_guard_armed;

static void boot_guard_disarm(void) MS_NONBANKED
{
    XBYTE[XRAM_BOOT_GUARD + 4U] = 0U;
    XBYTE[XRAM_BOOT_GUARD + 5U] = BOOT_GUARD_CHK_XOR;
    boot_guard_armed = 0U;
}

static void boot_guard_init(void) MS_NONBANKED
{
    uint8_t strikes = XBYTE[XRAM_BOOT_GUARD + 4U];

    if (XBYTE[XRAM_BOOT_GUARD + 0U] == BOOT_GUARD_M0
        && XBYTE[XRAM_BOOT_GUARD + 1U] == BOOT_GUARD_M1
        && XBYTE[XRAM_BOOT_GUARD + 2U] == BOOT_GUARD_M2
        && XBYTE[XRAM_BOOT_GUARD + 3U] == BOOT_GUARD_M3
        && XBYTE[XRAM_BOOT_GUARD + 5U] == (uint8_t)(strikes ^ BOOT_GUARD_CHK_XOR)) {
        if (strikes >= BOOT_GUARD_STRIKE_LIMIT) {
            /* Two consecutive warm resets occurred before reaching healthy uptime:
             * boot directly into 345f:0001 HID-only recovery mode and reset strikes. */
            hid_only = 1;
            recovery_mode = 1;
            boot_guard_disarm();
            return;
        }
        strikes++;
    } else {
        XBYTE[XRAM_BOOT_GUARD + 0U] = BOOT_GUARD_M0;
        XBYTE[XRAM_BOOT_GUARD + 1U] = BOOT_GUARD_M1;
        XBYTE[XRAM_BOOT_GUARD + 2U] = BOOT_GUARD_M2;
        XBYTE[XRAM_BOOT_GUARD + 3U] = BOOT_GUARD_M3;
        strikes = 1U;
    }
    XBYTE[XRAM_BOOT_GUARD + 4U] = strikes;
    XBYTE[XRAM_BOOT_GUARD + 5U] = (uint8_t)(strikes ^ BOOT_GUARD_CHK_XOR);
    boot_guard_armed = 1U;
}

static void wait_ep0_idle(void) MS_NONBANKED
{
    uint8_t wait = 50U;

    /* Let EP0 status stage complete before dropping off the bus. */
    while (wait != 0U && dwc.ep0state != EP0_SETUP_PHASE) {
        spin2(1U);
        wait--;
    }
    spin2(5U);
}

static void usb_pulloff_wait(void) MS_NONBANKED
{
    /* Match stock 400 ms USB pull-off so host xHCI detects a clean SuperSpeed
     * disconnect without error -71. */
    spin2(200U);
    spin2(200U);
#if MS_IS_S_SERIES
    XBYTE[REG_USB_REENUM_F21E] = 0x58U;
#endif
}

#if MS_IS_S_SERIES
extern void crt_bank0_select(void) MS_NONBANKED;
#endif

static const __code struct reg8_op cold_quiesce_seq[] = {
    REG8_W(REG_TIMER0_EN, 0x00U),
    REG8_W(REG_TIMER0_PEND_CLR, 0x00U),
    REG8_W(REG_WIN_PAGE_HI, 0x00U),
    REG8_CLR(REG_RX_F581, 0x01U),
    REG8_CLR(REG_RX_F58B, 0x80U),
    REG8_SET(REG_CAP_HOLD_F050, 0x01U),
    REG8_W(XRAM_REENUM_FLAG, 0x00U),
    REG8_W(XRAM_BOOT_GUARD, 0x00U),
};

static void chip_cold_reset(void) MS_NONBANKED
{
    wait_ep0_idle();

    /* Keep all interrupts permanently disabled from disconnect through reset:
     * spin2() is a pure busy-loop, and masking INT0/T0/T1/INT1 prevents any
     * ISR from firing during USB and MMIO teardown. */
    EA = 0;
    IE = 0x00U;
    cold_reset_pending = 0U;
    dwc3_disconnect();
    usb_pulloff_wait();

    /* Quiesce dirty XDATA/MMIO peripherals that survive 8051 core-only reset. */
    TR0 = 0;
    TR1 = 0;
    reg_apply_seq(cold_quiesce_seq, REG_SEQ_LEN(cold_quiesce_seq));

    /* Ensure clean SPI bus idle (PIN_MUX[4]=1, CS# high) and flush stale RX FIFO
     * bytes (SPIM_CFG bit 6 toggle + 4x SPIM_DATA drain) before Mask ROM 0x03. */
#if MS_IS_S_SERIES
    SFR_8E = 0x01U;
#endif
    spi_init();
    P2_2 = 1;
    delay_units(5U);

#if MS_IS_S_SERIES
    /* Zero-gap atomic Mask ROM handoff from HOME (Bank 0) at 24 MHz XTAL. */
    crt_bank0_select();
    CPU_CLK_SFR = 0x00U;
    NOP();
    NOP();
    NOP();
    NOP();
    SFR_FA = 0x00U;
    SFR_FE = 0x01U;
#else
    /* Hold DWC3 + USB PHY in hardware reset (matching POR 0xF00B[1:0]==0) across
     * V2 0xFFFF=1 MCU reset and next boot's board_init_usb_pll() PLL1 re-lock. */
    XBYTE[REG_USB_RST_CTL] &= (uint8_t)~0x03U;
    XBYTE[REG_V2_CPU_CLK_SEL] = 0x00U;
    NOP();
    NOP();
    NOP();
    NOP();
    XBYTE[REG_V2_RST_CTL] = 0x00U;
    XBYTE[REG_V2_BOOT_REMAP] = 0x00U;
    NOP();
    NOP();
    XBYTE[REG_V2_MCU_RESET] = 0x01U;
#endif
    for (;;) {
        NOP();
    }
}

static void usb_reenumerate(void) MS_NONBANKED
{
    uint8_t need_video_stop;

    wait_ep0_idle();

    if (!recovery_mode) {
        /* Stop active USB video/audio streamers and endpoints before halting
         * hardware capture pipelines and dropping off the bus. */
        EA = 0;
        uac_on_reset();
        uvc_on_reset();
#if MS_IS_S_SERIES && MS_UAC_OUT
        dwc3_audio_out_disable();
#endif
        dwc3_audio_in_disable();
        dwc3_video_in_disable();
        dwc3_hid_in_disable();
        need_video_stop = (video_running != 0U) ? 1U : 0U;
#if MS_IS_S_SERIES
        if (video_stop_pending != 0U) {
            video_stop_pending = 0U;
            need_video_stop = 1U;
        }
#endif
        video_running = 0U;
        EA = 1;

        /* Let ENDTRANSFER completions drain and stop hardware audio/video
         * DMA pipelines (BANK0/BANK1 calls) with interrupts enabled. */
        delay_units(200U);
        audio_mute_update();
#if MS_IS_S_SERIES
        audio_s_apply_alt();
#if MS_UAC_OUT
        audio_s_apply_out_alt();
#endif
#endif
        if (need_video_stop != 0U) {
            video_path_stop();
        } else {
            overlay_exit();
        }
    }

    EA = 0;
    reenum_pending = 0;
    XBYTE[XRAM_REENUM_FLAG] = 0U;
    if (!recovery_mode) {
        uac_on_reset();
        uvc_on_reset();
    }
    dwc3_disconnect();
    recovery_mode = hid_only;
    if (recovery_mode)
        boot_guard_disarm();
    EA = 1;
#if MS_IS_S_SERIES && MS_DEMO_HOOKS && MS_DEMO_PLL_BOOST
    if (recovery_mode && cpu_mhz > 48U)
        demo_cpu_restore_48mhz();
#endif

    usb_pulloff_wait();

    EA = 0;
    hid_reset_xfer();
    cfg_init();
    EA = 1;
    if (!recovery_mode) {
        uint8_t prev_sig = signal_present;

        spi_ensure_ready();
        nvs_boot_load();
        uvc_init();
        signal_present = prev_sig;
    }
    EA = 0;
    usb_descriptors_init();
    (void)dwc3_init();
    usb_idle_elapsed = 0U;
    EA = 1;
}

void main(void)
{
    __bit idle_dropped = 0;
    uint16_t elapsed;
    uint16_t now_tick;
    uint16_t last_rx_tick = 0U;

    board_init_clocks_timers();
    board_init_gpio_strap();
#if MS_DEMO_HOOKS && MS_DEMO_BOOT_EARLY
    demo_boot_early();
#endif
    boot_guard_init();
    cfg_init();
    spi_init();
    nvs_boot_load();
    if (!recovery_mode) {
        uac_init();
        video_init();
        overlay_init();
    }
    board_init_usb_pll();
#if MS_DEMO_HOOKS
    if (!recovery_mode)
        demo_boot_init();
#endif
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
    if (!recovery_mode)
        audio_codec_init();
#endif
    hid_init();
    uvc_init();
    usb_descriptors_init();
    (void)dwc3_init();

    /* Level-triggered INT0 for DWC3 event ring. */
    IT0 = 0;
    EX0 = 1;
    EA = 1;

    for (;;) {
        if (cold_reset_pending != 0U)
            chip_cold_reset();
        if (reenum_pending) {
            usb_reenumerate();
            idle_dropped = 0;
            continue;
        }
        if (erase_pending) {
            spi_ensure_ready();
            (void)spi_erase_fw_region();
            erase_pending = 0;
        }
        if (!recovery_mode) {
            if (cfg_dirty != 0U || cfg_dirty2 != 0U)
                cfg_apply_pending();
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
            if (mixer_dirty != 0U)
                audio_mixer_sync();
#endif
            EA = 0;
            now_tick = tick_count;
            EA = 1;
            if (nvs_pending_op != 0U)
                nvs_poll(now_tick);
#if !MS_IS_S_SERIES
            audio_v2_servo_poll(now_tick);
#endif
            if (boot_guard_armed != 0U && now_tick >= BOOT_GUARD_HEALTHY_TICK)
                boot_guard_disarm();
            if ((uint16_t)(now_tick - last_rx_tick) >= 2U) {
                last_rx_tick = now_tick;
#if !(MS_DEMO_HOOKS && MS_DEMO_NO_HDMI_RX)
                hdmi_rx_poll();
#endif
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC
                audio_codec_poll();
#endif
            }
            stream_state_sync();
#if !MS_IS_S_SERIES
            video_housekeeping_poll();
#endif
            overlay_task(now_tick);
#if MS_DEMO_HOOKS
            demo_main_tick();
#endif
        }
        if (!idle_dropped && usb_idle_timeout != 0U) {
            EA = 0;
            elapsed = usb_idle_elapsed;
            EA = 1;
            if (elapsed >= usb_idle_timeout) {
                XBYTE[REG_USB_STARTUP_WIN] = 0x3CU;
                idle_dropped = 1;
            }
        }
    }
}
