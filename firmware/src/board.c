/* SPDX-License-Identifier: GPL-2.0-only */
#include "ms213x.h"
#include "board.h"

__data uint8_t cpu_mhz = 24U;
__bit hid_only = 0;
__bit reenum_pending = 0;
__bit recovery_mode = 0;

void delay_units(uint8_t n) MS_NONBANKED
{
    uint16_t t;
    uint8_t scale;

    if (n == 0U)
        return;
    /* 8-bit divide emits hardware DIV AB (never pulls __divuint). */
    scale = (uint8_t)(cpu_mhz + 6U) / 12U;
    t = (uint16_t)scale * (uint16_t)n;
    do {
        NOP();
        NOP();
    } while (--t != 0U);
}

void spin2(uint8_t n) MS_NONBANKED
{
    while (n != 0U) {
        delay_units(250U);
        delay_units(250U);
        delay_units(250U);
        delay_units(250U);
        n--;
    }
}

#if MS_IS_S_SERIES
#define SPLL_MIN_10K        400U
#define SPLL_MAX_10K        60000U
#define SPLL_REF_10K        2400UL
#define SPLL_VCO_MAX_10K    250000UL
#define SPLL_LOCK_POLLS     100U

static const __code uint16_t spll_post_div[8] = {
    2U, 4U, 8U, 16U, 32U, 64U, 128U, 256U
};

/* Fixed 31-byte PLL5 preset for HDMI YUV420 input (0xD240..0xD25E). */
static const __code uint8_t spll5_preset[31] = {
    0x10U, 0x56U, 0xD0U, 0x20U, 0x10U, 0x01U, 0x31U, 0x00U,
    0x40U, 0x00U, 0x00U, 0x0EU, 0x00U, 0xFFU, 0x03U, 0x00U,
    0x00U, 0x21U, 0x00U, 0x02U, 0x00U, 0x04U, 0x07U, 0x00U,
    0x00U, 0x00U, 0x00U, 0x08U, 0x01U, 0x11U, 0x00U
};

void pll_s_enable(uint8_t inst, uint8_t on) MS_NONBANKED
{
    uint16_t base;
    uint8_t gate;

    if (inst > 5U || inst == 4U)
        return;
    base = (uint16_t)(REG_SPLL_BASE + ((uint16_t)inst << 6));
    gate = (uint8_t)(1U << inst);

    if (on != 0U) {
        XBYTE[base + SPLL_OFF_CTL] &= (uint8_t)~0x07U;
        delay_units(10U);
        XBYTE[REG_CLK_GATE] |= gate;
        XBYTE[base + SPLL_OFF_CTL1] |= 0x02U;
    } else {
        XBYTE[base + SPLL_OFF_CTL] |= 0x07U;
        XBYTE[REG_CLK_GATE] &= (uint8_t)~gate;
        XBYTE[base + SPLL_OFF_CTL1] &= (uint8_t)~0x02U;
    }
}

void pll_s_program(uint8_t inst, uint16_t clk_10k) MS_NONBANKED
{
    uint16_t base;
    uint8_t i;
    uint8_t sel = 0U;
    uint32_t vco = 0UL;
    uint8_t nint;
    uint32_t rem;
    uint32_t frac;
    uint8_t band;
    uint8_t retries;

    if (inst > 5U || inst == 4U)
        return;
    if (clk_10k < SPLL_MIN_10K || clk_10k > SPLL_MAX_10K)
        return;
    base = (uint16_t)(REG_SPLL_BASE + ((uint16_t)inst << 6));

    for (i = 1U; i <= 8U; i++) {
        sel = (uint8_t)(8U - i);
        vco = (uint32_t)clk_10k * (uint32_t)spll_post_div[sel];
        if (vco < SPLL_VCO_MAX_10K)
            break;
    }

    nint = (uint8_t)(vco / SPLL_REF_10K);
    rem  = vco % SPLL_REF_10K;
    frac = (rem << 20) / SPLL_REF_10K;

    XBYTE[base + SPLL_OFF_CTL1] &= (uint8_t)~0x40U;
    pll_s_enable(inst, 0U);

    XBYTE[base + SPLL_OFF_NINT]      = nint;
    XBYTE[base + SPLL_OFF_FRAC]      = (uint8_t)frac;
    XBYTE[base + SPLL_OFF_FRAC + 1U] = (uint8_t)(frac >> 8);
    XBYTE[base + SPLL_OFF_FRAC + 2U] = (uint8_t)(frac >> 16);
    if (frac != 0UL)
        XBYTE[base + SPLL_OFF_FRAC_EN] |= 0x01U;
    else
        XBYTE[base + SPLL_OFF_FRAC_EN] &= (uint8_t)~0x01U;

    band = (vco <= 148000UL) ? 0x10U : 0x20U;
    XBYTE[base + SPLL_OFF_CTL]  = (XBYTE[base + SPLL_OFF_CTL] & 0x0FU) | band;
    XBYTE[base + SPLL_OFF_CTL3] = 0x20U;

    /* Clear FRAC_EN[5] after writing POSTDIV_SEL (matches silicon bring-up). */
    XBYTE[base + SPLL_OFF_POSTDIV_SEL] = sel;
    XBYTE[base + SPLL_OFF_FRAC_EN]    &= (uint8_t)~0x20U;
    XBYTE[base + SPLL_OFF_CTL15]       = 0x00U;
    pll_s_enable(inst, 1U);
    XBYTE[base + SPLL_OFF_CTL16]       = 0x01U;

    /* Bounded lock poll (+0x16[2] may stay 0 on low VCO or emulators). */
    for (retries = 0U; retries < SPLL_LOCK_POLLS; retries++) {
        if ((XBYTE[base + SPLL_OFF_STATUS] & 0x07U) == 0x07U)
            break;
        delay_units(10U);
    }
}

void pll_s_fixed_5(void) MS_NONBANKED
{
    uint8_t i;

    XBYTE[REG_PIXCLK_DIV] |= 0x04U;
    for (i = 0U; i < 31U; i++)
        XBYTE[(uint16_t)(REG_SPLL_BASE + (5U * REG_SPLL_STRIDE) + i)] = spll5_preset[i];
}
#endif

void board_init_clocks_timers(void) MS_NONBANKED
{
#if MS_IS_S_SERIES
    /* Ungate all 6 S-series fractional PLL slots; stay on 24 MHz XTAL until PLL0 locks. */
    cpu_mhz = 24U;
    CPU_CLK_SFR = 0x00U;
    XBYTE[REG_CLK_GATE] |= 0x3FU;

#if MS_CPU_MHZ == 48U
    pll_s_program(0U, 4800U);
    CPU_CLK_SFR = 0x01U;
    NOP();
    NOP();
    NOP();
    NOP();
    cpu_mhz = 48U;
#endif
#else
    /* Non-S MS2130/MS2131 boots directly on the 24 MHz crystal; do not touch CPU_CLK_SEL. */
    cpu_mhz = 24U;
#endif

    /* Info block date stamp outside --xram-size 0x1F00. */
    XBYTE[XRAM_FW_DATE_MARK] = FW_DATE_MARK;
    XBYTE[XRAM_FW_DATE_YY]   = FW_DATE_YY;
    XBYTE[XRAM_FW_DATE_MM]   = FW_DATE_MM;
    XBYTE[XRAM_FW_DATE_DD]   = FW_DATE_DD;

#if MS_CPU_MHZ == 48U
    /* XDATA Timer 0: 5 ms tick at 48 MHz -> reload = (48 * 5000) / 1024 = 234 (0x00EA). */
    XBYTE[REG_TIMER0_RELOAD_L] = 0xEAU;
    XBYTE[REG_TIMER0_RELOAD_H] = 0x00U;
#else
    /* XDATA Timer 0: 5 ms tick at 24 MHz -> reload = (24 * 5000) / 1024 = 117 (0x0075). */
    XBYTE[REG_TIMER0_RELOAD_L] = 0x75U;
    XBYTE[REG_TIMER0_RELOAD_H] = 0x00U;
#endif
    XBYTE[REG_TIMER0_EN]       = 0x00U;
    XBYTE[REG_TIMER0_PEND_CLR] = 0x00U;
    XBYTE[REG_TIMER0_EN]       = 0x01U;
    TR0 = 1;
    ET0 = 1;

#if MS_CPU_MHZ == 48U
    /* 32-bit SFR Timer 1: 1 s tick at 48 MHz -> 0xFFFFFFFF - 48000000 = 0xFD2393FF. */
    T1_BC = 0xFFU;
    T1_BD = 0x93U;
    T1_BE = 0x23U;
    T1_BF = 0xFDU;
#else
    /* 32-bit SFR Timer 1: 1 s tick at 24 MHz -> 0xFFFFFFFF - 24000000 = 0xFE91C9FF. */
    T1_BC = 0xFFU;
    T1_BD = 0xC9U;
    T1_BE = 0x91U;
    T1_BF = 0xFEU;
#endif
    TR1 = 1;
    ET1 = 1;
}

void board_init_gpio_strap(void) MS_NONBANKED
{
    P2_0 = 1;
    P3_0 = 0;
    P3_CFG |= 0x02U;
    P3_1 = 1;
    P2_1 = 1;
    P3_6 = 1;
    P3_7 = 1;
    delay_units(10U);

    /* P2.1 is the hardware HDCP strap tied low on non-S and MS2130S boards;
     * cold boot always starts in normal mode and enters 345f:0001 only via 0xFC. */
    hid_only = 0;
    reenum_pending = 0;
    recovery_mode = 0;

    /* Match stock early pad defaults (unit 2 on, unit 4 off; F01D low nibble = 6). */
    XBYTE[REG_UNIT_OFF] = (XBYTE[REG_UNIT_OFF] & (uint8_t)~0x04U) | 0x10U;
    XBYTE[REG_PAD_F01D] = (XBYTE[REG_PAD_F01D] & 0xF0U) | 0x06U;
}

void board_init_usb_pll(void) MS_NONBANKED
{
#if MS_IS_S_SERIES
    /* S-series PLL1 (0xD140): 150 MHz USB/system clock + direct-MJPEG tick reference.
     * Stock S clears REG_SYS_GATE bit 6 (active-low gate, live 0xF005 = 0x3C). */
    pll_s_program(1U, 15000U);
    XBYTE[REG_SYS_GATE] &= (uint8_t)~0x40U;
#else
    uint8_t retries;

    /* Power on Integer PLL slot 1 (USB/system 250 MHz, VCO 752 MHz / 3 = 250.67 MHz). */
    XBYTE[REG_SLOT_HOLD] |= 0x01U;
    delay_units(10U);
    XBYTE[REG_SLOT_PWR1] |= 0x01U;
    delay_units(10U);
    XBYTE[REG_SLOT_PWR2] |= 0x01U;
    XBYTE[REG_SLOT_HOLD] &= (uint8_t)~0x01U;
    XBYTE[REG_PLL1_CTL]  |= 0x10U;
    XBYTE[REG_PLL1_SEED7] = 0x2CU;
    XBYTE[REG_PLL1_SEED8] = 0x90U;

    /* Gate off slot 1 before programming dividers (CLK_GATE bit 2 = slot 1). */
    XBYTE[REG_PLL1_CTL] &= (uint8_t)~0x01U;
    XBYTE[REG_CLK_GATE] &= (uint8_t)~0x04U;

    XBYTE[REG_PLL1_PREDIV]  = 0x02U;
    XBYTE[REG_PLL1_FB_LSB]  = 0x01U;
    XBYTE[REG_PLL1_FB_HI]   = 0x2EU;
    XBYTE[REG_PLL1_POSTDIV] = (XBYTE[REG_PLL1_POSTDIV] & 0x0FU) | 0xF0U;
    XBYTE[REG_PLL1_PROF9]   = 0x10U;
    XBYTE[REG_PLL1_PROF10]  = 0x04U;
    XBYTE[REG_PLL1_POSTDIV] = (XBYTE[REG_PLL1_POSTDIV] & 0xF8U) | 0x02U;

    /* Release and poll lock (bounded so emulator without PLL model never hangs). */
    XBYTE[REG_PLL1_CTL] |= 0x01U;
    delay_units(10U);
    XBYTE[REG_CLK_GATE] |= 0x04U;
    for (retries = 0U; retries < 100U; retries++) {
        if (XBYTE[REG_PLL1_LOCK] & 0x01U)
            break;
        delay_units(10U);
    }
    XBYTE[REG_SYS_GATE] |= 0x40U;
#endif
}
