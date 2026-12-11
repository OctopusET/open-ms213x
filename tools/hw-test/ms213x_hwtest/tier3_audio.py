# SPDX-License-Identifier: GPL-2.0-only
"""Tier 3: Pure-stdlib radix-2 FFT audio fidelity, 2ch/6ch channel-order, recovery, and drift."""

from __future__ import annotations

import cmath
import io
import math
import os
import shutil
import struct
import subprocess
import time
from typing import Any
import wave

from . import STATUS_FAIL, STATUS_PASS, STATUS_SKIP, STATUS_WARN, make_check
from .display import DisplayDriver
from .dut import DutProfile

# Orthogonal prime-ratio test frequencies (Hz) to avoid harmonic collisions.
TONES_2CH: list[float] = [997.0, 1493.0]
TONES_6CH: list[float] = [401.0, 601.0, 809.0, 1009.0, 1301.0, 1601.0]
CHANNEL_NAMES_6CH: list[str] = ["FL", "FR", "FC", "LFE", "BL", "BR"]


# 7-term Blackman-Harris window constants (sidelobes < -180 dB, ENBW = 2.6319).
_BH7_COEFFS = (
    0.27105140069342,
    0.43329793923448,
    0.21812299954311,
    0.06592544638803,
    0.01081174209837,
    0.00077658482522,
    0.00001388721735,
)
_BH7_ENBW = 2.6319
_BH7_MAINLOBE_HALF = 7


def bh7_window(n: int) -> list[float]:
    """Periodic 7-term Blackman-Harris window (sidelobes < -180 dB for 24-bit SNR)."""
    if n <= 1:
        return [1.0] * n
    a0, a1, a2, a3, a4, a5, a6 = _BH7_COEFFS
    step = 2.0 * math.pi / float(n)
    return [
        a0
        - a1 * math.cos(step * i)
        + a2 * math.cos(2.0 * step * i)
        - a3 * math.cos(3.0 * step * i)
        + a4 * math.cos(4.0 * step * i)
        - a5 * math.cos(5.0 * step * i)
        + a6 * math.cos(6.0 * step * i)
        for i in range(n)
    ]


def bh4_window(n: int) -> list[float]:
    """Periodic 4-term Blackman-Harris window (sidelobes < -92 dB)."""
    a0, a1, a2, a3 = 0.35875, 0.48829, 0.14128, 0.01168
    if n <= 1:
        return [1.0] * n
    step = 2.0 * math.pi / float(n)
    return [
        a0
        - a1 * math.cos(step * i)
        + a2 * math.cos(2.0 * step * i)
        - a3 * math.cos(3.0 * step * i)
        for i in range(n)
    ]


def fft_radix2(samples: list[float | complex]) -> list[complex]:
    """Iterative pure-Python Cooley-Tukey radix-2 FFT (zero external deps)."""
    n = len(samples)
    if n == 0 or (n & (n - 1)) != 0:
        raise ValueError(f"FFT length must be a power of 2, got {n}")

    # Bit-reversal permutation.
    out = [complex(x) for x in samples]
    j = 0
    for i in range(1, n):
        bit = n >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j ^= bit
        if i < j:
            out[i], out[j] = out[j], out[i]

    # Butterfly stages.
    length = 2
    while length <= n:
        half = length >> 1
        ang = -2.0 * math.pi / length
        w_step = complex(math.cos(ang), math.sin(ang))
        for start in range(0, n, length):
            w = 1.0 + 0.0j
            for k in range(half):
                u = out[start + k]
                v = out[start + k + half] * w
                out[start + k] = u + v
                out[start + k + half] = u - v
                w *= w_step
        length <<= 1
    return out


def _mag_spectrum(samples: list[float], n_fft: int) -> tuple[list[float], float]:
    """Compute single-sided magnitude spectrum with 7-term BH windowing."""
    if len(samples) < n_fft:
        padded = list(samples) + [0.0] * (n_fft - len(samples))
    else:
        offset = (len(samples) - n_fft) // 2
        padded = samples[offset : offset + n_fft]

    win = bh7_window(n_fft)
    win_sum = sum(win)
    windowed = [padded[i] * win[i] for i in range(n_fft)]
    spec = fft_radix2(windowed)
    half = n_fft // 2 + 1
    mags = [(2.0 * abs(spec[k])) / win_sum for k in range(half)]
    mags[0] *= 0.5
    return mags, win_sum


def bin_energy_db(
    mags: list[float],
    sample_rate: int,
    target_hz: float,
    span_bins: int = _BH7_MAINLOBE_HALF,
) -> float:
    """Measure integrated narrowband tone amplitude (dBFS) around target_hz."""
    n_fft = (len(mags) - 1) * 2
    center = int(round(target_hz * n_fft / float(sample_rate)))
    lo = max(1, center - span_bins)
    hi = min(len(mags) - 1, center + span_bins)
    # Coherent 7-term BH mainlobe power correction.
    pwr = sum(mags[k] ** 2 for k in range(lo, hi + 1)) / _BH7_ENBW
    return 10.0 * math.log10(max(pwr, 1e-18))


def analyze_tone_channel(
    samples: list[float],
    sample_rate: int,
    expected_hz: float,
    n_fft: int = 16384,
) -> dict[str, Any]:
    """Measure peak frequency, ppm error, amplitude dBFS, SNR, THD, DC, and clicks."""
    n_use = n_fft
    while n_use > len(samples) and n_use > 1024:
        n_use >>= 1

    dc_offset = sum(samples) / max(1, len(samples))
    centered = [x - dc_offset for x in samples]

    # Check inter-sample discontinuity for dropouts/clicks vs expected sine slope.
    max_step = 0.0
    for i in range(1, len(centered)):
        d = abs(centered[i] - centered[i - 1])
        if d > max_step:
            max_step = d

    mags, _ = _mag_spectrum(centered, n_use)
    df = float(sample_rate) / float(n_use)

    # Locate peak bin (ignoring DC lobe bins 0..7).
    dc_excl = _BH7_MAINLOBE_HALF + 1
    peak_bin = max(range(dc_excl, len(mags) - 2), key=lambda k: mags[k])

    # Parabolic log-magnitude interpolation for sub-bin frequency accuracy.
    y_m1 = math.log(max(mags[peak_bin - 1], 1e-15))
    y_0 = math.log(max(mags[peak_bin], 1e-15))
    y_p1 = math.log(max(mags[peak_bin + 1], 1e-15))
    denom = y_m1 - 2.0 * y_0 + y_p1
    delta = 0.5 * (y_m1 - y_p1) / denom if abs(denom) > 1e-12 else 0.0
    peak_hz = (peak_bin + delta) * df
    freq_err_ppm = ((peak_hz - expected_hz) / expected_hz) * 1e6 if expected_hz > 0 else 0.0

    # Fundamental power (mainlobe +/- 7 bins for 7-term BH).
    fund_lo = max(1, peak_bin - _BH7_MAINLOBE_HALF)
    fund_hi = min(len(mags) - 1, peak_bin + _BH7_MAINLOBE_HALF)
    fund_pwr = sum(mags[k] ** 2 for k in range(fund_lo, fund_hi + 1))

    # Harmonics 2..5.
    harm_bins: set[int] = set()
    harm_pwr = 0.0
    for h in range(2, 6):
        hb = int(round((peak_bin + delta) * h))
        if hb < len(mags) - _BH7_MAINLOBE_HALF:
            for k in range(max(1, hb - _BH7_MAINLOBE_HALF), min(len(mags) - 1, hb + _BH7_MAINLOBE_HALF + 1)):
                harm_bins.add(k)
                harm_pwr += mags[k] ** 2

    # Noise power outside DC, fundamental, and harmonics.
    noise_pwr = 0.0
    for k in range(dc_excl, len(mags)):
        if fund_lo <= k <= fund_hi or k in harm_bins:
            continue
        noise_pwr += mags[k] ** 2

    amp_dbfs = 10.0 * math.log10(max(fund_pwr / _BH7_ENBW, 1e-18))
    snr_db = 10.0 * math.log10(max(fund_pwr, 1e-18) / max(noise_pwr, 1e-18))
    thd_db = 10.0 * math.log10(max(harm_pwr, 1e-18) / max(fund_pwr, 1e-18))

    # Expected max sine step per sample at peak amplitude: A * 2 * pi * f / fs.
    amp_lin = math.sqrt(max(fund_pwr / _BH7_ENBW, 1e-18))
    exp_max_step = amp_lin * (2.0 * math.pi * peak_hz / float(sample_rate))
    click_ratio = max_step / max(exp_max_step, 1e-6)

    return {
        "expected_hz": expected_hz,
        "peak_hz": round(peak_hz, 3),
        "freq_err_ppm": round(freq_err_ppm, 2),
        "amp_dbfs": round(amp_dbfs, 2),
        "snr_db": round(snr_db, 2),
        "thd_db": round(thd_db, 2),
        "dc_offset": round(dc_offset, 6),
        "click_ratio": round(click_ratio, 2),
        "mags": mags,
    }


def generate_multitone_pcm(
    freqs_hz: list[float],
    sample_rate: int = 48000,
    duration_s: float = 1.5,
    amp_dbfs: float = -12.0,
    bit_depth: int = 16,
) -> list[list[float]]:
    """Generate normalized float PCM channels [-1, 1] with distinct tone per channel."""
    n_samples = int(round(sample_rate * duration_s))
    amp = 10.0 ** (amp_dbfs / 20.0)
    # Quantize to target bit depth to simulate realistic PCM generation.
    scale = float((1 << (bit_depth - 1)) - 1)
    channels: list[list[float]] = []
    for freq in freqs_hz:
        w = 2.0 * math.pi * freq / float(sample_rate)
        ch = [round(amp * math.sin(w * i) * scale) / scale for i in range(n_samples)]
        channels.append(ch)
    return channels


def encode_wav_bytes(
    channels: list[list[float]],
    sample_rate: int = 48000,
    bit_depth: int = 16,
) -> bytes:
    """Encode normalized multi-channel float PCM to standard WAV bytes (16-bit or 24-bit)."""
    n_ch = len(channels)
    n_frames = len(channels[0]) if channels else 0
    sampwidth = bit_depth // 8
    max_int = (1 << (bit_depth - 1)) - 1
    min_int = -(1 << (bit_depth - 1))

    raw = bytearray(n_frames * n_ch * sampwidth)
    pos = 0
    if bit_depth == 16:
        for i in range(n_frames):
            for c in range(n_ch):
                v = int(round(channels[c][i] * max_int))
                v = max(min_int, min(max_int, v))
                struct.pack_into("<h", raw, pos, v)
                pos += 2
    elif bit_depth == 24:
        for i in range(n_frames):
            for c in range(n_ch):
                v = int(round(channels[c][i] * max_int))
                v = max(min_int, min(max_int, v))
                b = struct.pack("<i", v)
                raw[pos : pos + 3] = b[:3]
                pos += 3
    else:
        raise ValueError(f"unsupported WAV bit depth: {bit_depth}")

    bio = io.BytesIO()
    with wave.open(bio, "wb") as wf:
        wf.setnchannels(n_ch)
        wf.setsampwidth(sampwidth)
        wf.setframerate(sample_rate)
        wf.writeframes(bytes(raw))
    return bio.getvalue()


def decode_wav_bytes(wav_bytes: bytes) -> tuple[int, int, list[list[float]]]:
    """Decode 16-bit, 24-bit, or 32-bit PCM WAV bytes into per-channel float arrays."""
    with wave.open(io.BytesIO(wav_bytes), "rb") as wf:
        n_ch = wf.getnchannels()
        sw = wf.getsampwidth()
        sr = wf.getframerate()
        n_frames = wf.getnframes()
        raw = wf.readframes(n_frames)

    channels: list[list[float]] = [[] for _ in range(n_ch)]
    if sw == 2:
        total = n_frames * n_ch
        vals = struct.unpack(f"<{total}h", raw[: total * 2])
        inv = 1.0 / 32768.0
        for c in range(n_ch):
            channels[c] = [v * inv for v in vals[c::n_ch]]
    elif sw == 3:
        inv = 1.0 / 8388608.0
        pos = 0
        for _ in range(n_frames):
            for c in range(n_ch):
                b0, b1, b2 = raw[pos], raw[pos + 1], raw[pos + 2]
                v = b0 | (b1 << 8) | (b2 << 16)
                if v & 0x800000:
                    v -= 0x1000000
                channels[c].append(v * inv)
                pos += 3
    elif sw == 4:
        total = n_frames * n_ch
        vals = struct.unpack(f"<{total}i", raw[: total * 4])
        inv = 1.0 / 2147483648.0
        for c in range(n_ch):
            channels[c] = [v * inv for v in vals[c::n_ch]]
    else:
        raise ValueError(f"unsupported WAV sample width: {sw}")

    return sr, sw * 8, channels


def analyze_2ch_pcm(
    channels: list[list[float]],
    sample_rate: int = 48000,
    bit_depth: int = 16,
    freqs_hz: list[float] | None = None,
) -> dict[str, Any]:
    """Analyze stereo 2ch multi-tone capture for SNR, THD, ppm drift, and L/R crosstalk."""
    tones = freqs_hz or TONES_2CH
    if len(channels) < 2:
        return {"status": STATUS_FAIL, "error": f"expected 2 channels, got {len(channels)}"}

    n_fft = 16384
    l_res = analyze_tone_channel(channels[0], sample_rate, tones[0], n_fft=n_fft)
    r_res = analyze_tone_channel(channels[1], sample_rate, tones[1], n_fft=n_fft)

    l_mags = l_res.pop("mags")
    r_mags = r_res.pop("mags")

    # Crosstalk: tone 1 leaking into ch0, tone 0 leaking into ch1 (relative to signal dBFS).
    xtalk_r_to_l = bin_energy_db(l_mags, sample_rate, tones[1]) - l_res["amp_dbfs"]
    xtalk_l_to_r = bin_energy_db(r_mags, sample_rate, tones[0]) - r_res["amp_dbfs"]
    worst_xtalk = max(xtalk_r_to_l, xtalk_l_to_r)

    snr_gate = 100.0 if bit_depth >= 24 else 85.0
    min_snr = min(l_res["snr_db"], r_res["snr_db"])
    max_thd = max(l_res["thd_db"], r_res["thd_db"])
    max_ppm = max(abs(l_res["freq_err_ppm"]), abs(r_res["freq_err_ppm"]))
    max_click = max(l_res["click_ratio"], r_res["click_ratio"])

    ok = (
        min_snr >= snr_gate
        and max_thd < -80.0
        and worst_xtalk < -80.0
        and max_ppm < 150.0
        and max_click < 2.5
    )

    return {
        "status": STATUS_PASS if ok else STATUS_FAIL,
        "sample_rate": sample_rate,
        "bit_depth": bit_depth,
        "left": l_res,
        "right": r_res,
        "crosstalk_db": {
            "r_into_l": round(xtalk_r_to_l, 2),
            "l_into_r": round(xtalk_l_to_r, 2),
            "worst": round(worst_xtalk, 2),
        },
        "min_snr_db": round(min_snr, 2),
        "max_thd_db": round(max_thd, 2),
        "max_freq_err_ppm": round(max_ppm, 2),
        "max_click_ratio": round(max_click, 2),
    }


def analyze_6ch_matrix(
    channels: list[list[float]],
    sample_rate: int = 48000,
    freqs_hz: list[float] | None = None,
) -> dict[str, Any]:
    """Build 6x6 slot-vs-tone energy matrix and auto-classify SMPTE 5.1 vs CEA-861 swap."""
    tones = freqs_hz or TONES_6CH
    if len(channels) < 6:
        return {
            "status": STATUS_FAIL,
            "detected_order": "MISSING_CHANNELS",
            "error": f"expected 6 channels, got {len(channels)}",
            "matrix_db": [],
        }

    n_fft = 16384
    while n_fft > len(channels[0]) and n_fft > 1024:
        n_fft >>= 1

    matrix_db: list[list[float]] = []
    dominant_tone_per_slot: list[int] = []
    worst_crosstalk = -150.0

    for slot_idx in range(6):
        ch = channels[slot_idx]
        dc = sum(ch) / max(1, len(ch))
        centered = [x - dc for x in ch]
        mags, _ = _mag_spectrum(centered, n_fft)
        row = [round(bin_energy_db(mags, sample_rate, f), 2) for f in tones]
        matrix_db.append(row)

        best_idx = max(range(6), key=lambda t: row[t])
        best_val = row[best_idx]
        if best_val < -45.0:
            dominant_tone_per_slot.append(-1)
        else:
            dominant_tone_per_slot.append(best_idx)
            for t_idx, val in enumerate(row):
                if t_idx != best_idx:
                    xt = val - best_val
                    if xt > worst_crosstalk:
                        worst_crosstalk = xt

    # Classify mapping.
    if dominant_tone_per_slot == [0, 1, 2, 3, 4, 5]:
        detected = "SMPTE_5_1"
        cea_swap = False
        order_ok = True
    elif dominant_tone_per_slot == [0, 1, 3, 2, 4, 5]:
        detected = "CEA861_SWAPPED"
        cea_swap = True
        order_ok = False
    elif -1 in dominant_tone_per_slot:
        detected = "MISSING_SIGNAL"
        cea_swap = False
        order_ok = False
    else:
        detected = "PERMUTED_OTHER"
        cea_swap = False
        order_ok = False

    labels_observed = [
        CHANNEL_NAMES_6CH[i] if 0 <= i < 6 else "SILENT" for i in dominant_tone_per_slot
    ]
    xtalk_ok = worst_crosstalk < -70.0
    status = STATUS_PASS if (order_ok and xtalk_ok) else STATUS_FAIL

    return {
        "status": status,
        "detected_order": detected,
        "cea861_lfe_fc_swap": cea_swap,
        "slot_mapping": labels_observed,
        "dominant_indices": dominant_tone_per_slot,
        "worst_crosstalk_db": round(worst_crosstalk, 2),
        "matrix_db": matrix_db,
        "tones_hz": tones,
    }


def _run_alsa_loopback_capture(
    play_dev: str,
    cap_dev: str,
    wav_in_path: str,
    wav_out_path: str,
    channels: int,
    sample_rate: int,
    bit_depth: int,
    duration_s: float,
) -> tuple[bool, str, float]:
    """Run synchronized aplay -> arecord loopback and return (ok, msg, elapsed_s)."""
    fmt = "S24_3LE" if bit_depth == 24 else "S16_LE"
    rec_dur = max(1, int(math.ceil(duration_s)))

    play_proc = subprocess.Popen(
        ["aplay", "-q", "-D", play_dev, wav_in_path],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )
    time.sleep(0.35)
    t0 = time.monotonic()
    rec_proc = subprocess.run(
        [
            "arecord",
            "-q",
            "-D",
            cap_dev,
            "-f",
            fmt,
            "-c",
            str(channels),
            "-r",
            str(sample_rate),
            "-d",
            str(rec_dur),
            wav_out_path,
        ],
        capture_output=True,
        text=True,
        timeout=rec_dur + 10.0,
        check=False,
    )
    elapsed = time.monotonic() - t0
    play_proc.wait(timeout=10.0)

    if rec_proc.returncode != 0:
        return False, f"arecord failed ({rec_proc.returncode}): {rec_proc.stderr.strip()}", elapsed
    if play_proc.returncode not in (0, None):
        err = play_proc.stderr.read().strip() if play_proc.stderr else ""
        return False, f"aplay failed ({play_proc.returncode}): {err}", elapsed
    return True, "ok", elapsed


def _run_mode_switch_audio_recovery(
    play_dev: str,
    cap_dev: str,
    display: DisplayDriver,
    work_dir: str,
) -> dict[str, Any]:
    """Keep continuous audio running across video mode switches & DPMS; catch EIO."""
    if not display.supports_automation():
        return make_check("audio_mode_recovery", STATUS_SKIP, "manual HDMI source")

    tones = generate_multitone_pcm(TONES_2CH, sample_rate=48000, duration_s=14.0, bit_depth=16)
    in_wav = os.path.join(work_dir, "recovery_in.wav")
    out_wav = os.path.join(work_dir, "recovery_out.wav")
    with open(in_wav, "wb") as fh:
        fh.write(encode_wav_bytes(tones, 48000, 16))

    play_proc = subprocess.Popen(
        ["aplay", "-q", "-D", play_dev, in_wav],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )
    rec_proc = subprocess.Popen(
        ["arecord", "-q", "-D", cap_dev, "-f", "S16_LE", "-c", "2", "-r", "48000", "-d", "12", out_wav],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )

    transitions = [
        ("mode", (1280, 720, 50.0)),
        ("dpms_off", None),
        ("dpms_on", None),
        ("mode", (1920, 1080, 60.0)),
    ]
    for kind, arg in transitions:
        time.sleep(1.5)
        if kind == "mode" and arg is not None:
            display.set_mode(arg[0], arg[1], arg[2])
        elif kind == "dpms_off":
            display.set_dpms(False)
        elif kind == "dpms_on":
            display.set_dpms(True)

    rec_rc = rec_proc.wait(timeout=15.0)
    rec_err = rec_proc.stderr.read().strip() if rec_proc.stderr else ""
    play_proc.terminate()
    try:
        play_proc.wait(timeout=5.0)
    except subprocess.TimeoutExpired:
        play_proc.kill()

    eio_hit = "input/output error" in rec_err.lower() or rec_rc != 0
    post_ok = False
    if os.path.isfile(out_wav) and not eio_hit:
        with open(out_wav, "rb") as fh:
            sr, bd, chs = decode_wav_bytes(fh.read())
        # Check tail 1.5s recovered clean tone.
        tail_n = min(len(chs[0]), int(sr * 1.5))
        tail_res = analyze_2ch_pcm([c[-tail_n:] for c in chs], sr, bd)
        post_ok = tail_res["status"] == STATUS_PASS

    ok = (not eio_hit) and post_ok
    return make_check(
        "audio_mode_recovery",
        STATUS_PASS if ok else STATUS_FAIL,
        f"arecord_rc={rec_rc} eio={eio_hit} post_tone_ok={post_ok} err={rec_err[:80]}",
        {"arecord_rc": rec_rc, "eio_hit": eio_hit, "post_tone_ok": post_ok},
    )


def run_tier3(
    profile: DutProfile,
    display: DisplayDriver,
    work_dir: str,
    hdmi_alsa: str = "",
    drift_s: float = 15.0,
) -> dict[str, Any]:
    """Execute Tier 3: 2ch/6ch multi-tone FFT, channel-order, recovery, and clock drift."""
    os.makedirs(work_dir, exist_ok=True)
    checks: list[dict[str, Any]] = []
    cap_dev = profile.alsa_capture_dev

    if not hdmi_alsa or not cap_dev:
        reason = "requires --hdmi-alsa and detected MS213x ALSA capture device"
        checks.append(make_check("audio_setup", STATUS_SKIP, reason))
        return {"checks": checks, "pcm_2ch": {}, "pcm_6ch": {}, "drift_ppm": None}

    if not shutil.which("aplay") or not shutil.which("arecord"):
        checks.append(make_check("audio_tools", STATUS_SKIP, "aplay/arecord not in PATH"))
        return {"checks": checks, "pcm_2ch": {}, "pcm_6ch": {}, "drift_ppm": None}

    # 1. 2ch 48k/16b test.
    pcm_2ch_res: dict[str, Any] = {}
    in_2ch = os.path.join(work_dir, "tone_2ch_48k.wav")
    out_2ch = os.path.join(work_dir, "cap_2ch_48k.wav")
    with open(in_2ch, "wb") as fh:
        fh.write(encode_wav_bytes(generate_multitone_pcm(TONES_2CH, 48000, 3.0, bit_depth=16), 48000, 16))
    ok, msg, _ = _run_alsa_loopback_capture(hdmi_alsa, cap_dev, in_2ch, out_2ch, 2, 48000, 16, 2.0)
    if not ok:
        checks.append(make_check("audio_2ch_48k", STATUS_FAIL, msg))
    else:
        with open(out_2ch, "rb") as fh:
            sr, bd, chs = decode_wav_bytes(fh.read())
        pcm_2ch_res = analyze_2ch_pcm(chs, sr, bd)
        checks.append(
            make_check(
                "audio_2ch_48k",
                pcm_2ch_res["status"],
                (
                    f"snr={pcm_2ch_res['min_snr_db']}dB thd={pcm_2ch_res['max_thd_db']}dB "
                    f"xtalk={pcm_2ch_res['crosstalk_db']['worst']}dB ppm={pcm_2ch_res['max_freq_err_ppm']}"
                ),
            )
        )

    # 2. 6ch / 5.1 channel order and crosstalk matrix (when 6ch alt is advertised).
    pcm_6ch_res: dict[str, Any] = {}
    if profile.has_6ch_audio:
        in_6ch = os.path.join(work_dir, "tone_6ch_48k.wav")
        out_6ch = os.path.join(work_dir, "cap_6ch_48k.wav")
        with open(in_6ch, "wb") as fh:
            fh.write(encode_wav_bytes(generate_multitone_pcm(TONES_6CH, 48000, 3.0, bit_depth=16), 48000, 16))
        ok6, msg6, _ = _run_alsa_loopback_capture(hdmi_alsa, cap_dev, in_6ch, out_6ch, 6, 48000, 16, 2.0)
        if not ok6:
            checks.append(make_check("audio_6ch_matrix", STATUS_FAIL, msg6))
        else:
            with open(out_6ch, "rb") as fh:
                sr6, _, chs6 = decode_wav_bytes(fh.read())
            pcm_6ch_res = analyze_6ch_matrix(chs6, sr6)
            checks.append(
                make_check(
                    "audio_6ch_matrix",
                    pcm_6ch_res["status"],
                    (
                        f"order={pcm_6ch_res['detected_order']} "
                        f"mapping={','.join(pcm_6ch_res.get('slot_mapping', []))} "
                        f"xtalk={pcm_6ch_res.get('worst_crosstalk_db')}dB"
                    ),
                )
            )
    else:
        checks.append(make_check("audio_6ch_matrix", STATUS_SKIP, "6ch UAC alt not advertised"))

    # 3. Mode-switch audio recovery.
    rec_check = _run_mode_switch_audio_recovery(hdmi_alsa, cap_dev, display, work_dir)
    checks.append(rec_check)

    # 4. Sample-rate clock drift measurement.
    drift_ppm: float | None = None
    fs_actual: float | None = None
    in_drift = os.path.join(work_dir, "tone_drift.wav")
    out_drift = os.path.join(work_dir, "cap_drift.wav")
    dur = max(3.0, float(drift_s))
    with open(in_drift, "wb") as fh:
        fh.write(encode_wav_bytes(generate_multitone_pcm(TONES_2CH, 48000, dur + 2.0, bit_depth=16), 48000, 16))
    ok_d, msg_d, elapsed_d = _run_alsa_loopback_capture(hdmi_alsa, cap_dev, in_drift, out_drift, 2, 48000, 16, dur)
    if not ok_d:
        checks.append(make_check("audio_clock_drift", STATUS_FAIL, msg_d))
    else:
        with open(out_drift, "rb") as fh:
            sr_d, _, chs_d = decode_wav_bytes(fh.read())
        # Use FFT tone frequency offset (independent of ALSA subprocess startup jitter).
        tone_info = analyze_tone_channel(chs_d[0], sr_d, TONES_2CH[0], n_fft=32768)
        drift_ppm = round(-tone_info["freq_err_ppm"], 2)
        fs_actual = round(sr_d * (1.0 + drift_ppm / 1e6), 2)
        drift_ok = abs(drift_ppm) < 150.0
        checks.append(
            make_check(
                "audio_clock_drift",
                STATUS_PASS if drift_ok else STATUS_FAIL,
                f"fs_actual={fs_actual}Hz drift={drift_ppm:+.2f}ppm (elapsed={elapsed_d:.1f}s)",
                {"fs_actual": fs_actual, "drift_ppm": drift_ppm, "duration_s": dur},
            )
        )

    return {
        "checks": checks,
        "pcm_2ch": pcm_2ch_res,
        "pcm_6ch": pcm_6ch_res,
        "recovery": rec_check,
        "drift_ppm": drift_ppm,
        "fs_actual": fs_actual,
    }
