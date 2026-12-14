/* SPDX-License-Identifier: GPL-2.0-only */
/*
 * Reference contract for external standalone builds compiled with -DMS_DEMO_HOOKS=1.
 *
 * Consumers provide their own "demo_hooks.h" on the compiler include path (-I).
 * config.h includes "demo_hooks.h" after defining target/banking macros
 * (MS_IS_S_SERIES, MS_BANKED, MS_NONBANKED, MS_SAMEBANK, MS_CPU_MHZ) and fills
 * in defaults for any MS_DEMO_* switch left undefined.
 *
 * When MS_DEMO_HOOKS == 0 (the default), none of these hooks are compiled.
 */
#ifndef DEMO_HOOKS_H
#define DEMO_HOOKS_H

#include <stdint.h>

/* -------------------------------------------------------------------------
 * 1. Feature Switches (override before or inside demo_hooks.h)
 * ------------------------------------------------------------------------- */

/* Omit full HDMI RX/EDID/hardware audio pipelines in BANK1 (preserves SDRAM
 * PHY training in source_scan() and MSCF fallback_edid). Default: 1. */
#define MS_DEMO_NO_HDMI_RX          1

/* Keep S-series PLL2 and SDRAM clocks/resets live across UVC stop/reopen.
 * Exposes volatile __xdata uint8_t demo_sdram_ready in video.h. Default: 0. */
#define MS_DEMO_SDRAM_PERSIST       1

/* Advertise a single UAC 1.0 IF 3 Alt 1 (48 kHz / 16-bit / 2ch, 192 B MPS) in
 * SS & HS descriptors, stall alt > 1, and bypass aud_cfg_dirty. Default: 0. */
#define MS_DEMO_UAC_48K_ONLY        0

/* Route UAC EP 5 ISO IN transfers through CPU ISR callbacks below instead of
 * the hardware audio streamer. Default: 0. */
#define MS_DEMO_AUDIO_ISR           0

/* Dispatch vendor HID 0xA0 subcommands to demo_hid_cmd() before core 0xA0
 * handlers. Default: 0. */
#define MS_DEMO_HID_CMD             0

/* Enable built-in 0xE7 (cmd_buf[7] == 0x01) Report-2/3 bulk SDRAM upload in
 * hid.c using pure-ASM 32-bit aligned writes (EA=0 + SFR_8E=2 + 0xF058=0 close)
 * routed through DMA_EP0_IN_BUF (ep0_bulk=2, <= 2048 B). Also exports
 * hid_sdram_stream_begin() / hid_sdram_stream_feed() in hid.h. Default: 0. */
#define MS_DEMO_HID_SDRAM_UPLOAD    0

/* Enable custom Report-2/3 bulk OUT reception when !recovery_mode via
 * demo_hid_bulk_reset / demo_hid_bulk_ready / demo_hid_bulk_rx. Default: 0. */
#define MS_DEMO_HID_BULK_RX         0

/* Export volatile __xdata uint8_t spi_isr_gen in spi.h and increment it on
 * every core SPI transaction for main-loop/ISR arbitration. Default: 0. */
#define MS_DEMO_SPI_ISR_GEN         0

/* Optional explicit SPI Mode-0 clock divider (0..3) in spi_init().
 * When omitted, spi_init() automatically selects safe div=2 at cpu_mhz >= 96. */
/* #define MS_DEMO_SPI_DIV          2U */

/* Enable pure-ASM 144 MHz-safe SDRAM window helpers in sfr_win.c:
 * demo_sdram_write_word / demo_sdram_read_word / demo_sdram_blit_16b /
 * demo_sdram_fill_words (declared in video.h). Default: 0. */
#define MS_DEMO_SDRAM_WIN           0

/* Enable 48 MHz SDRAM PHY training + 144 MHz split-CKCON PLL0 boost helpers in
 * video_v3.c: demo_sdram_selftest / demo_sdram_phy_train /
 * demo_cpu_boost_144mhz / demo_cpu_restore_48mhz (implies SDRAM helpers and
 * automatically unwinds back to 48 MHz on recovery re-enum). Default: 0. */
#define MS_DEMO_PLL_BOOST           0

/* Optional extra lifecycle hooks (set to 1 to enable). Default: 0. */
#define MS_DEMO_BOOT_EARLY          0
#define MS_DEMO_ON_STREAM_STOP      0

/* Built-in zero-call VSYNC page-flip in int1_isr (irq.c). Default: 0 (off).
 *   1 = 0x100000-word stride (Y hi=0x00/0x10, NV12 UV hi=0x0A/0x1A)
 *   2 = 0x010000-word stride (Y hi=demo_next_buf, NV12 UV hi=0x0A|demo_next_buf)
 *   3 = 0x008000-word stride (Y mid=0x00/0x80, hi=0x00)
 * Exports demo_swap_req, demo_next_buf, demo_front_buf, demo_vsync_cnt,
 * demo_vsync_target in irq.h. Optional fixed XRAM mirror addresses:
 *   #define MS_DEMO_VSYNC_FRONT_BUF_ADDR  0x1F80U
 *   #define MS_DEMO_VSYNC_FLIPS_ADDR      0x1F84U */
#define MS_DEMO_VSYNC_SWAP          0

/* Custom zero-call inline ISR bodies (must NOT make function calls, per
 * check_static.py simple-ISR invariant). Default: 0. */
#define MS_DEMO_T0_HOOK             0
#define MS_DEMO_VSYNC_HOOK          0
/* #define DEMO_T0_ISR_BODY()    do { ... } while (0) */
/* #define DEMO_VSYNC_ISR_BODY() do { ... } while (0) */

/* -------------------------------------------------------------------------
 * 2. Scaler & SDRAM Window Parameters (S-series V3)
 * ------------------------------------------------------------------------- */

/* Stage-2 Q12 HSCALE right-edge tap margins (0 disables manual clamp).
 * Defaults: 4U for NV12 (4-tap chroma), 2U for YUY2/MJPEG/RGB24. */
#define MS_DEMO_SCALER_NV12_MARGIN  4U
#define MS_DEMO_SCALER_YUY2_MARGIN  2U

/* SDRAM window word bounds for NV12 (Y on 0xF580, UV on 0xFE80) and YUY2. */
#define MS_DEMO_NV12_Y_END          0x19FFFFUL
#define MS_DEMO_NV12_Y_BASE1        0x100000UL
#define MS_DEMO_NV12_Y_END1         0x19FFFFUL
#define MS_DEMO_NV12_UV_BASE0       0x0A0000UL
#define MS_DEMO_NV12_UV_END0        0x1FFFFFUL
#define MS_DEMO_NV12_UV_BASE1       0x1A0000UL
#define MS_DEMO_NV12_UV_END1        0x1FFFFFUL
#define MS_DEMO_YUY2_END0           0x1FFFFFUL
#define MS_DEMO_YUY2_BASE1          0x100000UL
#define MS_DEMO_YUY2_END1           0x1FFFFFUL

/* Pixel clock cap in 10 kHz units (25000 = 250 MHz keeps 0xF008[2] clear). */
#define MS_DEMO_PIXCLK_CAP_10K      25000UL

/* -------------------------------------------------------------------------
 * 3. Required & Optional Hook Declarations
 * ------------------------------------------------------------------------- */

/* Required lifecycle hooks (BANK0 or BANK1; called from main() / video_v3.c). */
void demo_boot_init(void);
void demo_main_tick(void);
void demo_on_stream_start(void);

/* Required scaler canvas query (called from scaler_v3.c):
 *   void demo_scaler_params(uint8_t fmt, uint16_t out_w, uint16_t out_h,
 *                           __xdata struct demo_scaler_win *out);
 * Declared in scaler.h; consumer provides the definition. */

/* Optional lifecycle hooks (enable via MS_DEMO_BOOT_EARLY / MS_DEMO_ON_STREAM_STOP). */
#if MS_DEMO_BOOT_EARLY
void demo_boot_early(void);
#endif
#if MS_DEMO_ON_STREAM_STOP
void demo_on_stream_stop(void);
#endif

/* Optional ISR-reachable HID 0xA0 hook (HOME, --nooverlay, 0 SDCC lib helpers).
 * Return non-zero if handled (with reply placed in buf[0..7]), else 0. */
#if MS_DEMO_HID_CMD
uint8_t demo_hid_cmd(__xdata uint8_t *buf) MS_NONBANKED;
#endif

/* Optional 0xE7 SDRAM upload gate (HOME, --nooverlay).
 * Return non-zero to accept arming at (page, byte_ofs). */
#if MS_DEMO_HID_SDRAM_UPLOAD
uint8_t demo_hid_sdram_can_arm(uint16_t page, uint16_t ofs) MS_NONBANKED;
#endif

/* Optional custom HID Report-2/3 bulk OUT hooks (HOME, --nooverlay). */
#if MS_DEMO_HID_BULK_RX
void demo_hid_bulk_reset(void) MS_NONBANKED;
uint8_t demo_hid_bulk_ready(uint8_t report_id, uint16_t wlen) MS_NONBANKED;
void demo_hid_bulk_rx(uint8_t report_id, uint16_t payload_len) MS_NONBANKED;
#endif

/* Optional UAC EP 5 CPU audio ISR callbacks (HOME, --nooverlay, 0 lib helpers).
 * demo_audio_on_ep5_inprog returns: 0 = idle, 1 = rearmed (UPDATETRANSFER),
 * 2 = stop EP 5. */
#if MS_DEMO_AUDIO_ISR
void demo_audio_reset(void) MS_NONBANKED;
void demo_audio_fill_buf(uint16_t dma_addr, uint16_t pkt_len) MS_NONBANKED;
uint8_t demo_audio_on_ep5_inprog(uint8_t status) MS_NONBANKED;
#endif

#endif /* DEMO_HOOKS_H */
