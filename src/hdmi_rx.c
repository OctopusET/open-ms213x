/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "reg_sys.h"
#include "reg_video.h"
#include "reg_audio.h"
#include "reg_hdmi_rx.h"
#include "reg_ops.h"
#include "config.h"
#include "cfg.h"
#include "board.h"
#include "uvc.h"
#include "uac.h"
#include "video.h"
#include "scaler.h"
#include "audio.h"
#include "hdmi_rx.h"
#if MS_HAS_HDMI_TX
#include "hdmi_tx.h"
#include "edid_filter.h"
#endif
#include "nosig_overlay.h"

#define HDMI_RX_CTRL_MAIN           0x00001UL
#define HDMI_RX_CTRL_MODET          0x00002UL
#define HDMI_RX_CTRL_HDMI           0x00004UL
#define HDMI_RX_CTRL_AUD            0x00010UL

#define PHYG3_CTRL_REPROGRAM        0x00000052UL
#define PHYG3_CTRL_NORMAL           0x00000050UL
#define IREG_CMD_WRITE              1UL
#define IREG_CMD_READ               2UL
#define IREG_ISTS_MASK              0x70000000UL

#define RX_IRQ_LINK_TMDS_CHG        (1UL << 6)
#define RX_IRQ_LINK_AKSV            (1UL << 25)
#define RX_HDCP_ENC_ACTIVE          (1UL << 9)
#define RX_IRQ_PKT_AVI_RCV          (1UL << 18)
#define RX_IRQ_PKT_CTS_CHG          (1UL << 22)
#define RX_IRQ_PKT_N_CHG            (1UL << 23)
#define RX_IRQ_PKT_AVI_CHG          (1UL << 24)
#define RX_IRQ_PKT_AIF_CHG          (1UL << 25)
#define RX_IRQ_PKT_VSI_CHG          (1UL << 27)
#define RX_IRQ_AFIFO_ERR_MASK       ((1UL << 4) | (1UL << 3))
#define RX_AFIFO_STS_MASK           0x1FUL
#define RX_AFIFO_STS_WEDGED         0x1DUL
#define RX_IRQ_TIM_CHG_MASK         ((1UL << 13) | (1UL << 6) | (1UL << 2) | 1UL)
#define RX_IRQ_TIM_VALID_CLR        0xFE6FUL

#define RX_TIM_VALID_MASK           ((1UL << 12) | (1UL << 8) | 0x07UL)
#define RX_TIM_STS_ILACE_BIT        (1UL << 3)
#define TIM_MAX_HFREQ_HZ            400000UL
#define TIM_HT_CLK_HZ               (16UL * 24000000UL)
#define MUTE_CHROMA_NEUTRAL         0x8000U

enum hdmi_rx_limits {
    IREG_DONE               = 1,
    IREG_TIMEOUT            = 5000,
    AFIFO_WEDGE_TICKS       = 5,
    AFIFO_RECOV_COOLDOWN    = 100,
    TIM_MIN_DIM             = 50,
    TIM_MAX_HACT            = 4096,
    TIM_MAX_VACT            = 2160,
    TIM_MAX_HTOT            = 8192,
    TIM_MAX_VTOT            = 4096,
    TIM_MAX_ILACE_VACT      = 1080,
    TIM_MAX_ILACE_VTOT      = 2048,
    VFREQ_MIN_X100          = 500,
    VFREQ_MAX_X100          = 24000,
    CTA_1080I50_FIELD_LINES = 625,
    TMDS_CLK_MIN            = 500,
    TMDS_HIGH_THRESH        = 20000,
    RX_EQ_TAPS              = 32,
    RX_READY_WAIT           = 60,
};

#define SYNC_DATA_MASK              0x30000000UL
#define SYNC_DATA_ON                0x10000000UL
#define SYNC_DATA_OFF               0x20000000UL

#define CEAVID_SWRESET              0x80000000UL
#define CEAVID_BIT1                 0x00000002UL
#define HDMI20_ERRDET_CLR           0x00008000UL

__xdata uint8_t rx_state;
__xdata uint8_t av_muted;
__xdata uint8_t rx_hdcp_status;
__xdata uint8_t raw_bypass_mode;
__xdata uint16_t locked_tmds;
__xdata struct hdmi_info rx_info;
__xdata uint8_t rx_hdr_valid;
__xdata uint8_t rx_hdr_eotf;
__xdata uint8_t rx_hdr_pkt[26];

#if MS_DEMO_HOOKS && MS_DEMO_NO_HDMI_RX
#define DEMO_RX_READY_WAIT      2U

#if MS_IS_S_SERIES
static const __code struct reg8_op rx_s_sdram_phy_seq[] = {
    REG8_CLR(REG_UNIT_OFF, 0x01U),
    SDRAM_PHY_INIT_OPS,
};
#endif

static const __code struct reg8_op rx_eq_def_seq[] = {
    REG8_CLR(REG_RX_F5E0, 0x70U),
    REG8_W(REG_RX_F5C2, 0x20U),
    REG8_CLR(REG_RX_F5C3, 0x0FU),
    REG8_W(REG_RX_F5D6, 0x03U),
    REG8_RMW(REG_RX_F5CF, 0x0FU, 0x02U),
    REG8_CLR(REG_RX_EQ_TAP, 0x1FU),
};

static void rx_reset_pulse(void) MS_SAMEBANK
{
    XBYTE[REG_RX_F5CF] |= 0x80U;
    delay_units(1U);
    XBYTE[REG_RX_F5CF] &= (uint8_t)~0x80U;
}

static void rx_eq_defaults(void) MS_SAMEBANK
{
    reg_apply_seq(rx_eq_def_seq, REG_SEQ_LEN(rx_eq_def_seq));
    rx_reset_pulse();
}

static uint8_t rx_eq_train(void) MS_SAMEBANK
{
    uint8_t tap;
    uint8_t best_start = 0U;
    uint8_t head_run = 0U;
    uint8_t best_run = 0U;
    uint8_t run_start = 0U;
    uint8_t run_len = 0U;
    uint8_t in_run = 0U;
    uint8_t total;
    uint8_t chosen;

    for (tap = 0U; tap < RX_EQ_TAPS; tap++) {
        XBYTE[REG_RX_EQ_TAP] = (XBYTE[REG_RX_EQ_TAP] & (uint8_t)~0x1FU) | tap;
        rx_reset_pulse();
        XBYTE[REG_RX_STREAM_KICK] |= 0x01U;
        delay_units(DEMO_RX_READY_WAIT);
        if ((XBYTE[REG_RX_STREAM_KICK] & 0x01U) != 0U) {
            if (run_start == 0U)
                head_run++;
            run_len++;
            in_run = 1U;
        } else {
            if (run_len > best_run) {
                best_start = run_start;
                best_run = run_len;
            }
            run_start = (uint8_t)(tap + 1U);
            run_len = 0U;
            in_run = 0U;
        }
    }

    if (in_run != 0U) {
        total = (run_start == 0U) ? run_len : (uint8_t)(run_len + head_run);
        if (total > best_run) {
            best_start = run_start;
            best_run = total;
        }
    }

    if (best_run == 0U) {
        rx_eq_defaults();
        return 0U;
    }

    chosen = (uint8_t)((best_start + (best_run >> 1)) & (RX_EQ_TAPS - 1U));
    XBYTE[REG_RX_EQ_TAP] = (XBYTE[REG_RX_EQ_TAP] & (uint8_t)~0x1FU) | chosen;
    rx_reset_pulse();
    return 1U;
}

uint8_t source_scan(void)
{
#if MS_IS_S_SERIES
    reg_apply_seq(rx_s_sdram_phy_seq, REG_SEQ_LEN(rx_s_sdram_phy_seq));
    f5ed_f5cf_enable(1U);
#endif
    if (rx_eq_train() != 0U)
        return 1U;

    rx_eq_defaults();
    XBYTE[REG_RX_STREAM_KICK] |= 0x01U;
    delay_units(DEMO_RX_READY_WAIT);
    return (XBYTE[REG_RX_STREAM_KICK] & 0x01U) ? 1U : 0U;
}

uint32_t hdmi_rx_read32(uint16_t addr) MS_SAMEBANK { (void)addr; return 0UL; }
void hdmi_rx_write32(uint16_t addr, uint32_t v) MS_SAMEBANK { (void)addr; (void)v; }
void hdmi_rx_modify32(uint16_t addr, uint32_t mask, uint32_t val) MS_SAMEBANK { (void)addr; (void)mask; (void)val; }
void hdmi_rx_set_bits32(uint16_t addr, uint32_t mask) MS_SAMEBANK { (void)addr; (void)mask; }
void hdmi_rx_clear_bits32(uint16_t addr, uint32_t mask) MS_SAMEBANK { (void)addr; (void)mask; }
void hdmi_rx_modify_bool32(uint16_t addr, uint32_t mask, uint8_t on) MS_SAMEBANK { (void)addr; (void)mask; (void)on; }
void hdmirx_init(uint32_t clk_hz) { (void)clk_hz; av_muted = 0U; rx_state = RX_ST_NO_SIGNAL; }
void hdmi_rx_reapply_raw_bypass(void) { }
void hdmi_rx_poll(void) { }
#else
static __xdata struct video_timing meas_timing;
static __xdata struct video_timing tmp_timing;
static __xdata struct hdmi_info tmp_info;
static __xdata uint8_t rx_hdr_tmp[26];
static __xdata uint8_t rx_hdr_ticks;
static __xdata uint8_t rx_hdr_pos;
static __xdata uint16_t rx_hdr_reg;
static __xdata uint16_t tmds_sample0;
static __xdata uint8_t settle_ticks;
static __xdata uint8_t mdt_clean_ticks;
static __xdata uint8_t phy_step_count;
static __xdata uint8_t phy_reinit_retries;
static __xdata uint8_t md_recheck_ticks;
static __xdata uint8_t unmute_ticks;
static __xdata uint8_t last_raw_bypass;
static __xdata uint8_t rx_phy_cd;
static __xdata uint8_t rx_dc_tmp;
static __xdata uint8_t afifo_wedge_ticks;
static __xdata uint8_t afifo_recov_cd;
static __xdata uint8_t rx_hdcp_aksv;
static __xdata uint8_t tm_seq;
static __xdata uint16_t tm_lock_acq_cnt;
static __xdata uint16_t tm_lock_loss_cnt;
static __xdata uint16_t tm_sig_loss_cnt;
static __xdata uint16_t tm_clk_chg_cnt;
static __xdata uint32_t rx_scratch32;

/* Ascending +0..+3 byte-lane accessors: DWC HDMI RX commits side-effects on +3.
 * Bracket the 4-byte transfer with EA=0 so usb_isr HID 0xB5 peeks on 0xE000..0xEFFF
 * never split a 32-bit quartet. */
uint32_t hdmi_rx_read32(uint16_t addr) MS_SAMEBANK
{
    volatile __xdata uint8_t *p = &XBYTE[addr];
    __bit saved_ea = EA;
    uint8_t b0, b1, b2, b3;
    uint32_t v;

    EA = 0;
    b0 = p[0];
    b1 = p[1];
    b2 = p[2];
    b3 = p[3];
    EA = saved_ea;

    v = (uint32_t)b3;
    v = (v << 8) | (uint32_t)b2;
    v = (v << 8) | (uint32_t)b1;
    v = (v << 8) | (uint32_t)b0;
    return v;
}

void hdmi_rx_write32(uint16_t addr, uint32_t v) MS_SAMEBANK
{
    volatile __xdata uint8_t *p = &XBYTE[addr];
    __bit saved_ea = EA;
    uint8_t b0 = (uint8_t)v;
    uint8_t b1 = (uint8_t)(v >> 8);
    uint8_t b2 = (uint8_t)(v >> 16);
    uint8_t b3 = (uint8_t)(v >> 24);

    EA = 0;
    p[0] = b0;
    p[1] = b1;
    p[2] = b2;
    p[3] = b3;
    EA = saved_ea;
}

static __xdata uint32_t rx_mod_tmp;

void hdmi_rx_modify32(uint16_t addr, uint32_t mask, uint32_t val) MS_SAMEBANK
{
    rx_scratch32 = hdmi_rx_read32(addr);
    rx_mod_tmp = val & mask;
    rx_scratch32 &= ~mask;
    rx_scratch32 |= rx_mod_tmp;
    hdmi_rx_write32(addr, rx_scratch32);
}

void hdmi_rx_set_bits32(uint16_t addr, uint32_t mask) MS_SAMEBANK
{
    hdmi_rx_modify32(addr, mask, mask);
}

void hdmi_rx_clear_bits32(uint16_t addr, uint32_t mask) MS_SAMEBANK
{
    hdmi_rx_modify32(addr, mask, 0UL);
}

void hdmi_rx_modify_bool32(uint16_t addr, uint32_t mask, uint8_t on) MS_SAMEBANK
{
    if (on != 0U)
        hdmi_rx_set_bits32(addr, mask);
    else
        hdmi_rx_clear_bits32(addr, mask);
}

static uint16_t phy_ireg_read(uint8_t reg) MS_SAMEBANK
{
    uint8_t st = 0U;
    uint16_t n = 0U;

    hdmi_rx_write32(RX_PHY_I2C_ADDR, (uint32_t)reg);
    hdmi_rx_write32(RX_PHY_I2C_CMD, IREG_CMD_READ);
    while (st == 0U && n < IREG_TIMEOUT) {
        delay_units(1U);
        n++;
        st = (uint8_t)((hdmi_rx_read32(RX_IRQ_LINK_STS) >> 28) & 7UL);
    }
    hdmi_rx_write32(RX_IRQ_LINK_CLR, IREG_ISTS_MASK);
    return (st == IREG_DONE) ? (uint16_t)hdmi_rx_read32(RX_PHY_I2C_RDATA) : 0U;
}

static void phy_ireg_write(uint8_t reg, uint16_t val) MS_SAMEBANK
{
    uint8_t st = 0U;
    uint16_t n = 0U;

    hdmi_rx_write32(RX_PHY_I2C_ADDR, (uint32_t)reg);
    hdmi_rx_write32(RX_PHY_I2C_WDATA, (uint32_t)val);
    hdmi_rx_write32(RX_PHY_I2C_CMD, IREG_CMD_WRITE);
    while (st == 0U && n < IREG_TIMEOUT) {
        delay_units(1U);
        n++;
        st = (uint8_t)((hdmi_rx_read32(RX_IRQ_LINK_STS) >> 28) & 7UL);
    }
    hdmi_rx_write32(RX_IRQ_LINK_CLR, IREG_ISTS_MASK);
}

static void phy_ireg_update(uint8_t reg, uint16_t mask, uint16_t val) MS_SAMEBANK
{
    uint16_t cur = phy_ireg_read(reg);

    phy_ireg_write(reg, (uint16_t)((cur & ~mask) | (val & mask)));
}

static void ireg_write_triple(uint16_t val) MS_SAMEBANK
{
    phy_ireg_write(PHY_REG_EQ_CH0, val);
    phy_ireg_write(PHY_REG_EQ_CH1, val);
    phy_ireg_write(PHY_REG_EQ_CH2, val);
}

static void phy_eq_default(void) MS_SAMEBANK
{
    ireg_write_triple(PHY_EQ_WORD_DEFAULT);
}

static void phy_eqctrl1_write(uint8_t high) MS_SAMEBANK
{
    uint16_t v = (high != 0U) ? 0x4445U : 0x4444U;

    phy_ireg_write(PHY_REG_EQCTL_CH0, v);
    phy_ireg_write(PHY_REG_EQCTL_CH1, v);
    phy_ireg_write(PHY_REG_EQCTL_CH2, v);
}

struct phy_ireg_op {
    uint8_t  reg;
    uint16_t val;
};

struct reg32_op {
    uint16_t addr;
    uint32_t mask;
    uint32_t val;
};

#define REG32_W(a, v)       { (a), 0xFFFFFFFFUL, (v) }
#define REG32_M(a, m, v)    { (a), (m), (v) }
#define REG32_SET(a, m)     { (a), (m), (m) }
#define REG32_CLR(a, m)     { (a), (m), 0UL }

static const __code struct phy_ireg_op phy_preset_seq[] = {
    { PHY_REG_CMU_CFG, 0x2260U },
    { PHY_REG_MPLL2,   0x1394U },
    { PHY_REG_MPLL3,   0x24DAU },
    { PHY_REG_MPLL4,   0x1291U },
    { PHY_REG_MPLL5,   0x324AU },
    { PHY_REG_MPLL6,   0x0002U },
    { PHY_REG_MPLL7,   0x0100U },
    { PHY_REG_MPLL8,   0x0000U },
};

static const __code struct reg8_op rx_aupll_sys_seq[] = {
    REG8_W(REG_AUPLL_STEP_LO, 0x00U),
    REG8_W(REG_AUPLL_STEP_HI, 0x03U),
    REG8_W(REG_AUPLL_COEF, 0x0AU),
    REG8_CLR(REG_AUPLL_FIFO_EN, 0x01U),
    REG8_SET(REG_RX_SYS_F061, 0x04U),
    REG8_SET(REG_RX_SYS_F063, 0x02U),
    REG8_SET(REG_RX_SYS_F061, 0x08U),
    REG8_RMW(REG_RX_SYS_F061, 0x03U, 0x01U),
};

/* DWC HDMI RX bring-up fields: clock monitor, mode recovery, timing thresholds, audio, SCDC. */
static const __code struct reg32_op hdmirx_core_init_seq[] = {
    REG32_W(RX_CLKMON_CFG,     (0x11UL << 20) | (2UL << 16) | (0xFFFUL << 4)),
    REG32_W(RX_CLKMON_RANGE,   (0xFFFFUL << 16) | 0x0800UL),
    REG32_W(RX_MODE_CTRL,      (3UL << 28) | (1UL << 20) | (5UL << 16) | (1UL << 5)),
    REG32_W(RX_ERR_PROTECT,    (0x3FUL << 8) | (3UL << 3)),
    REG32_M(RX_TIM_ILACE,      (0xFFUL << 24), (1UL << 28) | (1UL << 24)),
    REG32_W(RX_TIM_HCTRL,      (2UL << 12) | (2UL << 8) | (3UL << 4) | 0x0AUL),
    REG32_W(RX_TIM_VTHRESH,    (2UL << 10) | (2UL << 8) | (2UL << 6) | (1UL << 4) | 2UL),
    REG32_M(RX_PKT_ACR_CTRL,   (7UL << 2), (5UL << 2)),
    REG32_M(RX_AMUTE_CTRL,     (3UL << 5), 0UL),
#if MS_IS_S_SERIES
    REG32_SET(RX_AFIFO_CTRL,   (1UL << 17)),
#if MS_HAS_HDMI_TX
    REG32_CLR(RX_ASAO_CTRL,    (0x3FFUL << 1)),
#endif
#else
    REG32_CLR(RX_ASAO_CTRL,    (0x3FFUL << 1)),
#endif
    REG32_M(RX_DEEPCOLOR_CTRL, (0x0FUL << 2), (2UL << 2)),
    REG32_SET(RX_PKT_ERR_FILT, 0x0FFFUL),
    REG32_SET(RX_SCDC_CFG,     1UL),
    REG32_SET(RX_HDMI20_CFG,   (0x0FUL << 8)),
    REG32_CLR(RX_HDMI20_CFG,   (1UL << 12)),
    REG32_SET(RX_HDMI20_CFG,   (1UL << 14)),
};

#if MS_IS_S_SERIES
static const __code struct reg8_op rx_s_sdram_phy_seq[] = {
    REG8_CLR(REG_UNIT_OFF, 0x01U),
    SDRAM_PHY_INIT_OPS,
};
#endif

static const __code struct reg8_op rx_eq_def_seq[] = {
    REG8_CLR(REG_RX_F5E0, 0x70U),
    REG8_W(REG_RX_F5C2, 0x20U),
    REG8_CLR(REG_RX_F5C3, 0x0FU),
    REG8_W(REG_RX_F5D6, 0x03U),
    REG8_RMW(REG_RX_F5CF, 0x0FU, 0x02U),
    REG8_CLR(REG_RX_EQ_TAP, 0x1FU),
};

static volatile __xdata uint16_t rx_seq_addr;
static volatile __xdata uint32_t rx_seq_mask;
static volatile __xdata uint32_t rx_seq_val;

static void hdmi_rx_apply_core_init(void) MS_SAMEBANK
{
    uint8_t i;

    for (i = 0U; i < REG_SEQ_LEN(hdmirx_core_init_seq); i++) {
        rx_seq_addr = hdmirx_core_init_seq[i].addr;
        rx_seq_mask = hdmirx_core_init_seq[i].mask;
        rx_seq_val  = hdmirx_core_init_seq[i].val;
        if (rx_seq_mask == 0xFFFFFFFFUL)
            hdmi_rx_write32(rx_seq_addr, rx_seq_val);
        else
            hdmi_rx_modify32(rx_seq_addr, rx_seq_mask, rx_seq_val);
    }
}

static void hdmi_phy_mpll_program(void) MS_SAMEBANK
{
    uint8_t i;

    phy_ireg_update(PHY_REG_OVL_CTRL, 0x0002U, 0x0002U);
    for (i = 0U; i < REG_SEQ_LEN(phy_preset_seq); i++)
        phy_ireg_write(phy_preset_seq[i].reg, phy_preset_seq[i].val);
    phy_ireg_write(PHY_REG_FSM_OVR2, 0x0020U);
    phy_ireg_update(PHY_REG_EQCTL_CH0, 0x0007U, 0x0004U);
    phy_ireg_update(PHY_REG_EQCTL_CH1, 0x0007U, 0x0004U);
    phy_ireg_update(PHY_REG_EQCTL_CH2, 0x0007U, 0x0004U);
}

static void hdmi_rx_sync_data_enable(uint8_t on) MS_SAMEBANK
{
    hdmi_rx_modify32(RX_SYNC_CTRL, SYNC_DATA_MASK,
                     (on != 0U) ? SYNC_DATA_ON : SYNC_DATA_OFF);
}

static void ceavid_bit1_apply(uint8_t on) MS_SAMEBANK
{
    hdmi_rx_modify_bool32(RX_VID_OUT_CFG, CEAVID_BIT1, on);
}

static void errdet_clr(void) MS_SAMEBANK
{
    hdmi_rx_set_bits32(RX_HDMI20_CFG, HDMI20_ERRDET_CLR);
    hdmi_rx_clear_bits32(RX_HDMI20_CFG, HDMI20_ERRDET_CLR);
    delay_units(10U);
}

static uint8_t errdet_wrong_status(uint16_t thresh) MS_SAMEBANK
{
    __xdata uint16_t cnt[3];
    uint8_t i;
    uint8_t any_nz = 0U;

    cnt[0] = (uint16_t)(hdmi_rx_read32(RX_SCDC_ERR0) >> 16);
    rx_scratch32 = hdmi_rx_read32(RX_SCDC_ERR1);
    cnt[1] = (uint16_t)rx_scratch32;
    cnt[2] = (uint16_t)(rx_scratch32 >> 16);

    for (i = 0U; i < 3U; i++) {
        if ((cnt[i] & 0x8000U) != 0U)
            cnt[i] &= 0x7FFFU;
        else
            cnt[i] = 0xFFFFU;
        if (cnt[i] > 0U)
            any_nz = 1U;
    }

    if (any_nz != 0U)
        errdet_clr();

    for (i = 0U; i < 3U; i++) {
        if (cnt[i] >= thresh)
            return 1U;
    }
    return 0U;
}

static void phy_eq_preset_apply(uint8_t sel) MS_SAMEBANK
{
    if (sel == 1U) {
        ireg_write_triple(PHY_EQ_WORD_P1);
        ireg_write_triple(PHY_EQ_WORD_DEFAULT);
        delay_units(100U);
        ireg_write_triple(PHY_EQ_WORD_P1);
    } else if (sel == 2U) {
        ireg_write_triple(PHY_EQ_WORD_P2);
    } else {
        phy_eq_default();
    }
    delay_units(50U);
    errdet_clr();
}

/* PHY escalation: reprogram PHY Gen3 MPLL and EQCTRL1 after repeated EQ steps. */
static void rx_phy_reinit(void) MS_SAMEBANK
{
    hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_REPROGRAM);
    spin2(1U);
    hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_NORMAL);
    hdmi_phy_mpll_program();
    rx_phy_cd = 0U;
}

static void rx_phy_default(void) MS_SAMEBANK
{
    phy_ireg_update(PHY_REG_SYS_CFG, PHY_SYSCFG_COLOR_DEPTH, 0U);
    rx_phy_cd = 0U;
    hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_REPROGRAM);
    hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_NORMAL);
    phy_eq_default();
    hdmi_rx_write32(RX_PHY_EQ_SLOT, 0UL);
}

/* Exact 98 x 32-bit LE writes (392 B, including 232 B IREG) for Synopsys PHY Gen3 init. */
void hdmirx_init(uint32_t clk_hz)
{
    uint16_t rate_a;
    uint16_t rate_b;

    rx_state = RX_ST_NO_SIGNAL;
    av_muted = 1U;
    rx_hdcp_status = 0U;
    rx_hdcp_aksv = 0U;
    raw_bypass_mode = cfg_live.raw_bypass_mode;
    last_raw_bypass = raw_bypass_mode;
    locked_tmds = 0U;
    tmds_sample0 = 0U;
    settle_ticks = 0U;
    mdt_clean_ticks = 0U;
    phy_step_count = 0U;
    phy_reinit_retries = 0U;
    md_recheck_ticks = 0U;
    unmute_ticks = 0U;
    rx_phy_cd = 0U;
    afifo_wedge_ticks = 0U;
    afifo_recov_cd = 0U;

    rx_info.hdmi_flag = 0U;
    rx_info.vic = 0U;
    rx_info.video_clk = 0U;
    rx_info.clk_rpt = 0U;
    rx_info.scan_info = 0U;
    rx_info.aspect_ratio = 0U;
    rx_info.color_space = HDMI_RGB;
    rx_info.color_depth = 0U;
    rx_info.colorimetry = 0U;
    rx_info.avi_q_yq = 0U;
    rx_info.avi_it_content = 0U;
    rx_info.video_format = 0U;
    rx_info.hdmi_vic = 0U;
    rx_info.structure_3d = 0U;
    rx_info.audio_channels = 1U;
    rx_info.audio_ca = 0U;

    /* Step A: RX soft reset + AUPLL + core clock gates + DWC RX core config (17 W32) */
    hdmi_rx_write32(RX_SW_RST, HDMI_RX_CTRL_MAIN);
    reg_apply_seq(rx_aupll_sys_seq, REG_SEQ_LEN(rx_aupll_sys_seq));
    hdmi_rx_apply_core_init();

    XBYTE[REG_RX_SYS_F060] |= 0x03U;
    XBYTE[REG_RX_SYS_F065] |= 0x08U;

    /* Step B: PHY Gen3 init (81 W32; exact 232 B in 0xE2C0..0xE2DF) */
    rate_a = (uint16_t)(clk_hz / 10000UL * 100UL / 10000UL);
    rate_b = (uint16_t)(clk_hz / 10000UL * 110UL / 10000UL);
    hdmi_rx_write32(RX_PHY_I2C_TIMING, ((uint32_t)rate_a << 16) | (uint32_t)rate_b);
    hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_REPROGRAM);
    spin2(1U);
    hdmi_phy_mpll_program();
    hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_NORMAL);
    phy_eq_default();
    hdmi_rx_write32(RX_PHY_EQ_SLOT, 0UL);
    hdmi_rx_sync_data_enable(0U);
#if MS_IS_S_SERIES
    hdmi_rx_write32(RX_SW_RST, HDMI_RX_CTRL_AUD);
#endif

    {
        uint8_t i;
        for (i = 0U; i < XRAM_TELEMETRY_LEN; i++)
            XBYTE[XRAM_TELEMETRY_BASE + i] = 0U;
        XBYTE[XRAM_TELEMETRY_BASE + 0x00U] = (uint8_t)'T';
        XBYTE[XRAM_TELEMETRY_BASE + 0x01U] = (uint8_t)'M';
        XBYTE[XRAM_TELEMETRY_BASE + 0x02U] = 1U;
        XBYTE[XRAM_TELEMETRY_BASE + 0x18U] = 0xFFU;
        for (i = 0U; i < XRAM_TELEMETRY_EXT_LEN; i++)
            XBYTE[XRAM_TELEMETRY_EXT_BASE + i] = 0U;
        XBYTE[XRAM_TELEMETRY_EXT_BASE + 0x00U] = (uint8_t)'T';
        XBYTE[XRAM_TELEMETRY_EXT_BASE + 0x01U] = (uint8_t)'2';
        XBYTE[XRAM_TELEMETRY_EXT_BASE + 0x02U] = 1U;
        tm_seq = 0U;
        tm_lock_acq_cnt = 0U;
        tm_lock_loss_cnt = 0U;
        tm_sig_loss_cnt = 0U;
        tm_clk_chg_cnt = 0U;
    }
    rx_hdr_valid = 0U;
    rx_hdr_eotf = 0xFFU;
    rx_hdr_ticks = 0U;
    {
        uint8_t i;
        for (i = 0U; i < 26U; i++)
            rx_hdr_pkt[i] = 0U;
    }
}

static void rx_reset_pulse(void) MS_SAMEBANK
{
    XBYTE[REG_RX_F5CF] |= 0x80U;
    delay_units(1U);
    XBYTE[REG_RX_F5CF] &= (uint8_t)~0x80U;
}

static void rx_eq_defaults(void) MS_SAMEBANK
{
    reg_apply_seq(rx_eq_def_seq, REG_SEQ_LEN(rx_eq_def_seq));
    rx_reset_pulse();
}

static uint8_t rx_eq_train(void) MS_SAMEBANK
{
    uint8_t tap;
    uint8_t best_start = 0U;
    uint8_t head_run = 0U;
    uint8_t best_run = 0U;
    uint8_t run_start = 0U;
    uint8_t run_len = 0U;
    uint8_t in_run = 0U;
    uint8_t total;
    uint8_t chosen;

    for (tap = 0U; tap < RX_EQ_TAPS; tap++) {
        XBYTE[REG_RX_EQ_TAP] = (XBYTE[REG_RX_EQ_TAP] & (uint8_t)~0x1FU) | tap;
        rx_reset_pulse();
        XBYTE[REG_RX_STREAM_KICK] |= 0x01U;
        delay_units(RX_READY_WAIT);
        if ((XBYTE[REG_RX_STREAM_KICK] & 0x01U) != 0U) {
            if (run_start == 0U)
                head_run++;
            run_len++;
            in_run = 1U;
        } else {
            if (run_len > best_run) {
                best_start = run_start;
                best_run = run_len;
            }
            run_start = (uint8_t)(tap + 1U);
            run_len = 0U;
            in_run = 0U;
        }
    }

    if (in_run != 0U) {
        total = (run_start == 0U) ? run_len : (uint8_t)(run_len + head_run);
        if (total > best_run) {
            best_start = run_start;
            best_run = total;
        }
    }

    if (best_run == 0U) {
        rx_eq_defaults();
        return 0U;
    }

    chosen = (uint8_t)((best_start + (best_run >> 1)) & (RX_EQ_TAPS - 1U));
    XBYTE[REG_RX_EQ_TAP] = (XBYTE[REG_RX_EQ_TAP] & (uint8_t)~0x1FU) | chosen;
    rx_reset_pulse();
    return 1U;
}

uint8_t source_scan(void)
{
#if MS_IS_S_SERIES
    /* S-series SDRAM/DDR PHY init runs here on each source scan. */
    reg_apply_seq(rx_s_sdram_phy_seq, REG_SEQ_LEN(rx_s_sdram_phy_seq));
    f5ed_f5cf_enable(1U);
#endif
    if (rx_eq_train() != 0U)
        return 1U;

    rx_eq_defaults();
    XBYTE[REG_RX_STREAM_KICK] |= 0x01U;
    delay_units(RX_READY_WAIT);
    return (XBYTE[REG_RX_STREAM_KICK] & 0x01U) ? 1U : 0U;
}

static uint16_t hdmi_rx_get_tmds_clk(void) MS_SAMEBANK
{
    rx_scratch32 = hdmi_rx_read32(RX_CLKMON_VAL);
    if (((rx_scratch32 >> 17) & 1UL) == 0UL)
        return 0U;
    return (uint16_t)(((rx_scratch32 & 0xFFFFUL) * 2400UL) / 4095UL);
}

static uint32_t mdt_get_hfreq(void) MS_SAMEBANK
{
    uint16_t n = (uint16_t)(hdmi_rx_read32(RX_TIM_HPER) >> 16);

    return (n != 0U) ? (TIM_HT_CLK_HZ / (uint32_t)n) : 0UL;
}

/* Measure active input timing into static tmp_timing to keep DSEG slocs near zero. */
static uint8_t rx_measure_timing(void) MS_SAMEBANK
{
    uint16_t hblk;
    uint16_t hfp;

    rx_scratch32 = hdmi_rx_read32(RX_TIM_STS);
    if ((rx_scratch32 & RX_TIM_VALID_MASK) != RX_TIM_VALID_MASK)
        return 0U;

    tmp_timing.polarity = ((rx_scratch32 & RX_TIM_STS_ILACE_BIT) == 0UL) ? 1U : 0U;
    tmp_timing.polarity |= (uint8_t)((hdmi_rx_read32(RX_LINK_STS) >> 7) & 6UL);

    tmp_timing.vtotal  = (uint16_t)hdmi_rx_read32(RX_TIM_VTOT);
    tmp_timing.vactive = (uint16_t)hdmi_rx_read32(RX_TIM_VACT);
    tmp_timing.pixclk  = hdmi_rx_get_tmds_clk();

    rx_scratch32 = hdmi_rx_read32(RX_TIM_HACT_BLK);
    tmp_timing.hactive = (uint16_t)rx_scratch32;
    hblk               = (uint16_t)(rx_scratch32 >> 16);

    rx_scratch32 = hdmi_rx_read32(RX_TIM_HFP_SYNC);
    hfp                   = (uint16_t)rx_scratch32;
    tmp_timing.hsyncwidth = (uint16_t)(rx_scratch32 >> 16);

    if (tmp_timing.hactive < TIM_MIN_DIM || tmp_timing.hactive > TIM_MAX_HACT)
        return 0U;
    if (hblk < hfp || hblk > (uint16_t)(TIM_MAX_HTOT - tmp_timing.hactive))
        return 0U;
    tmp_timing.htotal  = (uint16_t)(tmp_timing.hactive + hblk);
    tmp_timing.hoffset = (uint16_t)(hblk - hfp);

    if (tmp_timing.htotal < TIM_MIN_DIM || tmp_timing.vtotal < TIM_MIN_DIM
        || tmp_timing.vactive < TIM_MIN_DIM
        || tmp_timing.htotal < tmp_timing.hoffset
        || tmp_timing.vtotal < tmp_timing.vactive)
        return 0U;

    if ((tmp_timing.polarity & 1U) == 0U) {
        if (tmp_timing.vactive > TIM_MAX_ILACE_VACT
            || tmp_timing.vtotal > TIM_MAX_ILACE_VTOT)
            return 0U;
        /* Convert per-field line count to full-frame total (CTA-861 VIC 39 1080i50 is 2x625). */
        if (tmp_timing.vtotal == CTA_1080I50_FIELD_LINES)
            tmp_timing.vtotal <<= 1;
        else if ((tmp_timing.vtotal & 1U) != 0U)
            tmp_timing.vtotal = (uint16_t)((tmp_timing.vtotal << 1) - 1U);
        else
            tmp_timing.vtotal = (uint16_t)((tmp_timing.vtotal << 1) + 1U);
    } else if (tmp_timing.vactive > TIM_MAX_VACT || tmp_timing.vtotal > TIM_MAX_VTOT) {
        return 0U;
    }

    /* Cap hfreq before * 100UL so 32-bit multiplication can never overflow. */
    rx_scratch32 = mdt_get_hfreq();
    if (rx_scratch32 == 0UL || rx_scratch32 > TIM_MAX_HFREQ_HZ)
        return 0U;
    rx_scratch32 = (rx_scratch32 * 100UL) / (uint32_t)tmp_timing.vtotal;
    if ((tmp_timing.polarity & 1U) == 0U) {
        rx_scratch32 <<= 1;
        tmp_timing.vactive <<= 1;
    }
    if (rx_scratch32 < (uint32_t)VFREQ_MIN_X100 || rx_scratch32 > (uint32_t)VFREQ_MAX_X100)
        return 0U;
    tmp_timing.vfreq = (uint16_t)rx_scratch32;

    tmp_timing.vsyncwidth = (uint16_t)(hdmi_rx_read32(RX_TIM_VSYNC) >> 16);
    tmp_timing.voffset    = (uint16_t)hdmi_rx_read32(RX_TIM_VBACK);
    tmp_timing.voffset    = (uint16_t)(tmp_timing.voffset + tmp_timing.vsyncwidth);
    return 1U;
}

static uint8_t hdmi_rx_read_color_depth(void) MS_SAMEBANK
{
    uint8_t dcm;

    rx_scratch32 = hdmi_rx_read32(RX_LINK_STS);
    dcm = (uint8_t)(rx_scratch32 >> 28);
    if (dcm < 4U || dcm > 7U)
        return 0U;
    rx_scratch32 = hdmi_rx_read32(RX_PKT_GCP);
    if (((rx_scratch32 >> 4) & 0x0FUL) == 0UL)
        return 0U;
    return (uint8_t)(dcm - 4U);
}

/* Reads InfoFrame and link status into static tmp_info, one 32-bit reg at a time. */
static void hdmi_rx_read_tmp_config(void) MS_SAMEBANK
{
    uint8_t c;
    uint8_t itc;
    uint8_t vfmt;

    rx_scratch32 = hdmi_rx_read32(RX_PKT_STS);
    tmp_info.hdmi_flag = ((rx_scratch32 >> 28) & 1UL) ? 0U : 1U;
    tmp_info.video_clk = hdmi_rx_get_tmds_clk();

    rx_scratch32 = hdmi_rx_read32(RX_PKT_AVI_DATA);
    tmp_info.vic          = (uint8_t)((rx_scratch32 >> 24) & 0x7FUL);
    tmp_info.scan_info    = (uint8_t)(rx_scratch32 & 0x03UL);
    tmp_info.aspect_ratio = (uint8_t)((rx_scratch32 >> 12) & 0x03UL);
    /* Ignore stale AVI Y bits when receiver is in DVI mode. */
    tmp_info.color_space  = tmp_info.hdmi_flag ? (uint8_t)((rx_scratch32 >> 5) & 0x03UL) : HDMI_RGB;
    c = (uint8_t)((rx_scratch32 >> 14) & 0x03UL);
    tmp_info.colorimetry  = (c == 3U) ? (uint8_t)(((rx_scratch32 >> 20) & 0x07UL) + 3U) : c;
    tmp_info.avi_q_yq     = (uint8_t)((rx_scratch32 >> 18) & 0x03UL);
    itc                   = (rx_scratch32 & 0x00800000UL) ? 1U : 0U;

    rx_scratch32 = hdmi_rx_read32(RX_PKT_AVI_HDR);
    tmp_info.clk_rpt       = (uint8_t)((rx_scratch32 >> 24) & 0x0FUL);
    tmp_info.avi_q_yq     |= (uint8_t)((rx_scratch32 >> 26) & 0x30UL);
    tmp_info.avi_it_content = (itc != 0U) ? (uint8_t)(((rx_scratch32 >> 28) & 0x03UL) + 1U) : 0U;

    tmp_info.color_depth = hdmi_rx_read_color_depth();

    rx_scratch32 = hdmi_rx_read32(RX_PKT_VSI0);
    vfmt = (uint8_t)((rx_scratch32 >> 5) & 0x07UL);
    tmp_info.video_format = (vfmt == 1U || vfmt == 2U) ? vfmt : 0U;
    tmp_info.hdmi_vic     = (vfmt == 1U) ? (uint8_t)((rx_scratch32 >> 8) & 0xFFUL) : 0U;
    tmp_info.structure_3d = (vfmt == 2U) ? (uint8_t)((rx_scratch32 >> 20) & 0x0FUL) : 0U;

    rx_scratch32 = hdmi_rx_read32(RX_PKT_AIF0);
    tmp_info.audio_channels = (uint8_t)(rx_scratch32 & 0x07UL);
    if (tmp_info.audio_channels == 0U)
        tmp_info.audio_channels = 1U;
    tmp_info.audio_ca = (uint8_t)(rx_scratch32 >> 24);
}

static void rx_hdr_clear(void) MS_SAMEBANK
{
    uint8_t i;

    rx_hdr_valid = 0U;
    rx_hdr_eotf = 0xFFU;
    rx_hdr_ticks = 0U;
    for (i = 0U; i < 26U; i++)
        rx_hdr_pkt[i] = 0U;
}

static void rx_read_drm_infoframe(void) MS_SAMEBANK
{
    uint8_t sum;
    uint8_t i;

    rx_scratch32 = hdmi_rx_read32(RX_PKT_DRM_HDR);
    if ((uint8_t)rx_scratch32 != 0x01U || (uint8_t)(rx_scratch32 >> 8) != 0x1AU)
        return;

    rx_scratch32 = hdmi_rx_read32(RX_PKT_DRM0);
    sum = (uint8_t)(0x87U + 0x01U + 0x1AU + (uint8_t)rx_scratch32);
    rx_hdr_tmp[0] = (uint8_t)(rx_scratch32 >> 8);
    rx_hdr_tmp[1] = (uint8_t)(rx_scratch32 >> 16);
    rx_hdr_tmp[2] = (uint8_t)(rx_scratch32 >> 24);
    rx_hdr_pos = 3U;
    for (rx_hdr_reg = RX_PKT_DRM1; rx_hdr_reg <= RX_PKT_DRM5; rx_hdr_reg += 4U) {
        rx_scratch32 = hdmi_rx_read32(rx_hdr_reg);
        rx_hdr_tmp[rx_hdr_pos]      = (uint8_t)rx_scratch32;
        rx_hdr_tmp[rx_hdr_pos + 1U] = (uint8_t)(rx_scratch32 >> 8);
        rx_hdr_tmp[rx_hdr_pos + 2U] = (uint8_t)(rx_scratch32 >> 16);
        rx_hdr_tmp[rx_hdr_pos + 3U] = (uint8_t)(rx_scratch32 >> 24);
        rx_hdr_pos = (uint8_t)(rx_hdr_pos + 4U);
    }
    rx_scratch32 = hdmi_rx_read32(RX_PKT_DRM6);
    rx_hdr_tmp[23] = (uint8_t)rx_scratch32;
    rx_hdr_tmp[24] = (uint8_t)(rx_scratch32 >> 8);
    rx_hdr_tmp[25] = (uint8_t)(rx_scratch32 >> 16);

    for (i = 0U; i < 26U; i++)
        sum = (uint8_t)(sum + rx_hdr_tmp[i]);
    if (sum != 0U)
        return;

    for (i = 0U; i < 26U; i++)
        rx_hdr_pkt[i] = rx_hdr_tmp[i];
    rx_hdr_eotf = rx_hdr_pkt[0];
    rx_hdr_valid = 1U;
    rx_hdr_ticks = 0U;
}

static void copy_tmp_to_rx_info(void) MS_SAMEBANK
{
    rx_info.hdmi_flag      = tmp_info.hdmi_flag;
    rx_info.vic            = tmp_info.vic;
    rx_info.video_clk      = tmp_info.video_clk;
    rx_info.clk_rpt        = tmp_info.clk_rpt;
    rx_info.scan_info      = tmp_info.scan_info;
    rx_info.aspect_ratio   = tmp_info.aspect_ratio;
    rx_info.color_space    = tmp_info.color_space;
    rx_info.color_depth    = tmp_info.color_depth;
    rx_info.colorimetry    = tmp_info.colorimetry;
    rx_info.avi_q_yq       = tmp_info.avi_q_yq;
    rx_info.avi_it_content = tmp_info.avi_it_content;
    rx_info.video_format   = tmp_info.video_format;
    rx_info.hdmi_vic       = tmp_info.hdmi_vic;
    rx_info.structure_3d   = tmp_info.structure_3d;
    rx_info.audio_channels = tmp_info.audio_channels;
    rx_info.audio_ca       = tmp_info.audio_ca;
}

static void copy_tmp_to_meas_timing(void) MS_SAMEBANK
{
    meas_timing.polarity   = tmp_timing.polarity;
    meas_timing.htotal     = tmp_timing.htotal;
    meas_timing.vtotal     = tmp_timing.vtotal;
    meas_timing.hactive    = tmp_timing.hactive;
    meas_timing.vactive    = tmp_timing.vactive;
    meas_timing.pixclk     = tmp_timing.pixclk;
    meas_timing.vfreq      = tmp_timing.vfreq;
    meas_timing.hoffset    = tmp_timing.hoffset;
    meas_timing.voffset    = tmp_timing.voffset;
    meas_timing.hsyncwidth = tmp_timing.hsyncwidth;
    meas_timing.vsyncwidth = tmp_timing.vsyncwidth;
}

static uint8_t tmp_timing_differs_meas(void) MS_SAMEBANK
{
    if (meas_timing.polarity != tmp_timing.polarity
        || meas_timing.htotal != tmp_timing.htotal
        || meas_timing.vtotal != tmp_timing.vtotal
        || meas_timing.hactive != tmp_timing.hactive
        || meas_timing.vactive != tmp_timing.vactive
        || meas_timing.hoffset != tmp_timing.hoffset
        || meas_timing.voffset != tmp_timing.voffset
        || meas_timing.hsyncwidth != tmp_timing.hsyncwidth
        || meas_timing.vsyncwidth != tmp_timing.vsyncwidth)
        return 1U;
    return 0U;
}

static void hdmi_rx_pixel_clk_config(uint8_t color_depth) MS_SAMEBANK
{
    uint16_t cur = phy_ireg_read(PHY_REG_SYS_CFG);

    if (((cur & PHY_SYSCFG_COLOR_DEPTH) >> PHY_SYSCFG_CD_SHIFT) != color_depth) {
        hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_REPROGRAM);
        spin2(1U);
        phy_ireg_write(PHY_REG_SYS_CFG,
                       (uint16_t)((cur & (uint16_t)~PHY_SYSCFG_COLOR_DEPTH)
                                  | (((uint16_t)color_depth << PHY_SYSCFG_CD_SHIFT)
                                     & PHY_SYSCFG_COLOR_DEPTH)));
        hdmi_rx_write32(RX_PHY_CTRL, PHYG3_CTRL_NORMAL);
    }
    rx_phy_cd = color_depth;
}

static void rx_program_mute_color(uint8_t cs) MS_SAMEBANK
{
    hdmi_rx_write32(RX_MUTE_CH01,
                    (cs == HDMI_YCBCR444 || cs == HDMI_YUV420)
                        ? (uint32_t)MUTE_CHROMA_NEUTRAL : 0UL);
    hdmi_rx_write32(RX_MUTE_CH2,
                    (cs == HDMI_YCBCR444 || cs == HDMI_YCBCR422)
                        ? (uint32_t)MUTE_CHROMA_NEUTRAL : 0UL);
}

static void hdmirx_video_config(void) MS_SAMEBANK
{
    hdmi_rx_pixel_clk_config(rx_info.color_depth);
    rx_program_mute_color(rx_info.color_space);
    hdmi_rx_set_bits32(RX_VID_OUT_CFG, CEAVID_SWRESET);
    delay_units(100U);
    hdmi_rx_clear_bits32(RX_VID_OUT_CFG, CEAVID_SWRESET);
}

static uint8_t phy_mode_step(void) MS_SAMEBANK
{
    uint8_t cur;
    uint8_t next;

    if (errdet_wrong_status(1U) == 0U)
        return 0U;

    cur = (uint8_t)(hdmi_rx_read32(RX_PHY_EQ_SLOT) & 0x0FUL);
    next = (cur >= 2U) ? 0U : (uint8_t)(cur + 1U);
    phy_eq_preset_apply(next);
    hdmi_rx_write32(RX_PHY_EQ_SLOT, (uint32_t)next);
    return 1U;
}

#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC && MS_UAC_OUT
static void rx_notify_uac_out_route(void) MS_SAMEBANK
{
    if (alt_aud_out != 0U && mixer_state.monitor_user_set == 0U) {
        EA = 0;
        mixer_dirty |= MIXER_DIRTY_ROUTE;
        if (host_aud_out_mute != 0U)
            mixer_dirty |= MIXER_DIRTY_HP;
        EA = 1;
    }
}
#endif

static void rx_drop_lock(void) MS_SAMEBANK
{
    if (rx_state == RX_ST_LOCKED)
        tm_lock_loss_cnt++;
    signal_present = 0U;
    av_muted = 1U;
    rx_hdr_clear();
    video_mute_set(1U);
    audio_mute_update();
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC && MS_UAC_OUT
    rx_notify_uac_out_route();
#endif
    audio_watchdog_reset();
#if MS_HAS_HDMI_TX
    hdmi_tx_stop();
#endif
    mdt_clean_ticks = 0U;
    md_recheck_ticks = 0U;
    unmute_ticks = 0U;
    afifo_wedge_ticks = 0U;
    afifo_recov_cd = 0U;
}

static void rx_enter_nosig(void) MS_SAMEBANK
{
    uint8_t cap_active = 0U;

    if (rx_state == RX_ST_LOCKED)
        tm_lock_loss_cnt++;
    if (rx_state != RX_ST_NO_SIGNAL)
        tm_sig_loss_cnt++;
    signal_present = 0U;
    av_muted = 1U;
    in_predec_4k = 0U;
    rx_hdr_clear();
    video_mute_set(1U);
    audio_mute_update();
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC && MS_UAC_OUT
    rx_notify_uac_out_route();
#endif
    audio_watchdog_reset();
#if MS_HAS_HDMI_TX
    hdmi_tx_stop();
#endif

    if (uvc_want_stream() != 0U)
        cap_active = video_capture_pause();

    /* Reset input staging registers to non-UHD RGB progressive colorbar defaults. */
#if MS_IS_S_SERIES
    XBYTE[REG_S_IN_FMT]        = 0x10U;
    XBYTE[REG_S_IN_WIN]        = 0x08U;
    XBYTE[REG_S_IN_CSC]        = 0x08U;
    XBYTE[REG_S_IN_OUT]        = 0x00U;
    XBYTE[REG_CAPTURE_CTL]    &= (uint8_t)~0x70U;
#else
    XBYTE[REG_IN_FORMAT_A]     = (XBYTE[REG_IN_FORMAT_A] & (uint8_t)~0x23U) | 0x10U;
    XBYTE[REG_IN_WIN_CTRL]    &= (uint8_t)~0x80U;
    XBYTE[REG_IN_COLOUR_CTRL] &= (uint8_t)~0x22U;
    XBYTE[REG_IN_FORMAT_B]     = 0xA4U;
    XBYTE[REG_IN_PIXEL_REP]   &= 0x0FU;
    XBYTE[REG_CAPTURE_CTL]    &= (uint8_t)~0x70U;
#endif

    hdmi_rx_sync_data_enable(0U);
    ceavid_bit1_apply(0U);
    if (locked_tmds >= TMDS_CLK_MIN) {
        hdmi_rx_write32(RX_SW_RST, HDMI_RX_CTRL_HDMI);
        rx_phy_default();
    }

    video_reset_in_timing_1080p();
    in_vfreq_x100 = 6000U;
    scaler_window_apply();
#if !MS_IS_S_SERIES
    out_timing_apply(&out_timing);
#endif
    vehc_range_apply();
    if (cap_active != 0U)
        video_capture_resume();
#if !MS_IS_S_SERIES
    else if ((XBYTE[REG_SYS_F004] & 0x01U) != 0U)
        XBYTE[REG_OTG_STROBE] |= 0x01U;
#endif

    locked_tmds = 0U;
    tmds_sample0 = 0U;
    settle_ticks = 0U;
    mdt_clean_ticks = 0U;
    phy_step_count = 0U;
    phy_reinit_retries = 0U;
    md_recheck_ticks = 0U;
    unmute_ticks = 0U;
    afifo_wedge_ticks = 0U;
    afifo_recov_cd = 0U;
    rx_hdcp_aksv = 0U;
    rx_hdcp_status = 0U;
    rx_state = RX_ST_NO_SIGNAL;
}

static void rx_apply_video_stage(void) MS_SAMEBANK
{
    uint8_t cap_active = video_capture_pause();

    hdmirx_video_config();
    input_colour_format_apply(&rx_info, &meas_timing);
    in_vfreq_x100 = (in_timing.vfreq >= VFREQ_MIN_X100) ? in_timing.vfreq : VFREQ_MIN_X100;
    scaler_window_apply();
#if !MS_IS_S_SERIES
    out_timing_apply(&out_timing);
#endif
    frame_rate_mode(in_vfreq_x100, out_timing.vfreq);
    vehc_range_apply();
    if (cap_active != 0U)
        video_capture_resume();
#if !MS_IS_S_SERIES
    else if ((XBYTE[REG_SYS_F004] & 0x01U) != 0U)
        XBYTE[REG_OTG_STROBE] |= 0x01U;
#endif
}

static void rx_commit_lock(void) MS_SAMEBANK
{
    uint8_t avi_rcv;
    uint8_t drm_rcv;
#if MS_HAS_OVERLAY
    uint8_t was_overlay = overlay_active();
#endif

    rx_scratch32 = hdmi_rx_read32(RX_IRQ_PKT_STS);
    avi_rcv = ((rx_scratch32 & RX_IRQ_PKT_AVI_RCV) != 0UL) ? 1U : 0U;
    drm_rcv = ((rx_scratch32 & (RX_IRQ_PKT_DRM_RCV | RX_IRQ_PKT_DRM_CHG)) != 0UL) ? 1U : 0U;
    if (rx_scratch32 != 0UL)
        hdmi_rx_write32(RX_IRQ_PKT_CLR, rx_scratch32);

    hdmi_rx_read_tmp_config();
    copy_tmp_to_rx_info();
    rx_hdr_clear();
    if (drm_rcv != 0U)
        rx_read_drm_infoframe();
    if (avi_rcv == 0U) {
        rx_info.vic = 0U;
        rx_info.clk_rpt = 0U;
        rx_info.color_space = HDMI_RGB;
        rx_info.color_depth = 0U;
        rx_info.avi_q_yq = 0U;
        rx_info.avi_it_content = 0U;
    }

    last_raw_bypass = raw_bypass_mode;
    signal_present = 1U;
    tm_lock_acq_cnt++;
    av_muted = 1U;
    unmute_ticks = 0U;
    video_mute_set(1U);
    overlay_on_signal_lock(rx_hdcp_status);
    audio_mute_update();
#if MS_IS_S_SERIES && MS_HAS_EXT_CODEC && MS_UAC_OUT
    rx_notify_uac_out_route();
#endif
    rx_apply_video_stage();
#if MS_HAS_OVERLAY
    if (was_overlay != 0U && overlay_active() == 0U && video_running != 0U)
        frame_rate_apply();
#endif
    audio_watchdog_reset();
    (void)hdmi_rx_audio_config(locked_tmds, 1U);
}

static void rx_step_bringup(void) MS_SAMEBANK
{
    uint8_t preset;
    uint8_t best_preset = 0U;

    hdmi_rx_sync_data_enable(0U);
    ceavid_bit1_apply(0U);
    phy_eqctrl1_write((locked_tmds > TMDS_HIGH_THRESH) ? 1U : 0U);
    phy_eq_default();

    for (preset = 0U; preset < 3U; preset++) {
        phy_eq_preset_apply(preset);
        if ((hdmi_rx_read32(RX_IRQ_LINK_STS) & RX_IRQ_LINK_TMDS_CHG) != 0UL) {
            hdmi_rx_write32(RX_IRQ_LINK_CLR, RX_IRQ_LINK_TMDS_CHG);
            phy_eq_default();
            tmds_sample0 = hdmi_rx_get_tmds_clk();
            settle_ticks = 0U;
            rx_state = RX_ST_CLK_SETTLE;
            return;
        }
        if (errdet_wrong_status(1U) == 0U) {
            best_preset = preset;
            break;
        }
    }
    if (preset == 3U)
        phy_eq_default();

    hdmi_rx_write32(RX_PHY_EQ_SLOT, (uint32_t)(best_preset & 0x0FU));
    hdmi_rx_sync_data_enable(1U);
    hdmi_rx_write32(RX_IRQ_TIM_CLR, RX_IRQ_TIM_VALID_CLR);
    mdt_clean_ticks = 0U;
    phy_step_count = 0U;
    rx_state = RX_ST_MDT_DEBOUNCE;
}

static void rx_afifo_wedge_poll(void) MS_SAMEBANK
{
    uint8_t cur_mode;

    if (afifo_recov_cd != 0U) {
        afifo_recov_cd--;
        afifo_wedge_ticks = 0U;
        return;
    }
    if (signal_present == 0U) {
        afifo_wedge_ticks = 0U;
        return;
    }
    rx_scratch32 = hdmi_rx_read32(RX_AFIFO_STS);
    if ((rx_scratch32 & RX_AFIFO_STS_MASK) != RX_AFIFO_STS_WEDGED) {
        afifo_wedge_ticks = 0U;
        return;
    }
    if (alt_aud == 0U) {
        rx_scratch32 = hdmi_rx_read32(RX_PKT_ACR_CTS) & 0x000FFFFFUL;
        if (rx_scratch32 == 0UL) {
            afifo_wedge_ticks = 0U;
            return;
        }
        rx_scratch32 = hdmi_rx_read32(RX_PKT_ACR_N) & 0x000FFFFFUL;
        if (rx_scratch32 == 0UL) {
            afifo_wedge_ticks = 0U;
            return;
        }
    }
    afifo_wedge_ticks++;
    if (afifo_wedge_ticks < AFIFO_WEDGE_TICKS)
        return;

    /* Non-disruptive PHY CDR recovery (0x08/0x31/0x51/0x71) + audio FIFO reset. */
    afifo_wedge_ticks = 0U;
    afifo_recov_cd = AFIFO_RECOV_COOLDOWN;
    phy_ireg_write(PHY_REG_FSM_OVR2, 0x0020U);
    cur_mode = (uint8_t)(hdmi_rx_read32(RX_PHY_EQ_SLOT) & 0x03U);
    if (cur_mode == 1U)
        ireg_write_triple(PHY_EQ_WORD_P1);
    else if (cur_mode == 2U)
        ireg_write_triple(PHY_EQ_WORD_P2);
    else
        phy_eq_default();
    hdmi_rx_write32(RX_IRQ_AFIFO_CLR, RX_IRQ_AFIFO_ERR_MASK);
    hdmi_rx_audio_fifo_reset(1U);
    delay_units(100U);
    hdmi_rx_audio_fifo_reset(0U);
}

static void rx_step_locked(void) MS_SAMEBANK
{
    uint8_t aud_reconf = 0U;
    uint8_t drm_evt = 0U;

    if (phy_mode_step() != 0U && md_recheck_ticks == 0U)
        md_recheck_ticks = 1U;

    rx_scratch32 = hdmi_rx_read32(RX_IRQ_TIM_STS) & RX_IRQ_TIM_CHG_MASK;
    if (rx_scratch32 != 0UL) {
        hdmi_rx_write32(RX_IRQ_TIM_CLR, rx_scratch32);
        if (md_recheck_ticks == 0U) {
            rx_drop_lock();
            rx_state = RX_ST_MDT_DEBOUNCE;
            return;
        }
    }

    if (md_recheck_ticks > 0U) {
        md_recheck_ticks++;
        if (md_recheck_ticks >= 7U) {
            md_recheck_ticks = 0U;
            if (rx_measure_timing() == 0U || tmp_timing_differs_meas() != 0U) {
                rx_drop_lock();
                rx_state = RX_ST_MDT_DEBOUNCE;
                return;
            }
        }
    }

    rx_scratch32 = hdmi_rx_read32(RX_IRQ_PKT_STS)
                 & (RX_IRQ_PKT_AVI_CHG | RX_IRQ_PKT_AIF_CHG | RX_IRQ_PKT_VSI_CHG
                    | RX_IRQ_PKT_CTS_CHG | RX_IRQ_PKT_N_CHG
                    | RX_IRQ_PKT_DRM_RCV | RX_IRQ_PKT_DRM_CHG);
    if (rx_scratch32 != 0UL) {
        uint32_t pdec_evt = rx_scratch32;

        hdmi_rx_write32(RX_IRQ_PKT_CLR, pdec_evt);
        if ((pdec_evt & (RX_IRQ_PKT_DRM_RCV | RX_IRQ_PKT_DRM_CHG)) != 0UL) {
            rx_read_drm_infoframe();
            drm_evt = 1U;
        }
        if ((pdec_evt & (RX_IRQ_PKT_AVI_CHG | RX_IRQ_PKT_AIF_CHG | RX_IRQ_PKT_VSI_CHG)) != 0UL) {
            uint8_t vid_chg;
            uint8_t aud_chg;

            if ((pdec_evt & (RX_IRQ_PKT_AVI_CHG | RX_IRQ_PKT_VSI_CHG)) != 0UL
                && drm_evt == 0U && rx_hdr_valid != 0U && rx_hdr_ticks < 35U)
                rx_hdr_ticks = 35U;
            hdmi_rx_read_tmp_config();
            vid_chg = (tmp_info.hdmi_flag != rx_info.hdmi_flag
                       || tmp_info.color_space != rx_info.color_space
                       || tmp_info.color_depth != rx_info.color_depth
                       || tmp_info.clk_rpt != rx_info.clk_rpt
                       || tmp_info.avi_q_yq != rx_info.avi_q_yq
                       || tmp_info.colorimetry != rx_info.colorimetry
                       || tmp_info.vic != rx_info.vic
                       || tmp_info.avi_it_content != rx_info.avi_it_content
                       || tmp_info.video_format != rx_info.video_format
                       || tmp_info.hdmi_vic != rx_info.hdmi_vic) ? 1U : 0U;
            aud_chg = (tmp_info.audio_channels != rx_info.audio_channels
                       || tmp_info.audio_ca != rx_info.audio_ca) ? 1U : 0U;
            if (vid_chg != 0U || aud_chg != 0U) {
                copy_tmp_to_rx_info();
                if (vid_chg != 0U)
                    rx_apply_video_stage();
#if MS_HAS_HDMI_TX
                hdmi_tx_apply();
#endif
            }
        }
        if ((pdec_evt & (RX_IRQ_PKT_CTS_CHG | RX_IRQ_PKT_N_CHG)) != 0UL) {
            aud_reconf = hdmi_rx_audio_config(locked_tmds,
                                              ((pdec_evt & RX_IRQ_PKT_N_CHG) != 0UL) ? 1U : 0U);
        }
    }
    if (drm_evt == 0U && rx_hdr_valid != 0U) {
        rx_hdr_ticks++;
        if (rx_hdr_ticks >= 50U)
            rx_hdr_clear();
    }
    rx_dc_tmp = hdmi_rx_read_color_depth();
    if (rx_dc_tmp != rx_info.color_depth) {
        rx_info.color_depth = rx_dc_tmp;
        rx_apply_video_stage();
#if MS_HAS_HDMI_TX
        hdmi_tx_apply();
#endif
    }
    if (aud_reconf == 0U) {
        rx_scratch32 = hdmi_rx_read32(RX_IRQ_AFIFO_STS) & RX_IRQ_AFIFO_ERR_MASK;
        if (rx_scratch32 != 0UL) {
            hdmi_rx_write32(RX_IRQ_AFIFO_CLR, rx_scratch32);
            hdmi_rx_audio_fifo_reset(1U);
            delay_units(100U);
            hdmi_rx_audio_fifo_reset(0U);
        }
    }

    audio_watchdog_poll();
    rx_afifo_wedge_poll();

    if (raw_bypass_mode != last_raw_bypass) {
        last_raw_bypass = raw_bypass_mode;
        input_colour_format_apply(&rx_info, &meas_timing);
        scaler_window_apply();
#if !MS_IS_S_SERIES
        out_timing_apply(&out_timing);
        if ((XBYTE[REG_SYS_F004] & 0x01U) != 0U)
            XBYTE[REG_OTG_STROBE] |= 0x01U;
#endif
        vehc_range_apply();
    }

    if ((hdmi_rx_read32(RX_PKT_GCP) & 0x02UL) != 0UL) {
        av_muted = 1U;
        unmute_ticks = 0U;
        video_mute_set(1U);
        audio_mute_update();
    } else if (av_muted != 0U) {
        unmute_ticks++;
        if (unmute_ticks >= 5U) {
            av_muted = 0U;
            video_mute_set(0U);
            audio_mute_update();
        }
    }
}

void hdmi_rx_reapply_raw_bypass(void)
{
    last_raw_bypass = raw_bypass_mode;
    if (rx_state == RX_ST_LOCKED)
        input_colour_format_apply(&rx_info, &meas_timing);
    scaler_window_apply();
#if !MS_IS_S_SERIES
    out_timing_apply(&out_timing);
    if ((XBYTE[REG_SYS_F004] & 0x01U) != 0U)
        XBYTE[REG_OTG_STROBE] |= 0x01U;
#endif
    vehc_range_apply();
#if MS_IS_S_SERIES
    if (cur_format == UVC_FMT_RGB24 && video_running != 0U)
        frame_rate_apply();
#endif
}

/* Poll DWC HDMI RX HDCP encryption (0xE0FC[9], 0xEFE0[25] AKSV) and GCP AVMUTE (0xE380[1]). */
static void rx_hdcp_avmute_poll(uint8_t src_det) MS_SAMEBANK
{
    uint8_t st = 0U;

    if (src_det == 0U) {
        rx_hdcp_aksv = 0U;
        rx_hdcp_status = 0U;
        return;
    }
    if ((hdmi_rx_read32(RX_IRQ_LINK_STS) & RX_IRQ_LINK_AKSV) != 0UL) {
        hdmi_rx_write32(RX_IRQ_LINK_CLR, RX_IRQ_LINK_AKSV);
        rx_hdcp_aksv = 1U;
    }
    if (rx_hdcp_aksv != 0U || (hdmi_rx_read32(RX_HDCP_STS) & RX_HDCP_ENC_ACTIVE) != 0UL)
        st |= RX_HDCP_ENC_BIT;
    if (rx_state != RX_ST_NO_SIGNAL
        && (hdmi_rx_read32(RX_PKT_GCP) & 0x02UL) != 0UL)
        st |= RX_GCP_AVMUTE_BIT;
    rx_hdcp_status = st;
}

/* Compact 32-byte LE telemetry mirror (0x1F20..0x1F3A; +0x1B..0x1F owned by ISRs)
 * plus extended 32-byte LE diagnostics block (0x1F40..0x1F5F, magic "T2" v1). */
static void telemetry_mirror_update(uint8_t src_det, uint16_t live_tmds) MS_SAMEBANK
{
    volatile __xdata uint8_t *tm = &XBYTE[XRAM_TELEMETRY_BASE];
    volatile __xdata uint8_t *t2 = &XBYTE[XRAM_TELEMETRY_EXT_BASE];
    uint8_t flags = 0U;
    uint8_t sig = signal_present;
    uint8_t hdr_on = 0U;
    uint8_t acr_on = 0U;
    uint8_t cfg_bits = 0U;
    uint8_t b;

    if (sig != 0U) {
        flags |= 0x01U;
        if (rx_info.hdmi_flag != 0U)
            flags |= 0x02U;
        if (rx_hdr_valid != 0U) {
            flags |= 0x80U;
            hdr_on = 1U;
        }
        if (aud_acr_valid != 0U)
            acr_on = 1U;
    }
    if (av_muted != 0U)
        flags |= 0x04U;
    if (video_running != 0U)
        flags |= 0x08U;
    if ((in_timing.polarity & 0x01U) == 0U)
        flags |= 0x10U;
    if ((in_timing.polarity & 0x02U) != 0U)
        flags |= 0x20U;
    if ((in_timing.polarity & 0x04U) != 0U)
        flags |= 0x40U;

    tm[0x00U] = (uint8_t)'T';
    tm[0x01U] = (uint8_t)'M';
    tm[0x02U] = 1U;
    tm[0x03U] = ++tm_seq;
    tm[0x04U] = flags;
    tm[0x05U] = rx_state;
    put_le16_x(&tm[0x06U], in_timing.hactive);
    put_le16_x(&tm[0x08U], in_timing.vactive);
    put_le16_x(&tm[0x0AU], in_timing.vfreq);
    put_le16_x(&tm[0x0CU], in_timing.pixclk);
    if (sig != 0U) {
        tm[0x0EU] = (uint8_t)((rx_info.color_space & 0x03U)
                              | ((rx_info.color_depth & 0x03U) << 2)
                              | ((rx_info.clk_rpt & 0x0FU) << 4));
        tm[0x0FU] = rx_info.colorimetry;
        tm[0x10U] = rx_info.vic;
        tm[0x11U] = (uint8_t)((rx_info.avi_q_yq & 0x33U) | ((rx_hdcp_status & 0x03U) << 6));
    } else {
        tm[0x0EU] = 0U;
        tm[0x0FU] = 0U;
        tm[0x10U] = 0U;
        tm[0x11U] = (uint8_t)((rx_hdcp_status & 0x03U) << 6);
    }
    put_le16_x(&tm[0x12U], out_timing.hactive);
    put_le16_x(&tm[0x14U], out_timing.vactive);
    tm[0x16U] = stream_fps;
    tm[0x17U] = cur_format;
    tm[0x18U] = (hdr_on != 0U) ? rx_hdr_eotf : 0xFFU;
#if MS_HAS_HDMI_TX
    tm[0x19U] = (uint8_t)((edid_fsm_state & 0x7FU) | (edid_runtime_override ? 0x80U : 0U));
#else
    tm[0x19U] = edid_runtime_override ? 0x80U : 0U;
#endif
    tm[0x1AU] = iec958_fs_code;

    t2[0x00U] = (uint8_t)'T';
    t2[0x01U] = (uint8_t)'2';
    t2[0x02U] = 1U;
    b = src_det ? 0x80U : 0U;
    if (sig != 0U) {
        t2[0x03U] = (uint8_t)((raw_bypass_mode & 0x03U)
                              | ((rx_info.video_format & 0x03U) << 2)
                              | ((rx_info.structure_3d & 0x0FU) << 4));
        t2[0x04U] = rx_info.hdmi_vic;
        t2[0x05U] = (uint8_t)((rx_info.scan_info & 0x03U)
                              | ((rx_info.aspect_ratio & 0x03U) << 2)
                              | ((rx_info.avi_it_content & 0x07U) << 4)
                              | b);
        put_le16_x(&t2[0x06U], locked_tmds);
    } else {
        t2[0x03U] = (uint8_t)(raw_bypass_mode & 0x03U);
        t2[0x04U] = 0U;
        t2[0x05U] = b;
        put_le16_x(&t2[0x06U], live_tmds);
    }
    put_le16_x(&t2[0x08U], tm_lock_acq_cnt);
    put_le16_x(&t2[0x0AU], tm_lock_loss_cnt);
    put_le16_x(&t2[0x0CU], tm_sig_loss_cnt);
    if (hdr_on != 0U) {
        t2[0x0EU] = rx_hdr_pkt[18];
        t2[0x0FU] = rx_hdr_pkt[19];
        t2[0x10U] = rx_hdr_pkt[20];
        t2[0x11U] = rx_hdr_pkt[21];
        t2[0x12U] = rx_hdr_pkt[22];
        t2[0x13U] = rx_hdr_pkt[23];
        t2[0x14U] = rx_hdr_pkt[24];
        t2[0x15U] = rx_hdr_pkt[25];
    } else {
        t2[0x0EU] = 0U;
        t2[0x0FU] = 0U;
        t2[0x10U] = 0U;
        t2[0x11U] = 0U;
        t2[0x12U] = 0U;
        t2[0x13U] = 0U;
        t2[0x14U] = 0U;
        t2[0x15U] = 0U;
    }
    b = 0U;
    if (hdr_on != 0U)
        b |= (uint8_t)(rx_hdr_pkt[1] & 0x07U);
    if (sig != 0U)
        b |= (uint8_t)((rx_info.audio_channels & 0x07U) << 4);
    if (acr_on != 0U)
        b |= 0x80U;
    t2[0x16U] = b;
    if (cfg_live.nosig_mode != 0U)
        cfg_bits |= 0x01U;
    if (cfg_live.sharpness != 0U)
        cfg_bits |= 0x02U;
    if (cfg_live.edid_mode != 0U)
        cfg_bits |= 0x04U;
    if (cfg_live.deinterlace != 0U)
        cfg_bits |= 0x08U;
    t2[0x17U] = cfg_bits;
    if (acr_on != 0U) {
        t2[0x18U] = (uint8_t)aud_acr_n;
        t2[0x19U] = (uint8_t)(aud_acr_n >> 8);
        t2[0x1AU] = (uint8_t)(aud_acr_n >> 16);
        t2[0x1BU] = (uint8_t)aud_acr_cts;
        t2[0x1CU] = (uint8_t)(aud_acr_cts >> 8);
        t2[0x1DU] = (uint8_t)(aud_acr_cts >> 16);
    } else {
        t2[0x18U] = 0U;
        t2[0x19U] = 0U;
        t2[0x1AU] = 0U;
        t2[0x1BU] = 0U;
        t2[0x1CU] = 0U;
        t2[0x1DU] = 0U;
    }
    put_le16_x(&t2[0x1EU], tm_clk_chg_cnt);
}

void hdmi_rx_poll(void)
{
    uint8_t src_det;
    uint8_t clk_chg;
    uint16_t live_tmds;
    uint16_t diff;

#if MS_HAS_HDMI_TX
    edid_task();
#else
    edid_poll_hpd();
#endif

    src_det = (XBYTE[REG_SRC_DETECT] & 0x01U) ? 1U : 0U;
    if (rx_state == RX_ST_NO_SIGNAL && src_det == 0U) {
        rx_hdcp_aksv = 0U;
        rx_hdcp_status = 0U;
        telemetry_mirror_update(0U, 0U);
        return;
    }

    live_tmds = hdmi_rx_get_tmds_clk();
    clk_chg = ((hdmi_rx_read32(RX_IRQ_LINK_STS) & RX_IRQ_LINK_TMDS_CHG) != 0UL) ? 1U : 0U;

    switch (rx_state) {
    case RX_ST_NO_SIGNAL:
        if (clk_chg != 0U || live_tmds >= TMDS_CLK_MIN) {
            if (clk_chg != 0U)
                hdmi_rx_write32(RX_IRQ_LINK_CLR, RX_IRQ_LINK_TMDS_CHG);
            tmds_sample0 = live_tmds;
            settle_ticks = 0U;
            phy_reinit_retries = 0U;
            rx_state = RX_ST_CLK_SETTLE;
        }
        break;

    case RX_ST_CLK_SETTLE:
        if (src_det == 0U) {
            rx_enter_nosig();
            break;
        }
        if (clk_chg != 0U) {
            hdmi_rx_write32(RX_IRQ_LINK_CLR, RX_IRQ_LINK_TMDS_CHG);
            tmds_sample0 = live_tmds;
            settle_ticks = 0U;
            break;
        }
        settle_ticks++;
        if (settle_ticks >= 4U) {
            if (live_tmds < TMDS_CLK_MIN) {
                rx_enter_nosig();
                break;
            }
            diff = (live_tmds >= tmds_sample0)
                 ? (uint16_t)(live_tmds - tmds_sample0)
                 : (uint16_t)(tmds_sample0 - live_tmds);
            if (diff > (uint16_t)(live_tmds / 50U)) {
                tmds_sample0 = live_tmds;
                settle_ticks = 0U;
                break;
            }
            locked_tmds = live_tmds;
            rx_state = RX_ST_PHY_BRINGUP;
        }
        break;

    case RX_ST_PHY_BRINGUP:
        if (src_det == 0U || live_tmds < TMDS_CLK_MIN) {
            rx_enter_nosig();
            break;
        }
        rx_step_bringup();
        break;

    case RX_ST_MDT_DEBOUNCE:
        if (src_det == 0U || live_tmds < TMDS_CLK_MIN) {
            rx_enter_nosig();
            break;
        }
        if (clk_chg != 0U) {
            hdmi_rx_write32(RX_IRQ_LINK_CLR, RX_IRQ_LINK_TMDS_CHG);
            tmds_sample0 = live_tmds;
            settle_ticks = 0U;
            rx_state = RX_ST_CLK_SETTLE;
            break;
        }
        if (phy_mode_step() != 0U) {
            phy_step_count++;
            mdt_clean_ticks = 0U;
            if (phy_step_count >= 2U) {
                rx_phy_reinit();
                phy_step_count = 0U;
                if (phy_reinit_retries < 3U) {
                    phy_reinit_retries++;
                    rx_state = RX_ST_PHY_BRINGUP;
                }
            }
            break;
        }
        rx_scratch32 = hdmi_rx_read32(RX_IRQ_TIM_STS) & RX_IRQ_TIM_CHG_MASK;
        if (rx_scratch32 != 0UL) {
            hdmi_rx_write32(RX_IRQ_TIM_CLR, rx_scratch32);
            mdt_clean_ticks = 0U;
            break;
        }
        rx_dc_tmp = hdmi_rx_read_color_depth();
        if (rx_dc_tmp != rx_phy_cd) {
            hdmi_rx_pixel_clk_config(rx_dc_tmp);
            hdmi_rx_write32(RX_IRQ_TIM_CLR, RX_IRQ_TIM_VALID_CLR);
            mdt_clean_ticks = 0U;
            break;
        }
        if (rx_measure_timing() != 0U) {
            if (mdt_clean_ticks == 0U || tmp_timing_differs_meas() == 0U) {
                copy_tmp_to_meas_timing();
                mdt_clean_ticks++;
            } else {
                copy_tmp_to_meas_timing();
                mdt_clean_ticks = 1U;
            }
            if (mdt_clean_ticks >= 5U) {
                rx_commit_lock();
                rx_state = RX_ST_LOCKED;
#if MS_HAS_HDMI_TX
                hdmi_tx_apply();
#endif
            }
        } else {
            mdt_clean_ticks = 0U;
        }
        break;

    case RX_ST_LOCKED:
        if (src_det == 0U || live_tmds < TMDS_CLK_MIN) {
            rx_enter_nosig();
            break;
        }
        if (clk_chg != 0U) {
            hdmi_rx_write32(RX_IRQ_LINK_CLR, RX_IRQ_LINK_TMDS_CHG);
            tm_clk_chg_cnt++;
            rx_hdcp_aksv = 0U;
            rx_drop_lock();
            tmds_sample0 = live_tmds;
            settle_ticks = 0U;
            rx_state = RX_ST_CLK_SETTLE;
            break;
        }
        rx_step_locked();
        break;

    default:
        rx_enter_nosig();
        break;
    }
    rx_hdcp_avmute_poll(src_det);
    telemetry_mirror_update(src_det, live_tmds);
}
#endif /* !(MS_DEMO_HOOKS && MS_DEMO_NO_HDMI_RX) */
