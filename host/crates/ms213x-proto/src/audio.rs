// SPDX-License-Identifier: GPL-2.0-only

//! HDMI Audio Clock Regeneration (ACR), IEC 60958 rate snapper, Audio InfoFrame,
//! FIFO status, ASP format, UAC mute, and V2 hardware rate counter decoders.

use serde::{Deserialize, Serialize};

use crate::regs::{
    AUD_CTRL_6CH_BIT, AUD_CTRL_24BIT_BIT, AUD_CTRL_ACTIVE_BIT, AUD_CTRL_MUTE_BIT,
    PDEC_AUD_STS_ACTIVE_BIT, REG_ASP_FORMAT, REG_AUD_CTRL, REG_AUD_FIFO_STS, REG_AUD_RATE_HZ_V2,
    REG_AUD_RATE_STS_V2, REG_PDEC_ACR_CTS, REG_PDEC_ACR_N, REG_PDEC_AIF_PB0, REG_PDEC_AUD_STS,
    REG_V3_AUD_MIX_COEFF, REG_V3_UAC_RATE_BASE, V3_AUD_COEFF_2CH, V3_AUD_COEFF_6CH,
};

// Plausible HDMI IEC 60958 audio sample rate bounds (32..192 kHz with crystal tolerance).
const ACR_RATE_MIN_HZ: u32 = 28_000;
const ACR_RATE_MAX_HZ: u32 = 210_000;

/// Decode V3 `0xF025..0xF027` UAC sample-rate triplet (see `firmware/src/audio.c`).
pub const fn decode_v3_uac_rate_triplet(triplet: [u8; 3]) -> Option<u32> {
    match triplet {
        [0x40, 0x71, 0x02] => Some(48_000),
        [0x80, 0x71, 0x02] => Some(96_000),
        [0xFF, 0x6F, 0x02] => Some(192_000),
        _ => None,
    }
}

// Firmware IEC 60958 rate snapper thresholds in 100 Hz units
// (see firmware/src/audio.c and docs/hardware.md).
const FS100_32K_44K1: u32 = 376;
const FS100_44K1_48K: u32 = 460;
const FS100_48K_88K2: u32 = 622;
const FS100_88K2_96K: u32 = 919;
const FS100_96K_176K4: u32 = 1243;
const FS100_176K4_192K: u32 = 1839;

pub const IEC958_FS_44100: u8 = 0x00;
pub const IEC958_FS_48000: u8 = 0x02;
pub const IEC958_FS_32000: u8 = 0x03;
pub const IEC958_FS_88200: u8 = 0x08;
pub const IEC958_FS_96000: u8 = 0x0A;
pub const IEC958_FS_176400: u8 = 0x0C;
pub const IEC958_FS_192000: u8 = 0x0E;

/// Snap a measured audio sample rate (in 100 Hz units) to the firmware's standard rate
/// in Hz and IEC 60958-3 channel status byte 3 frequency code.
pub const fn snap_iec958_rate(fs_100hz: u32) -> (u32, u8) {
    if fs_100hz < FS100_32K_44K1 {
        (32_000, IEC958_FS_32000)
    } else if fs_100hz < FS100_44K1_48K {
        (44_100, IEC958_FS_44100)
    } else if fs_100hz < FS100_48K_88K2 {
        (48_000, IEC958_FS_48000)
    } else if fs_100hz < FS100_88K2_96K {
        (88_200, IEC958_FS_88200)
    } else if fs_100hz < FS100_96K_176K4 {
        (96_000, IEC958_FS_96000)
    } else if fs_100hz < FS100_176K4_192K {
        (176_400, IEC958_FS_176400)
    } else {
        (192_000, IEC958_FS_192000)
    }
}

/// Raw audio register snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioRegs {
    pub tmds_clock_hz: u32,
    pub acr_cts: u32,
    pub acr_n: u32,
    pub aif_pb0: u32,
    pub fifo_sts: u32,
    pub pdec_aud_sts: u32,
    pub aud_ctrl: Option<u8>,
    pub asp_format: Option<u8>,
    pub uac_rate_triplet_v3: Option<[u8; 3]>,
    pub aud_mixer_coeff_v3: Option<u8>,
    pub hw_rate_sts_v2: Option<u8>,
    pub hw_rate_hz_v2: Option<u32>,
}

impl AudioRegs {
    /// Extract audio registers from an XDATA slice covering at least `0xE27C..0xE3CC`.
    pub fn from_xdata_slice(base_addr: u16, data: &[u8], tmds_clock_hz: u32) -> Option<Self> {
        let read_u8 = |addr: u16| -> Option<u8> {
            let off = usize::from(addr.checked_sub(base_addr)?);
            data.get(off).copied()
        };
        let read_u32 = |addr: u16| -> Option<u32> {
            let off = usize::from(addr.checked_sub(base_addr)?);
            let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
            Some(u32::from_le_bytes(bytes))
        };

        let hw_rate_hz_v2 = read_u8(REG_AUD_RATE_HZ_V2).and_then(|b0| {
            let b1 = read_u8(REG_AUD_RATE_HZ_V2 + 1)?;
            let b2 = read_u8(REG_AUD_RATE_HZ_V2 + 2)?;
            Some(u32::from(b0) | (u32::from(b1) << 8) | (u32::from(b2) << 16))
        });

        // Only treat 0xF025..0xF027 as V3 UAC rate triplet in untagged XDATA dumps when it
        // matches a valid V3 triplet (V2 holds unrelated bytes 00 03 03 at 0xF025..0xF027).
        let uac_rate_triplet_v3 = read_u8(REG_V3_UAC_RATE_BASE)
            .and_then(|b0| {
                let b1 = read_u8(REG_V3_UAC_RATE_BASE + 1)?;
                let b2 = read_u8(REG_V3_UAC_RATE_BASE + 2)?;
                Some([b0, b1, b2])
            })
            .filter(|&t| decode_v3_uac_rate_triplet(t).is_some());
        let aud_mixer_coeff_v3 = uac_rate_triplet_v3.and_then(|_| read_u8(REG_V3_AUD_MIX_COEFF));

        Some(Self {
            tmds_clock_hz,
            acr_cts: read_u32(REG_PDEC_ACR_CTS)?,
            acr_n: read_u32(REG_PDEC_ACR_N)?,
            aif_pb0: read_u32(REG_PDEC_AIF_PB0)?,
            fifo_sts: read_u32(REG_AUD_FIFO_STS)?,
            pdec_aud_sts: read_u32(REG_PDEC_AUD_STS)?,
            aud_ctrl: read_u8(REG_AUD_CTRL),
            asp_format: read_u8(REG_ASP_FORMAT),
            uac_rate_triplet_v3,
            aud_mixer_coeff_v3,
            hw_rate_sts_v2: read_u8(REG_AUD_RATE_STS_V2),
            hw_rate_hz_v2,
        })
    }
}

/// Decoded V3 UAC USB capture stream state (`0xF0B0`, `0xF025..0xF027`, `0xD2A2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UacCaptureStatus {
    pub active: bool,
    pub muted: bool,
    pub sample_rate_hz: Option<u32>,
    pub sample_bits: u8,
    pub channels: u8,
    pub mixer_coeff_d2a2: Option<u8>,
    pub mixer_6ch_passthrough: Option<bool>,
    pub aud_ctrl_raw: u8,
    pub rate_triplet_raw: [u8; 3],
}

/// Decoded HDMI and UAC audio status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStatus {
    pub acr_cts: u32,
    pub acr_n: u32,
    pub measured_rate_hz: Option<u32>,
    pub snapped_rate_hz: Option<u32>,
    pub iec958_fs_code: Option<u8>,
    pub aif_channels: Option<u8>,
    pub aif_sample_bits: Option<u8>,
    pub aif_sample_freq_code: u8,
    pub aif_speaker_allocation: u8,
    pub fifo_status: u8,
    pub pdec_aud_sts: u32,
    pub uac_muted: Option<bool>,
    pub uac: Option<UacCaptureStatus>,
    pub asp_channels: Option<u8>,
    pub asp_sample_bits: Option<u8>,
    pub hw_rate_hz_v2: Option<u32>,
    pub hw_rate_sts_v2: Option<u8>,
}

/// Decode audio registers into structured telemetry.
pub fn decode_audio(regs: &AudioRegs) -> AudioStatus {
    let acr_cts = regs.acr_cts & 0x000F_FFFF;
    let acr_n = regs.acr_n & 0x000F_FFFF;
    let fifo_status = (regs.fifo_sts & 0x1F) as u8;
    // DWC HDMI RX keeps stale ACR N/CTS latched across silence and mode switches while
    // AUD_FIFO_STS[4:0] == 0 and PDEC_AUD_STS[7] == 0.
    let audio_present = fifo_status != 0 || (regs.pdec_aud_sts & PDEC_AUD_STS_ACTIVE_BIT) != 0;

    let (measured_rate_hz, snapped_rate_hz, iec958_fs_code) =
        if audio_present && regs.tmds_clock_hz > 0 && acr_cts > 0 && acr_n > 0 {
            let fs_hz = ((u64::from(regs.tmds_clock_hz) * u64::from(acr_n))
                / (128u64 * u64::from(acr_cts))) as u32;
            if (ACR_RATE_MIN_HZ..=ACR_RATE_MAX_HZ).contains(&fs_hz) {
                let fs_100hz = fs_hz / 100;
                let (snapped, code) = snap_iec958_rate(fs_100hz);
                (Some(fs_hz), Some(snapped), Some(code))
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

    let cc = (regs.aif_pb0 & 0x07) as u8;
    let aif_channels = if cc == 0 { None } else { Some(cc + 1) };

    let ss = ((regs.aif_pb0 >> 8) & 0x03) as u8;
    let aif_sample_bits = match ss {
        1 => Some(16),
        2 => Some(20),
        3 => Some(24),
        _ => None,
    };
    let aif_sample_freq_code = ((regs.aif_pb0 >> 10) & 0x07) as u8;
    let aif_speaker_allocation = ((regs.aif_pb0 >> 24) & 0xFF) as u8;

    let uac_muted = regs.aud_ctrl.map(|v| (v & AUD_CTRL_MUTE_BIT) != 0);
    let uac = match (regs.aud_ctrl, regs.uac_rate_triplet_v3) {
        (Some(ctrl), Some(triplet)) => {
            let mixer_6ch_passthrough = regs.aud_mixer_coeff_v3.and_then(|c| match c {
                V3_AUD_COEFF_6CH => Some(true),
                V3_AUD_COEFF_2CH => Some(false),
                _ => None,
            });
            Some(UacCaptureStatus {
                active: (ctrl & AUD_CTRL_ACTIVE_BIT) != 0,
                muted: (ctrl & AUD_CTRL_MUTE_BIT) != 0,
                sample_rate_hz: decode_v3_uac_rate_triplet(triplet),
                sample_bits: if (ctrl & AUD_CTRL_24BIT_BIT) != 0 {
                    24
                } else {
                    16
                },
                channels: if (ctrl & AUD_CTRL_6CH_BIT) != 0 { 6 } else { 2 },
                mixer_coeff_d2a2: regs.aud_mixer_coeff_v3,
                mixer_6ch_passthrough,
                aud_ctrl_raw: ctrl,
                rate_triplet_raw: triplet,
            })
        }
        _ => None,
    };

    let (asp_channels, asp_sample_bits) = match regs.asp_format {
        Some(v) => {
            let ch = match v & 0x07 {
                0 => Some(1),
                1 => Some(2),
                2 => Some(6),
                3 => Some(8),
                _ => None,
            };
            let bits = match (v >> 4) & 0x07 {
                0 => Some(8),
                1 => Some(16),
                2 => Some(24),
                3 => Some(32),
                _ => None,
            };
            (ch, bits)
        }
        None => (None, None),
    };

    AudioStatus {
        acr_cts,
        acr_n,
        measured_rate_hz,
        snapped_rate_hz,
        iec958_fs_code,
        aif_channels,
        aif_sample_bits,
        aif_sample_freq_code,
        aif_speaker_allocation,
        fifo_status,
        pdec_aud_sts: regs.pdec_aud_sts,
        uac_muted,
        uac,
        asp_channels,
        asp_sample_bits,
        hw_rate_hz_v2: regs.hw_rate_hz_v2.filter(|&v| v > 0 && v < 0xFF_FFFF),
        hw_rate_sts_v2: regs.hw_rate_sts_v2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hdmi::{HdmiRxRegs, decode_hdmi_rx};
    use crate::regs::REG_HDMI_CKM_RESULT;

    fn make_hdmi_audio_xdata_e000(
        ckm_result: u32,
        acr_n: u32,
        acr_cts: u32,
        aif_pb0: u32,
    ) -> Vec<u8> {
        let mut buf = vec![0u8; 0x0400];
        let put_u32 = |data: &mut [u8], addr: u16, val: u32| {
            let off = usize::from(addr - 0xE000);
            data[off..off + 4].copy_from_slice(&val.to_le_bytes());
        };
        put_u32(&mut buf, REG_HDMI_CKM_RESULT, ckm_result);
        put_u32(&mut buf, REG_AUD_FIFO_STS, 0x06);
        put_u32(&mut buf, REG_PDEC_AUD_STS, PDEC_AUD_STS_ACTIVE_BIT | 0x01);
        put_u32(&mut buf, REG_PDEC_ACR_CTS, acr_cts);
        put_u32(&mut buf, REG_PDEC_ACR_N, acr_n);
        put_u32(&mut buf, REG_PDEC_AIF_PB0, aif_pb0);
        buf
    }

    #[test]
    fn iec958_snap_boundaries() {
        assert_eq!(snap_iec958_rate(320), (32_000, IEC958_FS_32000));
        assert_eq!(snap_iec958_rate(375), (32_000, IEC958_FS_32000));
        assert_eq!(snap_iec958_rate(376), (44_100, IEC958_FS_44100));
        assert_eq!(snap_iec958_rate(441), (44_100, IEC958_FS_44100));
        assert_eq!(snap_iec958_rate(459), (44_100, IEC958_FS_44100));
        assert_eq!(snap_iec958_rate(460), (48_000, IEC958_FS_48000));
        assert_eq!(snap_iec958_rate(480), (48_000, IEC958_FS_48000));
        assert_eq!(snap_iec958_rate(882), (88_200, IEC958_FS_88200));
        assert_eq!(snap_iec958_rate(960), (96_000, IEC958_FS_96000));
        assert_eq!(snap_iec958_rate(1764), (176_400, IEC958_FS_176400));
        assert_eq!(snap_iec958_rate(1920), (192_000, IEC958_FS_192000));
    }

    #[test]
    fn decode_synthetic_44k1_and_48k_xdata_slices() {
        // 148.54 MHz TMDS (0x0003_6301 -> 148_542_124 Hz), Audio InfoFrame CC=1 (2ch).
        let d44 = make_hdmi_audio_xdata_e000(0x0003_6301, 6272, 165_000, 0x0000_0101);
        let d48 = make_hdmi_audio_xdata_e000(0x0003_6301, 6144, 148_500, 0x0000_0301);

        let hdmi44 = decode_hdmi_rx(&HdmiRxRegs::from_xdata_slice(0xE000, &d44, None).unwrap());
        let aud44 =
            decode_audio(&AudioRegs::from_xdata_slice(0xE000, &d44, hdmi44.tmds_clock_hz).unwrap());
        assert_eq!(aud44.measured_rate_hz, Some(44_112));
        assert_eq!(aud44.snapped_rate_hz, Some(44_100));
        assert_eq!(aud44.iec958_fs_code, Some(IEC958_FS_44100));
        assert_eq!(aud44.aif_channels, Some(2));
        assert_eq!(aud44.aif_sample_bits, Some(16));

        let hdmi48 = decode_hdmi_rx(&HdmiRxRegs::from_xdata_slice(0xE000, &d48, None).unwrap());
        let aud48 =
            decode_audio(&AudioRegs::from_xdata_slice(0xE000, &d48, hdmi48.tmds_clock_hz).unwrap());
        assert_eq!(aud48.measured_rate_hz, Some(48_013));
        assert_eq!(aud48.snapped_rate_hz, Some(48_000));
        assert_eq!(aud48.iec958_fs_code, Some(IEC958_FS_48000));
        assert_eq!(aud48.aif_channels, Some(2));
        assert_eq!(aud48.aif_sample_bits, Some(24));
    }

    #[test]
    fn stale_acr_gated_by_pdec_aud_sts_and_fifo_status() {
        // Post-audio silence at 640x480 (TMDS 25.21 MHz) and 2560x1440 (TMDS 241.75 MHz):
        // ACR N=6144/CTS=148502 stay latched while E27C=0x00 and E364=0x01 (bit 7=0).
        for tmds in [25_207_326u32, 241_752_000] {
            let stale = AudioRegs {
                tmds_clock_hz: tmds,
                acr_cts: 148_502,
                acr_n: 6144,
                fifo_sts: 0x00,
                pdec_aud_sts: 0x01,
                ..AudioRegs::default()
            };
            let st = decode_audio(&stale);
            assert_eq!(st.acr_n, 6144);
            assert_eq!(st.acr_cts, 148_502);
            assert_eq!(st.fifo_status, 0);
            assert_eq!(st.pdec_aud_sts, 0x01);
            assert_eq!(st.measured_rate_hz, None);
            assert_eq!(st.snapped_rate_hz, None);
            assert_eq!(st.iec958_fs_code, None);
        }

        // Out-of-range ACR (8147 Hz) stays rejected even if status bit is set.
        let bogus_range = AudioRegs {
            tmds_clock_hz: 25_207_326,
            acr_cts: 148_502,
            acr_n: 6144,
            fifo_sts: 0x06,
            pdec_aud_sts: 0x81,
            ..AudioRegs::default()
        };
        let st_bogus = decode_audio(&bogus_range);
        assert_eq!(st_bogus.measured_rate_hz, None);
        assert_eq!(st_bogus.snapped_rate_hz, None);

        // Live 1080p60 48 kHz PCM: E364=0x81, E27C=0x06 -> 48009 Hz snapped to 48000 Hz.
        let live = AudioRegs {
            tmds_clock_hz: 148_530_402,
            acr_cts: 148_500,
            acr_n: 6144,
            fifo_sts: 0x06,
            pdec_aud_sts: 0x81,
            ..AudioRegs::default()
        };
        let st_live = decode_audio(&live);
        assert_eq!(st_live.measured_rate_hz, Some(48_009));
        assert_eq!(st_live.snapped_rate_hz, Some(48_000));
        assert_eq!(st_live.iec958_fs_code, Some(IEC958_FS_48000));
        assert_eq!(st_live.fifo_status, 0x06);
        assert_eq!(st_live.pdec_aud_sts, 0x81);
    }

    #[test]
    fn decode_v3_uac_altsets_and_rates() {
        let cases = [
            // Idle (no capture): F0B0=0x18, 96 kHz triplet, 2ch mixer 0x09
            (
                0x18u8,
                [0x80, 0x71, 0x02],
                0x09u8,
                false,
                false,
                Some(96_000u32),
                24u8,
                2u8,
                Some(false),
            ),
            // Alt 1: 96 kHz / 24-bit / 2-ch
            (
                0x19,
                [0x80, 0x71, 0x02],
                0x09,
                true,
                false,
                Some(96_000),
                24,
                2,
                Some(false),
            ),
            // Alt 2: 48 kHz / 16-bit / 2-ch
            (
                0x09,
                [0x40, 0x71, 0x02],
                0x09,
                true,
                false,
                Some(48_000),
                16,
                2,
                Some(false),
            ),
            // Alt 3: 48 kHz / 16-bit / 6-ch (0xD2A2=0x00 passthrough)
            (
                0x49,
                [0x40, 0x71, 0x02],
                0x00,
                true,
                false,
                Some(48_000),
                16,
                6,
                Some(true),
            ),
            // 192 kHz / 24-bit / 2-ch muted
            (
                0x1D,
                [0xFF, 0x6F, 0x02],
                0x09,
                true,
                true,
                Some(192_000),
                24,
                2,
                Some(false),
            ),
        ];

        for (ctrl, triplet, coeff, active, muted, rate, bits, ch, mix6) in cases {
            let regs = AudioRegs {
                aud_ctrl: Some(ctrl),
                uac_rate_triplet_v3: Some(triplet),
                aud_mixer_coeff_v3: Some(coeff),
                ..AudioRegs::default()
            };
            let st = decode_audio(&regs);
            let uac = st.uac.expect("V3 UAC status");
            assert_eq!(uac.active, active);
            assert_eq!(uac.muted, muted);
            assert_eq!(uac.sample_rate_hz, rate);
            assert_eq!(uac.sample_bits, bits);
            assert_eq!(uac.channels, ch);
            assert_eq!(uac.mixer_coeff_d2a2, Some(coeff));
            assert_eq!(uac.mixer_6ch_passthrough, mix6);
            assert_eq!(uac.aud_ctrl_raw, ctrl);
            assert_eq!(uac.rate_triplet_raw, triplet);
        }
    }
}
