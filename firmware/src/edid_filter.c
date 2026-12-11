/* SPDX-License-Identifier: GPL-2.0-only */
#include "config.h"

#if MS_HAS_HDMI_TX

#include "ms213x.h"
#include "board.h"
#include "cfg.h"
#include "hdmi_rx.h"
#include "hdmi_tx.h"
#include "edid_filter.h"

#define DDC_SLAVE_7BIT          0x50U
#define DDC_SEGPTR_7BIT         0x30U
#define DDC_CMD_READ8           0x04U
#define DDC_CMD_SEG_READ8       0x08U
#define DDC_BUS_OK              0x02U
#define DDC_ACK_MASK            0x0CU
#define DDC_POLLS               5000U

#define EDID_PLUG_DEB_TICKS     5U
#define EDID_UNPLUG_DEB_TICKS   20U
#define EDID_HPD_HOLD_TICKS     15U
#define EDID_ERR_COOLDOWN_TICKS 100U
#define EDID_GATE_OPEN          0x80U

/* Static 384 B XRAM workspace (vs 1,024 B stock) keeps DSEG/stack usage minimal. */
static __xdata uint8_t edid_blk0[128];
static __xdata uint8_t edid_blk1[128];
static __xdata uint8_t edid_cta_tmp[128];
static __xdata uint8_t y420_vics[6];
/* 256-bit VIC bitmap persisted across all VDBs in a CTA block (0..255). */
static __xdata uint8_t vdb_seen_bits[32];

static __xdata uint8_t ef_out_pos;
static __xdata uint8_t ef_dtd_start;
static __xdata uint8_t ef_has_adb;
static __xdata uint8_t ef_has_spk;
static __xdata uint8_t ef_has_hdmi;
static __xdata uint8_t ef_has_vcdb;
static __xdata uint8_t ef_y420_cnt;

__xdata uint8_t edid_fsm_state;
static __xdata uint8_t edid_next_state;
static __xdata uint8_t hpd_deb_cnt;
static __xdata uint8_t hpd_hold_cnt;
static __xdata uint8_t ddc_cooldown;

/* Verified edid-decode 1.32.0 --check PASS CTA-861 Rev 3 synthesis for DVI sinks. */
static const __code uint8_t dvi_cta_prefix[21] = {
    0x02, 0x03, 0x15, 0xC0,
#if MS_IS_S_SERIES && MS_UAC_6CH
    0x23, 0x0D, 0x07, 0x07,
    0x83, 0x0F, 0x00, 0x00,
#else
    0x23, 0x09, 0x07, 0x07,
    0x83, 0x01, 0x00, 0x00,
#endif
    0x65, 0x03, 0x0C, 0x00, 0x10, 0x00,
    0xE2, 0x00, 0x4A
};

static uint8_t edid_header_valid(void) MS_SAMEBANK
{
    uint8_t i;

    if (edid_blk0[0] != 0x00U || edid_blk0[7] != 0x00U)
        return 0U;
    for (i = 1U; i < 7U; i++) {
        if (edid_blk0[i] != 0xFFU)
            return 0U;
    }
    return 1U;
}

static uint8_t edid_checksum_valid(const __xdata uint8_t *b) MS_SAMEBANK
{
    uint8_t sum = 0U;
    uint8_t i;

    for (i = 0U; i < 128U; i++)
        sum = (uint8_t)(sum + b[i]);
    return (sum == 0U) ? 1U : 0U;
}

static uint8_t edid_calc_checksum(const __xdata uint8_t *b) MS_SAMEBANK
{
    uint8_t sum = 0U;
    uint8_t i;

    for (i = 0U; i < 127U; i++)
        sum = (uint8_t)(sum + b[i]);
    return (uint8_t)(0U - sum);
}

/* Reads one 128-byte EDID block (0..3) via HW DDC 8-byte bursts into dst[0..127]. */
static uint8_t ddc_read_block(uint8_t blk_idx, __xdata uint8_t *dst) MS_SAMEBANK
{
    uint8_t off = (blk_idx & 1U) ? 0x80U : 0x00U;
    uint8_t use_seg = (blk_idx >= 2U) ? 1U : 0U;
    uint8_t base = 0U;
    uint8_t j;
    uint8_t st;
    uint16_t polls;

    XBYTE[REG_DDC_SLAVE] = DDC_SLAVE_7BIT;
    while (base < 128U) {
        if (use_seg != 0U) {
            XBYTE[REG_DDC_SEG_POINTER] = DDC_SEGPTR_7BIT;
            XBYTE[REG_DDC_SEG_INDEX]   = 1U;
            XBYTE[REG_DDC_SLAVE]       = DDC_SLAVE_7BIT;
        }
        XBYTE[REG_DDC_OFFSET] = off;
        XBYTE[REG_DDC_CMD]    = use_seg ? DDC_CMD_SEG_READ8 : DDC_CMD_READ8;

        st = 0U;
        polls = 0U;
        while (st == 0U && polls < DDC_POLLS) {
            delay_units(1U);
            polls++;
            st = XBYTE[REG_DDC_STATUS] & 0x03U;
        }
        XBYTE[REG_SERIAL_STATUS_ACK] = DDC_ACK_MASK;
        if (st != DDC_BUS_OK)
            return 0U;

        for (j = 0U; j < 8U; j++)
            dst[base + j] = XBYTE[REG_DDC_FIFO + j];
        off = (uint8_t)(off + 8U);
        base = (uint8_t)(base + 8U);
    }
    return 1U;
}

static void y420_vic_add(uint8_t vic) MS_SAMEBANK
{
    uint8_t i;

    if (vic == 0U || ef_y420_cnt >= 6U)
        return;
    for (i = 0U; i < ef_y420_cnt; i++) {
        if (y420_vics[i] == vic)
            return;
    }
    y420_vics[ef_y420_cnt++] = vic;
}

static uint8_t remap_4k_vic(uint8_t vic) MS_SAMEBANK
{
    switch (vic) {
    case 96U:  return 94U;
    case 97U:  return 95U;
    case 101U: return 99U;
    case 102U: return 100U;
    case 106U: return 104U;
    case 107U: return 105U;
    default:   return vic;
    }
}

static void ef_copy_raw_block(uint8_t src_p, uint8_t total_len) MS_SAMEBANK
{
    uint8_t i;

    /* Underflow-safe capacity check preserving ef_out_pos <= 127U. */
    if (total_len == 0U || total_len > 127U || ef_out_pos > (uint8_t)(127U - total_len))
        return;
    for (i = 0U; i < total_len; i++)
        edid_cta_tmp[ef_out_pos++] = edid_blk1[src_p + i];
}

static void ef_handle_adb(uint8_t p, uint8_t len) MS_SAMEBANK
{
    uint8_t sad_hdr;
    uint8_t sad_out;
    uint8_t k;
    uint8_t m;

    /* Need at least 1 header byte + 3 SAD bytes within edid_cta_tmp[0..126]. */
    if (ef_out_pos > 123U)
        return;

    sad_hdr = ef_out_pos;
    sad_out = (uint8_t)(ef_out_pos + 1U);

    for (k = 0U; (uint8_t)(k + 2U) < len; k = (uint8_t)(k + 3U)) {
        uint8_t idx = (uint8_t)(p + 1U + k);
        uint8_t s0 = edid_blk1[idx];
        uint8_t s1 = edid_blk1[idx + 1U];
        uint8_t s2 = edid_blk1[idx + 2U];
        uint8_t dup = 0U;

        if (((s0 >> 3) & 0x0FU) != 1U)
            continue;
#if MS_IS_S_SERIES && MS_UAC_6CH
        if ((s0 & 0x07U) > 5U)
            s0 = (s0 & 0xF8U) | 0x05U;
#else
        if ((s0 & 0x07U) > 1U)
            s0 = (s0 & 0xF8U) | 0x01U;
#endif
        s1 &= 0x7FU;
        s2 &= 0x07U;

        for (m = (uint8_t)(sad_hdr + 1U); m < sad_out; m = (uint8_t)(m + 3U)) {
            if (edid_cta_tmp[m] == s0 && edid_cta_tmp[m + 1U] == s1
                && edid_cta_tmp[m + 2U] == s2) {
                dup = 1U;
                break;
            }
        }
        /* Underflow-safe check: sad_out + 3 <= 127 and CTA 5-bit payload <= 30. */
        if (dup == 0U && sad_out <= 124U && (uint8_t)(sad_out - sad_hdr) <= 28U) {
            edid_cta_tmp[sad_out++] = s0;
            edid_cta_tmp[sad_out++] = s1;
            edid_cta_tmp[sad_out++] = s2;
        }
    }
    if (sad_out > (uint8_t)(sad_hdr + 1U)) {
        edid_cta_tmp[sad_hdr] = (uint8_t)(0x20U | (sad_out - sad_hdr - 1U));
        ef_out_pos = sad_out;
        ef_has_adb = 1U;
    }
}

static void ef_handle_vdb(uint8_t p, uint8_t len) MS_SAMEBANK
{
    uint8_t vdb_hdr;
    uint8_t vdb_out;
    uint8_t k;

    /* Need at least 1 header byte + 1 SVD byte within edid_cta_tmp[0..126]. */
    if (ef_out_pos > 125U)
        return;

    vdb_hdr = ef_out_pos;
    vdb_out = (uint8_t)(ef_out_pos + 1U);

    for (k = 0U; k < len; k++) {
        uint8_t svd = edid_blk1[p + 1U + k];
        uint8_t native = (svd <= 64U || (svd >= 129U && svd <= 192U)) ? (svd & 0x80U) : 0U;
        uint8_t vic = (native != 0U) ? (uint8_t)(svd & 0x7FU) : svd;
        uint8_t mapped;
        uint8_t mask;

        if (vic == 0U)
            continue;
        mapped = remap_4k_vic(vic);
        if (mapped != vic) {
            y420_vic_add(vic);
            vic = mapped;
            native = 0U;
        }
        mask = (uint8_t)(1U << (vic & 7U));
        if ((vdb_seen_bits[vic >> 3] & mask) != 0U)
            continue;
        if (vdb_out < 127U && (uint8_t)(vdb_out - vdb_hdr) <= 31U) {
            vdb_seen_bits[vic >> 3] |= mask;
            edid_cta_tmp[vdb_out++] = (uint8_t)(vic | native);
        }
    }
    if (vdb_out > (uint8_t)(vdb_hdr + 1U)) {
        edid_cta_tmp[vdb_hdr] = (uint8_t)(0x40U | (vdb_out - vdb_hdr - 1U));
        ef_out_pos = vdb_out;
    }
}

static void ef_handle_vsdb(uint8_t p, uint8_t len) MS_SAMEBANK
{
    uint8_t o0 = edid_blk1[p + 1U];
    uint8_t o1 = edid_blk1[p + 2U];
    uint8_t o2 = edid_blk1[p + 3U];
    uint8_t start = ef_out_pos;

    if (o0 == 0xD8U && o1 == 0x5DU && o2 == 0xC4U)
        return; /* Drop HDMI Forum HF-VSDB (>340 MHz / FRL). */

    if (o0 == 0x03U && o1 == 0x0CU && o2 == 0x00U) {
        sink_caps.is_hdmi = 1U;
        ef_has_hdmi = 1U;
        ef_copy_raw_block(p, (uint8_t)(1U + len));
        if (ef_out_pos > start && len >= 7U && edid_cta_tmp[start + 7U] > 0x44U)
            edid_cta_tmp[start + 7U] = 0x44U;
        return;
    }
    ef_copy_raw_block(p, (uint8_t)(1U + len));
}

static void ef_handle_ext(uint8_t p, uint8_t len) MS_SAMEBANK
{
    uint8_t ext_tag = edid_blk1[p + 1U];
    uint8_t start = ef_out_pos;
    uint8_t i;

    if (ext_tag == 0x00U) {
        if (len < 2U)
            return;
        ef_has_vcdb = 1U;
        ef_copy_raw_block(p, (uint8_t)(1U + len));
        if (ef_out_pos > start)
            edid_cta_tmp[start + 2U] |= 0x40U;
    } else if (ext_tag == 0x0EU) {
        for (i = 1U; i < len; i++)
            y420_vic_add(edid_blk1[p + 1U + i]);
    } else if (ext_tag != 0x0FU) {
        /* Drop Y420CMDB (0x0F); copy all other extended data blocks verbatim. */
        ef_copy_raw_block(p, (uint8_t)(1U + len));
    }
}

static void ef_filter_block0(void) MS_SAMEBANK
{
    uint8_t ofs;
    uint16_t clk;

    for (ofs = 54U; ofs <= 108U; ofs = (uint8_t)(ofs + 18U)) {
        clk = get_le16_x(&edid_blk0[ofs]);
        if (clk > 34000U) {
            clk >>= 1;
            edid_blk0[ofs]      = (uint8_t)(clk & 0xFFU);
            edid_blk0[ofs + 1U] = (uint8_t)(clk >> 8);
        } else if (clk == 0U && edid_blk0[ofs + 3U] == 0xFDU) {
            if (edid_blk0[ofs + 9U] > 0x22U && edid_blk0[ofs + 9U] != 0xFFU)
                edid_blk0[ofs + 9U] = 0x22U;
        }
    }
    edid_blk0[126] = 1U;
    edid_blk0[127] = edid_calc_checksum(edid_blk0);
}

static void ef_append_required(void) MS_SAMEBANK
{
    uint8_t i;

    if (ef_has_adb == 0U && ef_out_pos <= 123U) {
        edid_cta_tmp[ef_out_pos++] = 0x23U;
#if MS_IS_S_SERIES && MS_UAC_6CH
        edid_cta_tmp[ef_out_pos++] = 0x0DU;
#else
        edid_cta_tmp[ef_out_pos++] = 0x09U;
#endif
        edid_cta_tmp[ef_out_pos++] = 0x07U;
        edid_cta_tmp[ef_out_pos++] = 0x07U;
    }
    if (ef_has_spk == 0U && ef_out_pos <= 123U) {
        edid_cta_tmp[ef_out_pos++] = 0x83U;
#if MS_IS_S_SERIES && MS_UAC_6CH
        edid_cta_tmp[ef_out_pos++] = 0x0FU;
#else
        edid_cta_tmp[ef_out_pos++] = 0x01U;
#endif
        edid_cta_tmp[ef_out_pos++] = 0x00U;
        edid_cta_tmp[ef_out_pos++] = 0x00U;
    }
    if (ef_has_hdmi == 0U && ef_out_pos <= 121U) {
        edid_cta_tmp[ef_out_pos++] = 0x65U;
        edid_cta_tmp[ef_out_pos++] = 0x03U;
        edid_cta_tmp[ef_out_pos++] = 0x0CU;
        edid_cta_tmp[ef_out_pos++] = 0x00U;
        edid_cta_tmp[ef_out_pos++] = 0x10U;
        edid_cta_tmp[ef_out_pos++] = 0x00U;
    }
    if (ef_has_vcdb == 0U && ef_out_pos <= 124U) {
        edid_cta_tmp[ef_out_pos++] = 0xE2U;
        edid_cta_tmp[ef_out_pos++] = 0x00U;
        edid_cta_tmp[ef_out_pos++] = (sink_caps.ycc != 0U) ? 0xCAU : 0x4AU;
    }
    if (ef_y420_cnt > 0U && ef_out_pos <= (uint8_t)(125U - ef_y420_cnt)) {
        edid_cta_tmp[ef_out_pos++] = (uint8_t)(0xE0U | (1U + ef_y420_cnt));
        edid_cta_tmp[ef_out_pos++] = 0x0EU;
        for (i = 0U; i < ef_y420_cnt; i++)
            edid_cta_tmp[ef_out_pos++] = y420_vics[i];
    }
}

static void ef_copy_dtds_and_finish(void) MS_SAMEBANK
{
    uint8_t p;
    uint8_t n_dtds = 0U;
    uint8_t orig_nat;
    uint8_t i;
    uint16_t clk;
    uint16_t hblank;

    edid_cta_tmp[2] = ef_out_pos;
    /* CTA-861: dtd_start == 0 means zero data blocks and zero DTDs. */
    p = (ef_dtd_start == 0U) ? 127U : ef_dtd_start;
    while (p <= 109U && ef_out_pos <= 109U) {
        clk = get_le16_x(&edid_blk1[p]);
        if (clk == 0U)
            break;
        for (i = 0U; i < 18U; i++)
            edid_cta_tmp[ef_out_pos + i] = edid_blk1[p + i];
        if (clk > 34000U) {
            clk >>= 1;
            edid_cta_tmp[ef_out_pos]      = (uint8_t)(clk & 0xFFU);
            edid_cta_tmp[ef_out_pos + 1U] = (uint8_t)(clk >> 8);
        }
        /* Widen narrow CTA DTD horizontal blanking (< 110 px) to 110 px for RX timing lock. */
        hblank = (uint16_t)edid_cta_tmp[ef_out_pos + 3U]
               | ((uint16_t)(edid_cta_tmp[ef_out_pos + 4U] & 0x0FU) << 8);
        if (hblank < 110U) {
            edid_cta_tmp[ef_out_pos + 3U] = 110U;
            edid_cta_tmp[ef_out_pos + 4U] &= 0xF0U;
        }
        ef_out_pos = (uint8_t)(ef_out_pos + 18U);
        p = (uint8_t)(p + 18U);
        n_dtds++;
    }

    orig_nat = edid_blk1[3] & 0x0FU;
    if (orig_nat > n_dtds)
        orig_nat = n_dtds;

    edid_cta_tmp[0] = 0x02U;
    edid_cta_tmp[1] = 0x03U;
    edid_cta_tmp[3] = (uint8_t)((edid_blk1[3] & 0xF0U) | 0x40U | orig_nat);
    edid_cta_tmp[127] = edid_calc_checksum(edid_cta_tmp);

    for (i = 0U; i < 128U; i++)
        edid_blk1[i] = edid_cta_tmp[i];
}

static uint8_t ef_match_dtd_vic(uint8_t ofs) MS_SAMEBANK
{
    uint16_t clk = get_le16_x(&edid_blk0[ofs]);
    uint16_t hact;
    uint16_t hblk;
    uint16_t vact;
    uint16_t vblk;

    if (clk == 0U || (edid_blk0[ofs + 17U] & 0x80U) != 0U)
        return 0U;
    hact = (uint16_t)edid_blk0[ofs + 2U] | ((uint16_t)(edid_blk0[ofs + 4U] & 0xF0U) << 4);
    hblk = (uint16_t)edid_blk0[ofs + 3U] | ((uint16_t)(edid_blk0[ofs + 4U] & 0x0FU) << 8);
    vact = (uint16_t)edid_blk0[ofs + 5U] | ((uint16_t)(edid_blk0[ofs + 7U] & 0xF0U) << 4);
    vblk = (uint16_t)edid_blk0[ofs + 6U] | ((uint16_t)(edid_blk0[ofs + 7U] & 0x0FU) << 8);

    if (clk == 14850U && hact == 1920U && vact == 1080U && vblk == 45U) {
        if (hblk == 280U) return 16U;
        if (hblk == 720U) return 31U;
    }
    if (clk == 7425U && hact == 1280U && vact == 720U && vblk == 30U) {
        if (hblk == 370U) return 4U;
        if (hblk == 700U) return 19U;
    }
    if ((clk == 2517U || clk == 2518U) && hact == 640U && hblk == 160U
        && vact == 480U && vblk == 45U)
        return 1U;
    return 0U;
}

static uint8_t edid_filter_256(uint8_t has_cta) MS_SAMEBANK
{
    uint8_t i;
    uint8_t p;

    /* DVI sink (ext==0 or no CTA-861 block): synthesize compliant CTA-861 Rev 3 block. */
    if (has_cta == 0U || edid_blk1[0] != 0x02U || edid_blk1[1] != 0x03U) {
        uint8_t n_vics = 0U;
        uint8_t ofs;
        uint8_t pos;

        ef_filter_block0();
        sink_caps.is_hdmi = 0U;
        sink_caps.ycc = 0U;
        for (i = 0U; i < 128U; i++)
            edid_blk1[i] = 0x00U;
        for (ofs = 54U; ofs <= 108U; ofs = (uint8_t)(ofs + 18U)) {
            uint8_t vic = ef_match_dtd_vic(ofs);
            uint8_t dup = 0U;

            if (vic == 0U)
                continue;
            for (i = 0U; i < n_vics; i++) {
                if (edid_blk1[5U + i] == vic) {
                    dup = 1U;
                    break;
                }
            }
            if (dup == 0U && n_vics < 4U)
                edid_blk1[5U + n_vics++] = vic;
        }
        edid_blk1[0] = dvi_cta_prefix[0];
        edid_blk1[1] = dvi_cta_prefix[1];
        if (n_vics != 0U) {
            edid_blk1[2] = (uint8_t)(21U + 1U + n_vics);
            edid_blk1[3] = 0xC1U;
            edid_blk1[4] = (uint8_t)(0x40U | n_vics);
            pos = (uint8_t)(5U + n_vics);
        } else {
            edid_blk1[2] = dvi_cta_prefix[2];
            edid_blk1[3] = dvi_cta_prefix[3];
            pos = 4U;
        }
        for (i = 4U; i < 21U; i++)
            edid_blk1[pos++] = dvi_cta_prefix[i];
        edid_blk1[127] = edid_calc_checksum(edid_blk1);
        return 1U;
    }

    /* Validate CTA-861 dtd_start before modifying any state (0, or 4..127). */
    ef_dtd_start = edid_blk1[2];
    if (ef_dtd_start != 0U && (ef_dtd_start < 4U || ef_dtd_start > 127U))
        return 0U;

    for (i = 0U; i < 128U; i++)
        edid_cta_tmp[i] = 0x00U;
    for (i = 0U; i < 32U; i++)
        vdb_seen_bits[i] = 0x00U;

    sink_caps.ycc = edid_blk1[3] & 0x30U;
    sink_caps.is_hdmi = 0U;

    ef_out_pos = 4U;
    ef_has_adb = 0U;
    ef_has_spk = 0U;
    ef_has_hdmi = 0U;
    ef_has_vcdb = 0U;
    ef_y420_cnt = 0U;

    p = 4U;
    while (ef_dtd_start != 0U && p < ef_dtd_start) {
        uint8_t hdr = edid_blk1[p];
        uint8_t tag = (uint8_t)((hdr >> 5) & 0x07U);
        uint8_t len = hdr & 0x1FU;
        uint8_t step = (uint8_t)(1U + len);

        /* Truncated data block running past dtd_start: reject malformed CTA block. */
        if (step > (uint8_t)(ef_dtd_start - p))
            return 0U;

        if (tag == 0U) {
            /* Drop reserved tag 0. */
        } else if (tag == 1U) {
            ef_handle_adb(p, len);
        } else if (tag == 2U) {
            ef_handle_vdb(p, len);
        } else if (tag == 3U) {
            if (len >= 3U)
                ef_handle_vsdb(p, len);
        } else if (tag == 4U) {
            /* Accept only valid 3-byte Speaker Allocation DB; never expand len < 3. */
            if (len == 3U && ef_has_spk == 0U && ef_out_pos <= 123U) {
                edid_cta_tmp[ef_out_pos++] = 0x83U;
#if MS_IS_S_SERIES && MS_UAC_6CH
                edid_cta_tmp[ef_out_pos++] = (edid_blk1[p + 1U] & 0x0FU) | 0x01U;
#else
                edid_cta_tmp[ef_out_pos++] = 0x01U;
#endif
                edid_cta_tmp[ef_out_pos++] = 0x00U;
                edid_cta_tmp[ef_out_pos++] = 0x00U;
                ef_has_spk = 1U;
            }
        } else if (tag == 7U) {
            if (len >= 1U)
                ef_handle_ext(p, len);
        } else {
            ef_copy_raw_block(p, step);
        }
        p = (uint8_t)(p + step);
    }

    ef_filter_block0();
    ef_append_required();
    ef_copy_dtds_and_finish();
    return 1U;
}

static void edid_write_ram_256(void) MS_SAMEBANK
{
    uint8_t i;
    uint8_t b;

    XBYTE[REG_EDID_GATE] |= EDID_GATE_OPEN;
    for (i = 0U; i < 128U; i++) {
        b = edid_blk0[i];
        XBYTE[REG_EDID_RAM + i] = b;
        XBYTE[XRAM_EDID_SHADOW + i] = b;
    }
    for (i = 0U; i < 128U; i++) {
        b = edid_blk1[i];
        XBYTE[REG_EDID_RAM + 128U + i] = b;
        XBYTE[XRAM_EDID_SHADOW + 128U + i] = b;
    }
    XBYTE[REG_EDID_GATE] &= (uint8_t)~EDID_GATE_OPEN;
}

static uint8_t edid_read_and_filter_once(void) MS_SAMEBANK
{
    uint8_t ext;
    uint8_t has_cta = 0U;

    if (ddc_read_block(0U, edid_blk0) == 0U)
        return 0U;
    if (edid_header_valid() == 0U || edid_checksum_valid(edid_blk0) == 0U)
        return 0U;

    ext = edid_blk0[126];
    if (ext >= 1U) {
        if (ddc_read_block(1U, edid_blk1) == 0U || edid_checksum_valid(edid_blk1) == 0U)
            return 0U;

        if (edid_blk1[0] == 0xF0U && ext >= 2U) {
            /* Block 1 is E-DDC Block Map: fetch Block 2 (seg 1, off 0x00). */
            if (ddc_read_block(2U, edid_blk1) == 0U || edid_checksum_valid(edid_blk1) == 0U)
                return 0U;
            if ((edid_blk1[0] != 0x02U || edid_blk1[1] != 0x03U) && ext >= 3U) {
                if (ddc_read_block(3U, edid_blk1) == 0U || edid_checksum_valid(edid_blk1) == 0U)
                    return 0U;
            }
        }
        if (edid_blk1[0] == 0x02U && edid_blk1[1] == 0x03U)
            has_cta = 1U;
    }

    return edid_filter_256(has_cta);
}

void edid_filter_init(void)
{
    edid_fsm_state = EDID_ST_FALLBACK;
    edid_next_state = EDID_ST_FALLBACK;
    hpd_deb_cnt = 0U;
    hpd_hold_cnt = 0U;
    ddc_cooldown = 0U;
}

void edid_filter_on_mode_change(void)
{
    if (cfg_live.edid_mode != 0U) {
        hpd_deb_cnt = 0U;
        if (edid_fsm_state != EDID_ST_FALLBACK
            && !(edid_fsm_state == EDID_ST_HPD_HOLD && edid_next_state == EDID_ST_FALLBACK)) {
            sink_caps.is_hdmi = 1U;
            sink_caps.ycc = 0x30U;
            hdmi_rx_hpd_set(0U);
            edid_load_fallback_ram();
            hpd_hold_cnt = EDID_HPD_HOLD_TICKS;
            edid_next_state = EDID_ST_FALLBACK;
            edid_fsm_state = EDID_ST_HPD_HOLD;
        }
    } else {
        ddc_cooldown = 0U;
        hpd_deb_cnt = 0U;
    }
}

void edid_filter_on_runtime_cmd(uint8_t action, uint8_t hold_ticks)
{
    hpd_deb_cnt = 0U;
    if (action == 0U) {
        sink_caps.is_hdmi = 1U;
        sink_caps.ycc = 0x30U;
        ddc_cooldown = 0U;
        edid_next_state = EDID_ST_FALLBACK;
    } else if (action == 1U) {
        edid_next_state = EDID_ST_FALLBACK;
    } else if (edid_fsm_state != EDID_ST_HPD_HOLD) {
        edid_next_state = (edid_fsm_state == EDID_ST_SINK_ACTIVE)
                        ? EDID_ST_SINK_ACTIVE
                        : EDID_ST_FALLBACK;
    }
    hpd_hold_cnt = hold_ticks;
    edid_fsm_state = EDID_ST_HPD_HOLD;
}

/* Non-blocking 10 ms live DDC hotplug FSM (fixes tiliqua #180 cold-only EDID read). */
void edid_task(void)
{
    uint8_t sink_hpd = (XBYTE[REG_HD_TX_SHELL_STATUS] & 0x01U) ? 1U : 0U;
    uint8_t src_det;
    uint8_t ok;

    switch (edid_fsm_state) {
    case EDID_ST_FALLBACK:
        edid_poll_hpd();
        if (cfg_live.edid_mode != 0U || edid_runtime_override != 0U) {
            hpd_deb_cnt = 0U;
            if (sink_hpd != 0U) {
                if (rx_state == RX_ST_LOCKED && tx_active == 0U)
                    hdmi_tx_apply();
            } else if (tx_active != 0U) {
                hdmi_tx_stop();
            }
            return;
        }
        if (ddc_cooldown > 0U) {
            ddc_cooldown--;
            hpd_deb_cnt = 0U;
            return;
        }
        if (sink_hpd != 0U) {
            hpd_deb_cnt++;
            if (hpd_deb_cnt >= EDID_PLUG_DEB_TICKS) {
                hpd_deb_cnt = 0U;
                edid_fsm_state = EDID_ST_READ_SINK;
            }
        } else {
            hpd_deb_cnt = 0U;
        }
        break;

    case EDID_ST_READ_SINK:
        ok = edid_read_and_filter_once();
        if (ok == 0U)
            ok = edid_read_and_filter_once();
        if (ok != 0U) {
            hdmi_rx_hpd_set(0U);
            edid_write_ram_256();
            hpd_hold_cnt = EDID_HPD_HOLD_TICKS;
            edid_next_state = EDID_ST_SINK_ACTIVE;
            edid_fsm_state = EDID_ST_HPD_HOLD;
        } else {
            sink_caps.is_hdmi = 1U;
            sink_caps.ycc = 0x30U;
            ddc_cooldown = EDID_ERR_COOLDOWN_TICKS;
            hpd_deb_cnt = 0U;
            edid_fsm_state = EDID_ST_FALLBACK;
        }
        break;

    case EDID_ST_HPD_HOLD:
        if (hpd_hold_cnt > 0U) {
            hpd_hold_cnt--;
            if (hpd_hold_cnt > 0U)
                return;
        }
        src_det = (XBYTE[REG_SRC_DETECT] & 0x01U) ? 1U : 0U;
        edid_sync_src_det(src_det);
        if (src_det != 0U)
            hdmi_rx_hpd_set(1U);
        edid_fsm_state = edid_next_state;
        hpd_deb_cnt = 0U;
        if (edid_fsm_state == EDID_ST_SINK_ACTIVE && rx_state == RX_ST_LOCKED)
            hdmi_tx_apply();
        break;

    case EDID_ST_SINK_ACTIVE:
        edid_poll_hpd();
        if (sink_hpd == 0U) {
            hpd_deb_cnt++;
            if (hpd_deb_cnt >= EDID_UNPLUG_DEB_TICKS) {
                hpd_deb_cnt = 0U;
                hdmi_tx_stop();
                sink_caps.is_hdmi = 1U;
                sink_caps.ycc = 0x30U;
                hdmi_rx_hpd_set(0U);
                edid_load_fallback_ram();
                hpd_hold_cnt = EDID_HPD_HOLD_TICKS;
                edid_next_state = EDID_ST_FALLBACK;
                edid_fsm_state = EDID_ST_HPD_HOLD;
            }
        } else {
            hpd_deb_cnt = 0U;
            if (rx_state == RX_ST_LOCKED && tx_active == 0U)
                hdmi_tx_apply();
        }
        break;

    default:
        edid_fsm_state = EDID_ST_FALLBACK;
        break;
    }
}

#endif /* MS_HAS_HDMI_TX */
