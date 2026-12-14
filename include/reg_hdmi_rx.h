/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef REG_HDMI_RX_H
#define REG_HDMI_RX_H

/* DWC HDMI RX controller & Synopsys PHY Gen3 (32-bit LE MMIO, 0xE000..0xEFFF) */
#define REG_HDMI_SETUP_CTRL     0xE000U
#define REG_HDMI_MODE_RECOVER   0xE080U
#define REG_HDMI_ERROR_PROTECT  0xE084U
#define REG_HDMI_SYNC_CTRL      0xE090U
#define REG_HDMI_CKM_EVLTM      0xE094U
#define REG_HDMI_CKM_F          0xE098U
#define REG_HDMI_CKM_RESULT     0xE09CU
#define REG_HDMI_DCM_CTRL       0xE0A8U
#define REG_HDMI_VM_CFG_CH_0_1  0xE0B0U
#define REG_HDMI_VM_CFG_CH_2    0xE0B4U
#define REG_HDMI_STS            0xE0BCU
#define REG_HDCP_STS            0xE0FCU
#define REG_MD_HCTRL2           0xE144U
#define REG_MD_HT0              0xE148U
#define REG_MD_VTC              0xE160U
#define REG_MD_VAL              0xE168U
#define REG_MD_VTH              0xE16CU
#define REG_MD_VTL              0xE170U
#define REG_MD_IL_CTRL          0xE174U
#define REG_MD_STS              0xE180U
#define REG_MD_VTIMING2         0xE190U
#define REG_MD_VTIMING3         0xE194U
#define REG_MD_HTIMING1_LL      0xE198U
#define REG_MD_HTIMING2_LL      0xE19CU
#define REG_AUD_FIFO_CTRL       0xE240U
#define REG_AUD_MUTE_CTRL       0xE258U
#define REG_AUD_SAO_CTRL        0xE260U
#define REG_AUD_FIFO_STS        0xE27CU
#define REG_SNPS_PHYG3_CTRL     0xE2C0U
#define REG_IREG_INDEX          0xE2C8U
#define REG_IREG_WDATA          0xE2CCU
#define REG_IREG_RDATA          0xE2D0U
#define REG_IREG_CMD            0xE2D4U
#define REG_I2CM_PHYG3_SS_CNTS  0xE2E0U
#define REG_PHY_MODE            0xE2E4U
#define REG_PDEC_ACRM_CTRL      0xE330U
#define REG_PDEC_ERR_FILTER     0xE33CU
#define REG_PDEC_STS            0xE360U
#define REG_PDEC_AUD_STS        0xE364U
#define REG_PDEC_VSI_PAYLOAD0   0xE368U
#define REG_PDEC_GCP_AVMUTE     0xE380U
#define REG_PDEC_ACR_CTS        0xE390U
#define REG_PDEC_ACR_N          0xE394U
#define REG_PDEC_AVI_HB         0xE3A0U
#define REG_PDEC_AVI_PB         0xE3A4U
#define REG_PDEC_AIF_PB0        0xE3C8U
#define REG_CEAVID_CONFIG       0xE400U
#define REG_PDEC_DRM_HB         0xE4C0U
#define REG_PDEC_DRM_PAYLOAD0   0xE4C4U
#define REG_PDEC_DRM_PAYLOAD1   0xE4C8U
#define REG_PDEC_DRM_PAYLOAD2   0xE4CCU
#define REG_PDEC_DRM_PAYLOAD3   0xE4D0U
#define REG_PDEC_DRM_PAYLOAD4   0xE4D4U
#define REG_PDEC_DRM_PAYLOAD5   0xE4D8U
#define REG_PDEC_DRM_PAYLOAD6   0xE4DCU
#define REG_HDMI20_CONTROL      0xE800U
#define REG_SCDC_CONFIG         0xE808U
#define REG_SCDC_REGS1          0xE824U
#define REG_SCDC_REGS2          0xE828U
#define REG_PDEC_ISTS           0xEF80U
#define REG_PDEC_ICLR           0xEF88U
#define PDEC_DRM_RCV_ISTS       (1UL << 30)
#define PDEC_DRM_CKS_CHG_ISTS   (1UL << 31)
#define REG_AFIFO_ISTS          0xEFB0U
#define REG_AFIFO_ICLR          0xEFB8U
#define REG_MD_ISTS             0xEFC8U
#define REG_MD_ICLR             0xEFD0U
#define REG_HDMI_ISTS           0xEFE0U
#define REG_HDMI_ICLR           0xEFE8U
#define REG_SW_RST              0xEFF0U

/* Synopsys PHY Gen3 indirect register indices (0..0x7FFF enum-safe) */
enum phy_ireg {
    PHY_CMU_CONFIG         = 0x02,
    PHY_SYSTEM_CONFIG      = 0x03,
    PHY_MAIN_FSM_OVERRIDE2 = 0x08,
    PHY_OVL_PROT_CTRL      = 0x0D,
    PHY_MPLL_PARAMETERS2   = 0x27,
    PHY_MPLL_PARAMETERS3   = 0x28,
    PHY_MPLL_PARAMETERS4   = 0x29,
    PHY_MPLL_PARAMETERS5   = 0x2A,
    PHY_MPLL_PARAMETERS6   = 0x2B,
    PHY_MPLL_PARAMETERS7   = 0x2C,
    PHY_MPLL_PARAMETERS8   = 0x2D,
    PHY_EQ_CH0             = 0x31,
    PHY_EQCTRL1_CH0        = 0x32,
    PHY_EQ_CH1             = 0x51,
    PHY_EQCTRL1_CH1        = 0x52,
    PHY_EQ_CH2             = 0x71,
    PHY_EQCTRL1_CH2        = 0x72,
};

enum phy_syscfg_field {
    PHY_SYSCFG_COLOR_DEPTH = 0x0060,
    PHY_SYSCFG_CD_SHIFT    = 5,
};

/* Equalizer presets for PHY channel regs 0x31/0x51/0x71 */
enum phy_eq_word {
    PHY_EQ_WORD_DEFAULT = 0x111F,
    PHY_EQ_WORD_P1      = 0x011F,
    PHY_EQ_WORD_P2      = 0x211F,
};

#endif /* REG_HDMI_RX_H */
