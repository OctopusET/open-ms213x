# SPDX-License-Identifier: GPL-2.0-only
"""Tier 4: Configurable long-run soak orchestrator with atomic status.json and events.jsonl."""

from __future__ import annotations

from datetime import datetime, timezone
import json
import os
import shutil
import subprocess
import threading
import time
from typing import Any

from . import STATUS_FAIL, STATUS_PASS, make_check
from .display import DisplayDriver
from .dut import DutProfile, Ms213xCli
from .tier2_modes import diff_kernel_usb_errors, snapshot_kernel_log
from .v4l2 import V4L2Capture, V4L2_BUF_FLAG_ERROR


def atomic_write_json(path: str, payload: dict[str, Any]) -> None:
    """Atomically write JSON by writing to a sibling temp file and calling os.replace."""
    parent = os.path.dirname(os.path.abspath(path))
    if parent:
        os.makedirs(parent, exist_ok=True)
    tmp_path = f"{path}.tmp.{os.getpid()}"
    with open(tmp_path, "w", encoding="utf-8") as fh:
        json.dump(payload, fh, indent=2)
        fh.write("\n")
        fh.flush()
        os.fsync(fh.fileno())
    os.replace(tmp_path, path)


def append_event_jsonl(path: str, event: dict[str, Any]) -> None:
    """Append a single UTC-timestamped event line to events.jsonl."""
    parent = os.path.dirname(os.path.abspath(path))
    if parent:
        os.makedirs(parent, exist_ok=True)
    rec = {"ts_utc": datetime.now(timezone.utc).isoformat(), **event}
    with open(path, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(rec) + "\n")


def run_tier4_soak(
    profile: DutProfile,
    cli: Ms213xCli,
    display: DisplayDriver,
    work_dir: str,
    duration_s: float = 3600.0,
    switch_interval_s: float = 45.0,
) -> dict[str, Any]:
    """Run continuous soak with concurrent UVC, UAC, HID telemetry, and mode cycling."""
    os.makedirs(work_dir, exist_ok=True)
    status_path = os.path.join(work_dir, "status.json")
    events_path = os.path.join(work_dir, "events.jsonl")

    klog_snap = snapshot_kernel_log()
    vdev = profile.primary_video_dev
    cap_dev = profile.alsa_capture_dev
    fps_cap = 60.0 if profile.usb_speed_mbps >= 5000 else 30.0

    state: dict[str, Any] = {
        "started_utc": datetime.now(timezone.utc).isoformat(),
        "duration_target_s": duration_s,
        "elapsed_s": 0.0,
        "frames": 0,
        "zero_byte_frames": 0,
        "error_flag_frames": 0,
        "video_proc_restarts": 0,
        "audio_io_errors": 0,
        "switches": 0,
        "switches_timeout": 0,
        "hid_polls_ok": 0,
        "hid_errors": 0,
        "vsync_regressions": 0,
        "kernel_usb_errors": 0,
        "running": True,
    }
    lock = threading.Lock()
    stop_ev = threading.Event()
    t_start = time.monotonic()

    append_event_jsonl(events_path, {"type": "soak_start", "duration_s": duration_s, "port": profile.port})

    # Video soak worker thread.
    def video_worker() -> None:
        while not stop_ev.is_set():
            try:
                with V4L2Capture(vdev, 1920, 1080, "YUYV", fps=fps_cap) as cap:
                    while not stop_ev.is_set():
                        fr = cap.read_frame(timeout_s=2.0)
                        if fr is None:
                            continue
                        with lock:
                            state["frames"] += 1
                            if fr.bytesused == 0:
                                state["zero_byte_frames"] += 1
                            if fr.flags & V4L2_BUF_FLAG_ERROR:
                                state["error_flag_frames"] += 1
            except Exception as exc:
                if stop_ev.is_set():
                    break
                with lock:
                    state["video_proc_restarts"] += 1
                append_event_jsonl(events_path, {"type": "video_restart", "error": str(exc)})
                time.sleep(1.0)

    # Audio capture soak worker thread (discards audio into /dev/null while monitoring EIO).
    def audio_worker() -> None:
        if not cap_dev or not shutil.which("arecord"):
            return
        while not stop_ev.is_set():
            proc = subprocess.Popen(
                ["arecord", "-q", "-D", cap_dev, "-f", "S16_LE", "-c", "2", "-r", "48000", "/dev/null"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
            )
            while not stop_ev.is_set() and proc.poll() is None:
                time.sleep(0.5)
            if stop_ev.is_set():
                proc.terminate()
                try:
                    proc.wait(timeout=3.0)
                except subprocess.TimeoutExpired:
                    proc.kill()
                break
            err = proc.stderr.read().strip() if proc.stderr else ""
            with lock:
                state["audio_io_errors"] += 1
            append_event_jsonl(events_path, {"type": "audio_error", "rc": proc.returncode, "stderr": err[:120]})
            time.sleep(1.0)

    # HID telemetry watch worker thread.
    def hid_worker() -> None:
        last_vsync: int | None = None
        proc = cli.status_watch_process(profile, profile.min_poll_ms())
        try:
            assert proc.stdout is not None
            while not stop_ev.is_set():
                line = proc.stdout.readline()
                if not line:
                    with lock:
                        state["hid_errors"] += 1
                    break
                try:
                    obj = json.loads(line)
                except json.JSONDecodeError:
                    with lock:
                        state["hid_errors"] += 1
                    continue
                with lock:
                    state["hid_polls_ok"] += 1
                    vc = obj.get("vsync_cnt")
                    if isinstance(vc, int):
                        if last_vsync is not None and vc < last_vsync:
                            state["vsync_regressions"] += 1
                            append_event_jsonl(
                                events_path,
                                {"type": "vsync_regression", "prev": last_vsync, "cur": vc},
                            )
                        last_vsync = vc
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=3.0)
            except subprocess.TimeoutExpired:
                proc.kill()

    threads: list[threading.Thread] = []
    if vdev and os.path.exists(vdev):
        threads.append(threading.Thread(target=video_worker, daemon=True))
    threads.append(threading.Thread(target=audio_worker, daemon=True))
    threads.append(threading.Thread(target=hid_worker, daemon=True))
    for th in threads:
        th.start()

    soak_modes = [
        (1920, 1080, 60.0),
        (1280, 720, 60.0),
        (1920, 1080, 30.0),
        (720, 576, 50.0),
    ]
    mode_idx = 0
    next_switch = time.monotonic() + switch_interval_s

    try:
        while time.monotonic() - t_start < duration_s:
            now = time.monotonic()
            if display.supports_automation() and now >= next_switch:
                w, h, hz = soak_modes[mode_idx % len(soak_modes)]
                mode_idx += 1
                ok_m, msg_m = display.set_mode(w, h, hz)
                with lock:
                    state["switches"] += 1
                    if not ok_m:
                        state["switches_timeout"] += 1
                append_event_jsonl(
                    events_path,
                    {"type": "mode_switch", "mode": f"{w}x{h}@{hz}", "ok": ok_m, "detail": msg_m},
                )
                next_switch = now + switch_interval_s

            kdiff = diff_kernel_usb_errors(klog_snap)
            with lock:
                state["elapsed_s"] = round(time.monotonic() - t_start, 1)
                state["kernel_usb_errors"] = kdiff["usb_error_count"]
                snap = dict(state)
            atomic_write_json(status_path, snap)
            time.sleep(min(2.0, max(0.1, duration_s - (time.monotonic() - t_start))))
    finally:
        stop_ev.set()
        for th in threads:
            th.join(timeout=4.0)

    kdiff = diff_kernel_usb_errors(klog_snap)
    with lock:
        state["elapsed_s"] = round(time.monotonic() - t_start, 1)
        state["kernel_usb_errors"] = kdiff["usb_error_count"]
        state["running"] = False
        final_state = dict(state)
    atomic_write_json(status_path, final_state)
    append_event_jsonl(events_path, {"type": "soak_end", "summary": final_state})

    ok = (
        final_state["vsync_regressions"] == 0
        and final_state["switches_timeout"] == 0
        and final_state["video_proc_restarts"] == 0
        and final_state["audio_io_errors"] == 0
        and final_state["kernel_usb_errors"] == 0
        and final_state["zero_byte_frames"] == 0
        and final_state["error_flag_frames"] == 0
    )
    check = make_check(
        "soak_stability",
        STATUS_PASS if ok else STATUS_FAIL,
        (
            f"dur={final_state['elapsed_s']}s frames={final_state['frames']} "
            f"switches={final_state['switches']} restarts={final_state['video_proc_restarts']} "
            f"audio_eio={final_state['audio_io_errors']} kerr={final_state['kernel_usb_errors']}"
        ),
        final_state,
    )
    return {
        "checks": [check],
        "duration_s": final_state["elapsed_s"],
        "frames": final_state["frames"],
        "switches": final_state["switches"],
        "switches_timeout": final_state["switches_timeout"],
        "video_proc_restarts": final_state["video_proc_restarts"],
        "audio_io_errors": final_state["audio_io_errors"],
        "vsync_regressions": final_state["vsync_regressions"],
        "kernel_usb_errors": final_state["kernel_usb_errors"],
        "status_file": status_path,
        "events_file": events_path,
    }
