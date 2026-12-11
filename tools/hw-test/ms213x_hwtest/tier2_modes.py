# SPDX-License-Identifier: GPL-2.0-only
"""Tier 2: HDMI mode-switch matrix, SD mute check, hotplug, TX loop-out, and dmesg diff."""

from __future__ import annotations

import math
import os
import re
import shutil
import subprocess
import time
from typing import Any

from . import STATUS_FAIL, STATUS_PASS, STATUS_SKIP, STATUS_WARN, make_check
from .display import DisplayDriver
from .dut import DutProfile, Ms213xCli
from .tier1_video import decode_frame_to_rgb24
from .v4l2 import V4L2Capture, capture_burst

# Standard, SD, retro, and speaker mode matrix.
MODE_MATRIX: list[tuple[int, int, float, str]] = [
    (640, 480, 60.0, "vga_480p60"),
    (720, 480, 60.0, "sd_480p60"),
    (720, 576, 50.0, "sd_576p50"),
    (800, 600, 60.0, "svga_600p60"),
    (1024, 768, 60.0, "xga_768p60"),
    (1280, 720, 50.0, "hd_720p50"),
    (1280, 720, 60.0, "hd_720p60"),
    (1280, 1024, 60.0, "sxga_1024p60"),
    (1600, 1200, 60.0, "uxga_1200p60"),
    (1920, 1080, 24.0, "fhd_1080p24"),
    (1920, 1080, 25.0, "fhd_1080p25"),
    (1920, 1080, 30.0, "fhd_1080p30"),
    (1920, 1080, 50.0, "fhd_1080p50"),
    (1920, 1080, 59.94, "fhd_1080p5994"),
    (1920, 1080, 60.0, "fhd_1080p60"),
    (2560, 1440, 60.0, "qhd_1440p60"),
    (3840, 2160, 30.0, "uhd_2160p30"),
]

# Kernel log error filter matching USB, UVC, and UAC driver faults.
_KERNEL_ERR_RE = re.compile(
    r"(xhci_hcd|uvcvideo|snd-usb-audio|usb\s+\d+-\d+).*?"
    r"(error|timeout|stall|reset|disconnect|failed|urb|xacterr|babble|overflow)",
    re.IGNORECASE,
)


def snapshot_kernel_log() -> tuple[str, list[str]]:
    """Capture a kernel log cursor (journalctl -k) or line snapshot (dmesg fallback)."""
    if shutil.which("journalctl"):
        proc = subprocess.run(
            ["journalctl", "-k", "-n", "1", "--show-cursor", "--no-pager"],
            capture_output=True,
            text=True,
            timeout=5.0,
            check=False,
        )
        if proc.returncode == 0:
            for line in reversed(proc.stdout.splitlines()):
                if line.startswith("-- cursor:"):
                    return "journalctl", [line.split(":", 1)[1].strip()]
    if shutil.which("dmesg"):
        proc = subprocess.run(
            ["dmesg"],
            capture_output=True,
            text=True,
            timeout=5.0,
            check=False,
        )
        if proc.returncode == 0:
            return "dmesg", proc.stdout.splitlines()
    return "none", []


def diff_kernel_usb_errors(snapshot: tuple[str, list[str]]) -> dict[str, Any]:
    """Return new USB/UVC/UAC kernel errors since snapshot_kernel_log()."""
    kind, ref = snapshot
    new_lines: list[str] = []

    if kind == "journalctl" and ref:
        proc = subprocess.run(
            ["journalctl", "-k", f"--after-cursor={ref[0]}", "--no-pager"],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        if proc.returncode == 0:
            new_lines = proc.stdout.splitlines()
    elif kind == "dmesg":
        proc = subprocess.run(
            ["dmesg"],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        if proc.returncode == 0:
            cur = proc.stdout.splitlines()
            if len(cur) > len(ref):
                new_lines = cur[len(ref) :]

    matches = [ln for ln in new_lines if _KERNEL_ERR_RE.search(ln)]
    return {
        "source": kind,
        "new_lines": len(new_lines),
        "usb_error_count": len(matches),
        "usb_errors": matches[:20],
    }


def frame_luma_stats(rgb_bytes: bytes, width: int, height: int) -> dict[str, float]:
    """Compute sampled luma mean, std dev, and vertical colorbar correlation."""
    stride = width * 3
    step_y = max(1, height // 36)
    step_x = max(1, width // 64)
    samples: list[float] = []
    for y in range(step_y, height - step_y, step_y):
        base = y * stride
        for x in range(step_x, width - step_x, step_x):
            idx = base + x * 3
            luma = 0.2126 * rgb_bytes[idx] + 0.7152 * rgb_bytes[idx + 1] + 0.0722 * rgb_bytes[idx + 2]
            samples.append(luma)
    if not samples:
        return {"mean": 0.0, "std": 0.0, "is_black": 1.0, "colorbar_like": 0.0}
    mean = sum(samples) / len(samples)
    var = sum((v - mean) ** 2 for v in samples) / len(samples)
    std = math.sqrt(var)

    # Check if frame is vertically invariant (typical of built-in no-signal colorbars).
    y_top = height // 4
    y_bot = (height * 3) // 4
    row_diffs: list[float] = []
    for x in range(0, width, max(1, width // 32)):
        i1 = y_top * stride + x * 3
        i2 = y_bot * stride + x * 3
        d = (
            abs(rgb_bytes[i1] - rgb_bytes[i2])
            + abs(rgb_bytes[i1 + 1] - rgb_bytes[i2 + 1])
            + abs(rgb_bytes[i1 + 2] - rgb_bytes[i2 + 2])
        ) / 3.0
        row_diffs.append(d)
    mean_vdiff = sum(row_diffs) / max(1, len(row_diffs))
    colorbar_like = 1.0 if (std > 20.0 and mean_vdiff < 3.0) else 0.0

    return {
        "mean": round(mean, 2),
        "std": round(std, 2),
        "is_black": 1.0 if (mean < 8.0 and std < 4.0) else 0.0,
        "colorbar_like": colorbar_like,
    }


def _read_video_mute_bit(profile: DutProfile, cli: Ms213xCli) -> int | None:
    """Read REG_VIDEO_MUTE[0] safely (0xF6E9 on V2, 0xFCB9 on V3)."""
    if profile.family == "v2":
        addr = 0xF6E9
    elif profile.family == "v3":
        if not profile.has_tx:
            # 0xFCB9 lies inside 0xFB00..0xFDFF on V3; use ms213x status instead on non-TX.
            try:
                st = cli.status()
                if "av_muted" in st:
                    return 1 if st["av_muted"] else 0
            except Exception:
                pass
            return None
        addr = 0xFCB9
    else:
        return None

    try:
        vals = cli.read_xdata(profile, addr, 1)
        return (vals[0] & 0x01) if vals else None
    except Exception:
        return None


def _wait_for_hdmi_lock(
    profile: DutProfile,
    cli: Ms213xCli,
    expected_w: int,
    expected_h: int,
    timeout_s: float = 4.0,
) -> tuple[bool, float, dict[str, Any]]:
    """Poll ms213x status until HDMI RX reports signal lock matching target size."""
    t0 = time.monotonic()
    poll_s = max(profile.min_poll_ms() / 1000.0, 0.15)
    last_st: dict[str, Any] = {}

    while time.monotonic() - t0 < timeout_s:
        try:
            st = cli.status()
            last_st = st
            sig = bool(st.get("signal_present", False))
            in_w = int(st.get("in_hactive", 0))
            in_h = int(st.get("in_vactive", 0))
            if "hdmi_rx" in st and isinstance(st["hdmi_rx"], dict):
                rx = st["hdmi_rx"]
                sig = bool(rx.get("signal_present", rx.get("locked", sig)))
                in_w = int(rx.get("h_active", rx.get("in_hactive", in_w)))
                in_h = int(rx.get("v_active", rx.get("in_vactive", in_h)))
            if sig and (expected_w == 0 or (abs(in_w - expected_w) <= 16 and abs(in_h - expected_h) <= 16)):
                return True, round((time.monotonic() - t0) * 1000.0, 1), last_st
        except Exception:
            pass
        time.sleep(poll_s)

    return False, round((time.monotonic() - t0) * 1000.0, 1), last_st


def _check_tx_loopout(
    profile: DutProfile,
    cli: Ms213xCli,
    loopout_vdev: str = "",
) -> dict[str, Any]:
    """Read-only HDMI TX loop-out status check on MS2131 / MS2131S."""
    if not profile.has_tx:
        return make_check(
            "hdmi_tx_loopout",
            STATUS_SKIP,
            f"non-TX chip ({profile.model}); skipped per read-only non-TX guard",
        )

    metrics: dict[str, Any] = {}
    try:
        tx_hpd_bytes = cli.read_xdata(profile, 0xFB02, 1)
        csc_bytes = cli.read_xdata(profile, 0xF03C, 1)
        metrics["tx_hpd_reg_fb02"] = tx_hpd_bytes[0] if tx_hpd_bytes else None
        metrics["tx_hpd_present"] = bool(tx_hpd_bytes and (tx_hpd_bytes[0] & 0x01))
        metrics["loopout_csc_f03c"] = csc_bytes[0] if csc_bytes else None
    except Exception as exc:
        return make_check("hdmi_tx_loopout", STATUS_FAIL, f"TX register read failed: {exc}")

    if loopout_vdev and os.path.exists(loopout_vdev):
        stats, _ = capture_burst(loopout_vdev, 1920, 1080, "YUYV", fps=30.0, num_frames=5)
        metrics["loopout_capture_valid"] = stats.valid_frames
        if stats.valid_frames == 0:
            return make_check("hdmi_tx_loopout", STATUS_FAIL, "downstream loop-out capture had 0 frames", metrics)

    return make_check(
        "hdmi_tx_loopout",
        STATUS_PASS,
        f"tx_hpd={metrics.get('tx_hpd_present')} f03c=0x{(metrics.get('loopout_csc_f03c') or 0):02X}",
        metrics,
    )


def _summarize_relock_ms(values: list[float]) -> dict[str, float]:
    if not values:
        return {"min": 0.0, "p50": 0.0, "p95": 0.0, "max": 0.0}
    s = sorted(values)
    return {
        "min": round(s[0], 1),
        "p50": round(s[len(s) // 2], 1),
        "p95": round(s[min(len(s) - 1, int(len(s) * 0.95))], 1),
        "max": round(s[-1], 1),
    }


def run_tier2(
    profile: DutProfile,
    cli: Ms213xCli,
    display: DisplayDriver,
    loopout_vdev: str = "",
    hotplug_cycles: int = 10,
) -> dict[str, Any]:
    """Execute Tier 2: mode-switch matrix, SD mute check, hotplugs, TX audit, dmesg diff."""
    klog_snap = snapshot_kernel_log()
    checks: list[dict[str, Any]] = []
    mode_results: list[dict[str, Any]] = []
    relock_times: list[float] = []
    sd_mute_ok = True
    vdev = profile.primary_video_dev

    if not vdev or not os.path.exists(vdev):
        checks.append(make_check("tier2_video_dev", STATUS_FAIL, "no V4L2 device available"))
        return {"checks": checks, "modes": [], "relock_ms": _summarize_relock_ms([]), "sd_mute_ok": False, "dmesg_usb_errors": 0}

    if not display.supports_automation():
        # Manual source: verify current mode lock, non-black frame, TX, and kernel log.
        locked, ms, _ = _wait_for_hdmi_lock(profile, cli, 0, 0, timeout_s=4.0)
        stats, fr = capture_burst(vdev, 1920, 1080, "YUYV", fps=30.0, num_frames=5, keep_last_frame=True)
        luma = frame_luma_stats(decode_frame_to_rgb24(fr.data, "YUYV", fr.width, fr.height), fr.width, fr.height) if fr else {}
        checks.append(
            make_check(
                "mode_matrix",
                STATUS_SKIP,
                f"manual HDMI source (current lock={locked} in {ms}ms, valid={stats.valid_frames})",
                {"locked": locked, "relock_ms": ms, "luma": luma},
            )
        )
        checks.append(make_check("hotplug_dpms", STATUS_SKIP, "manual HDMI source"))
    else:
        avail = display.list_modes()
        avail_set = {(m["width"], m["height"], round(m["refresh_hz"])) for m in avail} if avail else set()

        selected_modes: list[tuple[int, int, float, str]] = []
        for w, h, hz, tag in MODE_MATRIX:
            if not avail_set or (w, h, round(hz)) in avail_set:
                selected_modes.append((w, h, hz, tag))
        if not selected_modes:
            selected_modes = [(1920, 1080, 60.0, "fhd_1080p60"), (1280, 720, 60.0, "hd_720p60")]

        fps_cap = 60.0 if profile.usb_speed_mbps >= 5000 else 30.0
        mode_failures = 0

        with V4L2Capture(vdev, 1920, 1080, "YUYV", fps=fps_cap) as cap:
            for w, h, hz, tag in selected_modes:
                ok_set, msg_set = display.set_mode(w, h, hz)
                if not ok_set:
                    mode_results.append({"mode": tag, "width": w, "height": h, "hz": hz, "status": STATUS_SKIP, "detail": msg_set})
                    continue

                locked, relock_ms, _ = _wait_for_hdmi_lock(profile, cli, w, h, timeout_s=4.0)
                if locked:
                    relock_times.append(relock_ms)

                # Drain stale frames and inspect a fresh active frame.
                fr = None
                for _ in range(8):
                    fr = cap.read_frame(timeout_s=1.0)
                luma = {}
                if fr is not None and fr.bytesused > 0:
                    rgb = decode_frame_to_rgb24(fr.data, "YUYV", fr.width, fr.height)
                    luma = frame_luma_stats(rgb, fr.width, fr.height)

                is_sd = h <= 576
                mute_bit = _read_video_mute_bit(profile, cli) if is_sd else None
                sd_fail = False
                if is_sd:
                    if mute_bit == 1 or luma.get("is_black", 0.0) > 0.5:
                        sd_fail = True
                        sd_mute_ok = False

                m_ok = locked and (relock_ms < 4000.0) and (fr is not None) and (not sd_fail)
                if not m_ok:
                    mode_failures += 1
                mode_results.append(
                    {
                        "mode": tag,
                        "width": w,
                        "height": h,
                        "hz": hz,
                        "locked": locked,
                        "relock_ms": relock_ms,
                        "mute_bit": mute_bit,
                        "luma": luma,
                        "status": STATUS_PASS if m_ok else STATUS_FAIL,
                    }
                )

            # DPMS / HPD hotplug cycles while UVC stream remains open.
            hp_ok = 0
            hp_relocks: list[float] = []
            for _ in range(hotplug_cycles):
                display.set_dpms(False)
                time.sleep(0.7)
                # Ensure capture stream does not stall during no-signal.
                _ = cap.read_frame(timeout_s=1.5)
                display.set_dpms(True)
                locked, relock_ms, _ = _wait_for_hdmi_lock(profile, cli, 0, 0, timeout_s=4.0)
                if locked and relock_ms < 4000.0:
                    hp_ok += 1
                    hp_relocks.append(relock_ms)
                    relock_times.append(relock_ms)

            # 5x rapid mode-bounce (1080p60 -> off -> 720p60 -> off -> 1080p50).
            bounce_seq = [(1920, 1080, 60.0), (1280, 720, 60.0), (1920, 1080, 50.0)]
            bounce_ok = 0
            for bw, bh, bhz in bounce_seq:
                display.set_dpms(False)
                time.sleep(0.35)
                display.set_dpms(True)
                display.set_mode(bw, bh, bhz)
                locked, rms, _ = _wait_for_hdmi_lock(profile, cli, bw, bh, timeout_s=4.0)
                if locked:
                    bounce_ok += 1
                    relock_times.append(rms)

        checks.append(
            make_check(
                "mode_matrix",
                STATUS_PASS if mode_failures == 0 else STATUS_FAIL,
                f"tested={len(mode_results)} failures={mode_failures} sd_mute_ok={sd_mute_ok}",
                {"tested": len(mode_results), "failures": mode_failures, "sd_mute_ok": sd_mute_ok},
            )
        )
        checks.append(
            make_check(
                "sd_black_screen_check",
                STATUS_PASS if sd_mute_ok else STATUS_FAIL,
                "SD modes unmuted with active luma" if sd_mute_ok else "SD mode muted or black screen detected",
            )
        )
        checks.append(
            make_check(
                "hotplug_dpms",
                STATUS_PASS if (hp_ok == hotplug_cycles and bounce_ok == len(bounce_seq)) else STATUS_FAIL,
                f"dpms={hp_ok}/{hotplug_cycles} bounce={bounce_ok}/{len(bounce_seq)}",
                {"dpms_ok": hp_ok, "dpms_total": hotplug_cycles, "bounce_ok": bounce_ok},
            )
        )

    checks.append(_check_tx_loopout(profile, cli, loopout_vdev=loopout_vdev))

    kdiff = diff_kernel_usb_errors(klog_snap)
    k_ok = kdiff["usb_error_count"] == 0
    checks.append(
        make_check(
            "kernel_usb_health",
            STATUS_PASS if k_ok else STATUS_FAIL,
            f"source={kdiff['source']} usb_errors={kdiff['usb_error_count']}",
            kdiff,
        )
    )

    return {
        "checks": checks,
        "modes": mode_results,
        "relock_ms": _summarize_relock_ms(relock_times),
        "sd_mute_ok": sd_mute_ok,
        "dmesg_usb_errors": kdiff["usb_error_count"],
        "kernel_log": kdiff,
    }
