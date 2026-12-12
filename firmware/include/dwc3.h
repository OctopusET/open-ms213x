/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef DWC3_H
#define DWC3_H

#include <stdint.h>
#include "config.h"

/* DWC3 Window A MMIO register offsets */
#define DWC3_GCTL                       0xC110U
#define DWC3_GUCTL1                     0xC11CU
#define DWC3_GHWPARAMS3                 0xC14CU
#define DWC3_GUCTL2                     0xC19CU
#define DWC3_GUSB2PHYCFG0               0xC200U
#define DWC3_GUSB2PHYCFG_SUSPHY         (1UL << 6)
#define DWC3_GUSB3PIPECTL0              0xC2C0U
#define DWC3_GUSB3PIPECTL_SUSPHY        (1UL << 17)
#define DWC3_GEVNTADRLO0                0xC400U
#define DWC3_GEVNTADRHI0                0xC404U
#define DWC3_GEVNTSIZ0                  0xC408U
#define DWC3_GEVNTCOUNT0                0xC40CU
#define DWC3_DCFG                       0xC700U
#define DWC3_DCTL                       0xC704U
#define DWC3_DEVTEN                     0xC708U
#define DWC3_DSTS                       0xC70CU
#define DWC3_DALEPENA                   0xC720U
#define DWC3_DEP_BASE(ep)               ((uint16_t)(0xC800U + ((uint16_t)(ep) << 4)))
#define DWC3_DEPCMDPAR2                 0x00U
#define DWC3_DEPCMDPAR1                 0x04U
#define DWC3_DEPCMDPAR0                 0x08U
#define DWC3_DEPCMD                     0x0CU

/* Controller Window B private DMA RAM layout (16-bit offsets, never C pointers) */
#define DMA_VIDEO_A                     0x0000U
#if MS_IS_S_SERIES
/* S-series moves HID IN to 0xE400 (avoids AUD_IN_DMA 0xE800..0xEFFF) and
 * EP0 IN to 0xF000 (2048 B, fits 1240 B SS / 1150 B HS with 0 wraparound). */
#define DMA_VIDEO_B                     0x7400U
#define DMA_HID_IN_BUF                  0xE400U
#define DMA_AUD_IN_A                    0xE800U
#define DMA_AUD_IN_B                    0xEC00U
#define DMA_AUD_IN_RING_LEN             0x0800U
#define DMA_EP0_IN_BUF                  0xF000U
#else
#define DMA_VIDEO_B                     0x7800U
#define DMA_HID_IN_BUF                  0xEC00U
#define DMA_AUD_IN_A                    0xF000U
#define DMA_AUD_IN_B                    0xF200U
#define DMA_AUD_IN_RING_LEN             0x0400U
#define DMA_EP0_IN_BUF                  0xFD00U
#endif
#define DMA_AUD_IN_PKT_LEN              0x00C0U
#define DMA_EP0_TRB                     0xF800U
#define DMA_EP5_TRB                     0xF8C0U
#define DMA_EP5_TRB1                    0xF8D0U
#define DMA_EP5_LINK_TRB                0xF8E0U
#define DMA_EP7_TRB                     0xF920U
#define DMA_EP7_TRB1                    0xF930U
#define DMA_EP7_LINK_TRB                0xF940U
#define DMA_EP9_TRB                     0xF950U
#define DMA_EP9_LINK_TRB                0xF960U
#define DMA_EVENT_BUF                   0xFA00U
#define DMA_EVENT_BUF_LEN               0x0100U
#define DMA_EP0_OUT_BUF                 0xFB00U
#define DMA_HID_BULK_OUT                0x0000U
#define DMA_HID_BULK_IN                 0x4000U

/* DWC3 speeds (Linux enum values) */
#define USB_SPEED_UNKNOWN               0U
#define USB_SPEED_FULL                  2U
#define USB_SPEED_HIGH                  3U
#define USB_SPEED_SUPER                 5U

/* USB device states */
#define USB_STATE_DEFAULT               0U
#define USB_STATE_ADDRESS               1U
#define USB_STATE_CONFIGURED            2U

/* EP0 control states */
#define EP0_SETUP_PHASE                 1U
#define EP0_DATA_PHASE                  2U
#define EP0_STATUS_PHASE                3U

/* Physical endpoint indices */
#define DWC3_MAX_EPS                    10U
#define DWC3_EP_AUDIO_IN                5U
#define DWC3_EP_VIDEO_IN                7U
#define DWC3_EP_HID_IN                  9U

/* Endpoint flags */
#define DWC3_EP_ENABLED                 0x01U
#define DWC3_EP_STALL                   0x02U
#define DWC3_EP_TRANSFER_STARTED        0x04U
#define DWC3_EP_END_TRANSFER_PENDING    0x08U

/* DEPCMD opcodes and flags */
#define DWC3_DEPCMD_SETEPCONFIG         0x01UL
#define DWC3_DEPCMD_SETTRANSFRESOURCE   0x02UL
#define DWC3_DEPCMD_SETSTALL            0x04UL
#define DWC3_DEPCMD_CLEARSTALL          0x05UL
#define DWC3_DEPCMD_STARTTRANSFER       0x06UL
#define DWC3_DEPCMD_UPDATETRANSFER      0x07UL
#define DWC3_DEPCMD_ENDTRANSFER         0x08UL
#define DWC3_DEPCMD_DEPSTARTCFG         0x09UL
#define DWC3_DEPCMD_CMDIOC              (1UL << 8)
#define DWC3_DEPCMD_CMDACT              (1UL << 10)
#define DWC3_DEPCMD_HIPRI_FORCERM       (1UL << 11)
#define DWC3_DEPCMD_CLEARPENDIN         (1UL << 11)
#define DWC3_DEPCMD_PARAM(x)            ((uint32_t)(x) << 16)

/* DEPCFG action bits */
#define DWC3_DEPCFG_ACTION_INIT         (0UL << 30)
#define DWC3_DEPCFG_ACTION_MODIFY       (2UL << 30)

/* TRB control words */
#define DWC3_TRB_CTRL_NORMAL_NOIOC      0x00000011UL
#define DWC3_TRB_CTRL_NORMAL            0x00000811UL
#define DWC3_TRB_CTRL_ISOC_FIRST        0x00000461UL
#define DWC3_TRB_CTRL_LINK              0x00000081UL
#define DWC3_TRB_CTRL_SETUP             0x00000C23UL
#define DWC3_TRB_CTRL_STATUS2           0x00000C33UL
#define DWC3_TRB_CTRL_STATUS3           0x00000C43UL
#define DWC3_TRB_CTRL_DATA              0x00000C53UL

/* DEPEVT types and status codes */
#define DWC3_DEPEVT_XFERCOMPLETE        1U
#define DWC3_DEPEVT_XFERINPROGRESS      2U
#define DWC3_DEPEVT_XFERNOTREADY        3U
#define DWC3_DEPEVT_EPCMDCMPLT          7U
#define DEPEVT_STATUS_CONTROL_DATA      1U
#define DEPEVT_STATUS_CONTROL_STATUS    2U

/* DEVT types */
#define DWC3_DEVT_DISCONN               0U
#define DWC3_DEVT_USBRST                1U
#define DWC3_DEVT_CONNECTDONE           2U
#define DWC3_DEVT_ULSTCHNG              3U
#define DWC3_DEVT_WKUP                  4U
#define DWC3_DEVT_EOPF                  6U
#define DWC3_DEVT_OVERFLOW              11U

struct dwc3_ep {
    uint16_t maxpacket;
    uint16_t trb_dma;
    uint8_t  flags;
    uint8_t  resource_index;
    uint8_t  type;
    uint8_t  binterval;
};

struct dwc3_state {
    struct dwc3_ep eps[DWC3_MAX_EPS];
    uint8_t num_eps;
    uint8_t speed;
    uint8_t usb_state;
    uint8_t ep0state;
    uint8_t evt_ofs;
    uint8_t three_stage;
    uint8_t expect_in;
    uint8_t ep0_stall;
    uint8_t ep0_bulk;
    uint8_t dev_asleep;
    uint8_t aud_exp_strikes;
    uint8_t lpm_u1;
    uint8_t lpm_u2;
    uint8_t test_mode;
    uint8_t test_mode_nr;
#if MS_IS_S_SERIES
    uint8_t ep0_had_data_stage;
#endif
    uint8_t aud_reconfig_pending;
};

extern __xdata struct dwc3_state dwc;

/* Window A / Window B 32-bit LE bus helpers */
uint32_t dwc3_read32(uint16_t addr) __reentrant MS_NONBANKED;
void dwc3_write32(uint16_t addr, uint32_t val) __reentrant MS_NONBANKED;
uint32_t dma_read32(uint16_t dma_addr) __reentrant MS_NONBANKED;
void dma_write32(uint16_t dma_addr, uint32_t val) __reentrant MS_NONBANKED;
void dma_write_trb(uint16_t trb_dma, uint32_t bpl, uint32_t size, uint32_t ctrl) MS_NONBANKED;
void dma_write_xdata(uint16_t dma_addr, const __xdata uint8_t *src, uint16_t len) MS_NONBANKED;
void dma_write_code(uint16_t dma_addr, const __code uint8_t *src, uint16_t len) MS_NONBANKED;
void dma_read_xdata(uint16_t dma_addr, __xdata uint8_t *dst, uint16_t len) MS_NONBANKED;

/* DWC3 core / gadget / event ring */
void dwc3_dctl_write_safe(uint32_t val) MS_NONBANKED;
uint8_t dwc3_send_ep_cmd(uint8_t ep, uint32_t cmd, uint32_t par0, uint32_t par1, uint32_t par2) MS_NONBANKED;
void dwc3_ep0_out_start(void) MS_NONBANKED;
void dwc3_ep0_stall_and_restart(void) MS_NONBANKED;
void dwc3_ep_set_halt(uint8_t ep, uint8_t halt) MS_NONBANKED;
void dwc3_video_in_enable(void) MS_NONBANKED;
void dwc3_video_in_disable(void) MS_NONBANKED;
void dwc3_video_kick(void) MS_NONBANKED;
void dwc3_audio_in_enable(void) MS_NONBANKED;
void dwc3_audio_in_stop(void) MS_NONBANKED;
void dwc3_audio_in_disable(void) MS_NONBANKED;
void dwc3_audio_in_start(uint16_t cur_uframe) MS_NONBANKED;
void dwc3_hid_in_enable(void) MS_NONBANKED;
void dwc3_hid_in_disable(void) MS_NONBANKED;
void dwc3_disconnect(void) MS_NONBANKED;
uint8_t dwc3_init(void) MS_NONBANKED;
void dwc3_poll_events(void) MS_NONBANKED;

#endif /* DWC3_H */
