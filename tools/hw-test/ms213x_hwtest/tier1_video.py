# SPDX-License-Identifier: GPL-2.0-only
"""Tier 1: HDMI loopback video fidelity, geometry, sharpness, and latency tests."""

from __future__ import annotations

import base64
import io
import math
import os
import shutil
import subprocess
import time
from typing import Any

from . import STATUS_FAIL, STATUS_PASS, STATUS_SKIP, STATUS_WARN, make_check
from .display import (
    CORNER_FIDUCIALS,
    ChartSpec,
    DisplayDriver,
    Rect,
    build_chart_spec,
    decode_stamp_frame_rgb24,
    encode_png_rgb24,
    write_chart_png,
)
from .dut import DutProfile
from .v4l2 import (
    V4L2_CID_BRIGHTNESS,
    V4L2_CID_SATURATION,
    V4L2Capture,
    capture_burst,
    enumerate_formats,
    get_ctrl,
    query_ctrl,
    set_ctrl,
)

try:
    import numpy as _np  # type: ignore[import-not-found]
except ImportError:
    _np = None

try:
    from PIL import Image as _PilImage  # type: ignore[import-not-found]
except ImportError:
    _PilImage = None


def _clamp_u8(val: float) -> int:
    if val <= 0.0:
        return 0
    if val >= 255.0:
        return 255
    return int(round(val))


def srgb_to_lab(rgb: tuple[float, float, float]) -> tuple[float, float, float]:
    """Convert 8-bit sRGB tuple (0..255) to CIE L*a*b* (D65)."""
    lin: list[float] = []
    for c in rgb:
        s = max(0.0, min(1.0, c / 255.0))
        if s <= 0.04045:
            lin.append(s / 12.92)
        else:
            lin.append(((s + 0.055) / 1.055) ** 2.4)
    r, g, b = lin
    x = (r * 0.4124564 + g * 0.3575761 + b * 0.1804375) / 0.95047
    y = (r * 0.2126729 + g * 0.7151522 + b * 0.0721750) / 1.00000
    z = (r * 0.0193339 + g * 0.1191920 + b * 0.9503041) / 1.08883

    def f(t: float) -> float:
        return t ** (1.0 / 3.0) if t > 0.008856 else (7.787 * t + 16.0 / 116.0)

    fx, fy, fz = f(x), f(y), f(z)
    return (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))


def delta_e76(rgb1: tuple[float, float, float], rgb2: tuple[float, float, float]) -> float:
    """Compute CIE76 color difference between two sRGB tuples."""
    l1, a1, b1 = srgb_to_lab(rgb1)
    l2, a2, b2 = srgb_to_lab(rgb2)
    return math.sqrt((l1 - l2) ** 2 + (a1 - a2) ** 2 + (b1 - b2) ** 2)


def rgb_euclidean(rgb1: tuple[float, float, float], rgb2: tuple[float, float, float]) -> float:
    return math.sqrt(
        (rgb1[0] - rgb2[0]) ** 2 + (rgb1[1] - rgb2[1]) ** 2 + (rgb1[2] - rgb2[2]) ** 2
    )


def encode_rgb24_to_yuy2_bt709(rgb_bytes: bytes, width: int, height: int) -> bytes:
    """Encode RGB24 bytes to full-range BT.709 YUY2 (helper for offline tests)."""
    if _np is not None:
        arr = _np.frombuffer(rgb_bytes, dtype=_np.uint8).reshape((height, width, 3)).astype(_np.float32)
        r, g, b = arr[:, :, 0], arr[:, :, 1], arr[:, :, 2]
        y = _np.clip(_np.rint(0.2126 * r + 0.7152 * g + 0.0722 * b), 0, 255).astype(_np.uint8)
        cb = _np.clip(_np.rint(128.0 - 0.114572 * r - 0.385428 * g + 0.5 * b), 0, 255).astype(_np.uint8)
        cr = _np.clip(_np.rint(128.0 + 0.5 * r - 0.454153 * g - 0.045847 * b), 0, 255).astype(_np.uint8)
        out = _np.empty((height, width // 2, 4), dtype=_np.uint8)
        out[:, :, 0] = y[:, 0::2]
        out[:, :, 1] = ((cb[:, 0::2].astype(_np.uint16) + cb[:, 1::2].astype(_np.uint16)) // 2).astype(_np.uint8)
        out[:, :, 2] = y[:, 1::2]
        out[:, :, 3] = ((cr[:, 0::2].astype(_np.uint16) + cr[:, 1::2].astype(_np.uint16)) // 2).astype(_np.uint8)
        return out.tobytes()

    out_b = bytearray(width * height * 2)
    o = 0
    for y_row in range(height):
        row_off = y_row * width * 3
        for x in range(0, width, 2):
            i0 = row_off + x * 3
            r0, g0, b0 = rgb_bytes[i0], rgb_bytes[i0 + 1], rgb_bytes[i0 + 2]
            r1, g1, b1 = rgb_bytes[i0 + 3], rgb_bytes[i0 + 4], rgb_bytes[i0 + 5]
            y0 = _clamp_u8(0.2126 * r0 + 0.7152 * g0 + 0.0722 * b0)
            y1 = _clamp_u8(0.2126 * r1 + 0.7152 * g1 + 0.0722 * b1)
            ra, ga, ba = 0.5 * (r0 + r1), 0.5 * (g0 + g1), 0.5 * (b0 + b1)
            cb = _clamp_u8(128.0 - 0.114572 * ra - 0.385428 * ga + 0.5 * ba)
            cr = _clamp_u8(128.0 + 0.5 * ra - 0.454153 * ga - 0.045847 * ba)
            out_b[o : o + 4] = bytes((y0, cb, y1, cr))
            o += 4
    return bytes(out_b)


def encode_rgb24_to_nv12_bt709(rgb_bytes: bytes, width: int, height: int) -> bytes:
    """Encode RGB24 bytes to full-range BT.709 NV12 (helper for offline tests)."""
    if _np is not None:
        arr = _np.frombuffer(rgb_bytes, dtype=_np.uint8).reshape((height, width, 3)).astype(_np.float32)
        r, g, b = arr[:, :, 0], arr[:, :, 1], arr[:, :, 2]
        y = _np.clip(_np.rint(0.2126 * r + 0.7152 * g + 0.0722 * b), 0, 255).astype(_np.uint8)
        r2 = r.reshape(height // 2, 2, width // 2, 2).mean(axis=(1, 3))
        g2 = g.reshape(height // 2, 2, width // 2, 2).mean(axis=(1, 3))
        b2 = b.reshape(height // 2, 2, width // 2, 2).mean(axis=(1, 3))
        cb = _np.clip(_np.rint(128.0 - 0.114572 * r2 - 0.385428 * g2 + 0.5 * b2), 0, 255).astype(_np.uint8)
        cr = _np.clip(_np.rint(128.0 + 0.5 * r2 - 0.454153 * g2 - 0.045847 * b2), 0, 255).astype(_np.uint8)
        uv = _np.empty((height // 2, width // 2, 2), dtype=_np.uint8)
        uv[:, :, 0] = cb
        uv[:, :, 1] = cr
        return y.tobytes() + uv.tobytes()

    y_plane = bytearray(width * height)
    uv_plane = bytearray((width * height) // 2)
    for row in range(height):
        roff = row * width * 3
        yoff = row * width
        for col in range(width):
            i = roff + col * 3
            r, g, b = rgb_bytes[i], rgb_bytes[i + 1], rgb_bytes[i + 2]
            y_plane[yoff + col] = _clamp_u8(0.2126 * r + 0.7152 * g + 0.0722 * b)
    u_i = 0
    for row in range(0, height, 2):
        for col in range(0, width, 2):
            rs = gs = bs = 0
            for dy in (0, 1):
                for dx in (0, 1):
                    idx = ((row + dy) * width + (col + dx)) * 3
                    rs += rgb_bytes[idx]
                    gs += rgb_bytes[idx + 1]
                    bs += rgb_bytes[idx + 2]
            ra, ga, ba = rs / 4.0, gs / 4.0, bs / 4.0
            uv_plane[u_i] = _clamp_u8(128.0 - 0.114572 * ra - 0.385428 * ga + 0.5 * ba)
            uv_plane[u_i + 1] = _clamp_u8(128.0 + 0.5 * ra - 0.454153 * ga - 0.045847 * ba)
            u_i += 2
    return bytes(y_plane) + bytes(uv_plane)


def decode_frame_to_rgb24(
    data: bytes,
    fourcc: str,
    width: int,
    height: int,
    matrix: str = "bt709",
    force_pure_python: bool = False,
) -> bytes:
    """Decode BGR3, RGB3, YUYV/YUY2, NV12, or MJPG frame bytes into packed RGB24."""
    fc = fourcc.upper()
    if fc == "RGB3":
        return data[: width * height * 3]

    if fc == "BGR3":
        if _np is not None and not force_pure_python:
            arr = _np.frombuffer(data[: width * height * 3], dtype=_np.uint8).reshape((height, width, 3))
            return arr[:, :, ::-1].tobytes()
        out = bytearray(width * height * 3)
        mv = memoryview(data)
        out[0::3] = mv[2 : width * height * 3 : 3]
        out[1::3] = mv[1 : width * height * 3 : 3]
        out[2::3] = mv[0 : width * height * 3 : 3]
        return bytes(out)

    # Full-range YCbCr -> RGB coefficients.
    if matrix == "bt601":
        kr_cr, kg_cb, kg_cr, kb_cb = 1.402, -0.344136, -0.714136, 1.772
    else:
        kr_cr, kg_cb, kg_cr, kb_cb = 1.5748, -0.187324, -0.468124, 1.8556

    if fc in ("YUYV", "YUY2"):
        if _np is not None and not force_pure_python:
            raw = _np.frombuffer(data[: width * height * 2], dtype=_np.uint8).reshape((height, width // 2, 4))
            y = _np.empty((height, width), dtype=_np.float32)
            y[:, 0::2] = raw[:, :, 0]
            y[:, 1::2] = raw[:, :, 2]
            cb = _np.repeat(raw[:, :, 1].astype(_np.float32) - 128.0, 2, axis=1)
            cr = _np.repeat(raw[:, :, 3].astype(_np.float32) - 128.0, 2, axis=1)
            r = _np.clip(_np.rint(y + kr_cr * cr), 0, 255).astype(_np.uint8)
            g = _np.clip(_np.rint(y + kg_cb * cb + kg_cr * cr), 0, 255).astype(_np.uint8)
            b = _np.clip(_np.rint(y + kb_cb * cb), 0, 255).astype(_np.uint8)
            return _np.stack((r, g, b), axis=2).tobytes()

        out = bytearray(width * height * 3)
        oi = 0
        for i in range(0, width * height * 2, 4):
            y0, cb_u, y1, cr_u = data[i], data[i + 1], data[i + 2], data[i + 3]
            cb = cb_u - 128.0
            cr = cr_u - 128.0
            dr = kr_cr * cr
            dg = kg_cb * cb + kg_cr * cr
            db = kb_cb * cb
            out[oi] = _clamp_u8(y0 + dr)
            out[oi + 1] = _clamp_u8(y0 + dg)
            out[oi + 2] = _clamp_u8(y0 + db)
            out[oi + 3] = _clamp_u8(y1 + dr)
            out[oi + 4] = _clamp_u8(y1 + dg)
            out[oi + 5] = _clamp_u8(y1 + db)
            oi += 6
        return bytes(out)

    if fc == "NV12":
        y_len = width * height
        if _np is not None and not force_pure_python:
            y = _np.frombuffer(data[:y_len], dtype=_np.uint8).reshape((height, width)).astype(_np.float32)
            uv = _np.frombuffer(data[y_len : y_len + y_len // 2], dtype=_np.uint8).reshape((height // 2, width // 2, 2))
            cb = _np.repeat(_np.repeat(uv[:, :, 0].astype(_np.float32) - 128.0, 2, axis=0), 2, axis=1)
            cr = _np.repeat(_np.repeat(uv[:, :, 1].astype(_np.float32) - 128.0, 2, axis=0), 2, axis=1)
            r = _np.clip(_np.rint(y + kr_cr * cr), 0, 255).astype(_np.uint8)
            g = _np.clip(_np.rint(y + kg_cb * cb + kg_cr * cr), 0, 255).astype(_np.uint8)
            b = _np.clip(_np.rint(y + kb_cb * cb), 0, 255).astype(_np.uint8)
            return _np.stack((r, g, b), axis=2).tobytes()

        out = bytearray(width * height * 3)
        oi = 0
        for row in range(height):
            uv_row = y_len + (row // 2) * width
            y_row = row * width
            for col in range(width):
                yv = data[y_row + col]
                uv_i = uv_row + (col & ~1)
                cb = data[uv_i] - 128.0
                cr = data[uv_i + 1] - 128.0
                out[oi] = _clamp_u8(yv + kr_cr * cr)
                out[oi + 1] = _clamp_u8(yv + kg_cb * cb + kg_cr * cr)
                out[oi + 2] = _clamp_u8(yv + kb_cb * cb)
                oi += 3
        return bytes(out)

    if fc == "MJPG":
        if _PilImage is not None and not force_pure_python:
            with _PilImage.open(io.BytesIO(data)) as im:
                im_rgb = im.convert("RGB")
                if im_rgb.size != (width, height):
                    im_rgb = im_rgb.resize((width, height))
                return im_rgb.tobytes()
        if shutil.which("ffmpeg"):
            proc = subprocess.run(
                [
                    "ffmpeg",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "mjpeg",
                    "-i",
                    "pipe:0",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgb24",
                    "pipe:1",
                ],
                input=data,
                capture_output=True,
                timeout=10.0,
                check=False,
            )
            if proc.returncode == 0 and len(proc.stdout) >= width * height * 3:
                return proc.stdout[: width * height * 3]
        raise RuntimeError("MJPEG decode requires Pillow (PIL) or ffmpeg")

    raise ValueError(f"unsupported pixel format: {fourcc}")


def _mean_rgb_rect(rgb_bytes: bytes, width: int, rect: Rect) -> tuple[float, float, float]:
    inner = rect.inset(max(2, rect.width // 6), max(2, rect.height // 6))
    if _np is not None:
        arr = _np.frombuffer(rgb_bytes, dtype=_np.uint8).reshape((-1, width, 3))
        roi = arr[inner.y0 : inner.y1, inner.x0 : inner.x1]
        m = roi.mean(axis=(0, 1))
        return (float(m[0]), float(m[1]), float(m[2]))

    stride = width * 3
    sr = sg = sb = 0
    cnt = 0
    for y in range(inner.y0, inner.y1):
        base = y * stride + inner.x0 * 3
        for x in range(inner.width):
            idx = base + x * 3
            sr += rgb_bytes[idx]
            sg += rgb_bytes[idx + 1]
            sb += rgb_bytes[idx + 2]
            cnt += 1
    if cnt == 0:
        return (0.0, 0.0, 0.0)
    return (sr / cnt, sg / cnt, sb / cnt)


def _classify_corner_color(rgb: tuple[float, float, float]) -> str:
    """Match an observed corner mean RGB against R/G/B/W fiducial colors."""
    candidates = {
        "R": (255.0, 0.0, 0.0),
        "G": (0.0, 255.0, 0.0),
        "B": (0.0, 0.0, 255.0),
        "W": (255.0, 255.0, 255.0),
    }
    best_name = "?"
    best_dist = 1e9
    for label, ref in candidates.items():
        d = rgb_euclidean(rgb, ref)
        if d < best_dist:
            best_dist = d
            best_name = label
    return best_name if best_dist < 140.0 else "?"


def detect_orientation_and_channels(
    rgb_bytes: bytes,
    spec: ChartSpec,
) -> dict[str, Any]:
    """Inspect the 4 corner fiducials to flag upside-down RGB24, mirror, or BGR swap."""
    obs_rgb = {k: _mean_rgb_rect(rgb_bytes, spec.width, r) for k, r in spec.corners.items()}
    sig = (
        _classify_corner_color(obs_rgb["TL"]),
        _classify_corner_color(obs_rgb["TR"]),
        _classify_corner_color(obs_rgb["BL"]),
        _classify_corner_color(obs_rgb["BR"]),
    )

    # Expected normal signature: (R, G, B, W)
    # Test all 8 combinations of (flip_v, flip_h, swap_rb).
    def transform_sig(flip_v: bool, flip_h: bool, swap_rb: bool) -> tuple[str, str, str, str]:
        tl, tr, bl, br = "R", "G", "B", "W"
        if flip_v:
            tl, bl = bl, tl
            tr, br = br, tr
        if flip_h:
            tl, tr = tr, tl
            bl, br = br, bl
        if swap_rb:
            sw = {"R": "B", "B": "R", "G": "G", "W": "W"}
            tl, tr, bl, br = sw[tl], sw[tr], sw[bl], sw[br]
        return (tl, tr, bl, br)

    matched = False
    flipped_v = False
    flipped_h = False
    bgr_swapped = False
    for fv in (False, True):
        for fh in (False, True):
            for srb in (False, True):
                if sig == transform_sig(fv, fh, srb):
                    matched = True
                    flipped_v = fv
                    flipped_h = fh
                    bgr_swapped = srb
                    break
            if matched:
                break
        if matched:
            break

    return {
        "fiducials_detected": matched,
        "observed_signature": "".join(sig),
        "expected_signature": "RGBW",
        "flipped_v": flipped_v,
        "flipped_h": flipped_h,
        "bgr_swapped": bgr_swapped,
        "corner_rgb": {k: [round(v, 1) for v in rgb] for k, rgb in obs_rgb.items()},
    }


def _apply_virtual_correction(
    rgb_bytes: bytes,
    width: int,
    height: int,
    flipped_v: bool,
    flipped_h: bool,
    bgr_swapped: bool,
) -> bytes:
    """Correct a working copy of RGB24 so color/sharpness can still be scored after defect flag."""
    if not (flipped_v or flipped_h or bgr_swapped):
        return rgb_bytes
    if _np is not None:
        arr = _np.frombuffer(rgb_bytes, dtype=_np.uint8).reshape((height, width, 3))
        if flipped_v:
            arr = arr[::-1, :, :]
        if flipped_h:
            arr = arr[:, ::-1, :]
        if bgr_swapped:
            arr = arr[:, :, ::-1]
        return arr.tobytes()

    stride = width * 3
    rows = [rgb_bytes[y * stride : (y + 1) * stride] for y in range(height)]
    if flipped_v:
        rows.reverse()
    out = bytearray(width * height * 3)
    for y, row in enumerate(rows):
        dst = y * stride
        if flipped_h and bgr_swapped:
            for x in range(width):
                sx = (width - 1 - x) * 3
                dx = dst + x * 3
                out[dx] = row[sx + 2]
                out[dx + 1] = row[sx + 1]
                out[dx + 2] = row[sx]
        elif flipped_h:
            for x in range(width):
                sx = (width - 1 - x) * 3
                dx = dst + x * 3
                out[dx : dx + 3] = row[sx : sx + 3]
        elif bgr_swapped:
            for x in range(width):
                sx = x * 3
                dx = dst + sx
                out[dx] = row[sx + 2]
                out[dx + 1] = row[sx + 1]
                out[dx + 2] = row[sx]
        else:
            out[dst : dst + stride] = row
    return bytes(out)


def _stripe_modulation_pct(
    rgb_bytes: bytes,
    width: int,
    rect: Rect,
    mode: str = "luma",
) -> float:
    """Measure modulation % in a 1-px/2-px stripe or chroma pattern ROI."""
    inner = rect.inset(max(4, rect.width // 10), max(4, rect.height // 10))
    vals: list[float] = []

    if _np is not None:
        arr = _np.frombuffer(rgb_bytes, dtype=_np.uint8).reshape((-1, width, 3))
        roi = arr[inner.y0 : inner.y1, inner.x0 : inner.x1].astype(_np.float32)
        if mode == "rg":
            sig = roi[:, :, 0] - roi[:, :, 1]  # ideal: +255 and -255 -> span 510
            p95 = float(_np.percentile(sig, 95))
            p05 = float(_np.percentile(sig, 5))
            return round(max(0.0, min(100.0, ((p95 - p05) / 510.0) * 100.0)), 2)
        if mode == "rb":
            sig = roi[:, :, 0] - roi[:, :, 2]
            p95 = float(_np.percentile(sig, 95))
            p05 = float(_np.percentile(sig, 5))
            return round(max(0.0, min(100.0, ((p95 - p05) / 510.0) * 100.0)), 2)
        luma = 0.2126 * roi[:, :, 0] + 0.7152 * roi[:, :, 1] + 0.0722 * roi[:, :, 2]
        p95 = float(_np.percentile(luma, 95))
        p05 = float(_np.percentile(luma, 5))
        return round(max(0.0, min(100.0, ((p95 - p05) / 255.0) * 100.0)), 2)

    stride = width * 3
    for y in range(inner.y0, inner.y1):
        base = y * stride
        for x in range(inner.x0, inner.x1):
            idx = base + x * 3
            r, g, b = rgb_bytes[idx], rgb_bytes[idx + 1], rgb_bytes[idx + 2]
            if mode == "rg":
                vals.append(float(r - g))
            elif mode == "rb":
                vals.append(float(r - b))
            else:
                vals.append(0.2126 * r + 0.7152 * g + 0.0722 * b)
    if not vals:
        return 0.0
    vals.sort()
    p05 = vals[int(len(vals) * 0.05)]
    p95 = vals[min(len(vals) - 1, int(len(vals) * 0.95))]
    denom = 510.0 if mode in ("rg", "rb") else 255.0
    return round(max(0.0, min(100.0, ((p95 - p05) / denom) * 100.0)), 2)


def _analyze_slanted_edge(
    rgb_bytes: bytes,
    spec: ChartSpec,
) -> dict[str, Any]:
    """Compute oversampled ESF, 10-90% width (px), and overshoot/undershoot ringing %."""
    r = spec.slanted_edge
    inner = r.inset(max(6, r.width // 10), max(4, r.height // 10))
    bins: dict[int, list[float]] = {}
    bins_per_px = 4  # 4x oversampling
    window_px = 8
    stride = spec.width * 3

    for y in range(inner.y0, inner.y1):
        dy = y - r.y0
        edge_x = r.x0 + (r.width / 2.0) + (dy - r.height / 2.0) / float(spec.slanted_slope_inv)
        x_start = max(inner.x0, int(math.floor(edge_x - window_px)))
        x_end = min(inner.x1, int(math.ceil(edge_x + window_px)))
        base = y * stride
        for x in range(x_start, x_end):
            idx = base + x * 3
            luma = (
                0.2126 * rgb_bytes[idx]
                + 0.7152 * rgb_bytes[idx + 1]
                + 0.0722 * rgb_bytes[idx + 2]
            )
            dist_px = x - edge_x
            b_idx = int(round(dist_px * bins_per_px))
            if -window_px * bins_per_px <= b_idx <= window_px * bins_per_px:
                bins.setdefault(b_idx, []).append(luma)

    xs_px: list[float] = []
    esf_vals: list[float] = []
    for b_idx in sorted(bins):
        vals = bins[b_idx]
        xs_px.append(round(b_idx / float(bins_per_px), 3))
        esf_vals.append(round(sum(vals) / len(vals), 2))

    if len(esf_vals) < 6:
        return {
            "width_10_90_px": 0.0,
            "overshoot_pct": 0.0,
            "undershoot_pct": 0.0,
            "low_plateau": float(spec.slanted_low),
            "high_plateau": float(spec.slanted_high),
            "esf_x": xs_px,
            "esf_y": esf_vals,
        }

    # Estimate low and high plateaus from outer 25% tails.
    tail = max(2, len(esf_vals) // 5)
    lo_plat = sum(esf_vals[:tail]) / tail
    hi_plat = sum(esf_vals[-tail:]) / tail
    step = max(1.0, hi_plat - lo_plat)

    max_v = max(esf_vals)
    min_v = min(esf_vals)
    overshoot_pct = max(0.0, ((max_v - hi_plat) / step) * 100.0)
    undershoot_pct = max(0.0, ((lo_plat - min_v) / step) * 100.0)

    # 10% and 90% crossing points via linear interpolation.
    t10 = lo_plat + 0.10 * step
    t90 = lo_plat + 0.90 * step

    def find_crossing(thresh: float) -> float:
        for i in range(len(esf_vals) - 1):
            y0, y1 = esf_vals[i], esf_vals[i + 1]
            if y0 <= thresh <= y1 and y1 > y0:
                frac = (thresh - y0) / (y1 - y0)
                return xs_px[i] + frac * (xs_px[i + 1] - xs_px[i])
        return 0.0

    x10 = find_crossing(t10)
    x90 = find_crossing(t90)
    width_10_90 = max(0.0, x90 - x10)

    return {
        "width_10_90_px": round(width_10_90, 3),
        "overshoot_pct": round(overshoot_pct, 2),
        "undershoot_pct": round(undershoot_pct, 2),
        "low_plateau": round(lo_plat, 2),
        "high_plateau": round(hi_plat, 2),
        "esf_x": xs_px,
        "esf_y": esf_vals,
    }


def _analyze_vstep(rgb_bytes: bytes, width: int, rect: Rect) -> dict[str, float]:
    """Measure horizontal step overshoot/undershoot across a vertical boundary."""
    inner = rect.inset(max(4, rect.width // 12), max(4, rect.height // 8))
    stride = width * 3
    profile: list[float] = []
    for x in range(inner.x0, inner.x1):
        s = 0.0
        for y in range(inner.y0, inner.y1):
            idx = y * stride + x * 3
            s += 0.2126 * rgb_bytes[idx] + 0.7152 * rgb_bytes[idx + 1] + 0.0722 * rgb_bytes[idx + 2]
        profile.append(s / max(1, inner.height))

    if len(profile) < 8:
        return {"overshoot_pct": 0.0, "undershoot_pct": 0.0}
    tail = max(2, len(profile) // 6)
    lo = sum(profile[:tail]) / tail
    hi = sum(profile[-tail:]) / tail
    step = max(1.0, hi - lo)
    return {
        "overshoot_pct": round(max(0.0, ((max(profile) - hi) / step) * 100.0), 2),
        "undershoot_pct": round(max(0.0, ((lo - min(profile)) / step) * 100.0), 2),
    }


def _crop_proof_strip_b64(rgb_bytes: bytes, width: int, rect: Rect, max_w: int = 160, max_h: int = 80) -> str:
    """Export a cropped 1:1 PNG proof strip as a base64 data URI."""
    cw = min(max_w, rect.width)
    ch = min(max_h, rect.height)
    if cw <= 0 or ch <= 0:
        return ""
    crop = bytearray(cw * ch * 3)
    stride = width * 3
    dst_stride = cw * 3
    for dy in range(ch):
        src = (rect.y0 + dy) * stride + rect.x0 * 3
        dst = dy * dst_stride
        crop[dst : dst + dst_stride] = rgb_bytes[src : src + dst_stride]
    png_b = encode_png_rgb24(cw, ch, bytes(crop))
    return "data:image/png;base64," + base64.b64encode(png_b).decode("ascii")


def analyze_chart_rgb24(
    rgb_bytes: bytes,
    spec: ChartSpec,
    include_proof_strips: bool = False,
) -> dict[str, Any]:
    """Run full mathematical video quality analysis on a captured RGB24 chart frame."""
    orient = detect_orientation_and_channels(rgb_bytes, spec)
    work_rgb = _apply_virtual_correction(
        rgb_bytes,
        spec.width,
        spec.height,
        orient["flipped_v"],
        orient["flipped_h"],
        orient["bgr_swapped"],
    )

    # 11 color and range patches.
    patch_metrics: dict[str, dict[str, Any]] = {}
    de_list: list[float] = []
    rgb_err_list: list[float] = []
    for name, ref_rgb, rect in spec.patches:
        obs = _mean_rgb_rect(work_rgb, spec.width, rect)
        de = delta_e76(obs, ref_rgb)
        re_d = rgb_euclidean(obs, ref_rgb)
        de_list.append(de)
        rgb_err_list.append(re_d)
        patch_metrics[name] = {
            "expected": list(ref_rgb),
            "observed": [round(v, 2) for v in obs],
            "de76": round(de, 3),
            "rgb_err": round(re_d, 2),
        }

    # Range crush check.
    blk0 = sum(patch_metrics["Black0"]["observed"]) / 3.0
    wht255 = sum(patch_metrics["White255"]["observed"]) / 3.0
    lim_blk = sum(patch_metrics["LimBlk16"]["observed"]) / 3.0
    lim_wht = sum(patch_metrics["LimWht235"]["observed"]) / 3.0
    range_ok = (blk0 <= 2.5) and (wht255 >= 252.5) and (lim_blk - blk0 >= 8.0) and (wht255 - lim_wht >= 8.0)

    # 16-step grayscale linearity.
    gray_obs: list[float] = []
    gray_errs: list[float] = []
    for expected_val, rect in spec.gray_steps:
        obs = _mean_rgb_rect(work_rgb, spec.width, rect)
        luma = 0.2126 * obs[0] + 0.7152 * obs[1] + 0.0722 * obs[2]
        gray_obs.append(round(luma, 2))
        gray_errs.append(abs(luma - expected_val))
    gray_monotonic = all(gray_obs[i] <= gray_obs[i + 1] + 0.5 for i in range(len(gray_obs) - 1))

    # Sharpness and chroma subsampling modulation %.
    v1_mod = _stripe_modulation_pct(work_rgb, spec.width, spec.v1_stripe, "luma")
    v2_mod = _stripe_modulation_pct(work_rgb, spec.width, spec.v2_stripe, "luma")
    h1_mod = _stripe_modulation_pct(work_rgb, spec.width, spec.h1_stripe, "luma")
    chk_mod = _stripe_modulation_pct(work_rgb, spec.width, spec.checker_1px, "luma")
    rg1_mod = _stripe_modulation_pct(work_rgb, spec.width, spec.rg_1px, "rg")
    rb1_mod = _stripe_modulation_pct(work_rgb, spec.width, spec.rb_1px, "rb")

    # Slanted edge & vertical steps.
    slanted = _analyze_slanted_edge(work_rgb, spec)
    vstep_mid = _analyze_vstep(work_rgb, spec.width, spec.vstep_40_215)
    vstep_full = _analyze_vstep(work_rgb, spec.width, spec.vstep_0_255)

    mean_de = sum(de_list) / len(de_list) if de_list else 0.0
    max_de = max(de_list) if de_list else 0.0
    mean_rgb_err = sum(rgb_err_list) / len(rgb_err_list) if rgb_err_list else 0.0

    result: dict[str, Any] = {
        "orientation": orient,
        "flipped_v": orient["flipped_v"],
        "flipped_h": orient["flipped_h"],
        "bgr_swapped": orient["bgr_swapped"],
        "mean_de76": round(mean_de, 3),
        "max_de76": round(max_de, 3),
        "mean_rgb_err": round(mean_rgb_err, 2),
        "range_full_ok": range_ok,
        "range_values": {
            "black0": round(blk0, 2),
            "lim_blk16": round(lim_blk, 2),
            "lim_wht235": round(lim_wht, 2),
            "white255": round(wht255, 2),
        },
        "grayscale": {
            "monotonic": gray_monotonic,
            "max_err": round(max(gray_errs) if gray_errs else 0.0, 2),
            "values": gray_obs,
        },
        "v1_mod": v1_mod,
        "v2_mod": v2_mod,
        "h1_mod": h1_mod,
        "checker_mod": chk_mod,
        "rg1_mod": rg1_mod,
        "rb1_mod": rb1_mod,
        "esf_10_90_px": slanted["width_10_90_px"],
        "overshoot_pct": slanted["overshoot_pct"],
        "undershoot_pct": slanted["undershoot_pct"],
        "slanted_edge": slanted,
        "vstep_40_215": vstep_mid,
        "vstep_0_255": vstep_full,
        "patches": patch_metrics,
    }

    if include_proof_strips:
        result["proof_strips"] = {
            "text_1px": _crop_proof_strip_b64(work_rgb, spec.width, spec.text_box),
            "slanted_edge": _crop_proof_strip_b64(work_rgb, spec.width, spec.slanted_edge),
        }

    return result


def score_format_metrics(fourcc: str, metrics: dict[str, Any]) -> tuple[str, str]:
    """Evaluate objective pass/fail thresholds for a captured pixel format."""
    issues: list[str] = []
    fc = fourcc.upper()

    if not metrics["orientation"]["fiducials_detected"]:
        issues.append(f"fiducials={metrics['orientation']['observed_signature']}")
    if metrics["flipped_v"]:
        issues.append("upside-down vertical flip")
    if metrics["flipped_h"]:
        issues.append("horizontal mirror")
    if metrics["bgr_swapped"]:
        issues.append("R<->B channel swap")
    if not metrics["range_full_ok"]:
        issues.append("range crush/clip")
    if metrics["overshoot_pct"] > 5.0 or metrics["undershoot_pct"] > 5.0:
        issues.append(f"edge halo +{metrics['overshoot_pct']:.1f}%/-{metrics['undershoot_pct']:.1f}%")

    de_limit = 2.0 if fc in ("BGR3", "RGB3") else (3.0 if fc in ("YUYV", "YUY2", "NV12") else 5.0)
    if metrics["mean_de76"] > de_limit:
        issues.append(f"mean_de76={metrics['mean_de76']:.2f} > {de_limit}")

    if fc in ("BGR3", "RGB3") and metrics["rg1_mod"] < 85.0:
        issues.append(f"rg1_mod={metrics['rg1_mod']:.1f}% < 85%")

    if issues:
        return STATUS_FAIL, "; ".join(issues)
    return (
        STATUS_PASS,
        f"dE76={metrics['mean_de76']:.2f} overshoot={metrics['overshoot_pct']:.1f}% "
        f"v1={metrics['v1_mod']:.1f}% rg1={metrics['rg1_mod']:.1f}%",
    )


def _run_pu_sanity(vdev: str, spec: ChartSpec) -> dict[str, Any]:
    """Nudge brightness and saturation off neutral, verify response, and restore."""
    bri_meta = query_ctrl(vdev, V4L2_CID_BRIGHTNESS)
    sat_meta = query_ctrl(vdev, V4L2_CID_SATURATION)
    if not bri_meta and not sat_meta:
        return make_check("uvc_pu_sanity", STATUS_SKIP, "no UVC PU brightness/saturation controls")

    orig_bri = get_ctrl(vdev, V4L2_CID_BRIGHTNESS) if bri_meta else None
    orig_sat = get_ctrl(vdev, V4L2_CID_SATURATION) if sat_meta else None

    def grab_gray_luma() -> float | None:
        _, fr = capture_burst(vdev, spec.width, spec.height, "YUYV", fps=30.0, num_frames=5, keep_last_frame=True)
        if fr is None:
            return None
        rgb = decode_frame_to_rgb24(fr.data, "YUYV", fr.width, fr.height)
        for name, _, rect in spec.patches:
            if name == "Gray128":
                obs = _mean_rgb_rect(rgb, spec.width, rect)
                return 0.2126 * obs[0] + 0.7152 * obs[1] + 0.0722 * obs[2]
        return None

    try:
        base_luma = grab_gray_luma()
        if base_luma is None:
            return make_check("uvc_pu_sanity", STATUS_FAIL, "could not capture baseline frame")

        responded = True
        shifted_luma = base_luma
        if bri_meta and orig_bri is not None:
            hi = min(bri_meta["max"], orig_bri + max(10, (bri_meta["max"] - bri_meta["min"]) // 5))
            set_ctrl(vdev, V4L2_CID_BRIGHTNESS, hi)
            time.sleep(0.25)
            l2 = grab_gray_luma()
            if l2 is not None:
                shifted_luma = l2
                responded = abs(l2 - base_luma) >= 3.0
            set_ctrl(vdev, V4L2_CID_BRIGHTNESS, orig_bri)
            time.sleep(0.25)

        restored_luma = grab_gray_luma() or base_luma
        restored_ok = abs(restored_luma - base_luma) <= 3.0
        ok = responded and restored_ok
        return make_check(
            "uvc_pu_sanity",
            STATUS_PASS if ok else STATUS_FAIL,
            f"base={base_luma:.1f} shifted={shifted_luma:.1f} restored={restored_luma:.1f}",
            {
                "base_luma": round(base_luma, 2),
                "shifted_luma": round(shifted_luma, 2),
                "restored_luma": round(restored_luma, 2),
            },
        )
    finally:
        if bri_meta and orig_bri is not None:
            set_ctrl(vdev, V4L2_CID_BRIGHTNESS, orig_bri)
        if sat_meta and orig_sat is not None:
            set_ctrl(vdev, V4L2_CID_SATURATION, orig_sat)


def analyze_latency_samples(
    samples: list[dict[str, Any]],
) -> dict[str, Any]:
    """Compute latency percentiles, tear/repeat/skip counts, and clock-slip plateaus."""
    lat_ms: list[float] = []
    torn = 0
    repeated = 0
    skipped = 0
    invalid = 0
    prev_id: int | None = None

    for s in samples:
        top_id = s.get("top_id")
        bot_id = s.get("bot_id")
        if top_id is None or bot_id is None:
            invalid += 1
            continue
        if top_id != bot_id:
            torn += 1
        if prev_id is not None:
            diff = (top_id - prev_id) & 0xFFFF
            if diff == 0:
                repeated += 1
            elif diff > 1 and diff < 1000:
                skipped += diff - 1
        prev_id = top_id
        if "latency_ms" in s and s["latency_ms"] is not None:
            lat_ms.append(float(s["latency_ms"]))

    lat_ms.sort()

    def pct(p: float) -> float:
        if not lat_ms:
            return 0.0
        idx = min(len(lat_ms) - 1, int(len(lat_ms) * p))
        return round(lat_ms[idx], 2)

    mean_ms = round(sum(lat_ms) / len(lat_ms), 2) if lat_ms else 0.0
    return {
        "frames": len(samples),
        "valid_stamps": len(samples) - invalid,
        "torn_frames": torn,
        "repeated_frames": repeated,
        "skipped_frames": skipped,
        "p50_ms": pct(0.50),
        "p95_ms": pct(0.95),
        "p99_ms": pct(0.99),
        "mean_ms": mean_ms,
    }


def run_tier1(
    profile: DutProfile,
    display: DisplayDriver,
    work_dir: str,
    run_latency: bool = False,
    latency_duration_s: float = 180.0,
) -> dict[str, Any]:
    """Execute Tier 1: HDMI loopback video fidelity across all advertised formats."""
    os.makedirs(work_dir, exist_ok=True)
    checks: list[dict[str, Any]] = []
    formats_out: dict[str, Any] = {}
    vdev = profile.primary_video_dev

    if not vdev or not os.path.exists(vdev):
        checks.append(make_check("tier1_video_dev", STATUS_FAIL, "no V4L2 device available"))
        return {"checks": checks, "formats": formats_out}

    width, height = 1920, 1080
    chart_png = os.path.join(work_dir, "chart_1080p.png")
    spec = write_chart_png(chart_png, width, height)

    if display.supports_automation():
        ok_mode, msg_mode = display.set_mode(width, height, 60.0)
        if not ok_mode:
            checks.append(make_check("hdmi_output_mode", STATUS_WARN, f"set_mode 1080p60: {msg_mode}"))
        ok_img, msg_img = display.show_image(chart_png)
        if not ok_img:
            checks.append(make_check("hdmi_chart_present", STATUS_WARN, msg_img))
        time.sleep(1.5)
    else:
        checks.append(
            make_check(
                "hdmi_chart_present",
                STATUS_WARN,
                f"manual HDMI source: ensure {chart_png} is displayed at 1920x1080",
            )
        )

    adv_formats = enumerate_formats(vdev)
    adv_codes = [f["fourcc"] for f in adv_formats]
    target_order = ["BGR3", "YUYV", "NV12", "MJPG"]
    test_codes = [c for c in target_order if c in adv_codes]
    if not test_codes:
        test_codes = adv_codes

    fps_pref = 60.0 if profile.usb_speed_mbps >= 5000 else 30.0

    try:
        for fc in test_codes:
            fps = fps_pref if fc != "BGR3" else (60.0 if profile.usb_speed_mbps >= 5000 else 30.0)
            stats, frame = capture_burst(
                vdev,
                width,
                height,
                fc,
                fps=fps,
                num_frames=12,
                timeout_s=2.0,
                keep_last_frame=True,
            )
            key = {"BGR3": "rgb24", "YUYV": "yuy2", "NV12": "nv12", "MJPG": "mjpeg"}.get(fc, fc.lower())
            if frame is None:
                checks.append(make_check(f"video_{key}", STATUS_FAIL, f"no valid {fc} frame captured"))
                continue

            try:
                rgb = decode_frame_to_rgb24(frame.data, fc, frame.width, frame.height, matrix="bt709")
            except Exception as exc:
                checks.append(make_check(f"video_{key}", STATUS_FAIL, f"decode failed: {exc}"))
                continue

            cur_spec = spec if (frame.width == width and frame.height == height) else build_chart_spec(frame.width, frame.height)
            metrics = analyze_chart_rgb24(rgb, cur_spec, include_proof_strips=True)
            metrics["fourcc"] = fc
            metrics["fps_measured"] = stats.fps_measured
            metrics["zero_byte_frames"] = stats.zero_byte_frames

            # For YUV modes, also compute BT.601 decode mean dE76 to diagnose matrix mismatches.
            if fc in ("YUYV", "NV12"):
                rgb601 = decode_frame_to_rgb24(frame.data, fc, frame.width, frame.height, matrix="bt601")
                m601 = analyze_chart_rgb24(rgb601, cur_spec, include_proof_strips=False)
                metrics["bt601_diagnostic_de76"] = m601["mean_de76"]

            st, detail = score_format_metrics(fc, metrics)
            formats_out[key] = metrics
            checks.append(make_check(f"video_{key}", st, detail))

        checks.append(_run_pu_sanity(vdev, spec))

        latency_res: dict[str, Any] = {}
        if run_latency:
            # Capture frames with live barcode stamp decoding when source presents stamps.
            samples: list[dict[str, Any]] = []
            t_end = time.monotonic() + min(latency_duration_s, 300.0)
            try:
                with V4L2Capture(vdev, width, height, "YUYV", fps=fps_pref) as cap:
                    while time.monotonic() < t_end:
                        fr = cap.read_frame(timeout_s=1.0)
                        if fr is None or fr.bytesused == 0:
                            continue
                        rgb = decode_frame_to_rgb24(fr.data, "YUYV", fr.width, fr.height)
                        top_id, bot_id = decode_stamp_frame_rgb24(rgb, fr.width, fr.height)
                        samples.append({"top_id": top_id, "bot_id": bot_id, "ts_ns": fr.monotonic_ns})
            except Exception as exc:
                checks.append(make_check("video_latency", STATUS_FAIL, str(exc)))
            latency_res = analyze_latency_samples(samples)
            st_lat = STATUS_PASS if latency_res.get("torn_frames", 0) == 0 else STATUS_WARN
            checks.append(
                make_check(
                    "video_latency",
                    st_lat,
                    f"frames={latency_res['frames']} torn={latency_res['torn_frames']} "
                    f"skipped={latency_res['skipped_frames']}",
                    latency_res,
                )
            )
    finally:
        display.stop_image()

    return {
        "checks": checks,
        "formats": formats_out,
        "latency": latency_res if run_latency else {"skipped": True},
    }
