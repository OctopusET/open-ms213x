# SPDX-License-Identifier: GPL-2.0-only
"""Pluggable HDMI output driver and mathematical test chart generator."""

from __future__ import annotations

from dataclasses import dataclass
import json
import os
import re
import shutil
import struct
import subprocess
import time
from typing import Any
import zlib

# Optional NumPy acceleration for fast 1080p chart synthesis.
try:
    import numpy as _np  # type: ignore[import-not-found]
except ImportError:
    _np = None

# 11 standard color and dynamic-range patches.
COLOR_PATCHES: list[tuple[str, tuple[int, int, int]]] = [
    ("White255", (255, 255, 255)),
    ("Yellow", (255, 255, 0)),
    ("Cyan", (0, 255, 255)),
    ("Green", (0, 255, 0)),
    ("Magenta", (255, 0, 255)),
    ("Red", (255, 0, 0)),
    ("Blue", (0, 0, 255)),
    ("Black0", (0, 0, 0)),
    ("Gray128", (128, 128, 128)),
    ("LimBlk16", (16, 16, 16)),
    ("LimWht235", (235, 235, 235)),
]

# Asymmetric corner fiducials for orientation and channel-order detection.
CORNER_FIDUCIALS: dict[str, tuple[int, int, int]] = {
    "TL": (255, 0, 0),      # Red
    "TR": (0, 255, 0),      # Green
    "BL": (0, 0, 255),      # Blue
    "BR": (255, 255, 255),  # White
}

# Minimal 5x7 1-px bitmap font for crisp single-pixel RGB legibility check.
_FONT_5X7: dict[str, list[str]] = {
    "M": ["10001", "11011", "10101", "10001", "10001", "10001", "10001"],
    "S": ["01110", "10001", "10000", "01110", "00001", "10001", "01110"],
    "2": ["01110", "10001", "00001", "00110", "01000", "10000", "11111"],
    "1": ["00100", "01100", "00100", "00100", "00100", "00100", "01110"],
    "3": ["11110", "00001", "00001", "01110", "00001", "00001", "11110"],
    "X": ["10001", "10001", "01010", "00100", "01010", "10001", "10001"],
    "P": ["11110", "10001", "10001", "11110", "10000", "10000", "10000"],
    "R": ["11110", "10001", "10001", "11110", "10100", "10010", "10001"],
    "G": ["01110", "10001", "10000", "10111", "10001", "10001", "01110"],
    "B": ["11110", "10001", "10001", "11110", "10001", "10001", "11110"],
    "T": ["11111", "00100", "00100", "00100", "00100", "00100", "00100"],
    "E": ["11111", "10000", "10000", "11110", "10000", "10000", "11111"],
    " ": ["00000", "00000", "00000", "00000", "00000", "00000", "00000"],
}


@dataclass(frozen=True)
class Rect:
    """Axis-aligned pixel rectangle [x0, x1) x [y0, y1)."""

    x0: int
    y0: int
    x1: int
    y1: int

    @property
    def width(self) -> int:
        return self.x1 - self.x0

    @property
    def height(self) -> int:
        return self.y1 - self.y0

    def inset(self, margin_x: int, margin_y: int) -> "Rect":
        mx = min(margin_x, max(0, (self.width - 2) // 2))
        my = min(margin_y, max(0, (self.height - 2) // 2))
        return Rect(self.x0 + mx, self.y0 + my, self.x1 - mx, self.y1 - my)


@dataclass(frozen=True)
class ChartSpec:
    """Exact geometry of all regions on the mathematical test chart."""

    width: int
    height: int
    corners: dict[str, Rect]
    patches: list[tuple[str, tuple[int, int, int], Rect]]
    gray_steps: list[tuple[int, Rect]]
    v1_stripe: Rect
    v2_stripe: Rect
    h1_stripe: Rect
    checker_1px: Rect
    slanted_edge: Rect
    vstep_40_215: Rect
    vstep_0_255: Rect
    rg_1px: Rect
    rb_1px: Rect
    text_box: Rect
    slanted_low: int = 40
    slanted_high: int = 215
    slanted_slope_inv: int = 16


def build_chart_spec(width: int = 1920, height: int = 1080) -> ChartSpec:
    """Compute exact non-overlapping chart ROIs for any target resolution."""
    cw = max(16, width // 24)
    ch = max(16, height // 14)
    pad = max(8, width // 160)

    corners = {
        "TL": Rect(pad, pad, pad + cw, pad + ch),
        "TR": Rect(width - pad - cw, pad, width - pad, pad + ch),
        "BL": Rect(pad, height - pad - ch, pad + cw, height - pad),
        "BR": Rect(width - pad - cw, height - pad - ch, width - pad, height - pad),
    }

    # Top band: 11 color/range patches centered between TL and TR fiducials.
    top_y0 = pad
    top_y1 = int(height * 0.30)
    top_x0 = pad + cw + pad
    top_x1 = width - pad - cw - pad
    patch_w = (top_x1 - top_x0) // len(COLOR_PATCHES)
    patches: list[tuple[str, tuple[int, int, int], Rect]] = []
    for idx, (name, rgb) in enumerate(COLOR_PATCHES):
        px0 = top_x0 + idx * patch_w
        px1 = px0 + patch_w - 2
        patches.append((name, rgb, Rect(px0, top_y0, px1, top_y1)))

    # Middle band: 16-step grayscale ramp (0..255).
    mid_y0 = int(height * 0.34)
    mid_y1 = int(height * 0.48)
    mid_x0 = pad + cw + pad
    mid_x1 = width - pad - cw - pad
    step_w = (mid_x1 - mid_x0) // 16
    gray_steps: list[tuple[int, Rect]] = []
    for i in range(16):
        val = int(round(i * 255 / 15))
        sx0 = mid_x0 + i * step_w
        sx1 = sx0 + step_w
        gray_steps.append((val, Rect(sx0, mid_y0, sx1, mid_y1)))

    # Bottom band: two rows of sharpness, edge, and chroma subsampling targets.
    bot_x0 = pad + cw + pad
    bot_x1 = width - pad - cw - pad
    bot_w = bot_x1 - bot_x0
    r1_y0 = int(height * 0.52)
    r1_y1 = int(height * 0.72)
    r2_y0 = int(height * 0.75)
    r2_y1 = height - pad

    # Row 1: 5 equal columns (v1, v2, h1, checker, slanted edge).
    col_w1 = bot_w // 5
    gap = max(4, width // 240)
    v1_stripe = Rect(bot_x0 + 0 * col_w1, r1_y0, bot_x0 + 1 * col_w1 - gap, r1_y1)
    v2_stripe = Rect(bot_x0 + 1 * col_w1, r1_y0, bot_x0 + 2 * col_w1 - gap, r1_y1)
    h1_stripe = Rect(bot_x0 + 2 * col_w1, r1_y0, bot_x0 + 3 * col_w1 - gap, r1_y1)
    checker_1px = Rect(bot_x0 + 3 * col_w1, r1_y0, bot_x0 + 4 * col_w1 - gap, r1_y1)
    slanted_edge = Rect(bot_x0 + 4 * col_w1, r1_y0, bot_x1, r1_y1)

    # Row 2: 5 equal columns (vstep 40->215, vstep 0->255, R/G 1px, R/B 1px, 1px text).
    vstep_40_215 = Rect(bot_x0 + 0 * col_w1, r2_y0, bot_x0 + 1 * col_w1 - gap, r2_y1)
    vstep_0_255 = Rect(bot_x0 + 1 * col_w1, r2_y0, bot_x0 + 2 * col_w1 - gap, r2_y1)
    rg_1px = Rect(bot_x0 + 2 * col_w1, r2_y0, bot_x0 + 3 * col_w1 - gap, r2_y1)
    rb_1px = Rect(bot_x0 + 3 * col_w1, r2_y0, bot_x0 + 4 * col_w1 - gap, r2_y1)
    text_box = Rect(bot_x0 + 4 * col_w1, r2_y0, bot_x1, r2_y1)

    return ChartSpec(
        width=width,
        height=height,
        corners=corners,
        patches=patches,
        gray_steps=gray_steps,
        v1_stripe=v1_stripe,
        v2_stripe=v2_stripe,
        h1_stripe=h1_stripe,
        checker_1px=checker_1px,
        slanted_edge=slanted_edge,
        vstep_40_215=vstep_40_215,
        vstep_0_255=vstep_0_255,
        rg_1px=rg_1px,
        rb_1px=rb_1px,
        text_box=text_box,
    )


def _fill_rect_py(buf: bytearray, w: int, r: Rect, rgb: tuple[int, int, int]) -> None:
    row_bytes = bytes(rgb) * r.width
    stride = w * 3
    for y in range(r.y0, r.y1):
        start = y * stride + r.x0 * 3
        buf[start : start + len(row_bytes)] = row_bytes


def _draw_text_py(
    buf: bytearray,
    w: int,
    x: int,
    y: int,
    text: str,
    rgb: tuple[int, int, int],
) -> None:
    stride = w * 3
    r_c, g_c, b_c = rgb
    cx = x
    for ch in text:
        glyph = _FONT_5X7.get(ch, _FONT_5X7[" "])
        for gy, row in enumerate(glyph):
            py = y + gy
            for gx, bit in enumerate(row):
                if bit == "1":
                    px = cx + gx
                    if 0 <= px < w and py >= 0:
                        idx = py * stride + px * 3
                        if idx + 2 < len(buf):
                            buf[idx] = r_c
                            buf[idx + 1] = g_c
                            buf[idx + 2] = b_c
        cx += 6


def generate_chart_rgb24(
    width: int = 1920,
    height: int = 1080,
    force_pure_python: bool = False,
) -> tuple[bytes, ChartSpec]:
    """Generate packed RGB24 mathematical test chart bytes and its ChartSpec."""
    spec = build_chart_spec(width, height)

    if _np is not None and not force_pure_python:
        img = _np.full((height, width, 3), 24, dtype=_np.uint8)

        for name, rect in spec.corners.items():
            img[rect.y0 : rect.y1, rect.x0 : rect.x1] = CORNER_FIDUCIALS[name]

        for _, rgb, rect in spec.patches:
            img[rect.y0 : rect.y1, rect.x0 : rect.x1] = rgb

        for val, rect in spec.gray_steps:
            img[rect.y0 : rect.y1, rect.x0 : rect.x1] = (val, val, val)

        # 1-px vertical B/W stripes.
        r = spec.v1_stripe
        xs = _np.arange(r.width)
        pat = ((xs % 2) * 255).astype(_np.uint8)
        img[r.y0 : r.y1, r.x0 : r.x1] = pat[None, :, None]

        # 2-px vertical B/W stripes.
        r = spec.v2_stripe
        xs = _np.arange(r.width)
        pat = (((xs // 2) % 2) * 255).astype(_np.uint8)
        img[r.y0 : r.y1, r.x0 : r.x1] = pat[None, :, None]

        # 1-px horizontal B/W stripes.
        r = spec.h1_stripe
        ys = _np.arange(r.height)
        pat = ((ys % 2) * 255).astype(_np.uint8)
        img[r.y0 : r.y1, r.x0 : r.x1] = pat[:, None, None]

        # 1-px checkerboard.
        r = spec.checker_1px
        ys = _np.arange(r.height)[:, None]
        xs = _np.arange(r.width)[None, :]
        chk = (((xs + ys) % 2) * 255).astype(_np.uint8)
        img[r.y0 : r.y1, r.x0 : r.x1] = chk[:, :, None]

        # ISO-12233 slanted edge (40 -> 215, slope 1/16).
        r = spec.slanted_edge
        ys = _np.arange(r.height)[:, None]
        xs = _np.arange(r.width)[None, :]
        edge_x = (r.width / 2.0) + (ys - r.height / 2.0) / float(spec.slanted_slope_inv)
        slanted = _np.where(xs < edge_x, spec.slanted_low, spec.slanted_high).astype(_np.uint8)
        img[r.y0 : r.y1, r.x0 : r.x1] = slanted[:, :, None]

        # Vertical step 40 -> 215.
        r = spec.vstep_40_215
        mid_x = r.x0 + r.width // 2
        img[r.y0 : r.y1, r.x0 : mid_x] = (40, 40, 40)
        img[r.y0 : r.y1, mid_x : r.x1] = (215, 215, 215)

        # Vertical step 0 -> 255.
        r = spec.vstep_0_255
        mid_x = r.x0 + r.width // 2
        img[r.y0 : r.y1, r.x0 : mid_x] = (0, 0, 0)
        img[r.y0 : r.y1, mid_x : r.x1] = (255, 255, 255)

        # 1-px R/G chroma stripes.
        r = spec.rg_1px
        xs = _np.arange(r.width)
        odd = (xs % 2) == 1
        row_rg = _np.zeros((r.width, 3), dtype=_np.uint8)
        row_rg[~odd] = (255, 0, 0)
        row_rg[odd] = (0, 255, 0)
        img[r.y0 : r.y1, r.x0 : r.x1] = row_rg[None, :, :]

        # 1-px R/B chroma stripes.
        r = spec.rb_1px
        xs = _np.arange(r.width)
        odd = (xs % 2) == 1
        row_rb = _np.zeros((r.width, 3), dtype=_np.uint8)
        row_rb[~odd] = (255, 0, 0)
        row_rb[odd] = (0, 0, 255)
        img[r.y0 : r.y1, r.x0 : r.x1] = row_rb[None, :, :]

        # 1-px colored bitmap text on black background.
        r = spec.text_box
        img[r.y0 : r.y1, r.x0 : r.x1] = (0, 0, 0)
        raw = bytearray(img.tobytes())
        _draw_text_py(raw, width, r.x0 + 8, r.y0 + 12, "MS213X 1PX", (255, 255, 255))
        _draw_text_py(raw, width, r.x0 + 8, r.y0 + 26, "RGB TEST", (255, 0, 0))
        _draw_text_py(raw, width, r.x0 + 8, r.y0 + 40, "RGB TEST", (0, 255, 0))
        _draw_text_py(raw, width, r.x0 + 8, r.y0 + 54, "RGB TEST", (0, 0, 255))
        return bytes(raw), spec

    # Pure-Python stdlib fallback.
    buf = bytearray([24] * (width * height * 3))
    stride = width * 3

    for name, rect in spec.corners.items():
        _fill_rect_py(buf, width, rect, CORNER_FIDUCIALS[name])

    for _, rgb, rect in spec.patches:
        _fill_rect_py(buf, width, rect, rgb)

    for val, rect in spec.gray_steps:
        _fill_rect_py(buf, width, rect, (val, val, val))

    # 1-px vertical B/W stripes.
    r = spec.v1_stripe
    row_v1 = bytes(255 if (x % 2) else 0 for x in range(r.width) for _ in range(3))
    for y in range(r.y0, r.y1):
        s = y * stride + r.x0 * 3
        buf[s : s + len(row_v1)] = row_v1

    # 2-px vertical B/W stripes.
    r = spec.v2_stripe
    row_v2 = bytes(255 if ((x // 2) % 2) else 0 for x in range(r.width) for _ in range(3))
    for y in range(r.y0, r.y1):
        s = y * stride + r.x0 * 3
        buf[s : s + len(row_v2)] = row_v2

    # 1-px horizontal B/W stripes.
    r = spec.h1_stripe
    row_blk = bytes([0] * (r.width * 3))
    row_wht = bytes([255] * (r.width * 3))
    for y in range(r.y0, r.y1):
        s = y * stride + r.x0 * 3
        buf[s : s + len(row_blk)] = row_wht if ((y - r.y0) % 2) else row_blk

    # 1-px checkerboard.
    r = spec.checker_1px
    row_chk0 = bytes(255 if (x % 2) else 0 for x in range(r.width) for _ in range(3))
    row_chk1 = bytes(255 if ((x + 1) % 2) else 0 for x in range(r.width) for _ in range(3))
    for y in range(r.y0, r.y1):
        s = y * stride + r.x0 * 3
        buf[s : s + len(row_chk0)] = row_chk1 if ((y - r.y0) % 2) else row_chk0

    # ISO-12233 slanted edge (40 -> 215, slope 1/16).
    r = spec.slanted_edge
    lo_px = bytes([spec.slanted_low] * 3)
    hi_px = bytes([spec.slanted_high] * 3)
    for dy in range(r.height):
        edge_x = int((r.width / 2.0) + (dy - r.height / 2.0) / float(spec.slanted_slope_inv))
        edge_x = max(0, min(r.width, edge_x))
        row_sl = lo_px * edge_x + hi_px * (r.width - edge_x)
        s = (r.y0 + dy) * stride + r.x0 * 3
        buf[s : s + len(row_sl)] = row_sl

    # Vertical steps.
    r = spec.vstep_40_215
    mid_x = r.x0 + r.width // 2
    _fill_rect_py(buf, width, Rect(r.x0, r.y0, mid_x, r.y1), (40, 40, 40))
    _fill_rect_py(buf, width, Rect(mid_x, r.y0, r.x1, r.y1), (215, 215, 215))

    r = spec.vstep_0_255
    mid_x = r.x0 + r.width // 2
    _fill_rect_py(buf, width, Rect(r.x0, r.y0, mid_x, r.y1), (0, 0, 0))
    _fill_rect_py(buf, width, Rect(mid_x, r.y0, r.x1, r.y1), (255, 255, 255))

    # 1-px R/G chroma stripes.
    r = spec.rg_1px
    row_rg = b"".join((b"\x00\xff\x00" if (x % 2) else b"\xff\x00\x00") for x in range(r.width))
    for y in range(r.y0, r.y1):
        s = y * stride + r.x0 * 3
        buf[s : s + len(row_rg)] = row_rg

    # 1-px R/B chroma stripes.
    r = spec.rb_1px
    row_rb = b"".join((b"\x00\x00\xff" if (x % 2) else b"\xff\x00\x00") for x in range(r.width))
    for y in range(r.y0, r.y1):
        s = y * stride + r.x0 * 3
        buf[s : s + len(row_rb)] = row_rb

    # 1-px colored bitmap text.
    r = spec.text_box
    _fill_rect_py(buf, width, r, (0, 0, 0))
    _draw_text_py(buf, width, r.x0 + 8, r.y0 + 12, "MS213X 1PX", (255, 255, 255))
    _draw_text_py(buf, width, r.x0 + 8, r.y0 + 26, "RGB TEST", (255, 0, 0))
    _draw_text_py(buf, width, r.x0 + 8, r.y0 + 40, "RGB TEST", (0, 255, 0))
    _draw_text_py(buf, width, r.x0 + 8, r.y0 + 54, "RGB TEST", (0, 0, 255))

    return bytes(buf), spec


def encode_png_rgb24(width: int, height: int, rgb_bytes: bytes) -> bytes:
    """Zero-dependency pure-Python RGB24 PNG encoder using zlib and struct."""
    expected = width * height * 3
    if len(rgb_bytes) != expected:
        raise ValueError(f"expected {expected} RGB24 bytes, got {len(rgb_bytes)}")

    def chunk(tag: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(tag)
        crc = zlib.crc32(payload, crc) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)

    stride = width * 3
    raw_rows = bytearray()
    mv = memoryview(rgb_bytes)
    for y in range(height):
        raw_rows.append(0)  # Filter type 0 (None)
        raw_rows.extend(mv[y * stride : (y + 1) * stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw_rows), level=6)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


def write_chart_png(
    path: str,
    width: int = 1920,
    height: int = 1080,
) -> ChartSpec:
    """Generate the mathematical test chart and write it as a PNG file."""
    rgb, spec = generate_chart_rgb24(width, height)
    png_bytes = encode_png_rgb24(width, height, rgb)
    parent = os.path.dirname(os.path.abspath(path))
    if parent:
        os.makedirs(parent, exist_ok=True)
    with open(path, "wb") as fh:
        fh.write(png_bytes)
    return spec


# Optical/loopback frame-stamp barcode for latency and tear measurement.
_STAMP_MAGIC = 0xA5
_STAMP_BITS = 32  # 8-bit magic + 16-bit frame_id + 8-bit XOR checksum


def _pack_stamp_word(frame_id: int) -> int:
    fid = frame_id & 0xFFFF
    chk = (_STAMP_MAGIC ^ (fid & 0xFF) ^ ((fid >> 8) & 0xFF)) & 0xFF
    return (_STAMP_MAGIC << 24) | (fid << 8) | chk


def _unpack_stamp_word(word: int) -> int | None:
    magic = (word >> 24) & 0xFF
    fid = (word >> 8) & 0xFFFF
    chk = word & 0xFF
    expected_chk = (_STAMP_MAGIC ^ (fid & 0xFF) ^ ((fid >> 8) & 0xFF)) & 0xFF
    if magic != _STAMP_MAGIC or chk != expected_chk:
        return None
    return fid


def generate_stamp_frame_rgb24(
    frame_id: int,
    width: int = 1920,
    height: int = 1080,
    bottom_frame_id: int | None = None,
) -> bytes:
    """Render binary barcode frame IDs at top and bottom rows for latency/tear testing."""
    top_word = _pack_stamp_word(frame_id)
    bot_word = _pack_stamp_word(frame_id if bottom_frame_id is None else bottom_frame_id)

    buf = bytearray([16] * (width * height * 3))
    cell_w = max(8, width // (_STAMP_BITS + 4))
    bar_h = max(16, height // 24)
    x_off = (width - cell_w * _STAMP_BITS) // 2

    def draw_bar(y0: int, word: int) -> None:
        for bit_idx in range(_STAMP_BITS):
            bit = (word >> (_STAMP_BITS - 1 - bit_idx)) & 1
            col = (245, 245, 245) if bit else (10, 10, 10)
            bx0 = x_off + bit_idx * cell_w
            _fill_rect_py(buf, width, Rect(bx0, y0, bx0 + cell_w, y0 + bar_h), col)

    draw_bar(8, top_word)
    draw_bar(height - bar_h - 8, bot_word)
    return bytes(buf)


def decode_stamp_frame_rgb24(
    rgb_bytes: bytes,
    width: int,
    height: int,
) -> tuple[int | None, int | None]:
    """Decode top and bottom binary barcode frame IDs from a captured RGB24 frame."""
    cell_w = max(8, width // (_STAMP_BITS + 4))
    bar_h = max(16, height // 24)
    x_off = (width - cell_w * _STAMP_BITS) // 2
    stride = width * 3

    def read_bar(y0: int) -> int | None:
        ym = min(height - 1, y0 + bar_h // 2)
        word = 0
        for bit_idx in range(_STAMP_BITS):
            xm = min(width - 1, x_off + bit_idx * cell_w + cell_w // 2)
            idx = ym * stride + xm * 3
            luma = (rgb_bytes[idx] + rgb_bytes[idx + 1] + rgb_bytes[idx + 2]) // 3
            word = (word << 1) | (1 if luma >= 128 else 0)
        return _unpack_stamp_word(word)

    return read_bar(8), read_bar(height - bar_h - 8)


class DisplayDriver:
    """Abstract base class for local or manual HDMI output drivers."""

    backend_name: str = "base"

    def __init__(self, output: str = "") -> None:
        self.output = output
        self._viewer_proc: subprocess.Popen[bytes] | None = None

    def list_modes(self) -> list[dict[str, Any]]:
        return []

    def set_mode(
        self,
        width: int,
        height: int,
        refresh_hz: float,
        interlaced: bool = False,
        bpc: int | None = None,
        colorspace: str | None = None,
    ) -> tuple[bool, str]:
        return False, "not implemented"

    def set_dpms(self, on: bool) -> tuple[bool, str]:
        return False, "not implemented"

    def show_image(self, png_path: str) -> tuple[bool, str]:
        return False, "not implemented"

    def stop_image(self) -> None:
        if self._viewer_proc is not None:
            try:
                self._viewer_proc.terminate()
                self._viewer_proc.wait(timeout=2.0)
            except Exception:
                try:
                    self._viewer_proc.kill()
                except Exception:
                    pass
            self._viewer_proc = None

    def supports_automation(self) -> bool:
        return True


class ManualDriver(DisplayDriver):
    """Fallback driver when an external HDMI source or pattern generator is used."""

    backend_name = "manual"

    def supports_automation(self) -> bool:
        return False

    def set_mode(
        self,
        width: int,
        height: int,
        refresh_hz: float,
        interlaced: bool = False,
        bpc: int | None = None,
        colorspace: str | None = None,
    ) -> tuple[bool, str]:
        return False, "manual HDMI source: mode switching skipped"

    def set_dpms(self, on: bool) -> tuple[bool, str]:
        return False, "manual HDMI source: DPMS control skipped"

    def show_image(self, png_path: str) -> tuple[bool, str]:
        return True, f"manual HDMI source: display {png_path} externally"


class SwayDriver(DisplayDriver):
    """Wayland Sway output driver using swaymsg and swaybg/imv."""

    backend_name = "sway"

    def _swaymsg(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["swaymsg", *args],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )

    def list_modes(self) -> list[dict[str, Any]]:
        proc = self._swaymsg("-t", "get_outputs")
        if proc.returncode != 0:
            return []
        try:
            outputs = json.loads(proc.stdout)
        except json.JSONDecodeError:
            return []
        modes: list[dict[str, Any]] = []
        for out in outputs:
            if out.get("name") != self.output:
                continue
            for m in out.get("modes") or []:
                modes.append(
                    {
                        "width": int(m.get("width", 0)),
                        "height": int(m.get("height", 0)),
                        "refresh_hz": round(int(m.get("refresh", 0)) / 1000.0, 2),
                    }
                )
        return modes

    def set_mode(
        self,
        width: int,
        height: int,
        refresh_hz: float,
        interlaced: bool = False,
        bpc: int | None = None,
        colorspace: str | None = None,
    ) -> tuple[bool, str]:
        if not self.output:
            return False, "no --hdmi-out specified"
        hz_s = f"{refresh_hz:.3f}".rstrip("0").rstrip(".")
        mode_spec = f"{width}x{height}@{hz_s}Hz"
        proc = self._swaymsg("output", self.output, "mode", mode_spec)
        if proc.returncode != 0:
            return False, (proc.stderr or proc.stdout).strip()
        if bpc is not None:
            self._swaymsg("output", self.output, "render_bit_depth", str(bpc))
        return True, mode_spec

    def set_dpms(self, on: bool) -> tuple[bool, str]:
        if not self.output:
            return False, "no --hdmi-out specified"
        state = "on" if on else "off"
        proc = self._swaymsg("output", self.output, "dpms", state)
        if proc.returncode != 0:
            return False, (proc.stderr or proc.stdout).strip()
        return True, f"dpms {state}"

    def show_image(self, png_path: str) -> tuple[bool, str]:
        self.stop_image()
        if shutil.which("swaybg"):
            cmd = ["swaybg", "-o", self.output, "-i", png_path, "-m", "fill"]
            self._viewer_proc = subprocess.Popen(
                cmd,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            time.sleep(0.3)
            return True, f"swaybg on {self.output}"
        return False, "swaybg not found in PATH"


class XrandrDriver(DisplayDriver):
    """X11 xrandr output driver."""

    backend_name = "xrandr"

    def list_modes(self) -> list[dict[str, Any]]:
        proc = subprocess.run(
            ["xrandr", "--query"],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        if proc.returncode != 0:
            return []
        modes: list[dict[str, Any]] = []
        active = False
        for line in proc.stdout.splitlines():
            if not line.startswith(" "):
                active = line.startswith(f"{self.output} ")
                continue
            if not active:
                continue
            m = re.match(r"\s+(\d+)x(\d+)\s+(.+)", line)
            if not m:
                continue
            w, h = int(m.group(1)), int(m.group(2))
            for rate_s in re.findall(r"\d+\.\d+", m.group(3)):
                modes.append({"width": w, "height": h, "refresh_hz": float(rate_s)})
        return modes

    def set_mode(
        self,
        width: int,
        height: int,
        refresh_hz: float,
        interlaced: bool = False,
        bpc: int | None = None,
        colorspace: str | None = None,
    ) -> tuple[bool, str]:
        if not self.output:
            return False, "no --hdmi-out specified"
        cmd = [
            "xrandr",
            "--output",
            self.output,
            "--mode",
            f"{width}x{height}",
            "--rate",
            f"{refresh_hz:.2f}",
        ]
        if bpc is not None:
            cmd.extend(["--set", "max bpc", str(bpc)])
        if colorspace:
            cmd.extend(["--set", "Colorspace", colorspace])
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=10.0, check=False)
        if proc.returncode != 0:
            return False, (proc.stderr or proc.stdout).strip()
        return True, f"{width}x{height}@{refresh_hz:.2f}"

    def set_dpms(self, on: bool) -> tuple[bool, str]:
        if not self.output:
            return False, "no --hdmi-out specified"
        cmd = ["xrandr", "--output", self.output, "--auto" if on else "--off"]
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=10.0, check=False)
        if proc.returncode != 0:
            return False, (proc.stderr or proc.stdout).strip()
        return True, "on" if on else "off"

    def show_image(self, png_path: str) -> tuple[bool, str]:
        self.stop_image()
        if shutil.which("feh"):
            cmd = ["feh", "--fullscreen", "--no-menus", "--hide-pointer", png_path]
            self._viewer_proc = subprocess.Popen(
                cmd,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            time.sleep(0.4)
            return True, "feh fullscreen"
        return False, "feh not found in PATH"


class KmsModetestDriver(DisplayDriver):
    """Headless DRM/KMS driver using libdrm modetest (zero compositor needed)."""

    backend_name = "kms"

    def __init__(self, output: str = "", drm_module: str = "") -> None:
        super().__init__(output=output)
        self.drm_module = drm_module
        self._mode_proc: subprocess.Popen[bytes] | None = None

    def _base_cmd(self) -> list[str]:
        cmd = ["modetest"]
        if self.drm_module:
            cmd.extend(["-M", self.drm_module])
        return cmd

    def stop_image(self) -> None:
        super().stop_image()
        if self._mode_proc is not None:
            try:
                self._mode_proc.terminate()
                self._mode_proc.wait(timeout=2.0)
            except Exception:
                try:
                    self._mode_proc.kill()
                except Exception:
                    pass
            self._mode_proc = None

    def set_mode(
        self,
        width: int,
        height: int,
        refresh_hz: float,
        interlaced: bool = False,
        bpc: int | None = None,
        colorspace: str | None = None,
    ) -> tuple[bool, str]:
        if not self.output:
            return False, "no KMS connector ID specified in --hdmi-out"
        if not shutil.which("modetest"):
            return False, "modetest not found in PATH"
        self.stop_image()
        hz_i = int(round(refresh_hz))
        mode_s = f"{width}x{height}i@{hz_i}" if interlaced else f"{width}x{height}@{hz_i}"
        cmd = [*self._base_cmd(), "-s", f"{self.output}:{mode_s}"]
        self._mode_proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        time.sleep(0.4)
        return True, f"modetest {self.output}:{mode_s}"

    def set_dpms(self, on: bool) -> tuple[bool, str]:
        if not on:
            self.stop_image()
            return True, "modetest stopped"
        return True, "modetest ready"

    def show_image(self, png_path: str) -> tuple[bool, str]:
        # modetest outputs built-in SMPTE test bars unless an external KMS presenter is used.
        if shutil.which("kmsxx-show"):
            self.stop_image()
            self._viewer_proc = subprocess.Popen(
                ["kmsxx-show", "-c", self.output, png_path],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            time.sleep(0.4)
            return True, f"kmsxx-show on {self.output}"
        return False, "headless KMS image presentation requires kmsxx-show or compositor"


def create_display_driver(
    backend: str = "auto",
    output: str = "",
) -> DisplayDriver:
    """Instantiate the requested or auto-detected HDMI display driver."""
    choice = backend.lower().strip()
    if not output and choice in ("auto", "manual"):
        return ManualDriver(output="")
    if choice == "manual":
        return ManualDriver(output=output)
    if choice == "sway":
        return SwayDriver(output=output)
    if choice == "xrandr":
        return XrandrDriver(output=output)
    if choice == "kms":
        return KmsModetestDriver(output=output)

    # Auto-detect active display environment.
    if os.environ.get("SWAYSOCK") and shutil.which("swaymsg"):
        return SwayDriver(output=output)
    if os.environ.get("DISPLAY") and shutil.which("xrandr"):
        return XrandrDriver(output=output)
    if shutil.which("modetest"):
        return KmsModetestDriver(output=output)
    return ManualDriver(output=output)
