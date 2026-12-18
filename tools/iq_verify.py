#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Image Quality & Live Runtime Verification Tool for MS213x capture devices.

Pure Python 3 stdlib implementation (zero third-party packages). Pairs with
web/test-pattern.html and ms213xtool to mathematically detect capture-card
image-quality and runtime bugs:

- Hidden downscaling (1080p->720p->1080p, 1440p->1080p, H-halving 1920->960)
- Edge row/col cropping (e.g. 640x360 NV12 bottom-4-row clip, Q12 rounding)
- Black crush / white clip (Full 0..255 vs Limited 16..235 mismatch)
- BT.601 vs BT.709 color matrix drift
- Edge-ringing / sharpening overshoot halos
- Chroma 4:4:4 vs 4:2:2 / 4:2:0 subsampling loss
- Frame drops, duplicates, and rolling tears (16-bit barcode + sweep bar)
- Bit-exact hsdaoh 24-bit PRNG verification (xorshift32 seed 0x21315344)
- Exact A/V sync offset measurement (flash + 1 kHz Goertzel/RMS burst onset)
- Optional live register cross-check via ms213xtool
"""

from __future__ import annotations

import argparse
import glob
import io
import json
import math
import os
import struct
import subprocess
import sys
import unittest
import wave
import zlib
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple, Union

PRNG_SEED = 0x21315344

QUANT_LEVELS: Tuple[int, ...] = (
    0, 4, 8, 12, 16, 20, 24, 32, 64, 128, 192, 224,
    231, 235, 239, 243, 247, 251, 255,
)

KEY_QUANT_LEVELS: Tuple[int, ...] = (
    0, 4, 8, 12, 16, 20, 231, 235, 239, 243, 247, 251, 255,
)

COLOR_PATCHES: Tuple[Tuple[str, Tuple[int, int, int]], ...] = (
    ("red", (255, 0, 0)),
    ("green", (0, 255, 0)),
    ("blue", (0, 0, 255)),
    ("cyan", (0, 255, 255)),
    ("magenta", (255, 0, 255)),
    ("yellow", (255, 255, 0)),
    ("gray50", (128, 128, 128)),
    ("red75", (191, 0, 0)),
    ("green75", (0, 191, 0)),
    ("blue75", (0, 0, 191)),
)

SWEEP_STEPS = 60
BARCODE_BITS = 16
BARCODE_CELLS = BARCODE_BITS + 2  # [SYNC_WHITE, b15..b0, SYNC_BLACK]
REG_USB_RST_CTL = 0xF00B
REG_USB_RST_CTL_TX_CSC_BIT = 0x20

BG_GRAY = 24

# ITU-R matrix coefficients: (Kr, Kg, Kb)
MATRIX_COEFFS: Dict[str, Tuple[float, float, float]] = {
    "bt709": (0.2126, 0.7152, 0.0722),
    "bt601": (0.2990, 0.5870, 0.1140),
}


@dataclass(frozen=True)
class Rect:
    x: int
    y: int
    w: int
    h: int

    @property
    def x2(self) -> int:
        return self.x + self.w

    @property
    def y2(self) -> int:
        return self.y + self.h

    def inset(self, dx: int, dy: Optional[int] = None) -> "Rect":
        if dy is None:
            dy = dx
        dx = min(dx, max(0, (self.w - 2) // 2))
        dy = min(dy, max(0, (self.h - 2) // 2))
        return Rect(self.x + dx, self.y + dy, self.w - 2 * dx, self.h - 2 * dy)


@dataclass(frozen=True)
class PatternLayout:
    width: int
    height: int
    nyquist_h: Rect
    nyquist_v: Rect
    checkerboard: Rect
    chroma_v_rb: Rect
    chroma_h_rb: Rect
    quant_strip: Rect
    quant_patches: Tuple[Tuple[int, Rect], ...]
    color_strip: Rect
    color_patches: Tuple[Tuple[str, Tuple[int, int, int], Rect], ...]
    ringing_0_255: Rect
    ringing_64_192: Rect
    prng_strip: Rect
    barcode: Rect
    barcode_cells: Tuple[Rect, ...]
    sweep_bar: Rect
    sweep_bar_width: int

    def to_dict(self) -> dict:
        return {
            "width": self.width,
            "height": self.height,
            "nyquist_h": asdict(self.nyquist_h),
            "nyquist_v": asdict(self.nyquist_v),
            "checkerboard": asdict(self.checkerboard),
            "chroma_v_rb": asdict(self.chroma_v_rb),
            "chroma_h_rb": asdict(self.chroma_h_rb),
            "quant_strip": asdict(self.quant_strip),
            "quant_patches": [
                {"level": lv, **asdict(r)} for lv, r in self.quant_patches
            ],
            "color_strip": asdict(self.color_strip),
            "color_patches": [
                {"name": name, "rgb": list(rgb), **asdict(r)}
                for name, rgb, r in self.color_patches
            ],
            "ringing_0_255": asdict(self.ringing_0_255),
            "ringing_64_192": asdict(self.ringing_64_192),
            "prng_strip": asdict(self.prng_strip),
            "barcode": asdict(self.barcode),
            "sweep_bar": asdict(self.sweep_bar),
            "sweep_bar_width": self.sweep_bar_width,
        }


def _split_span(start: int, total: int, count: int, gap: int) -> List[Tuple[int, int]]:
    """Split a 1D integer span into `count` non-overlapping segments."""
    usable = total - gap * (count - 1)
    if usable < count:
        raise ValueError(f"Span too small ({total}) for {count} segments with gap {gap}")
    out: List[Tuple[int, int]] = []
    pos = start
    for i in range(count):
        seg = usable // count + (1 if i < (usable % count) else 0)
        out.append((pos, seg))
        pos += seg + gap
    return out


def layout(width: int, height: int) -> PatternLayout:
    """Compute exact deterministic pixel coordinates for generator and analyzer."""
    if width < 320 or height < 240:
        raise ValueError(f"Resolution {width}x{height} is below minimum 320x240")

    margin = max(6, min(width, height) // 60)
    gap = max(4, min(width, height) // 90)
    ix = margin
    iy = margin
    iw = width - 2 * margin
    ih = height - 2 * margin

    # Four horizontal bands covering the full interior without touching the 2px border.
    band_usable = ih - 3 * gap
    b0_h = (band_usable * 26) // 100
    b1_h = (band_usable * 24) // 100
    b2_h = (band_usable * 24) // 100
    b3_h = band_usable - b0_h - b1_h - b2_h

    b0_y = iy
    b1_y = b0_y + b0_h + gap
    b2_y = b1_y + b1_h + gap
    b3_y = b2_y + b2_h + gap

    # Band 0: 5 equal panels (Nyquist H/V, 1x1 checkerboard, R/B vertical & horizontal)
    b0_cols = _split_span(ix, iw, 5, gap)
    nyquist_h = Rect(b0_cols[0][0], b0_y, b0_cols[0][1], b0_h)
    nyquist_v = Rect(b0_cols[1][0], b0_y, b0_cols[1][1], b0_h)
    checkerboard = Rect(b0_cols[2][0], b0_y, b0_cols[2][1], b0_h)
    chroma_v_rb = Rect(b0_cols[3][0], b0_y, b0_cols[3][1], b0_h)
    chroma_h_rb = Rect(b0_cols[4][0], b0_y, b0_cols[4][1], b0_h)

    # Band 1: Quantization step patches (top) + Color matrix patches (bottom)
    sub_gap = max(2, gap // 2)
    q_h = (b1_h - sub_gap) // 2
    c_h = b1_h - sub_gap - q_h
    quant_strip = Rect(ix, b1_y, iw, q_h)
    color_strip = Rect(ix, b1_y + q_h + sub_gap, iw, c_h)

    q_spans = _split_span(ix, iw, len(QUANT_LEVELS), 0)
    quant_patches = tuple(
        (lv, Rect(px, quant_strip.y, pw, quant_strip.h))
        for lv, (px, pw) in zip(QUANT_LEVELS, q_spans)
    )

    c_spans = _split_span(ix, iw, len(COLOR_PATCHES), 0)
    color_patches = tuple(
        (name, rgb, Rect(px, color_strip.y, pw, color_strip.h))
        for (name, rgb), (px, pw) in zip(COLOR_PATCHES, c_spans)
    )

    # Band 2: Left half = ringing step edges (0->255 & 64->192), Right half = xorshift32 PRNG
    b2_halves = _split_span(ix, iw, 2, gap)
    ring_x, ring_w = b2_halves[0]
    prng_x, prng_w = b2_halves[1]
    r_h0 = (b2_h - sub_gap) // 2
    r_h1 = b2_h - sub_gap - r_h0
    # Make ringing rects even-width so exact midpoint transition is clean
    ring_w_even = ring_w - (ring_w % 2)
    ringing_0_255 = Rect(ring_x, b2_y, ring_w_even, r_h0)
    ringing_64_192 = Rect(ring_x, b2_y + r_h0 + sub_gap, ring_w_even, r_h1)
    prng_strip = Rect(prng_x, b2_y, prng_w, b2_h)

    # Band 3: 16-bit binary frame barcode (top) + moving tear-detection sweep bar (bottom)
    bc_h = ((b3_h - sub_gap) * 42) // 100
    sw_h = b3_h - sub_gap - bc_h
    barcode = Rect(ix, b3_y, iw, bc_h)
    bc_spans = _split_span(ix, iw, BARCODE_CELLS, 0)
    barcode_cells = tuple(Rect(px, barcode.y, pw, barcode.h) for px, pw in bc_spans)
    sweep_bar = Rect(ix, b3_y + bc_h + sub_gap, iw, sw_h)
    sweep_bar_width = max(8, sweep_bar.w // 32)

    return PatternLayout(
        width=width,
        height=height,
        nyquist_h=nyquist_h,
        nyquist_v=nyquist_v,
        checkerboard=checkerboard,
        chroma_v_rb=chroma_v_rb,
        chroma_h_rb=chroma_h_rb,
        quant_strip=quant_strip,
        quant_patches=quant_patches,
        color_strip=color_strip,
        color_patches=color_patches,
        ringing_0_255=ringing_0_255,
        ringing_64_192=ringing_64_192,
        prng_strip=prng_strip,
        barcode=barcode,
        barcode_cells=barcode_cells,
        sweep_bar=sweep_bar,
        sweep_bar_width=sweep_bar_width,
    )


def sweep_bar_x(lay: PatternLayout, frame_idx: int) -> int:
    """Deterministic left X pixel coordinate of the moving sweep bar."""
    travel = max(0, lay.sweep_bar.w - lay.sweep_bar_width)
    step = frame_idx % SWEEP_STEPS
    return lay.sweep_bar.x + (step * travel) // (SWEEP_STEPS - 1)


def generate_prng_bytes(width: int, height: int, seed: int = PRNG_SEED) -> bytes:
    """Generate deterministic xorshift32 RGB24 payload for a width x height patch."""
    count = width * height
    out = bytearray(count * 3)
    state = seed & 0xFFFFFFFF
    if state == 0:
        state = PRNG_SEED
    idx = 0
    for _ in range(count):
        state ^= (state << 13) & 0xFFFFFFFF
        state ^= state >> 17
        state ^= (state << 5) & 0xFFFFFFFF
        out[idx] = (state >> 16) & 0xFF
        out[idx + 1] = (state >> 8) & 0xFF
        out[idx + 2] = state & 0xFF
        idx += 3
    return bytes(out)


def _fill_rect(buf: bytearray, stride: int, rect: Rect, rgb: Tuple[int, int, int]) -> None:
    row = bytes(rgb) * rect.w
    x_off = rect.x * 3
    row_len = rect.w * 3
    for y in range(rect.y, rect.y2):
        off = y * stride + x_off
        buf[off:off + row_len] = row


def _fill_alternating_rows(
    buf: bytearray,
    stride: int,
    rect: Rect,
    rgb_even: Tuple[int, int, int],
    rgb_odd: Tuple[int, int, int],
) -> None:
    row_e = bytes(rgb_even) * rect.w
    row_o = bytes(rgb_odd) * rect.w
    x_off = rect.x * 3
    row_len = rect.w * 3
    for y in range(rect.y, rect.y2):
        off = y * stride + x_off
        buf[off:off + row_len] = row_e if (y & 1) == 0 else row_o


def _fill_alternating_cols(
    buf: bytearray,
    stride: int,
    rect: Rect,
    rgb_even: Tuple[int, int, int],
    rgb_odd: Tuple[int, int, int],
) -> None:
    pair = bytes(rgb_even) + bytes(rgb_odd)
    reps = (rect.w + 2) // 2
    full = pair * reps
    start_parity = rect.x & 1
    row = full[start_parity * 3:start_parity * 3 + rect.w * 3]
    x_off = rect.x * 3
    row_len = rect.w * 3
    for y in range(rect.y, rect.y2):
        off = y * stride + x_off
        buf[off:off + row_len] = row


def _fill_checkerboard(
    buf: bytearray,
    stride: int,
    rect: Rect,
    rgb0: Tuple[int, int, int],
    rgb1: Tuple[int, int, int],
) -> None:
    pair = bytes(rgb0) + bytes(rgb1)
    reps = (rect.w + 2) // 2
    full = pair * reps
    row_a = full[0:rect.w * 3]
    row_b = full[3:3 + rect.w * 3]
    x_off = rect.x * 3
    row_len = rect.w * 3
    x_par = rect.x & 1
    for y in range(rect.y, rect.y2):
        off = y * stride + x_off
        buf[off:off + row_len] = row_a if ((y + x_par) & 1) == 0 else row_b


def generate_frame_rgb24(width: int, height: int, frame_idx: int = 0) -> bytes:
    """Render a deterministic pixel-exact RGB24 diagnostic test frame."""
    lay = layout(width, height)
    stride = width * 3
    buf = bytearray(bytes((BG_GRAY, BG_GRAY, BG_GRAY)) * (width * height))

    # 1. Exact 1px white outer border + 1px black inner guard
    white_row = b"\xff\xff\xff" * width
    black_inner = b"\xff\xff\xff" + (b"\x00\x00\x00" * (width - 2)) + b"\xff\xff\xff"
    buf[0:stride] = white_row
    buf[(height - 1) * stride:height * stride] = white_row
    buf[stride:2 * stride] = black_inner
    buf[(height - 2) * stride:(height - 1) * stride] = black_inner
    for y in range(2, height - 2):
        off = y * stride
        buf[off:off + 6] = b"\xff\xff\xff\x00\x00\x00"
        buf[off + stride - 6:off + stride] = b"\x00\x00\x00\xff\xff\xff"

    # 2. 1px Nyquist gratings and 1x1 checkerboard
    _fill_alternating_rows(buf, stride, lay.nyquist_h, (255, 255, 255), (0, 0, 0))
    _fill_alternating_cols(buf, stride, lay.nyquist_v, (255, 255, 255), (0, 0, 0))
    _fill_checkerboard(buf, stride, lay.checkerboard, (255, 255, 255), (0, 0, 0))

    # 3. 1px R/B 4:4:4 chroma subsampling stripes
    _fill_alternating_cols(buf, stride, lay.chroma_v_rb, (255, 0, 0), (0, 0, 255))
    _fill_alternating_rows(buf, stride, lay.chroma_h_rb, (255, 0, 0), (0, 0, 255))

    # 4. Quantization range step patches
    for lv, rect in lay.quant_patches:
        _fill_rect(buf, stride, rect, (lv, lv, lv))

    # 5. Color matrix verification patches
    for _name, rgb, rect in lay.color_patches:
        _fill_rect(buf, stride, rect, rgb)

    # 6. Sharpness / ringing step-edge bars (0->255 and 64->192)
    half_w0 = lay.ringing_0_255.w // 2
    _fill_rect(buf, stride, Rect(lay.ringing_0_255.x, lay.ringing_0_255.y, half_w0, lay.ringing_0_255.h), (0, 0, 0))
    _fill_rect(buf, stride, Rect(lay.ringing_0_255.x + half_w0, lay.ringing_0_255.y, lay.ringing_0_255.w - half_w0, lay.ringing_0_255.h), (255, 255, 255))

    half_w1 = lay.ringing_64_192.w // 2
    _fill_rect(buf, stride, Rect(lay.ringing_64_192.x, lay.ringing_64_192.y, half_w1, lay.ringing_64_192.h), (64, 64, 64))
    _fill_rect(buf, stride, Rect(lay.ringing_64_192.x + half_w1, lay.ringing_64_192.y, lay.ringing_64_192.w - half_w1, lay.ringing_64_192.h), (192, 192, 192))

    # 7. Deterministic xorshift32 24-bit PRNG strip
    prng = generate_prng_bytes(lay.prng_strip.w, lay.prng_strip.h, PRNG_SEED)
    prng_row_len = lay.prng_strip.w * 3
    x_off = lay.prng_strip.x * 3
    for row_i in range(lay.prng_strip.h):
        dst = (lay.prng_strip.y + row_i) * stride + x_off
        src = row_i * prng_row_len
        buf[dst:dst + prng_row_len] = prng[src:src + prng_row_len]

    # 8. 16-bit binary frame barcode: [SYNC_WHITE, bit15..bit0, SYNC_BLACK]
    fid = frame_idx & 0xFFFF
    for cell_i, cell_rect in enumerate(lay.barcode_cells):
        if cell_i == 0:
            bit_val = 1
        elif cell_i == BARCODE_CELLS - 1:
            bit_val = 0
        else:
            bit_pos = BARCODE_BITS - cell_i
            bit_val = (fid >> bit_pos) & 1
        _fill_rect(buf, stride, cell_rect, (255, 255, 255) if bit_val else (0, 0, 0))

    # 9. Moving vertical sweep bar (catches rolling tears, drops, duplicates)
    _fill_rect(buf, stride, lay.sweep_bar, (0, 0, 0))
    bx = sweep_bar_x(lay, frame_idx)
    _fill_rect(buf, stride, Rect(bx, lay.sweep_bar.y, lay.sweep_bar_width, lay.sweep_bar.h), (255, 255, 255))

    return bytes(buf)


# ---------------------------------------------------------------------------
# Pure-stdlib lossless PNG codec (supports RGB, RGBA, Grayscale, filters 0..4)
# ---------------------------------------------------------------------------

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


def _png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type + data) & 0xFFFFFFFF
    return struct.pack(">I4s", len(data), chunk_type) + data + struct.pack(">I", crc)


def encode_png_bytes(rgb: bytes, width: int, height: int) -> bytes:
    """Encode RGB24 buffer as a lossless 8-bit RGB PNG."""
    expected = width * height * 3
    if len(rgb) != expected:
        raise ValueError(f"Expected {expected} bytes for {width}x{height} rgb24, got {len(rgb)}")
    stride = width * 3
    raw = bytearray((stride + 1) * height)
    mv = memoryview(rgb)
    for y in range(height):
        dst = y * (stride + 1)
        raw[dst] = 0
        raw[dst + 1:dst + 1 + stride] = mv[y * stride:(y + 1) * stride]
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return PNG_SIGNATURE + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def decode_png_bytes(data: bytes) -> Tuple[int, int, bytes]:
    """Decode an 8-bit non-interlaced PNG (Gray/RGB/RGBA) to (width, height, rgb24)."""
    if len(data) < 8 or data[:8] != PNG_SIGNATURE:
        raise ValueError("Invalid PNG signature")
    pos = 8
    width = height = 0
    bit_depth = color_type = interlace = -1
    idat_parts: List[bytes] = []
    saw_ihdr = False
    saw_iend = False

    while pos + 12 <= len(data):
        length, ctype = struct.unpack_from(">I4s", data, pos)
        pos += 8
        if pos + length + 4 > len(data):
            raise ValueError("Truncated PNG chunk")
        chunk_data = data[pos:pos + length]
        pos += length
        expected_crc = struct.unpack_from(">I", data, pos)[0]
        pos += 4
        actual_crc = zlib.crc32(ctype + chunk_data) & 0xFFFFFFFF
        if actual_crc != expected_crc:
            raise ValueError(f"PNG CRC mismatch in chunk {ctype!r}")

        if ctype == b"IHDR":
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(">IIBBBBB", chunk_data)
            if comp != 0 or filt != 0:
                raise ValueError("Unsupported PNG compression/filter method")
            saw_ihdr = True
        elif ctype == b"IDAT":
            idat_parts.append(chunk_data)
        elif ctype == b"IEND":
            saw_iend = True
            break

    if not saw_ihdr or not saw_iend:
        raise ValueError("Missing IHDR or IEND chunk in PNG")
    if bit_depth != 8 or interlace != 0:
        raise ValueError(f"Unsupported PNG bit_depth={bit_depth} interlace={interlace}")
    if color_type == 0:
        bpp = 1
    elif color_type == 2:
        bpp = 3
    elif color_type == 6:
        bpp = 4
    else:
        raise ValueError(f"Unsupported PNG color_type={color_type}")

    raw = zlib.decompress(b"".join(idat_parts))
    stride = width * bpp
    expected_raw = (stride + 1) * height
    if len(raw) != expected_raw:
        raise ValueError(f"PNG decompressed size mismatch: got {len(raw)}, expected {expected_raw}")

    recon = bytearray(stride * height)
    prev_row = bytes(stride)
    for y in range(height):
        row_start = y * (stride + 1)
        ftype = raw[row_start]
        src = raw[row_start + 1:row_start + 1 + stride]
        cur = bytearray(stride)
        if ftype == 0:
            cur[:] = src
        elif ftype == 1:
            for i in range(stride):
                left = cur[i - bpp] if i >= bpp else 0
                cur[i] = (src[i] + left) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                cur[i] = (src[i] + prev_row[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                left = cur[i - bpp] if i >= bpp else 0
                cur[i] = (src[i] + ((left + prev_row[i]) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                left = cur[i - bpp] if i >= bpp else 0
                up = prev_row[i]
                up_left = prev_row[i - bpp] if i >= bpp else 0
                cur[i] = (src[i] + _paeth(left, up, up_left)) & 0xFF
        else:
            raise ValueError(f"Unknown PNG filter type {ftype}")
        recon[y * stride:(y + 1) * stride] = cur
        prev_row = bytes(cur)

    if color_type == 2:
        return width, height, bytes(recon)
    if color_type == 6:
        rgb = bytearray(width * height * 3)
        rgb[0::3] = recon[0::4]
        rgb[1::3] = recon[1::4]
        rgb[2::3] = recon[2::4]
        return width, height, bytes(rgb)
    # color_type == 0 (grayscale)
    rgb = bytearray(width * height * 3)
    rgb[0::3] = recon
    rgb[1::3] = recon
    rgb[2::3] = recon
    return width, height, bytes(rgb)


# ---------------------------------------------------------------------------
# Pixel format conversions: bgr24, yuyv422, nv12 <-> rgb24
# ---------------------------------------------------------------------------

def _clamp_u8(v: int) -> int:
    if v < 0:
        return 0
    if v > 255:
        return 255
    return v


def _yuv_to_rgb_luts(matrix: str, color_range: str) -> Tuple[List[int], List[int], List[int], List[int], List[int]]:
    """Build Q16 fixed-point LUTs for fast exact YCbCr -> RGB conversion."""
    kr, kg, kb = MATRIX_COEFFS[matrix]
    y_scale = (255.0 / 219.0) if color_range == "limited" else 1.0
    c_scale = (255.0 / 224.0) if color_range == "limited" else 1.0
    y_off = 16.0 if color_range == "limited" else 0.0

    rv = 2.0 * (1.0 - kr) * c_scale
    bu = 2.0 * (1.0 - kb) * c_scale
    gu = -(2.0 * kb * (1.0 - kb) / kg) * c_scale
    gv = -(2.0 * kr * (1.0 - kr) / kg) * c_scale

    y_lut = [int(round((y - y_off) * y_scale * 65536.0)) for y in range(256)]
    cr_r = [int(round((v - 128) * rv * 65536.0)) for v in range(256)]
    cb_g = [int(round((u - 128) * gu * 65536.0)) for u in range(256)]
    cr_g = [int(round((v - 128) * gv * 65536.0)) for v in range(256)]
    cb_b = [int(round((u - 128) * bu * 65536.0)) for u in range(256)]
    return y_lut, cr_r, cb_g, cr_g, cb_b


def _rgb_to_yuv_coeffs(matrix: str, color_range: str) -> Tuple[float, float, float, float, float, float, float, float, float, float, float]:
    kr, kg, kb = MATRIX_COEFFS[matrix]
    y_scale = (219.0 / 255.0) if color_range == "limited" else 1.0
    c_scale = (224.0 / 255.0) if color_range == "limited" else 1.0
    y_off = 16.0 if color_range == "limited" else 0.0

    yr = kr * y_scale
    yg = kg * y_scale
    yb = kb * y_scale

    denom_u = 2.0 * (1.0 - kb)
    ur = (-kr / denom_u) * c_scale
    ug = (-kg / denom_u) * c_scale
    ub = ((1.0 - kb) / denom_u) * c_scale

    denom_v = 2.0 * (1.0 - kr)
    vr = ((1.0 - kr) / denom_v) * c_scale
    vg = (-kg / denom_v) * c_scale
    vb = (-kb / denom_v) * c_scale

    return yr, yg, yb, y_off, ur, ug, ub, vr, vg, vb, 128.0


def rgb_tuple_matrix_convert(
    rgb: Tuple[float, float, float],
    src_matrix: str,
    dst_matrix: str,
    color_range: str = "limited",
) -> Tuple[float, float, float]:
    """Simulate encoding RGB with src_matrix and decoding with dst_matrix."""
    r, g, b = rgb
    yr, yg, yb, y_off, ur, ug, ub, vr, vg, vb, c_off = _rgb_to_yuv_coeffs(src_matrix, color_range)
    y_val = max(0.0, min(255.0, yr * r + yg * g + yb * b + y_off))
    u_val = max(0.0, min(255.0, ur * r + ug * g + ub * b + c_off))
    v_val = max(0.0, min(255.0, vr * r + vg * g + vb * b + c_off))

    kr, kg, kb = MATRIX_COEFFS[dst_matrix]
    y_scale = (255.0 / 219.0) if color_range == "limited" else 1.0
    c_scale = (255.0 / 224.0) if color_range == "limited" else 1.0
    yd = (y_val - y_off) * y_scale
    ud = (u_val - 128.0) * c_scale
    vd = (v_val - 128.0) * c_scale

    ro = max(0.0, min(255.0, yd + 2.0 * (1.0 - kr) * vd))
    bo = max(0.0, min(255.0, yd + 2.0 * (1.0 - kb) * ud))
    go = max(
        0.0,
        min(
            255.0,
            yd - (2.0 * kb * (1.0 - kb) / kg) * ud - (2.0 * kr * (1.0 - kr) / kg) * vd,
        ),
    )
    return (ro, go, bo)


def rgb24_to_bgr24(rgb: bytes) -> bytes:
    out = bytearray(len(rgb))
    out[0::3] = rgb[2::3]
    out[1::3] = rgb[1::3]
    out[2::3] = rgb[0::3]
    return bytes(out)


def bgr24_to_rgb24(bgr: bytes) -> bytes:
    return rgb24_to_bgr24(bgr)


def rgb24_to_yuyv422(
    rgb: bytes,
    width: int,
    height: int,
    matrix: str = "bt709",
    color_range: str = "limited",
) -> bytes:
    if width % 2 != 0:
        raise ValueError("yuyv422 requires even width")
    yr, yg, yb, y_off, ur, ug, ub, vr, vg, vb, c_off = _rgb_to_yuv_coeffs(matrix, color_range)
    yr_l = [yr * i for i in range(256)]
    yg_l = [yg * i for i in range(256)]
    yb_l = [yb * i for i in range(256)]
    ur_l = [ur * i for i in range(256)]
    ug_l = [ug * i for i in range(256)]
    ub_l = [ub * i for i in range(256)]
    vr_l = [vr * i for i in range(256)]
    vg_l = [vg * i for i in range(256)]
    vb_l = [vb * i for i in range(256)]

    out = bytearray(width * height * 2)
    dst = 0
    src = 0
    total_pairs = (width * height) // 2
    for _ in range(total_pairs):
        r0 = rgb[src]
        g0 = rgb[src + 1]
        b0 = rgb[src + 2]
        r1 = rgb[src + 3]
        g1 = rgb[src + 4]
        b1 = rgb[src + 5]
        src += 6

        y0 = int(yr_l[r0] + yg_l[g0] + yb_l[b0] + y_off + 0.5)
        y1 = int(yr_l[r1] + yg_l[g1] + yb_l[b1] + y_off + 0.5)
        u_val = int(0.5 * (ur_l[r0] + ug_l[g0] + ub_l[b0] + ur_l[r1] + ug_l[g1] + ub_l[b1]) + c_off + 0.5)
        v_val = int(0.5 * (vr_l[r0] + vg_l[g0] + vb_l[b0] + vr_l[r1] + vg_l[g1] + vb_l[b1]) + c_off + 0.5)

        out[dst] = 0 if y0 < 0 else (255 if y0 > 255 else y0)
        out[dst + 1] = 0 if u_val < 0 else (255 if u_val > 255 else u_val)
        out[dst + 2] = 0 if y1 < 0 else (255 if y1 > 255 else y1)
        out[dst + 3] = 0 if v_val < 0 else (255 if v_val > 255 else v_val)
        dst += 4
    return bytes(out)


def yuyv422_to_rgb24(
    yuyv: bytes,
    width: int,
    height: int,
    matrix: str = "bt709",
    color_range: str = "limited",
) -> bytes:
    if width % 2 != 0:
        raise ValueError("yuyv422 requires even width")
    expected = width * height * 2
    if len(yuyv) != expected:
        raise ValueError(f"Expected {expected} bytes for {width}x{height} yuyv422, got {len(yuyv)}")
    y_lut, cr_r, cb_g, cr_g, cb_b = _yuv_to_rgb_luts(matrix, color_range)
    out = bytearray(width * height * 3)
    src = 0
    dst = 0
    total_pairs = (width * height) // 2
    for _ in range(total_pairs):
        y0 = y_lut[yuyv[src]]
        u = yuyv[src + 1]
        y1 = y_lut[yuyv[src + 2]]
        v = yuyv[src + 3]
        src += 4

        dr = cr_r[v]
        dg = cb_g[u] + cr_g[v]
        db = cb_b[u]

        r0 = (y0 + dr + 32768) >> 16
        g0 = (y0 + dg + 32768) >> 16
        b0 = (y0 + db + 32768) >> 16
        r1 = (y1 + dr + 32768) >> 16
        g1 = (y1 + dg + 32768) >> 16
        b1 = (y1 + db + 32768) >> 16

        out[dst] = 0 if r0 < 0 else (255 if r0 > 255 else r0)
        out[dst + 1] = 0 if g0 < 0 else (255 if g0 > 255 else g0)
        out[dst + 2] = 0 if b0 < 0 else (255 if b0 > 255 else b0)
        out[dst + 3] = 0 if r1 < 0 else (255 if r1 > 255 else r1)
        out[dst + 4] = 0 if g1 < 0 else (255 if g1 > 255 else g1)
        out[dst + 5] = 0 if b1 < 0 else (255 if b1 > 255 else b1)
        dst += 6
    return bytes(out)


def rgb24_to_nv12(
    rgb: bytes,
    width: int,
    height: int,
    matrix: str = "bt709",
    color_range: str = "limited",
) -> bytes:
    if (width % 2) != 0 or (height % 2) != 0:
        raise ValueError("nv12 requires even width and height")
    yr, yg, yb, y_off, ur, ug, ub, vr, vg, vb, c_off = _rgb_to_yuv_coeffs(matrix, color_range)
    yr_l = [yr * i for i in range(256)]
    yg_l = [yg * i for i in range(256)]
    yb_l = [yb * i for i in range(256)]
    ur_l = [ur * i for i in range(256)]
    ug_l = [ug * i for i in range(256)]
    ub_l = [ub * i for i in range(256)]
    vr_l = [vr * i for i in range(256)]
    vg_l = [vg * i for i in range(256)]
    vb_l = [vb * i for i in range(256)]

    y_size = width * height
    out = bytearray(y_size + (y_size // 2))
    stride = width * 3

    # Fill Y plane
    dst_y = 0
    src = 0
    for _ in range(y_size):
        yv = int(yr_l[rgb[src]] + yg_l[rgb[src + 1]] + yb_l[rgb[src + 2]] + y_off + 0.5)
        out[dst_y] = 0 if yv < 0 else (255 if yv > 255 else yv)
        dst_y += 1
        src += 3

    # Fill interleaved UV plane (2x2 box average)
    dst_uv = y_size
    for y in range(0, height, 2):
        row0 = y * stride
        row1 = (y + 1) * stride
        for x in range(0, width, 2):
            o00 = row0 + x * 3
            o01 = o00 + 3
            o10 = row1 + x * 3
            o11 = o10 + 3

            u_sum = (
                ur_l[rgb[o00]] + ug_l[rgb[o00 + 1]] + ub_l[rgb[o00 + 2]]
                + ur_l[rgb[o01]] + ug_l[rgb[o01 + 1]] + ub_l[rgb[o01 + 2]]
                + ur_l[rgb[o10]] + ug_l[rgb[o10 + 1]] + ub_l[rgb[o10 + 2]]
                + ur_l[rgb[o11]] + ug_l[rgb[o11 + 1]] + ub_l[rgb[o11 + 2]]
            )
            v_sum = (
                vr_l[rgb[o00]] + vg_l[rgb[o00 + 1]] + vb_l[rgb[o00 + 2]]
                + vr_l[rgb[o01]] + vg_l[rgb[o01 + 1]] + vb_l[rgb[o01 + 2]]
                + vr_l[rgb[o10]] + vg_l[rgb[o10 + 1]] + vb_l[rgb[o10 + 2]]
                + vr_l[rgb[o11]] + vg_l[rgb[o11 + 1]] + vb_l[rgb[o11 + 2]]
            )
            uv_u = int(0.25 * u_sum + c_off + 0.5)
            uv_v = int(0.25 * v_sum + c_off + 0.5)
            out[dst_uv] = 0 if uv_u < 0 else (255 if uv_u > 255 else uv_u)
            out[dst_uv + 1] = 0 if uv_v < 0 else (255 if uv_v > 255 else uv_v)
            dst_uv += 2
    return bytes(out)


def nv12_to_rgb24(
    nv12: bytes,
    width: int,
    height: int,
    matrix: str = "bt709",
    color_range: str = "limited",
) -> bytes:
    if (width % 2) != 0 or (height % 2) != 0:
        raise ValueError("nv12 requires even width and height")
    y_size = width * height
    expected = y_size + (y_size // 2)
    if len(nv12) != expected:
        raise ValueError(f"Expected {expected} bytes for {width}x{height} nv12, got {len(nv12)}")

    y_lut, cr_r, cb_g, cr_g, cb_b = _yuv_to_rgb_luts(matrix, color_range)
    out = bytearray(width * height * 3)
    uv_base = y_size
    for y in range(height):
        y_row = y * width
        uv_row = uv_base + (y >> 1) * width
        dst = y * width * 3
        for x in range(0, width, 2):
            u = nv12[uv_row + x]
            v = nv12[uv_row + x + 1]
            dr = cr_r[v]
            dg = cb_g[u] + cr_g[v]
            db = cb_b[u]

            y0 = y_lut[nv12[y_row + x]]
            y1 = y_lut[nv12[y_row + x + 1]]

            r0 = (y0 + dr + 32768) >> 16
            g0 = (y0 + dg + 32768) >> 16
            b0 = (y0 + db + 32768) >> 16
            r1 = (y1 + dr + 32768) >> 16
            g1 = (y1 + dg + 32768) >> 16
            b1 = (y1 + db + 32768) >> 16

            out[dst] = 0 if r0 < 0 else (255 if r0 > 255 else r0)
            out[dst + 1] = 0 if g0 < 0 else (255 if g0 > 255 else g0)
            out[dst + 2] = 0 if b0 < 0 else (255 if b0 > 255 else b0)
            out[dst + 3] = 0 if r1 < 0 else (255 if r1 > 255 else r1)
            out[dst + 4] = 0 if g1 < 0 else (255 if g1 > 255 else g1)
            out[dst + 5] = 0 if b1 < 0 else (255 if b1 > 255 else b1)
            dst += 6
    return bytes(out)


def frame_size_bytes(width: int, height: int, pixfmt: str) -> int:
    if pixfmt in ("rgb24", "bgr24"):
        return width * height * 3
    if pixfmt == "yuyv422":
        return width * height * 2
    if pixfmt == "nv12":
        return (width * height * 3) // 2
    raise ValueError(f"Unsupported raw pixfmt: {pixfmt}")


def raw_frame_to_rgb24(
    raw: bytes,
    width: int,
    height: int,
    pixfmt: str,
    matrix: str = "bt709",
    color_range: str = "limited",
) -> bytes:
    if pixfmt == "rgb24":
        return raw
    if pixfmt == "bgr24":
        return bgr24_to_rgb24(raw)
    if pixfmt == "yuyv422":
        return yuyv422_to_rgb24(raw, width, height, matrix=matrix, color_range=color_range)
    if pixfmt == "nv12":
        return nv12_to_rgb24(raw, width, height, matrix=matrix, color_range=color_range)
    raise ValueError(f"Unsupported pixfmt: {pixfmt}")


def rgb24_to_raw_frame(
    rgb: bytes,
    width: int,
    height: int,
    pixfmt: str,
    matrix: str = "bt709",
    color_range: str = "limited",
) -> bytes:
    if pixfmt == "rgb24":
        return rgb
    if pixfmt == "bgr24":
        return rgb24_to_bgr24(rgb)
    if pixfmt == "yuyv422":
        return rgb24_to_yuyv422(rgb, width, height, matrix=matrix, color_range=color_range)
    if pixfmt == "nv12":
        return rgb24_to_nv12(rgb, width, height, matrix=matrix, color_range=color_range)
    raise ValueError(f"Unsupported pixfmt: {pixfmt}")


# ---------------------------------------------------------------------------
# Analysis primitives
# ---------------------------------------------------------------------------

def _luma_bt709(r: int, g: int, b: int) -> float:
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def _rect_mean_rgb(rgb: bytes, stride: int, rect: Rect) -> Tuple[float, float, float]:
    r_sum = g_sum = b_sum = 0
    x_off = rect.x * 3
    row_len = rect.w * 3
    for y in range(rect.y, rect.y2):
        off = y * stride + x_off
        sl = rgb[off:off + row_len]
        r_sum += sum(sl[0::3])
        g_sum += sum(sl[1::3])
        b_sum += sum(sl[2::3])
    n = max(1, rect.w * rect.h)
    return (r_sum / n, g_sum / n, b_sum / n)


def _row_luma_stats(rgb: bytes, stride: int, y: int, x0: int, x1: int) -> Tuple[float, float, float]:
    """Return (mean_luma, frac_white>=200, frac_black<=55) on a horizontal segment."""
    off = y * stride + x0 * 3
    n = x1 - x0
    l_sum = 0.0
    n_white = 0
    n_black = 0
    for i in range(n):
        p = off + i * 3
        lv = 0.2126 * rgb[p] + 0.7152 * rgb[p + 1] + 0.0722 * rgb[p + 2]
        l_sum += lv
        if lv >= 200.0:
            n_white += 1
        elif lv <= 55.0:
            n_black += 1
    return (l_sum / max(1, n), n_white / max(1, n), n_black / max(1, n))


def _col_luma_stats(rgb: bytes, stride: int, x: int, y0: int, y1: int) -> Tuple[float, float, float]:
    """Return (mean_luma, frac_white>=200, frac_black<=55) on a vertical segment."""
    n = y1 - y0
    l_sum = 0.0
    n_white = 0
    n_black = 0
    x_off = x * 3
    for y in range(y0, y1):
        p = y * stride + x_off
        lv = 0.2126 * rgb[p] + 0.7152 * rgb[p + 1] + 0.0722 * rgb[p + 2]
        l_sum += lv
        if lv >= 200.0:
            n_white += 1
        elif lv <= 55.0:
            n_black += 1
    return (l_sum / max(1, n), n_white / max(1, n), n_black / max(1, n))


def _check_border_1px(rgb: bytes, width: int, height: int) -> dict:
    stride = width * 3
    top_m, top_wf, _ = _row_luma_stats(rgb, stride, 0, 0, width)
    bot_m, bot_wf, _ = _row_luma_stats(rgb, stride, height - 1, 0, width)
    left_m, left_wf, _ = _col_luma_stats(rgb, stride, 0, 0, height)
    right_m, right_wf, _ = _col_luma_stats(rgb, stride, width - 1, 0, height)

    top_gm, _, top_bf = _row_luma_stats(rgb, stride, 1, 1, width - 1)
    bot_gm, _, bot_bf = _row_luma_stats(rgb, stride, height - 2, 1, width - 1)
    left_gm, _, left_bf = _col_luma_stats(rgb, stride, 1, 1, height - 1)
    right_gm, _, right_bf = _col_luma_stats(rgb, stride, width - 2, 1, height - 1)

    scan_max = min(16, height // 8, width // 8)
    clipped: Dict[str, int] = {"top": 0, "bottom": 0, "left": 0, "right": 0}

    def _scan_edge_clip(is_row: bool, reverse: bool) -> int:
        # Count contiguous missing/zeroed rows/cols before finding bright/active content
        limit = height if is_row else width
        count = 0
        for d in range(scan_max):
            idx = (limit - 1 - d) if reverse else d
            if is_row:
                m, wf, _ = _row_luma_stats(rgb, stride, idx, 2, width - 2)
            else:
                m, wf, _ = _col_luma_stats(rgb, stride, idx, 2, height - 2)
            if wf >= 0.90:
                return d
            if m <= 8.0:
                count += 1
        return max(1, count)

    failed_edges: List[str] = []
    if top_m < 200.0 or top_wf < 0.95 or top_gm > 55.0 or top_bf < 0.95:
        failed_edges.append("top")
        clipped["top"] = _scan_edge_clip(True, False)
    if bot_m < 200.0 or bot_wf < 0.95 or bot_gm > 55.0 or bot_bf < 0.95:
        failed_edges.append("bottom")
        clipped["bottom"] = _scan_edge_clip(True, True)
    if left_m < 200.0 or left_wf < 0.95 or left_gm > 55.0 or left_bf < 0.95:
        failed_edges.append("left")
        clipped["left"] = _scan_edge_clip(False, False)
    if right_m < 200.0 or right_wf < 0.95 or right_gm > 55.0 or right_bf < 0.95:
        failed_edges.append("right")
        clipped["right"] = _scan_edge_clip(False, True)

    passed = len(failed_edges) == 0
    diag = "ok"
    if not passed:
        parts = [f"{e} (est_clip={clipped[e]}px)" for e in failed_edges]
        diag = "edge border/guard failure on " + ", ".join(parts)

    return {
        "passed": passed,
        "diagnostic": diag,
        "failed_edges": failed_edges,
        "clipped_px": clipped,
        "outer_luma": {
            "top": round(top_m, 2),
            "bottom": round(bot_m, 2),
            "left": round(left_m, 2),
            "right": round(right_m, 2),
        },
        "guard_luma": {
            "top": round(top_gm, 2),
            "bottom": round(bot_gm, 2),
            "left": round(left_gm, 2),
            "right": round(right_gm, 2),
        },
    }


def _rect_luma_grid(rgb: bytes, stride: int, rect: Rect) -> List[List[float]]:
    rows: List[List[float]] = []
    x_off = rect.x * 3
    w = rect.w
    for y in range(rect.y, rect.y2):
        off = y * stride + x_off
        row = [
            0.2126 * rgb[off + i * 3] + 0.7152 * rgb[off + i * 3 + 1] + 0.0722 * rgb[off + i * 3 + 2]
            for i in range(w)
        ]
        rows.append(row)
    return rows


def _mean_adj_h_contrast(grid: List[List[float]]) -> float:
    total = 0.0
    count = 0
    for row in grid:
        for i in range(len(row) - 1):
            total += abs(row[i] - row[i + 1])
        count += max(0, len(row) - 1)
    return total / max(1, count)


def _mean_adj_v_contrast(grid: List[List[float]]) -> float:
    total = 0.0
    count = 0
    for r_i in range(len(grid) - 1):
        r0 = grid[r_i]
        r1 = grid[r_i + 1]
        for x in range(len(r0)):
            total += abs(r0[x] - r1[x])
        count += len(r0)
    return total / max(1, count)


def _check_nyquist(rgb: bytes, stride: int, lay: PatternLayout) -> Tuple[dict, dict, dict]:
    inset_h = lay.nyquist_h.inset(max(4, lay.nyquist_h.w // 10), max(4, lay.nyquist_h.h // 10))
    inset_v = lay.nyquist_v.inset(max(4, lay.nyquist_v.w // 10), max(4, lay.nyquist_v.h // 10))
    inset_c = lay.checkerboard.inset(max(4, lay.checkerboard.w // 10), max(4, lay.checkerboard.h // 10))

    # nyquist_h has alternating horizontal rows (measures vertical resolution)
    c_h = _mean_adj_v_contrast(_rect_luma_grid(rgb, stride, inset_h))
    # nyquist_v has alternating vertical columns (measures horizontal resolution)
    c_v = _mean_adj_h_contrast(_rect_luma_grid(rgb, stride, inset_v))

    cb_grid = _rect_luma_grid(rgb, stride, inset_c)
    cb_h = _mean_adj_h_contrast(cb_grid)
    cb_v = _mean_adj_v_contrast(cb_grid)
    cb_min = min(cb_h, cb_v)

    thresh = 180.0
    pass_h = c_h >= thresh
    pass_v = c_v >= thresh
    pass_cb = cb_min >= thresh

    diag_h = "ok" if pass_h else "possible hidden vertical downscale (e.g. 1080p->720p or 1440p->1080p)"
    if not pass_v:
        if pass_h:
            diag_v = "possible hidden horizontal downscale or H-halving (e.g. 1920->960)"
        else:
            diag_v = "possible hidden downscale (e.g. 1080p->720p or H-halving)"
    else:
        diag_v = "ok"

    diag_cb = "ok" if pass_cb else "possible hidden downscale (1x1 checkerboard contrast collapsed)"

    res_h = {
        "passed": pass_h,
        "contrast": round(c_h, 2),
        "threshold": thresh,
        "diagnostic": diag_h,
    }
    res_v = {
        "passed": pass_v,
        "contrast": round(c_v, 2),
        "threshold": thresh,
        "diagnostic": diag_v,
    }
    res_cb = {
        "passed": pass_cb,
        "contrast": round(cb_min, 2),
        "h_contrast": round(cb_h, 2),
        "v_contrast": round(cb_v, 2),
        "threshold": thresh,
        "diagnostic": diag_cb,
    }
    return res_h, res_v, res_cb


def _check_quantization_range(rgb: bytes, stride: int, lay: PatternLayout) -> dict:
    measured: Dict[int, float] = {}
    max_err = 0.0
    for lv, rect in lay.quant_patches:
        inner = rect.inset(max(2, rect.w // 5), max(2, rect.h // 5))
        r, g, b = _rect_mean_rgb(rgb, stride, inner)
        luma = 0.2126 * r + 0.7152 * g + 0.0722 * b
        measured[lv] = round(luma, 2)
        err = abs(luma - lv)
        if err > max_err:
            max_err = err

    black_crush = (
        measured[0] >= 10.0
        or (measured[16] - measured[0]) < 8.0
        or (measured[12] - measured[0]) < 5.0
    )
    white_clip = (
        measured[255] <= 245.0
        or (measured[255] - measured[235]) < 10.0
        or (measured[255] - measured[239]) < 7.0
    )
    linear_fail = max_err > 12.0

    passed = (not black_crush) and (not white_clip) and (not linear_fail)
    reasons: List[str] = []
    if black_crush:
        reasons.append(f"black crush detected (level0={measured[0]}, level16={measured[16]})")
    if white_clip:
        reasons.append(f"white clip detected (level235={measured[235]}, level255={measured[255]})")
    if linear_fail and not reasons:
        reasons.append(f"level linearity drift (max_err={round(max_err, 2)})")

    key_levels = {str(k): measured[k] for k in KEY_QUANT_LEVELS}
    return {
        "passed": passed,
        "black_crush": black_crush,
        "white_clip": white_clip,
        "max_level_error": round(max_err, 2),
        "key_levels": key_levels,
        "all_levels": {str(k): v for k, v in measured.items()},
        "diagnostic": "ok" if passed else "; ".join(reasons),
    }


def _check_color_matrix(rgb: bytes, stride: int, lay: PatternLayout) -> dict:
    patch_results: Dict[str, dict] = {}
    max_ch_err = 0.0
    l2_sum = 0.0

    # Compare observed colors against identity, BT.601->BT.709, and BT.709->BT.601 hypotheses
    err_ident = 0.0
    err_601_as_709 = 0.0
    err_709_as_601 = 0.0

    for name, ref_rgb, rect in lay.color_patches:
        inner = rect.inset(max(3, rect.w // 5), max(3, rect.h // 5))
        obs = _rect_mean_rgb(rgb, stride, inner)
        dr = obs[0] - ref_rgb[0]
        dg = obs[1] - ref_rgb[1]
        db = obs[2] - ref_rgb[2]
        ch_err = max(abs(dr), abs(dg), abs(db))
        l2 = math.sqrt(dr * dr + dg * dg + db * db)
        if ch_err > max_ch_err:
            max_ch_err = ch_err
        l2_sum += l2
        err_ident += l2

        pred_601_709 = rgb_tuple_matrix_convert(ref_rgb, "bt601", "bt709", "limited")
        pred_709_601 = rgb_tuple_matrix_convert(ref_rgb, "bt709", "bt601", "limited")
        err_601_as_709 += math.sqrt(
            (obs[0] - pred_601_709[0]) ** 2
            + (obs[1] - pred_601_709[1]) ** 2
            + (obs[2] - pred_601_709[2]) ** 2
        )
        err_709_as_601 += math.sqrt(
            (obs[0] - pred_709_601[0]) ** 2
            + (obs[1] - pred_709_601[1]) ** 2
            + (obs[2] - pred_709_601[2]) ** 2
        )

        patch_results[name] = {
            "expected": list(ref_rgb),
            "measured": [round(obs[0], 2), round(obs[1], 2), round(obs[2], 2)],
            "max_channel_err": round(ch_err, 2),
            "l2_err": round(l2, 2),
        }

    mean_l2 = l2_sum / max(1, len(lay.color_patches))
    thresh = 12.0
    passed = max_ch_err <= thresh

    matrix_diagnosis = "matched"
    diag = "ok"
    if not passed:
        if err_601_as_709 < err_ident * 0.45 and err_601_as_709 < err_709_as_601:
            matrix_diagnosis = "bt601_decoded_as_bt709"
            diag = "color matrix mismatch: BT.601 signal decoded with BT.709 matrix"
        elif err_709_as_601 < err_ident * 0.45 and err_709_as_601 < err_601_as_709:
            matrix_diagnosis = "bt709_decoded_as_bt601"
            diag = "color matrix mismatch: BT.709 signal decoded with BT.601 matrix"
        else:
            matrix_diagnosis = "unknown_color_drift"
            diag = f"color error exceeded threshold (max_channel_err={round(max_ch_err, 2)})"

    return {
        "passed": passed,
        "max_channel_err": round(max_ch_err, 2),
        "mean_l2_err": round(mean_l2, 2),
        "threshold": thresh,
        "matrix_diagnosis": matrix_diagnosis,
        "diagnostic": diag,
        "patches": patch_results,
    }


def _analyze_step_edge(rgb: bytes, stride: int, rect: Rect) -> Tuple[float, float, float, float]:
    """Return (base_low, base_high, undershoot, overshoot) for a horizontal step edge."""
    inner = rect.inset(0, max(3, rect.h // 6))
    w = inner.w
    h = inner.h
    edge = w // 2
    ring_w = max(4, min(16, edge // 3))
    flat_margin = max(2, min(8, edge // 8))

    # Build vertically averaged 1D horizontal luma profile
    prof = [0.0] * w
    x_off = inner.x * 3
    for y in range(inner.y, inner.y2):
        off = y * stride + x_off
        for i in range(w):
            p = off + i * 3
            prof[i] += 0.2126 * rgb[p] + 0.7152 * rgb[p + 1] + 0.0722 * rgb[p + 2]
    inv_h = 1.0 / max(1, h)
    prof = [v * inv_h for v in prof]

    # Far flat plateaus away from the edge
    low_flat = prof[flat_margin:max(flat_margin + 1, edge - ring_w)]
    high_flat = prof[min(w - flat_margin - 1, edge + ring_w):max(w - flat_margin, edge + ring_w + 1)]
    base_low = sum(low_flat) / max(1, len(low_flat))
    base_high = sum(high_flat) / max(1, len(high_flat))

    near_low = prof[max(0, edge - ring_w):edge]
    near_high = prof[edge:min(w, edge + ring_w)]

    undershoot = max(0.0, base_low - min(near_low)) if near_low else 0.0
    overshoot = max(0.0, max(near_high) - base_high) if near_high else 0.0
    return (base_low, base_high, undershoot, overshoot)


def _check_ringing_overshoot(rgb: bytes, stride: int, lay: PatternLayout) -> dict:
    low64, high192, under64, over192 = _analyze_step_edge(rgb, stride, lay.ringing_64_192)
    low0, high255, under0, over255 = _analyze_step_edge(rgb, stride, lay.ringing_0_255)

    max_overshoot = max(under64, over192, under0, over255)
    thresh = 2.5
    passed = max_overshoot <= thresh
    diag = "ok"
    if not passed:
        diag = (
            f"sharpening ringing halo detected on 64->192 edge "
            f"(undershoot={round(under64, 2)}, overshoot={round(over192, 2)})"
        )
    return {
        "passed": passed,
        "max_overshoot": round(max_overshoot, 2),
        "threshold": thresh,
        "edge_64_192": {
            "base_low": round(low64, 2),
            "base_high": round(high192, 2),
            "undershoot": round(under64, 2),
            "overshoot": round(over192, 2),
        },
        "edge_0_255": {
            "base_low": round(low0, 2),
            "base_high": round(high255, 2),
            "undershoot": round(under0, 2),
            "overshoot": round(over255, 2),
        },
        "diagnostic": diag,
    }


def _check_chroma_444(rgb: bytes, stride: int, lay: PatternLayout) -> dict:
    # Vertical 1px R/B columns: tests horizontal chroma separation (lost in 4:2:2 and 4:2:0)
    iv = lay.chroma_v_rb.inset(max(4, lay.chroma_v_rb.w // 10), max(4, lay.chroma_v_rb.h // 10))
    v_total = 0.0
    v_cnt = 0
    for y in range(iv.y, iv.y2):
        off = y * stride + iv.x * 3
        prev_c = rgb[off] - rgb[off + 2]
        for i in range(1, iv.w):
            p = off + i * 3
            cur_c = rgb[p] - rgb[p + 2]
            v_total += abs(cur_c - prev_c)
            prev_c = cur_c
        v_cnt += max(0, iv.w - 1)
    v_sep = (v_total / max(1, v_cnt)) * 0.5

    # Horizontal 1px R/B rows: tests vertical chroma separation (kept in 4:2:2, lost in 4:2:0)
    ih = lay.chroma_h_rb.inset(max(4, lay.chroma_h_rb.w // 10), max(4, lay.chroma_h_rb.h // 10))
    h_total = 0.0
    h_cnt = 0
    prev_row_c: Optional[List[int]] = None
    for y in range(ih.y, ih.y2):
        off = y * stride + ih.x * 3
        cur_row_c = [rgb[off + i * 3] - rgb[off + i * 3 + 2] for i in range(ih.w)]
        if prev_row_c is not None:
            for a, b in zip(prev_row_c, cur_row_c):
                h_total += abs(a - b)
            h_cnt += ih.w
        prev_row_c = cur_row_c
    h_sep = (h_total / max(1, h_cnt)) * 0.5

    thresh = 180.0
    if v_sep >= thresh and h_sep >= thresh:
        subsampling = "4:4:4"
        passed = True
        diag = "ok"
    elif v_sep < thresh and h_sep >= thresh:
        subsampling = "4:2:2"
        passed = False
        diag = "4:2:2 horizontal chroma subsampling detected (1px vertical R/B stripes collapsed)"
    elif v_sep < thresh and h_sep < thresh:
        subsampling = "4:2:0"
        passed = False
        diag = "4:2:0 chroma subsampling detected (both vertical and horizontal 1px R/B stripes collapsed)"
    else:
        subsampling = "4:4:0"
        passed = False
        diag = "vertical chroma subsampling detected (1px horizontal R/B stripes collapsed)"

    return {
        "passed": passed,
        "detected_subsampling": subsampling,
        "v_stripe_separation": round(v_sep, 2),
        "h_stripe_separation": round(h_sep, 2),
        "threshold": thresh,
        "diagnostic": diag,
    }


def _bit_count(v: int) -> int:
    if hasattr(int, "bit_count"):
        return v.bit_count()
    return bin(v).count("1")


def _check_bit_exact_prng(rgb: bytes, stride: int, lay: PatternLayout) -> dict:
    rect = lay.prng_strip
    expected = generate_prng_bytes(rect.w, rect.h, PRNG_SEED)
    row_len = rect.w * 3
    x_off = rect.x * 3

    mismatched_pixels = 0
    mismatched_bytes = 0
    bit_errors = 0
    max_diff = 0

    for row_i in range(rect.h):
        dst = (rect.y + row_i) * stride + x_off
        src = row_i * row_len
        actual_row = rgb[dst:dst + row_len]
        exp_row = expected[src:src + row_len]
        if actual_row == exp_row:
            continue
        for px in range(rect.w):
            o = px * 3
            px_bad = False
            for c in range(3):
                a = actual_row[o + c]
                e = exp_row[o + c]
                if a != e:
                    px_bad = True
                    mismatched_bytes += 1
                    bit_errors += _bit_count(a ^ e)
                    d = abs(a - e)
                    if d > max_diff:
                        max_diff = d
            if px_bad:
                mismatched_pixels += 1

    total_pixels = rect.w * rect.h
    total_bits = total_pixels * 24
    passed = bit_errors == 0
    diag = "ok" if passed else f"{bit_errors} bit errors across {mismatched_pixels}/{total_pixels} pixels"
    return {
        "passed": passed,
        "seed": f"0x{PRNG_SEED:08X}",
        "total_pixels": total_pixels,
        "total_bits": total_bits,
        "mismatched_pixels": mismatched_pixels,
        "mismatched_bytes": mismatched_bytes,
        "bit_errors": bit_errors,
        "max_channel_diff": max_diff,
        "diagnostic": diag,
    }


def _decode_frame_barcode(rgb: bytes, stride: int, lay: PatternLayout) -> dict:
    cell_lumas: List[float] = []
    for cell in lay.barcode_cells:
        inner = cell.inset(max(2, cell.w // 4), max(2, cell.h // 4))
        r, g, b = _rect_mean_rgb(rgb, stride, inner)
        cell_lumas.append(_luma_bt709(r, g, b))

    sync_white = cell_lumas[0]
    sync_black = cell_lumas[-1]
    sync_ok = (sync_white >= 180.0) and (sync_black <= 75.0)
    thresh = 0.5 * (sync_white + sync_black)

    frame_id = 0
    min_margin = 255.0
    for lv in cell_lumas[1:-1]:
        margin = abs(lv - thresh)
        if margin < min_margin:
            min_margin = margin
        frame_id = (frame_id << 1) | (1 if lv >= thresh else 0)

    valid = sync_ok and (min_margin >= 30.0)
    return {
        "valid": valid,
        "frame_id": frame_id,
        "sync_white": round(sync_white, 2),
        "sync_black": round(sync_black, 2),
        "min_bit_margin": round(min_margin, 2),
    }


def _check_sweep_tear(rgb: bytes, stride: int, lay: PatternLayout) -> dict:
    """Measure sweep bar centroid across horizontal slices to catch rolling tears."""
    sw = lay.sweep_bar.inset(0, max(2, lay.sweep_bar.h // 16))
    n_slices = min(8, max(2, sw.h // 4))
    slice_h = sw.h // n_slices
    centroids: List[Optional[float]] = []
    slice_ys: List[int] = []

    for s in range(n_slices):
        y0 = sw.y + s * slice_h
        y1 = sw.y + (s + 1) * slice_h if s < n_slices - 1 else sw.y2
        slice_ys.append((y0 + y1) // 2)
        wx_sum = 0.0
        w_cnt = 0
        for y in range(y0, y1):
            off = y * stride + sw.x * 3
            for i in range(sw.w):
                p = off + i * 3
                lv = 0.2126 * rgb[p] + 0.7152 * rgb[p + 1] + 0.0722 * rgb[p + 2]
                if lv >= 180.0:
                    wx_sum += sw.x + i
                    w_cnt += 1
        centroids.append((wx_sum / w_cnt) if w_cnt >= max(4, lay.sweep_bar_width // 2) else None)

    valid_cx = [c for c in centroids if c is not None]
    if len(valid_cx) < n_slices:
        return {
            "torn": True,
            "mean_x": round(sum(valid_cx) / len(valid_cx), 2) if valid_cx else None,
            "max_slice_jump_px": None,
            "tear_y": None,
            "diagnostic": "sweep bar missing or broken in one or more horizontal slices",
        }

    max_jump = 0.0
    tear_y: Optional[int] = None
    jump_thresh = max(2.0, lay.sweep_bar_width * 0.25)
    for i in range(len(centroids) - 1):
        c0 = centroids[i]
        c1 = centroids[i + 1]
        assert c0 is not None and c1 is not None
        jump = abs(c1 - c0)
        if jump > max_jump:
            max_jump = jump
            if jump > jump_thresh:
                tear_y = (slice_ys[i] + slice_ys[i + 1]) // 2

    torn = max_jump > jump_thresh
    mean_x = sum(valid_cx) / len(valid_cx)
    diag = "ok"
    if torn:
        diag = f"rolling tear detected near y={tear_y} (sweep bar jumped {round(max_jump, 2)}px)"
    return {
        "torn": torn,
        "mean_x": round(mean_x, 2),
        "max_slice_jump_px": round(max_jump, 2),
        "tear_y": tear_y,
        "diagnostic": diag,
    }


def analyze_frames_rgb24(
    frames_rgb: Sequence[bytes],
    width: int,
    height: int,
    expect_bit_exact: bool = False,
    pixfmt_label: str = "rgb24",
    reg_check: Optional[dict] = None,
) -> dict:
    """Run full IQ verification scorecard on 1 or more decoded RGB24 frames."""
    if not frames_rgb:
        raise ValueError("No frames provided for analysis")
    lay = layout(width, height)
    stride = width * 3
    first = frames_rgb[0]
    expected_bytes = width * height * 3
    if len(first) != expected_bytes:
        raise ValueError(f"Frame 0 size mismatch: got {len(first)}, expected {expected_bytes}")

    border = _check_border_1px(first, width, height)
    nyq_h, nyq_v, checker = _check_nyquist(first, stride, lay)
    quant = _check_quantization_range(first, stride, lay)
    color = _check_color_matrix(first, stride, lay)
    ringing = _check_ringing_overshoot(first, stride, lay)
    chroma = _check_chroma_444(first, stride, lay)
    prng = _check_bit_exact_prng(first, stride, lay)

    checks: Dict[str, dict] = {
        "border_1px": border,
        "nyquist_1px_h": nyq_h,
        "nyquist_1px_v": nyq_v,
        "checkerboard_1px": checker,
        "quantization_range": quant,
        "color_matrix": color,
        "ringing_overshoot": ringing,
        "chroma_444": chroma,
        "bit_exact_prng": prng,
    }

    # Always decode barcode + sweep tear on all frames, and include frame_sequence when >= 2 frames
    # or if a tear is detected even on a single frame.
    frame_ids: List[Optional[int]] = []
    invalid_barcodes: List[int] = []
    torn_frames: List[dict] = []
    sweep_positions: List[Optional[float]] = []

    for idx, fbuf in enumerate(frames_rgb):
        if len(fbuf) != expected_bytes:
            raise ValueError(f"Frame {idx} size mismatch: got {len(fbuf)}, expected {expected_bytes}")
        bc = _decode_frame_barcode(fbuf, stride, lay)
        if bc["valid"]:
            frame_ids.append(bc["frame_id"])
        else:
            frame_ids.append(None)
            invalid_barcodes.append(idx)

        sw = _check_sweep_tear(fbuf, stride, lay)
        sweep_positions.append(sw["mean_x"])
        if sw["torn"]:
            torn_frames.append({"frame_index": idx, **sw})

    if len(frames_rgb) >= 2:
        dropped_total = 0
        drop_events: List[dict] = []
        duplicate_indices: List[int] = []
        out_of_order_indices: List[int] = []

        for i in range(len(frame_ids) - 1):
            a = frame_ids[i]
            b = frame_ids[i + 1]
            if a is None or b is None:
                continue
            delta = (b - a) & 0xFFFF
            if delta == 0:
                duplicate_indices.append(i + 1)
            elif delta == 1:
                continue
            elif delta < 32768:
                missed = delta - 1
                dropped_total += missed
                drop_events.append({
                    "between_indices": [i, i + 1],
                    "from_id": a,
                    "to_id": b,
                    "dropped": missed,
                })
            else:
                out_of_order_indices.append(i + 1)

        seq_ok = (
            len(invalid_barcodes) == 0
            and dropped_total == 0
            and len(duplicate_indices) == 0
            and len(out_of_order_indices) == 0
            and len(torn_frames) == 0
        )
        reasons: List[str] = []
        if invalid_barcodes:
            reasons.append(f"invalid barcode on {len(invalid_barcodes)} frame(s)")
        if dropped_total > 0:
            reasons.append(f"{dropped_total} dropped frame(s)")
        if duplicate_indices:
            reasons.append(f"{len(duplicate_indices)} duplicate frame(s)")
        if out_of_order_indices:
            reasons.append(f"{len(out_of_order_indices)} out-of-order frame(s)")
        if torn_frames:
            reasons.append(f"{len(torn_frames)} torn frame(s)")

        checks["frame_sequence"] = {
            "passed": seq_ok,
            "frame_count": len(frames_rgb),
            "frame_ids": frame_ids,
            "dropped_frames": dropped_total,
            "drop_events": drop_events,
            "duplicate_frames": len(duplicate_indices),
            "duplicate_indices": duplicate_indices,
            "out_of_order_frames": len(out_of_order_indices),
            "torn_frames": torn_frames,
            "invalid_barcode_indices": invalid_barcodes,
            "diagnostic": "ok" if seq_ok else "; ".join(reasons),
        }
    else:
        checks["single_frame_barcode"] = {
            "passed": len(invalid_barcodes) == 0 and len(torn_frames) == 0,
            "frame_id": frame_ids[0],
            "torn": len(torn_frames) > 0,
            "torn_detail": torn_frames[0] if torn_frames else None,
            "sweep_x": sweep_positions[0],
            "diagnostic": (
                "ok"
                if (len(invalid_barcodes) == 0 and len(torn_frames) == 0)
                else (
                    torn_frames[0]["diagnostic"]
                    if torn_frames
                    else "barcode sync failed"
                )
            ),
        }

    if reg_check is not None:
        checks["live_registers"] = reg_check

    # Overall PASS logic:
    # Core checks are always required. Chroma 4:4:4 is required for 4:4:4 formats (png/rgb24/bgr24)
    # and bit_exact_prng is required when expect_bit_exact is True.
    required_keys = [
        "border_1px",
        "nyquist_1px_h",
        "nyquist_1px_v",
        "checkerboard_1px",
        "quantization_range",
        "color_matrix",
        "ringing_overshoot",
    ]
    if pixfmt_label in ("png", "rgb24", "bgr24"):
        required_keys.append("chroma_444")
    if expect_bit_exact:
        required_keys.append("bit_exact_prng")
    if "frame_sequence" in checks:
        required_keys.append("frame_sequence")
    elif "single_frame_barcode" in checks:
        required_keys.append("single_frame_barcode")
    if reg_check is not None:
        required_keys.append("live_registers")

    failed_required = [k for k in required_keys if not checks[k]["passed"]]
    overall_passed = len(failed_required) == 0

    return {
        "passed": overall_passed,
        "width": width,
        "height": height,
        "pixfmt": pixfmt_label,
        "frame_count": len(frames_rgb),
        "expect_bit_exact": expect_bit_exact,
        "failed_checks": failed_required,
        "checks": checks,
    }


# ---------------------------------------------------------------------------
# Optional ms213xtool live register cross-check
# ---------------------------------------------------------------------------

def _run_ms213xtool_json(ms213xtool: str, args: Sequence[str], port: Optional[str] = None) -> dict:
    cmd = [ms213xtool]
    if port:
        cmd.extend(["--port", port])
    cmd.extend(args)
    if "--json" not in cmd:
        cmd.append("--json")
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        err = proc.stderr.strip() or proc.stdout.strip() or f"exit {proc.returncode}"
        raise RuntimeError(f"ms213xtool failed ({' '.join(cmd)}): {err}")
    return json.loads(proc.stdout)


def evaluate_register_snapshot(
    status_json: dict,
    reg_f00b_before: Optional[int],
    reg_f00b_after: Optional[int],
    expected_width: Optional[int] = None,
    expected_height: Optional[int] = None,
) -> dict:
    """Validate scaler window dimensions and REG_USB_RST_CTL[5] preservation."""
    issues: List[str] = []
    details: Dict[str, object] = {}

    live = status_json.get("live")
    scaler = live.get("scaler") if isinstance(live, dict) else None
    picture = live.get("picture") if isinstance(live, dict) else None
    hdmi_tx = live.get("hdmi_tx") if isinstance(live, dict) else None

    if isinstance(scaler, dict):
        out_w = scaler.get("out_width")
        out_h = scaler.get("out_height")
        win_w = scaler.get("win_width")
        win_h = scaler.get("win_height")
        details["scaler"] = {
            "in_width": scaler.get("in_width"),
            "in_height": scaler.get("in_height"),
            "out_width": out_w,
            "out_height": out_h,
            "win_width": win_w,
            "win_height": win_h,
            "hscale_q12": scaler.get("hscale_q12"),
            "vscale_q12": scaler.get("vscale_q12"),
            "v3_path_mode": scaler.get("v3_path_mode"),
        }
        if out_w and win_w != out_w:
            issues.append(f"sc_win_w ({win_w}) != out_w ({out_w})")
        if out_h and win_h != out_h:
            issues.append(f"sc_win_h ({win_h}) != out_h ({out_h})")
        if expected_width is not None and out_w and out_w != expected_width:
            issues.append(f"scaler out_w ({out_w}) != captured width ({expected_width})")
        if expected_height is not None and out_h and out_h != expected_height:
            issues.append(f"scaler out_h ({out_h}) != captured height ({expected_height})")

    if isinstance(picture, dict):
        details["sharpness_enabled"] = picture.get("sharpness_enabled")

    tx_active = False
    if isinstance(hdmi_tx, dict):
        details["hdmi_tx"] = hdmi_tx
        tx_active = bool(hdmi_tx.get("active") or hdmi_tx.get("hpd") or hdmi_tx.get("enabled"))

    details["reg_usb_rst_ctl_before"] = f"0x{reg_f00b_before:02X}" if reg_f00b_before is not None else None
    details["reg_usb_rst_ctl_after"] = f"0x{reg_f00b_after:02X}" if reg_f00b_after is not None else None

    if reg_f00b_before is not None and reg_f00b_after is not None:
        was_set = (reg_f00b_before & REG_USB_RST_CTL_TX_CSC_BIT) != 0
        still_set = (reg_f00b_after & REG_USB_RST_CTL_TX_CSC_BIT) != 0
        if was_set and not still_set:
            issues.append(
                f"REG_USB_RST_CTL[5] (0x20) cleared on UVC stop "
                f"(0x{reg_f00b_before:02X} -> 0x{reg_f00b_after:02X})"
            )
    elif reg_f00b_after is not None and tx_active:
        if (reg_f00b_after & REG_USB_RST_CTL_TX_CSC_BIT) == 0:
            issues.append(
                f"REG_USB_RST_CTL[5] (0x20) is 0 (0x{reg_f00b_after:02X}) while HDMI TX loop-out is active"
            )

    passed = len(issues) == 0
    return {
        "passed": passed,
        "issues": issues,
        "details": details,
        "diagnostic": "ok" if passed else "; ".join(issues),
    }


def query_live_registers(
    ms213xtool: str,
    port: Optional[str] = None,
    reg_f00b_before: Optional[int] = None,
    expected_width: Optional[int] = None,
    expected_height: Optional[int] = None,
    status_full_force: bool = False,
) -> dict:
    """Invoke ms213xtool status and reg read for live register cross-check."""
    status_args = ["status", "--full"]
    if status_full_force:
        status_args.append("--force")
    try:
        status_json = _run_ms213xtool_json(ms213xtool, status_args, port=port)
    except Exception:
        # Fallback to fast telemetry-only status if --full is blocked by active capture
        status_json = _run_ms213xtool_json(ms213xtool, ["status"], port=port)

    reg_json = _run_ms213xtool_json(
        ms213xtool, ["reg", "read", "xdata", f"0x{REG_USB_RST_CTL:04X}", "1"], port=port
    )
    reg_bytes = reg_json.get("bytes", [])
    reg_f00b_after = int(reg_bytes[0]) if reg_bytes else None

    return evaluate_register_snapshot(
        status_json=status_json,
        reg_f00b_before=reg_f00b_before,
        reg_f00b_after=reg_f00b_after,
        expected_width=expected_width,
        expected_height=expected_height,
    )


def read_reg_usb_rst_ctl(ms213xtool: str, port: Optional[str] = None) -> Optional[int]:
    reg_json = _run_ms213xtool_json(
        ms213xtool, ["reg", "read", "xdata", f"0x{REG_USB_RST_CTL:04X}", "1"], port=port
    )
    reg_bytes = reg_json.get("bytes", [])
    return int(reg_bytes[0]) if reg_bytes else None


# ---------------------------------------------------------------------------
# Formatting & CLI commands
# ---------------------------------------------------------------------------

def format_scorecard_text(report: dict) -> str:
    lines: List[str] = []
    status = "PASS" if report["passed"] else "FAIL"
    lines.append(
        f"IQ Verify: {status} ({report['width']}x{report['height']}, "
        f"pixfmt={report['pixfmt']}, frames={report['frame_count']})"
    )
    for name, res in report["checks"].items():
        tag = "PASS" if res["passed"] else "FAIL"
        diag = res.get("diagnostic", "")
        extra = ""
        if name in ("nyquist_1px_h", "nyquist_1px_v", "checkerboard_1px"):
            extra = f" contrast={res['contrast']:.1f}"
        elif name == "quantization_range":
            extra = f" max_err={res['max_level_error']:.1f}"
        elif name == "color_matrix":
            extra = f" max_ch_err={res['max_channel_err']:.1f} mean_l2={res['mean_l2_err']:.1f}"
        elif name == "ringing_overshoot":
            extra = f" max_overshoot={res['max_overshoot']:.2f}"
        elif name == "chroma_444":
            extra = (
                f" mode={res['detected_subsampling']} "
                f"v_sep={res['v_stripe_separation']:.1f} h_sep={res['h_stripe_separation']:.1f}"
            )
        elif name == "bit_exact_prng":
            extra = f" bit_errors={res['bit_errors']}/{res['total_bits']}"
        elif name == "frame_sequence":
            extra = (
                f" dropped={res['dropped_frames']} dup={res['duplicate_frames']} "
                f"torn={len(res['torn_frames'])}"
            )
        lines.append(f"  [{tag}] {name:<20s}{extra} ({diag})")
    return "\n".join(lines)


def _load_input_frames(
    path: Path,
    width: Optional[int],
    height: Optional[int],
    pixfmt: str,
    matrix: str,
    color_range: str,
    max_frames: Optional[int] = None,
) -> Tuple[int, int, str, List[bytes]]:
    resolved_fmt = pixfmt
    if resolved_fmt == "auto":
        if path.suffix.lower() == ".png":
            resolved_fmt = "png"
        else:
            resolved_fmt = "rgb24"

    raw_bytes = path.read_bytes()
    if resolved_fmt == "png":
        pw, ph, rgb = decode_png_bytes(raw_bytes)
        if width is not None and width != pw:
            raise ValueError(f"PNG width {pw} does not match --width {width}")
        if height is not None and height != ph:
            raise ValueError(f"PNG height {ph} does not match --height {height}")
        return pw, ph, "png", [rgb]

    if width is None or height is None:
        raise ValueError(f"--width and --height are required for raw pixfmt '{resolved_fmt}'")

    fsize = frame_size_bytes(width, height, resolved_fmt)
    if len(raw_bytes) < fsize or (len(raw_bytes) % fsize) != 0:
        raise ValueError(
            f"Raw file size {len(raw_bytes)} is not a positive multiple of frame size {fsize} "
            f"for {width}x{height} {resolved_fmt}"
        )
    n_frames = len(raw_bytes) // fsize
    if max_frames is not None:
        n_frames = min(n_frames, max_frames)

    frames: List[bytes] = []
    for i in range(n_frames):
        chunk = raw_bytes[i * fsize:(i + 1) * fsize]
        frames.append(raw_frame_to_rgb24(chunk, width, height, resolved_fmt, matrix=matrix, color_range=color_range))
    return width, height, resolved_fmt, frames


def cmd_generate(args: argparse.Namespace) -> int:
    w, h = args.width, args.height
    lay = layout(w, h)
    if args.print_layout:
        print(json.dumps(lay.to_dict(), indent=2))

    out_path = Path(args.output)
    fmt = args.format
    if fmt == "auto":
        fmt = "png" if out_path.suffix.lower() == ".png" else "rgb24"

    out_path.parent.mkdir(parents=True, exist_ok=True)
    if fmt == "png":
        if args.frames == 1:
            rgb = generate_frame_rgb24(w, h, args.start_frame)
            out_path.write_bytes(encode_png_bytes(rgb, w, h))
        else:
            for i in range(args.frames):
                fid = args.start_frame + i
                rgb = generate_frame_rgb24(w, h, fid)
                stem = out_path.stem
                target = out_path.with_name(f"{stem}_{fid:04d}.png")
                target.write_bytes(encode_png_bytes(rgb, w, h))
    else:
        with out_path.open("wb") as fh:
            for i in range(args.frames):
                fid = args.start_frame + i
                rgb = generate_frame_rgb24(w, h, fid)
                fh.write(rgb24_to_raw_frame(rgb, w, h, fmt, matrix=args.matrix, color_range=args.range))
    return 0


def cmd_analyze(args: argparse.Namespace) -> int:
    w, h, fmt, frames = _load_input_frames(
        Path(args.input),
        width=args.width,
        height=args.height,
        pixfmt=args.pixfmt,
        matrix=args.matrix,
        color_range=args.range,
        max_frames=args.max_frames,
    )
    reg_check = None
    if args.ms213xtool:
        reg_check = query_live_registers(
            ms213xtool=args.ms213xtool,
            port=args.port,
            expected_width=w,
            expected_height=h,
            status_full_force=args.status_full,
        )

    report = analyze_frames_rgb24(
        frames,
        width=w,
        height=h,
        expect_bit_exact=args.expect_bit_exact,
        pixfmt_label=fmt,
        reg_check=reg_check,
    )
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(format_scorecard_text(report))
    return 0 if report["passed"] else 1


def cmd_capture(args: argparse.Namespace) -> int:
    reg_before: Optional[int] = None
    if args.ms213xtool:
        reg_before = read_reg_usb_rst_ctl(args.ms213xtool, port=args.port)

    v4l2_in_fmt = args.pixfmt
    out_raw_fmt = "rgb24" if args.pixfmt == "mjpeg" else args.pixfmt

    ff_cmd = [
        args.ffmpeg,
        "-hide_banner",
        "-loglevel", "error",
        "-f", "v4l2",
        "-input_format", v4l2_in_fmt,
        "-video_size", f"{args.width}x{args.height}",
        "-framerate", str(args.fps),
        "-i", args.device,
        "-frames:v", str(args.frames),
        "-f", "rawvideo",
        "-pix_fmt", out_raw_fmt,
        "pipe:1",
    ]
    proc = subprocess.run(ff_cmd, capture_output=True, check=False)
    if proc.returncode != 0:
        err = proc.stderr.decode("ascii", errors="replace").strip()
        raise RuntimeError(f"ffmpeg capture failed (rc={proc.returncode}): {err}")

    raw_data = proc.stdout
    if args.save_raw:
        save_path = Path(args.save_raw)
        save_path.parent.mkdir(parents=True, exist_ok=True)
        save_path.write_bytes(raw_data)

    fsize = frame_size_bytes(args.width, args.height, out_raw_fmt)
    if len(raw_data) < fsize:
        raise RuntimeError(f"Captured {len(raw_data)} bytes, less than one {args.width}x{args.height} {out_raw_fmt} frame ({fsize} bytes)")
    n_frames = len(raw_data) // fsize
    frames_rgb = [
        raw_frame_to_rgb24(
            raw_data[i * fsize:(i + 1) * fsize],
            args.width,
            args.height,
            out_raw_fmt,
            matrix=args.matrix,
            color_range=args.range,
        )
        for i in range(n_frames)
    ]

    reg_check = None
    if args.ms213xtool:
        reg_check = query_live_registers(
            ms213xtool=args.ms213xtool,
            port=args.port,
            reg_f00b_before=reg_before,
            expected_width=args.width,
            expected_height=args.height,
            status_full_force=False,
        )

    report = analyze_frames_rgb24(
        frames_rgb,
        width=args.width,
        height=args.height,
        expect_bit_exact=args.expect_bit_exact,
        pixfmt_label=args.pixfmt,
        reg_check=reg_check,
    )
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(format_scorecard_text(report))
    return 0 if report["passed"] else 1


# ---------------------------------------------------------------------------
# A/V sync offset measurement (flash + 1 kHz Goertzel/RMS audio burst onset)
# ---------------------------------------------------------------------------

def encode_wav_mono_i16(samples: Sequence[float], sample_rate: int = 48000) -> bytes:
    """Serialize normalized float samples [-1, 1] into 16-bit PCM mono WAV bytes."""
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        ints = [max(-32768, min(32767, int(round(s * 32767.0)))) for s in samples]
        wf.writeframes(struct.pack(f"<{len(ints)}h", *ints))
    return buf.getvalue()


def read_wav_mono(source: Union[Path, bytes, io.BytesIO]) -> Tuple[int, List[float]]:
    """Read PCM WAV (8/16/24/32-bit, mono or multi-channel) into normalized mono floats."""
    if isinstance(source, bytes):
        fh: Union[str, io.BytesIO] = io.BytesIO(source)
    elif isinstance(source, Path):
        fh = str(source)
    else:
        fh = source

    with wave.open(fh, "rb") as wf:
        nch = wf.getnchannels()
        sampwidth = wf.getsampwidth()
        sample_rate = wf.getframerate()
        nframes = wf.getnframes()
        raw = wf.readframes(nframes)

    if nframes == 0:
        return sample_rate, []

    total_vals = nframes * nch
    if sampwidth == 1:
        vals = [(b - 128) / 128.0 for b in raw[:total_vals]]
    elif sampwidth == 2:
        raw_ints = struct.unpack(f"<{total_vals}h", raw[:total_vals * 2])
        vals = [v / 32768.0 for v in raw_ints]
    elif sampwidth == 3:
        vals = []
        for i in range(0, total_vals * 3, 3):
            b0 = raw[i]
            b1 = raw[i + 1]
            b2 = raw[i + 2]
            v = b0 | (b1 << 8) | (b2 << 16)
            if v & 0x800000:
                v -= 0x1000000
            vals.append(v / 8388608.0)
    elif sampwidth == 4:
        raw_ints = struct.unpack(f"<{total_vals}i", raw[:total_vals * 4])
        vals = [v / 2147483648.0 for v in raw_ints]
    else:
        raise ValueError(f"Unsupported WAV sample width: {sampwidth} bytes")

    if nch == 1:
        return sample_rate, vals

    inv_ch = 1.0 / nch
    mono = [
        sum(vals[i:i + nch]) * inv_ch
        for i in range(0, total_vals, nch)
    ]
    return sample_rate, mono


def _median(values: Sequence[float]) -> float:
    s = sorted(values)
    n = len(s)
    if n == 0:
        return 0.0
    mid = n // 2
    if (n & 1) == 1:
        return s[mid]
    return 0.5 * (s[mid - 1] + s[mid])


def detect_audio_beeps(
    samples: Sequence[float],
    sample_rate: int,
    tone_hz: float = 1000.0,
    min_gap_s: float = 0.25,
) -> dict:
    """Detect 1 kHz burst onset timestamps using Goertzel tone detection + RMS refinement."""
    n = len(samples)
    if n < 32 or sample_rate <= 0:
        return {"onsets_s": [], "peak_goertzel": 0.0, "noise_floor": 0.0}

    win_n = max(16, int(round(sample_rate * 0.002)))
    hop_n = max(4, int(round(sample_rate * 0.0005)))
    if n < win_n:
        return {"onsets_s": [], "peak_goertzel": 0.0, "noise_floor": 0.0}

    coeff = 2.0 * math.cos(2.0 * math.pi * tone_hz / float(sample_rate))
    scale = 2.0 / float(win_n)

    mags: List[float] = []
    starts: List[int] = []
    pos = 0
    while pos + win_n <= n:
        s1 = 0.0
        s2 = 0.0
        for i in range(pos, pos + win_n):
            s0 = samples[i] + coeff * s1 - s2
            s2 = s1
            s1 = s0
        power = s1 * s1 + s2 * s2 - coeff * s1 * s2
        mags.append(scale * math.sqrt(power) if power > 0.0 else 0.0)
        starts.append(pos)
        pos += hop_n

    if not mags:
        return {"onsets_s": [], "peak_goertzel": 0.0, "noise_floor": 0.0}

    peak_mag = max(mags)
    noise_floor = _median(mags)
    if peak_mag < 0.01 or peak_mag < noise_floor * 4.0:
        return {
            "onsets_s": [],
            "peak_goertzel": round(peak_mag, 5),
            "noise_floor": round(noise_floor, 5),
        }

    thresh = noise_floor + 0.35 * (peak_mag - noise_floor)
    min_gap_hops = max(1, int(round((min_gap_s * sample_rate) / hop_n)))

    coarse_hits: List[int] = []
    last_hit = -min_gap_hops - 1
    for i, m in enumerate(mags):
        if m >= thresh and (i == 0 or mags[i - 1] < thresh):
            if (i - last_hit) >= min_gap_hops:
                coarse_hits.append(i)
                last_hit = i

    # Refine each burst onset to sample-level accuracy using pre-onset quiet RMS
    pre_far = int(round(sample_rate * 0.020))
    pre_near = int(round(sample_rate * 0.004))
    burst_span = int(round(sample_rate * 0.012))
    micro_n = max(4, int(round(sample_rate * 0.0005)))

    onsets_s: List[float] = []
    for h_idx in coarse_hits:
        c_start = starts[h_idx]
        q0 = max(0, c_start - pre_far)
        q1 = max(q0, c_start - pre_near)
        if q1 > q0:
            q_rms = math.sqrt(sum(samples[k] * samples[k] for k in range(q0, q1)) / (q1 - q0))
        else:
            q_rms = 0.0005

        b1 = min(n, c_start + burst_span)
        burst_slice = samples[c_start:b1]
        burst_peak = max((abs(v) for v in burst_slice), default=0.0)
        if burst_peak <= 0.0:
            continue

        s_lo = max(0, c_start - win_n)
        s_hi = min(n - micro_n, c_start + win_n)
        amp_th = max(5.0 * q_rms, 0.06 * burst_peak)
        rms_th = max(3.5 * q_rms, 0.12 * burst_peak)

        refined = c_start
        for k in range(s_lo, max(s_lo + 1, s_hi)):
            if abs(samples[k]) >= amp_th:
                loc_rms = math.sqrt(
                    sum(samples[j] * samples[j] for j in range(k, k + micro_n)) / micro_n
                )
                if loc_rms >= rms_th:
                    refined = k
                    break
        onsets_s.append(refined / float(sample_rate))

    return {
        "onsets_s": onsets_s,
        "peak_goertzel": round(peak_mag, 5),
        "noise_floor": round(noise_floor, 5),
    }


def _parse_roi_spec(roi_spec: str, width: int, height: int) -> Optional[Rect]:
    if roi_spec == "auto":
        return None
    if roi_spec == "full":
        return Rect(0, 0, width, height)
    if roi_spec == "web-flash":
        # Bottom-right flash box of web/test-pattern.html Sub-zone 7C
        x0 = int(round(width * 0.85))
        y0 = int(round(height * 0.82))
        x1 = int(round(width * 0.97))
        y1 = int(round(height * 0.96))
        return Rect(x0, y0, max(2, x1 - x0), max(2, y1 - y0))
    parts = [p.strip() for p in roi_spec.split(",")]
    if len(parts) != 4:
        raise ValueError("ROI must be 'auto', 'full', 'web-flash', or 'x,y,w,h'")
    vals = [float(p) for p in parts]
    if all(0.0 <= v <= 1.0 for v in vals):
        x = int(round(vals[0] * width))
        y = int(round(vals[1] * height))
        w = max(1, int(round(vals[2] * width)))
        h = max(1, int(round(vals[3] * height)))
    else:
        x, y, w, h = (int(round(v)) for v in vals)
    x = max(0, min(width - 1, x))
    y = max(0, min(height - 1, y))
    w = max(1, min(width - x, w))
    h = max(1, min(height - y, h))
    return Rect(x, y, w, h)


def _sample_rect_luma_fast(rgb: bytes, stride: int, rect: Rect, step_x: int, step_y: int) -> float:
    total = 0.0
    cnt = 0
    for y in range(rect.y, rect.y2, step_y):
        row_off = y * stride
        for x in range(rect.x, rect.x2, step_x):
            p = row_off + x * 3
            total += 0.2126 * rgb[p] + 0.7152 * rgb[p + 1] + 0.0722 * rgb[p + 2]
            cnt += 1
    return total / max(1, cnt)


def detect_video_flashes(
    frames_rgb: Sequence[bytes],
    width: int,
    height: int,
    fps: float,
    roi: str = "auto",
    min_gap_s: float = 0.25,
    frame_timestamps: Optional[Sequence[float]] = None,
) -> dict:
    """Detect rising white flash timestamps from RGB24 frames (full-frame or auto-ROI box)."""
    n_frames = len(frames_rgb)
    if n_frames < 2:
        return {"flashes_s": [], "flash_frames": [], "selected_roi": roi, "luma_jump": 0.0}

    stride = width * 3
    explicit_rect = _parse_roi_spec(roi, width, height)
    step_x = max(1, width // 64)
    step_y = max(1, height // 48)

    selected_label = roi
    if explicit_rect is not None:
        sx = max(1, explicit_rect.w // 32)
        sy = max(1, explicit_rect.h // 24)
        luma_series = [_sample_rect_luma_fast(f, stride, explicit_rect, sx, sy) for f in frames_rgb]
        selected_label = f"{explicit_rect.x},{explicit_rect.y},{explicit_rect.w},{explicit_rect.h}"
    else:
        # Compute whole-frame luma and an 8x6 tile grid so small flash boxes are auto-detected
        full_rect = Rect(0, 0, width, height)
        full_series = [_sample_rect_luma_fast(f, stride, full_rect, step_x, step_y) for f in frames_rgb]
        full_jump = max(full_series) - _median(full_series)
        if full_jump >= 60.0:
            luma_series = full_series
            selected_label = "full"
        else:
            nx, ny = 8, 6
            tiles: List[Rect] = []
            for ty in range(ny):
                y0 = (ty * height) // ny
                y1 = ((ty + 1) * height) // ny
                for tx in range(nx):
                    x0 = (tx * width) // nx
                    x1 = ((tx + 1) * width) // nx
                    tiles.append(Rect(x0, y0, max(1, x1 - x0), max(1, y1 - y0)))
            tile_series: List[List[float]] = [[] for _ in tiles]
            for f in frames_rgb:
                for ti, tr in enumerate(tiles):
                    tsx = max(1, tr.w // 8)
                    tsy = max(1, tr.h // 8)
                    tile_series[ti].append(_sample_rect_luma_fast(f, stride, tr, tsx, tsy))
            best_i = 0
            best_jump = -1.0
            for ti, ser in enumerate(tile_series):
                j = max(ser) - _median(ser)
                if j > best_jump:
                    best_jump = j
                    best_i = ti
            luma_series = tile_series[best_i]
            tr = tiles[best_i]
            selected_label = f"auto_tile({tr.x},{tr.y},{tr.w},{tr.h})"

    low = _median(luma_series)
    high = max(luma_series)
    jump = high - low
    if jump < 40.0:
        return {
            "flashes_s": [],
            "flash_frames": [],
            "selected_roi": selected_label,
            "luma_jump": round(jump, 2),
        }

    thresh = low + 0.5 * jump
    min_gap_frames = max(2, int(round(fps * min_gap_s)))
    flash_frames: List[int] = []
    flashes_s: List[float] = []
    last_f = -min_gap_frames - 1

    for i, lv in enumerate(luma_series):
        if lv >= thresh and (i == 0 or luma_series[i - 1] < thresh):
            if (i - last_f) >= min_gap_frames:
                flash_frames.append(i)
                ts = frame_timestamps[i] if frame_timestamps is not None else (i / float(fps))
                flashes_s.append(ts)
                last_f = i

    return {
        "flashes_s": flashes_s,
        "flash_frames": flash_frames,
        "selected_roi": selected_label,
        "luma_jump": round(jump, 2),
    }


def compute_avsync_offsets(
    video_flashes_s: Sequence[float],
    audio_onsets_s: Sequence[float],
    max_offset_ms: float = 450.0,
) -> dict:
    """Pair flash and beep timestamps and compute A/V sync offset + tool configs.

    Convention: delta_ms = (t_video - t_audio) * 1000.0
      - Positive delta_ms: audio leads video (delay audio by +delta_ms)
      - Negative delta_ms: video leads audio (advance audio / delay video by |delta_ms|)
    """
    used_audio: set = set()
    pairs: List[dict] = []
    deltas_ms: List[float] = []

    for tv in video_flashes_s:
        best_j: Optional[int] = None
        best_abs = max_offset_ms + 1.0
        for j, ta in enumerate(audio_onsets_s):
            if j in used_audio:
                continue
            diff_ms = (tv - ta) * 1000.0
            if abs(diff_ms) <= max_offset_ms and abs(diff_ms) < best_abs:
                best_abs = abs(diff_ms)
                best_j = j
        if best_j is not None:
            used_audio.add(best_j)
            ta = audio_onsets_s[best_j]
            delta = (tv - ta) * 1000.0
            deltas_ms.append(delta)
            pairs.append({
                "t_video_s": round(tv, 6),
                "t_audio_s": round(ta, 6),
                "delta_ms": round(delta, 3),
            })

    if not deltas_ms:
        return {
            "passed": False,
            "matched_cycles": 0,
            "video_flashes": len(video_flashes_s),
            "audio_beeps": len(audio_onsets_s),
            "diagnostic": "no matching flash/beep pairs found within max_offset_ms",
            "pairs": [],
        }

    med = _median(deltas_ms)
    mean = sum(deltas_ms) / len(deltas_ms)
    var = sum((d - mean) ** 2 for d in deltas_ms) / len(deltas_ms)
    jitter = math.sqrt(var)
    d_min = min(deltas_ms)
    d_max = max(deltas_ms)

    if med > 0.5:
        direction = "audio_leads_video"
    elif med < -0.5:
        direction = "video_leads_audio"
    else:
        direction = "in_sync"

    gst_ns = int(round(med * 1_000_000.0))
    ffmpeg_s = round(med / 1000.0, 6)
    obs_ms_exact = round(med, 2)
    obs_ms_int = int(round(med))
    hw_delay_applicable = med > 0.0
    hw_delay_ms = round(med, 2) if hw_delay_applicable else 0.0

    return {
        "passed": True,
        "matched_cycles": len(deltas_ms),
        "video_flashes": len(video_flashes_s),
        "audio_beeps": len(audio_onsets_s),
        "direction": direction,
        "median_ms": round(med, 3),
        "mean_ms": round(mean, 3),
        "jitter_ms": round(jitter, 3),
        "min_ms": round(d_min, 3),
        "max_ms": round(d_max, 3),
        "peak_to_peak_ms": round(d_max - d_min, 3),
        "offsets": {
            "gstreamer_ts_offset_ns": gst_ns,
            "ffmpeg_itsoffset_s": ffmpeg_s,
            "obs_sync_offset_ms": obs_ms_int,
            "obs_sync_offset_ms_exact": obs_ms_exact,
            "hardware_audio_delay_ms": hw_delay_ms,
            "hardware_audio_delay_applicable": hw_delay_applicable,
        },
        "pairs": pairs,
        "diagnostic": "ok",
    }


def format_avsync_text(report: dict) -> str:
    if not report.get("passed"):
        return (
            f"A/V Sync: FAIL ({report.get('diagnostic', 'unknown error')}, "
            f"flashes={report.get('video_flashes', 0)}, beeps={report.get('audio_beeps', 0)})"
        )
    off = report["offsets"]
    lines = [
        f"A/V Sync: {report['median_ms']:+.2f} ms ({report['direction']}, "
        f"cycles={report['matched_cycles']}, mean={report['mean_ms']:+.2f} ms, "
        f"jitter={report['jitter_ms']:.2f} ms, p2p={report['peak_to_peak_ms']:.2f} ms)",
        f"  Video flashes : {report['video_flashes']} (ROI={report.get('selected_roi', 'auto')})",
        f"  Audio 1kHz    : {report['audio_beeps']} burst(s)",
        "  Ready-to-paste alignment settings:",
        f"    GStreamer (audio)        : ts-offset={off['gstreamer_ts_offset_ns']:+d}",
        f"    FFmpeg (before -i audio) : -itsoffset {off['ffmpeg_itsoffset_s']:+.6f}",
        f"    OBS Sync Offset          : {off['obs_sync_offset_ms']:+d} ms ({off['obs_sync_offset_ms_exact']:+.2f} ms)",
    ]
    if off["hardware_audio_delay_applicable"]:
        lines.append(
            f"    Hardware audio delay     : {off['hardware_audio_delay_ms']:.2f} ms"
        )
    else:
        lines.append(
            "    Hardware audio delay     : N/A (video leads audio, hardware audio delay must be >= 0 ms)"
        )
    return "\n".join(lines)


def _probe_video_fps(video_path: str, ffprobe: str = "ffprobe") -> Optional[float]:
    cmd = [
        ffprobe, "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=avg_frame_rate,r_frame_rate",
        "-of", "json", video_path,
    ]
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        return None
    try:
        info = json.loads(proc.stdout)
        streams = info.get("streams", [])
        if not streams:
            return None
        for key in ("avg_frame_rate", "r_frame_rate"):
            val = streams[0].get(key, "")
            if "/" in val:
                num_s, den_s = val.split("/", 1)
                num, den = float(num_s), float(den_s)
                if num > 0.0 and den > 0.0:
                    return num / den
    except Exception:
        return None
    return None


def _load_avsync_video(
    video_spec: str,
    width: Optional[int],
    height: Optional[int],
    pixfmt: str,
    fps: Optional[float],
    matrix: str,
    color_range: str,
    ffmpeg: str = "ffmpeg",
    ffprobe: str = "ffprobe",
) -> Tuple[int, int, float, List[bytes]]:
    p = Path(video_spec)

    # Case 1: Directory of PNG sequence
    if p.is_dir():
        pngs = sorted(p.glob("*.png"))
        if not pngs:
            raise ValueError(f"No .png files found in directory {video_spec}")
        frames: List[bytes] = []
        w = h = 0
        for fp in pngs:
            pw, ph, rgb = decode_png_bytes(fp.read_bytes())
            if w == 0:
                w, h = pw, ph
            elif (pw, ph) != (w, h):
                raise ValueError(f"Inconsistent PNG resolution in {fp}: {pw}x{ph} vs {w}x{h}")
            frames.append(rgb)
        return w, h, float(fps if fps is not None else 60.0), frames

    # Case 2: Glob pattern of PNG files
    if any(ch in video_spec for ch in ("*", "?", "[")):
        matches = sorted(glob.glob(video_spec))
        if not matches:
            raise ValueError(f"No files matched pattern {video_spec}")
        frames = []
        w = h = 0
        for m in matches:
            pw, ph, rgb = decode_png_bytes(Path(m).read_bytes())
            if w == 0:
                w, h = pw, ph
            frames.append(rgb)
        return w, h, float(fps if fps is not None else 60.0), frames

    # Case 3: Raw video file
    raw_exts = {".raw", ".rgb", ".rgb24", ".bgr24", ".yuyv", ".yuv", ".nv12"}
    if pixfmt in ("rgb24", "bgr24", "yuyv422", "nv12") or p.suffix.lower() in raw_exts:
        rfmt = "rgb24" if pixfmt == "auto" else pixfmt
        rw, rh, _fmt, frames = _load_input_frames(
            p, width=width, height=height, pixfmt=rfmt, matrix=matrix, color_range=color_range
        )
        return rw, rh, float(fps if fps is not None else 60.0), frames

    # Case 4: Container file (mp4/mkv/mov/avi/ts/webm) decoded via ffmpeg
    probed_fps = fps if fps is not None else (_probe_video_fps(str(p), ffprobe=ffprobe) or 60.0)
    an_w, an_h = 320, 180
    ff_cmd = [
        ffmpeg, "-hide_banner", "-loglevel", "error",
        "-i", str(p),
        "-vf", f"scale={an_w}:{an_h}",
        "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
    ]
    proc = subprocess.run(ff_cmd, capture_output=True, check=False)
    if proc.returncode != 0:
        err = proc.stderr.decode("ascii", errors="replace").strip()
        raise RuntimeError(f"ffmpeg video decode failed: {err}")
    fsize = an_w * an_h * 3
    n_frames = len(proc.stdout) // fsize
    frames = [proc.stdout[i * fsize:(i + 1) * fsize] for i in range(n_frames)]
    return an_w, an_h, float(probed_fps), frames


def _load_avsync_audio(
    audio_path: str,
    sample_rate: Optional[int],
    ffmpeg: str = "ffmpeg",
) -> Tuple[int, List[float]]:
    p = Path(audio_path)
    if p.suffix.lower() == ".wav":
        return read_wav_mono(p)
    sr = sample_rate if sample_rate is not None else 48000
    ff_cmd = [
        ffmpeg, "-hide_banner", "-loglevel", "error",
        "-i", str(p),
        "-vn", "-ac", "1", "-ar", str(sr),
        "-f", "wav", "pipe:1",
    ]
    proc = subprocess.run(ff_cmd, capture_output=True, check=False)
    if proc.returncode != 0:
        err = proc.stderr.decode("ascii", errors="replace").strip()
        raise RuntimeError(f"ffmpeg audio decode failed: {err}")
    return read_wav_mono(proc.stdout)


def cmd_avsync(args: argparse.Namespace) -> int:
    temp_capture: Optional[Path] = None
    video_src = args.video
    audio_src = args.audio

    try:
        if args.video_dev or args.audio_dev:
            if not (args.video_dev and args.audio_dev):
                raise ValueError("Live A/V sync capture requires both --video-dev and --audio-dev")
            cap_path = (
                Path(args.save_capture)
                if args.save_capture
                else Path.cwd() / f".iq_verify_avsync_{os.getpid()}.mkv"
            )
            if not args.save_capture:
                temp_capture = cap_path
            cap_path.parent.mkdir(parents=True, exist_ok=True)
            v_fps = args.fps if args.fps is not None else 60.0
            a_sr = args.sample_rate if args.sample_rate is not None else 48000
            v_w = args.width if args.width is not None else 1920
            v_h = args.height if args.height is not None else 1080
            v_fmt = "yuyv422" if args.pixfmt == "auto" else args.pixfmt
            ff_cmd = [
                args.ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
                "-f", "v4l2", "-input_format", v_fmt,
                "-video_size", f"{v_w}x{v_h}", "-framerate", str(v_fps),
                "-i", args.video_dev,
                "-f", "alsa", "-ar", str(a_sr), "-ac", "2",
                "-i", args.audio_dev,
                "-t", str(args.duration),
                "-c:v", "rawvideo", "-c:a", "pcm_s16le",
                str(cap_path),
            ]
            proc = subprocess.run(ff_cmd, capture_output=True, check=False)
            if proc.returncode != 0:
                err = proc.stderr.decode("ascii", errors="replace").strip()
                raise RuntimeError(f"ffmpeg live V4L2+ALSA capture failed: {err}")
            video_src = str(cap_path)
            audio_src = str(cap_path)
        elif args.input:
            video_src = args.input
            audio_src = args.input
        else:
            if not video_src:
                raise ValueError("Provide --video (and --audio), --input <muxed>, or --video-dev + --audio-dev")
            if not audio_src:
                audio_src = video_src

        vw, vh, vfps, frames_rgb = _load_avsync_video(
            video_src,
            width=args.width,
            height=args.height,
            pixfmt=args.pixfmt,
            fps=args.fps,
            matrix=args.matrix,
            color_range=args.range,
            ffmpeg=args.ffmpeg,
            ffprobe=args.ffprobe,
        )
        asr, samples = _load_avsync_audio(audio_src, sample_rate=args.sample_rate, ffmpeg=args.ffmpeg)

        v_det = detect_video_flashes(frames_rgb, vw, vh, fps=vfps, roi=args.roi)
        a_det = detect_audio_beeps(samples, asr, tone_hz=args.tone_hz)
        report = compute_avsync_offsets(
            v_det["flashes_s"],
            a_det["onsets_s"],
            max_offset_ms=args.max_offset_ms,
        )
        report["fps"] = round(vfps, 4)
        report["sample_rate"] = asr
        report["selected_roi"] = v_det["selected_roi"]
        report["video_luma_jump"] = v_det["luma_jump"]
        report["audio_peak_goertzel"] = a_det["peak_goertzel"]

        if args.json:
            print(json.dumps(report, indent=2))
        else:
            print(format_avsync_text(report))
        return 0 if report["passed"] else 1
    finally:
        if temp_capture is not None and temp_capture.exists():
            temp_capture.unlink()


# ---------------------------------------------------------------------------
# Synthetic degradation helpers & built-in unittest suite
# ---------------------------------------------------------------------------

def _bilinear_resize_h(rgb: bytes, src_w: int, dst_w: int, height: int) -> bytes:
    """Separable horizontal bilinear resample (center-aligned pixel centers)."""
    if src_w == dst_w:
        return rgb
    scale = src_w / dst_w
    idx0: List[int] = []
    idx1: List[int] = []
    w0_list: List[int] = []
    w1_list: List[int] = []
    for x in range(dst_w):
        sx = (x + 0.5) * scale - 0.5
        if sx < 0.0:
            sx = 0.0
        elif sx > src_w - 1:
            sx = float(src_w - 1)
        x0 = int(sx)
        x1 = x0 + 1 if x0 + 1 < src_w else x0
        frac = sx - x0
        w1 = int(round(frac * 256.0))
        w0 = 256 - w1
        idx0.append(x0 * 3)
        idx1.append(x1 * 3)
        w0_list.append(w0)
        w1_list.append(w1)

    out = bytearray(dst_w * height * 3)
    src_stride = src_w * 3
    dst_stride = dst_w * 3
    for y in range(height):
        s_row = rgb[y * src_stride:(y + 1) * src_stride]
        d_base = y * dst_stride
        for x in range(dst_w):
            o0 = idx0[x]
            o1 = idx1[x]
            w0 = w0_list[x]
            w1 = w1_list[x]
            d = d_base + x * 3
            out[d] = (s_row[o0] * w0 + s_row[o1] * w1 + 128) >> 8
            out[d + 1] = (s_row[o0 + 1] * w0 + s_row[o1 + 1] * w1 + 128) >> 8
            out[d + 2] = (s_row[o0 + 2] * w0 + s_row[o1 + 2] * w1 + 128) >> 8
    return bytes(out)


def _bilinear_resize_v(rgb: bytes, width: int, src_h: int, dst_h: int) -> bytes:
    """Separable vertical bilinear resample (center-aligned pixel centers)."""
    if src_h == dst_h:
        return rgb
    scale = src_h / dst_h
    stride = width * 3
    out = bytearray(stride * dst_h)
    for y in range(dst_h):
        sy = (y + 0.5) * scale - 0.5
        if sy < 0.0:
            sy = 0.0
        elif sy > src_h - 1:
            sy = float(src_h - 1)
        y0 = int(sy)
        y1 = y0 + 1 if y0 + 1 < src_h else y0
        w1 = int(round((sy - y0) * 256.0))
        w0 = 256 - w1
        r0 = rgb[y0 * stride:(y0 + 1) * stride]
        r1 = rgb[y1 * stride:(y1 + 1) * stride]
        d_base = y * stride
        if w1 == 0:
            out[d_base:d_base + stride] = r0
        elif w0 == 0:
            out[d_base:d_base + stride] = r1
        else:
            out[d_base:d_base + stride] = bytes(
                (a * w0 + b * w1 + 128) >> 8 for a, b in zip(r0, r1)
            )
    return bytes(out)


def _bilinear_resize_rgb24(rgb: bytes, src_w: int, src_h: int, dst_w: int, dst_h: int) -> bytes:
    tmp = _bilinear_resize_h(rgb, src_w, dst_w, src_h)
    return _bilinear_resize_v(tmp, dst_w, src_h, dst_h)


def _apply_sharpening_1d(rgb: bytes, width: int, height: int, strength: float = 0.45) -> bytes:
    """Apply horizontal unsharp-mask / peaking FIR [-k, 1+2k, -k] to simulate ringing."""
    stride = width * 3
    out = bytearray(rgb)
    for y in range(height):
        base = y * stride
        for x in range(1, width - 1):
            p = base + x * 3
            for c in range(3):
                val = (
                    (1.0 + 2.0 * strength) * rgb[p + c]
                    - strength * rgb[p - 3 + c]
                    - strength * rgb[p + 3 + c]
                )
                out[p + c] = _clamp_u8(int(round(val)))
    return bytes(out)


class TestIQVerify(unittest.TestCase):
    def test_01_clean_rgb24_passes_all_including_bit_exact(self) -> None:
        w, h = 640, 360
        frame = generate_frame_rgb24(w, h, frame_idx=42)
        report = analyze_frames_rgb24([frame], w, h, expect_bit_exact=True, pixfmt_label="rgb24")
        self.assertTrue(report["passed"], format_scorecard_text(report))
        self.assertEqual(report["checks"]["bit_exact_prng"]["bit_errors"], 0)
        self.assertEqual(report["checks"]["single_frame_barcode"]["frame_id"], 42)
        self.assertEqual(report["checks"]["chroma_444"]["detected_subsampling"], "4:4:4")
        self.assertEqual(report["checks"]["ringing_overshoot"]["max_overshoot"], 0.0)

    def test_02_clean_png_and_bgr24_roundtrip(self) -> None:
        w, h = 640, 360
        rgb = generate_frame_rgb24(w, h, frame_idx=7)
        png = encode_png_bytes(rgb, w, h)
        pw, ph, dec_rgb = decode_png_bytes(png)
        self.assertEqual((pw, ph), (w, h))
        self.assertEqual(dec_rgb, rgb)

        bgr = rgb24_to_bgr24(rgb)
        rec_rgb = bgr24_to_rgb24(bgr)
        report = analyze_frames_rgb24([rec_rgb], w, h, expect_bit_exact=True, pixfmt_label="bgr24")
        self.assertTrue(report["passed"], format_scorecard_text(report))
        self.assertEqual(report["checks"]["bit_exact_prng"]["bit_errors"], 0)

    def test_03_hidden_1080p_to_720p_downscale_fails_nyquist_hv(self) -> None:
        w, h = 1920, 1080
        clean = generate_frame_rgb24(w, h, frame_idx=1)
        down = _bilinear_resize_rgb24(clean, w, h, 1280, 720)
        up = _bilinear_resize_rgb24(down, 1280, 720, w, h)
        report = analyze_frames_rgb24([up], w, h, expect_bit_exact=False, pixfmt_label="rgb24")
        self.assertFalse(report["passed"])
        self.assertFalse(report["checks"]["nyquist_1px_h"]["passed"])
        self.assertFalse(report["checks"]["nyquist_1px_v"]["passed"])
        self.assertFalse(report["checks"]["checkerboard_1px"]["passed"])
        self.assertIn("downscale", report["checks"]["nyquist_1px_v"]["diagnostic"])

    def test_04_horizontal_halving_1920_to_960_fails_nyquist_v_only(self) -> None:
        w, h = 1920, 1080
        clean = generate_frame_rgb24(w, h, frame_idx=2)
        half = _bilinear_resize_h(clean, w, 960, h)
        restored = _bilinear_resize_h(half, 960, w, h)
        report = analyze_frames_rgb24([restored], w, h, expect_bit_exact=False, pixfmt_label="rgb24")
        self.assertFalse(report["passed"])
        self.assertFalse(report["checks"]["nyquist_1px_v"]["passed"])
        self.assertTrue(report["checks"]["nyquist_1px_h"]["passed"])
        self.assertIn("H-halving", report["checks"]["nyquist_1px_v"]["diagnostic"])

    def test_05_bottom_4_row_clip_640x360_nv12_fails_border(self) -> None:
        w, h = 640, 360
        clean = generate_frame_rgb24(w, h, frame_idx=3)
        nv12 = bytearray(rgb24_to_nv12(clean, w, h, matrix="bt709", color_range="limited"))
        # Simulate 4-row bottom clip in NV12 Y plane (rows 356..359 zeroed)
        for row in range(h - 4, h):
            nv12[row * w:(row + 1) * w] = bytes([16] * w)
        decoded = nv12_to_rgb24(bytes(nv12), w, h, matrix="bt709", color_range="limited")
        report = analyze_frames_rgb24([decoded], w, h, expect_bit_exact=False, pixfmt_label="nv12")
        self.assertFalse(report["passed"])
        self.assertFalse(report["checks"]["border_1px"]["passed"])
        self.assertIn("bottom", report["checks"]["border_1px"]["failed_edges"])

    def test_06_black_crush_and_white_clip_fail_quantization(self) -> None:
        w, h = 640, 360
        clean = generate_frame_rgb24(w, h, frame_idx=4)
        # Black crush: collapse 0..15 -> 16
        crushed = bytes(16 if b < 16 else b for b in clean)
        rep_crush = analyze_frames_rgb24([crushed], w, h, expect_bit_exact=False, pixfmt_label="rgb24")
        self.assertFalse(rep_crush["checks"]["quantization_range"]["passed"])
        self.assertTrue(rep_crush["checks"]["quantization_range"]["black_crush"])

        # White clip: collapse 236..255 -> 235
        clipped = bytes(235 if b > 235 else b for b in clean)
        rep_clip = analyze_frames_rgb24([clipped], w, h, expect_bit_exact=False, pixfmt_label="rgb24")
        self.assertFalse(rep_clip["checks"]["quantization_range"]["passed"])
        self.assertTrue(rep_clip["checks"]["quantization_range"]["white_clip"])

    def test_07_sharpening_ringing_overshoot_fails(self) -> None:
        w, h = 640, 360
        clean = generate_frame_rgb24(w, h, frame_idx=5)
        ringed = _apply_sharpening_1d(clean, w, h, strength=0.45)
        report = analyze_frames_rgb24([ringed], w, h, expect_bit_exact=False, pixfmt_label="rgb24")
        self.assertFalse(report["checks"]["ringing_overshoot"]["passed"])
        self.assertGreater(report["checks"]["ringing_overshoot"]["max_overshoot"], 20.0)

    def test_08_bt601_as_bt709_matrix_swap_fails_color_matrix(self) -> None:
        w, h = 640, 360
        clean = generate_frame_rgb24(w, h, frame_idx=6)
        # Encode with BT.601, decode with BT.709
        yuyv_601 = rgb24_to_yuyv422(clean, w, h, matrix="bt601", color_range="limited")
        decoded_709 = yuyv422_to_rgb24(yuyv_601, w, h, matrix="bt709", color_range="limited")
        report = analyze_frames_rgb24([decoded_709], w, h, expect_bit_exact=False, pixfmt_label="yuyv422")
        self.assertFalse(report["checks"]["color_matrix"]["passed"])
        self.assertEqual(
            report["checks"]["color_matrix"]["matrix_diagnosis"],
            "bt601_decoded_as_bt709",
        )

    def test_09_yuyv422_and_nv12_chroma_subsampling_classification(self) -> None:
        w, h = 640, 360
        clean = generate_frame_rgb24(w, h, frame_idx=8)

        # YUYV 4:2:2: passes luma Nyquist + color + quant + border, fails chroma_444 vertical R/B
        yuyv = rgb24_to_yuyv422(clean, w, h, matrix="bt709", color_range="limited")
        yuyv_rgb = yuyv422_to_rgb24(yuyv, w, h, matrix="bt709", color_range="limited")
        rep_422 = analyze_frames_rgb24([yuyv_rgb], w, h, expect_bit_exact=False, pixfmt_label="yuyv422")
        self.assertTrue(rep_422["checks"]["nyquist_1px_h"]["passed"])
        self.assertTrue(rep_422["checks"]["nyquist_1px_v"]["passed"])
        self.assertTrue(rep_422["checks"]["checkerboard_1px"]["passed"])
        self.assertTrue(rep_422["checks"]["quantization_range"]["passed"])
        self.assertTrue(rep_422["checks"]["color_matrix"]["passed"])
        self.assertTrue(rep_422["checks"]["ringing_overshoot"]["passed"])
        self.assertFalse(rep_422["checks"]["chroma_444"]["passed"])
        self.assertEqual(rep_422["checks"]["chroma_444"]["detected_subsampling"], "4:2:2")

        # NV12 4:2:0: passes luma Nyquist, fails chroma_444 on both axes
        nv12 = rgb24_to_nv12(clean, w, h, matrix="bt709", color_range="limited")
        nv12_rgb = nv12_to_rgb24(nv12, w, h, matrix="bt709", color_range="limited")
        rep_420 = analyze_frames_rgb24([nv12_rgb], w, h, expect_bit_exact=False, pixfmt_label="nv12")
        self.assertTrue(rep_420["checks"]["nyquist_1px_h"]["passed"])
        self.assertTrue(rep_420["checks"]["nyquist_1px_v"]["passed"])
        self.assertFalse(rep_420["checks"]["chroma_444"]["passed"])
        self.assertEqual(rep_420["checks"]["chroma_444"]["detected_subsampling"], "4:2:0")

    def test_10_frame_sequence_drops_duplicates_and_rolling_tear(self) -> None:
        w, h = 640, 360
        lay = layout(w, h)
        stride = w * 3

        # Clean sequence 10, 11, 12, 13 passes
        clean_seq = [generate_frame_rgb24(w, h, fid) for fid in (10, 11, 12, 13)]
        rep_ok = analyze_frames_rgb24(clean_seq, w, h, expect_bit_exact=True, pixfmt_label="rgb24")
        self.assertTrue(rep_ok["passed"], format_scorecard_text(rep_ok))
        self.assertEqual(rep_ok["checks"]["frame_sequence"]["frame_ids"], [10, 11, 12, 13])

        # Dropped frame (10, 11, 13) + duplicate frame (13, 13)
        drop_dup_seq = [
            generate_frame_rgb24(w, h, 10),
            generate_frame_rgb24(w, h, 11),
            generate_frame_rgb24(w, h, 13),
            generate_frame_rgb24(w, h, 13),
        ]
        rep_dd = analyze_frames_rgb24(drop_dup_seq, w, h, expect_bit_exact=False, pixfmt_label="rgb24")
        self.assertFalse(rep_dd["checks"]["frame_sequence"]["passed"])
        self.assertEqual(rep_dd["checks"]["frame_sequence"]["dropped_frames"], 1)
        self.assertEqual(rep_dd["checks"]["frame_sequence"]["duplicate_frames"], 1)

        # Mid-frame rolling tear: top half from frame 10, bottom half from frame 20
        f_a = generate_frame_rgb24(w, h, 10)
        f_b = generate_frame_rgb24(w, h, 20)
        tear_y = lay.sweep_bar.y + lay.sweep_bar.h // 2
        torn = f_a[:tear_y * stride] + f_b[tear_y * stride:]
        rep_tear = analyze_frames_rgb24([f_a, torn], w, h, expect_bit_exact=False, pixfmt_label="rgb24")
        self.assertFalse(rep_tear["checks"]["frame_sequence"]["passed"])
        self.assertEqual(len(rep_tear["checks"]["frame_sequence"]["torn_frames"]), 1)

    def test_11_multi_resolution_layout_non_overlapping(self) -> None:
        for w, h in ((640, 360), (1280, 720), (1600, 1200), (1920, 1080), (2560, 1440), (3840, 2160)):
            lay = layout(w, h)
            rects = [
                lay.nyquist_h, lay.nyquist_v, lay.checkerboard,
                lay.chroma_v_rb, lay.chroma_h_rb,
                lay.quant_strip, lay.color_strip,
                lay.ringing_0_255, lay.ringing_64_192, lay.prng_strip,
                lay.barcode, lay.sweep_bar,
            ]
            for r in rects:
                self.assertGreaterEqual(r.x, 2)
                self.assertGreaterEqual(r.y, 2)
                self.assertLessEqual(r.x2, w - 2)
                self.assertLessEqual(r.y2, h - 2)
                self.assertGreater(r.w, 10)
                self.assertGreater(r.h, 10)
            for i in range(len(rects)):
                for j in range(i + 1, len(rects)):
                    a, b = rects[i], rects[j]
                    overlap = (a.x < b.x2 and a.x2 > b.x and a.y < b.y2 and a.y2 > b.y)
                    self.assertFalse(overlap, f"Overlap at {w}x{h}: {a} vs {b}")

    def test_12_register_crosscheck_validation(self) -> None:
        good_status = {
            "mode": "open",
            "live": {
                "scaler": {"out_width": 1920, "out_height": 1080, "win_width": 1920, "win_height": 1080},
                "picture": {"sharpness_enabled": False},
                "hdmi_tx": {"active": True},
            },
        }
        ok = evaluate_register_snapshot(good_status, 0x27, 0x27, 1920, 1080)
        self.assertTrue(ok["passed"], ok)

        bad_win = {
            "mode": "open",
            "live": {
                "scaler": {"out_width": 1920, "out_height": 1080, "win_width": 1280, "win_height": 720},
                "hdmi_tx": {"active": True},
            },
        }
        fail_win = evaluate_register_snapshot(bad_win, 0x27, 0x07, 1920, 1080)
        self.assertFalse(fail_win["passed"])
        self.assertTrue(any("sc_win_w" in m for m in fail_win["issues"]))
        self.assertTrue(any("REG_USB_RST_CTL[5]" in m for m in fail_win["issues"]))

    def _make_synth_avsync(
        self,
        offset_ms: float,
        small_web_box: bool = False,
        fps: float = 60.0,
        sample_rate: int = 48000,
        cycles: int = 4,
    ) -> Tuple[List[bytes], bytes, int, int]:
        """Generate synthetic flash video + 1 kHz WAV with exact delta_ms = (t_v - t_a) * 1000."""
        w, h = 160, 90
        total_frames = int(round(fps * (cycles + 1)))
        dark_frame = bytes((16, 16, 16)) * (w * h)
        if not small_web_box:
            flash_frame = bytes((255, 255, 255)) * (w * h)
        else:
            # Small bottom-right box (~2% area) matching web/test-pattern.html Sub-zone 7C
            buf = bytearray(dark_frame)
            bx0, by0 = int(w * 0.85), int(h * 0.82)
            bw, bh = int(w * 0.12), int(h * 0.14)
            _fill_rect(buf, w * 3, Rect(bx0, by0, bw, bh), (255, 255, 255))
            flash_frame = bytes(buf)

        flash_indices = [int(round(fps * (c + 1))) - 15 for c in range(cycles)]
        frames = [flash_frame if i in flash_indices else dark_frame for i in range(total_frames)]

        total_samples = int(round((total_frames / fps + 0.2) * sample_rate))
        audio = [0.0] * total_samples
        beep_len = int(round(sample_rate / fps))
        for f_idx in flash_indices:
            t_video = f_idx / fps
            t_audio = t_video - (offset_ms / 1000.0)
            s0 = int(round(t_audio * sample_rate))
            for k in range(beep_len):
                idx = s0 + k
                if 0 <= idx < total_samples:
                    audio[idx] = 0.5 * math.sin(2.0 * math.pi * 1000.0 * k / sample_rate)

        wav_bytes = encode_wav_mono_i16(audio, sample_rate=sample_rate)
        return frames, wav_bytes, w, h

    def test_13_avsync_audio_leads_plus_29ms(self) -> None:
        frames, wav_bytes, w, h = self._make_synth_avsync(offset_ms=29.0, small_web_box=False)
        sr, samples = read_wav_mono(wav_bytes)
        self.assertEqual(sr, 48000)
        v_det = detect_video_flashes(frames, w, h, fps=60.0, roi="auto")
        a_det = detect_audio_beeps(samples, sr, tone_hz=1000.0)
        rep = compute_avsync_offsets(v_det["flashes_s"], a_det["onsets_s"])
        self.assertTrue(rep["passed"], rep)
        self.assertEqual(rep["matched_cycles"], 4)
        self.assertEqual(rep["direction"], "audio_leads_video")
        self.assertLessEqual(abs(rep["median_ms"] - 29.0), 1.0, rep)
        self.assertLessEqual(rep["jitter_ms"], 0.5, rep)
        self.assertAlmostEqual(rep["offsets"]["gstreamer_ts_offset_ns"] / 1e6, 29.0, delta=1.0)
        self.assertAlmostEqual(rep["offsets"]["ffmpeg_itsoffset_s"], 0.029, delta=0.001)
        self.assertIn(rep["offsets"]["obs_sync_offset_ms"], (28, 29, 30))
        self.assertTrue(rep["offsets"]["hardware_audio_delay_applicable"])
        self.assertAlmostEqual(rep["offsets"]["hardware_audio_delay_ms"], 29.0, delta=1.0)

    def test_14_avsync_video_leads_minus_16_7ms(self) -> None:
        frames, wav_bytes, w, h = self._make_synth_avsync(offset_ms=-16.7, small_web_box=False)
        sr, samples = read_wav_mono(wav_bytes)
        v_det = detect_video_flashes(frames, w, h, fps=60.0, roi="auto")
        a_det = detect_audio_beeps(samples, sr, tone_hz=1000.0)
        rep = compute_avsync_offsets(v_det["flashes_s"], a_det["onsets_s"])
        self.assertTrue(rep["passed"], rep)
        self.assertEqual(rep["matched_cycles"], 4)
        self.assertEqual(rep["direction"], "video_leads_audio")
        self.assertLessEqual(abs(rep["median_ms"] - (-16.7)), 1.0, rep)
        self.assertAlmostEqual(rep["offsets"]["gstreamer_ts_offset_ns"] / 1e6, -16.7, delta=1.0)
        self.assertAlmostEqual(rep["offsets"]["ffmpeg_itsoffset_s"], -0.0167, delta=0.001)
        self.assertIn(rep["offsets"]["obs_sync_offset_ms"], (-18, -17, -16))
        self.assertFalse(rep["offsets"]["hardware_audio_delay_applicable"])
        self.assertEqual(rep["offsets"]["hardware_audio_delay_ms"], 0.0)

    def test_15_avsync_web_pattern_small_box_auto_roi(self) -> None:
        frames, wav_bytes, w, h = self._make_synth_avsync(offset_ms=29.0, small_web_box=True)
        sr, samples = read_wav_mono(wav_bytes)
        v_det = detect_video_flashes(frames, w, h, fps=60.0, roi="auto")
        a_det = detect_audio_beeps(samples, sr, tone_hz=1000.0)
        rep = compute_avsync_offsets(v_det["flashes_s"], a_det["onsets_s"])
        self.assertTrue(rep["passed"], rep)
        self.assertTrue(v_det["selected_roi"].startswith("auto_tile("), v_det["selected_roi"])
        self.assertLessEqual(abs(rep["median_ms"] - 29.0), 1.0, rep)


def cmd_self_test(args: argparse.Namespace) -> int:
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(TestIQVerify)
    verbosity = 2 if args.verbose else 1
    runner = unittest.TextTestRunner(verbosity=verbosity)
    result = runner.run(suite)
    return 0 if result.wasSuccessful() else 1


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="iq_verify.py",
        description="Deterministic Image Quality & Live Runtime Verification Tool for MS213x.",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    p_gen = sub.add_parser("generate", help="Generate deterministic reference PNG or raw frame sequence.")
    p_gen.add_argument("--width", type=int, default=1920)
    p_gen.add_argument("--height", type=int, default=1080)
    p_gen.add_argument("-o", "--output", required=True, help="Output PNG or raw file path.")
    p_gen.add_argument(
        "--format",
        choices=("auto", "png", "rgb24", "bgr24", "yuyv422", "nv12"),
        default="auto",
    )
    p_gen.add_argument("--frames", type=int, default=1, help="Number of sequential frames to generate.")
    p_gen.add_argument("--start-frame", type=int, default=0, help="Initial 16-bit frame barcode ID.")
    p_gen.add_argument("--matrix", choices=("bt709", "bt601"), default="bt709")
    p_gen.add_argument("--range", choices=("limited", "full"), default="limited")
    p_gen.add_argument("--print-layout", action="store_true", help="Print JSON layout coordinates.")
    p_gen.set_defaults(func=cmd_generate)

    p_ana = sub.add_parser("analyze", help="Analyze captured PNG or raw frames and print PASS/FAIL scorecard.")
    p_ana.add_argument("input", help="Captured PNG or raw frame file.")
    p_ana.add_argument("--width", type=int, default=None, help="Frame width (required for raw formats).")
    p_ana.add_argument("--height", type=int, default=None, help="Frame height (required for raw formats).")
    p_ana.add_argument(
        "--pixfmt",
        choices=("auto", "png", "rgb24", "bgr24", "yuyv422", "nv12"),
        default="auto",
    )
    p_ana.add_argument("--matrix", choices=("bt709", "bt601"), default="bt709")
    p_ana.add_argument("--range", choices=("limited", "full"), default="limited")
    p_ana.add_argument("--expect-bit-exact", action="store_true", help="Require 0 bit errors in xorshift32 PRNG patch.")
    p_ana.add_argument("--max-frames", type=int, default=None, help="Limit number of frames analyzed from raw file.")
    p_ana.add_argument("--ms213xtool", default=None, help="Optional ms213xtool path for live register cross-check.")
    p_ana.add_argument("--port", default=None, help="Optional USB physical port passed to ms213xtool --port.")
    p_ana.add_argument("--status-full", action="store_true", help="Pass --full --force to ms213xtool status.")
    p_ana.add_argument("--json", action="store_true", help="Output machine-readable JSON scorecard.")
    p_ana.set_defaults(func=cmd_analyze)

    p_cap = sub.add_parser("capture", help="Capture live V4L2 frames via ffmpeg and run IQ analysis.")
    p_cap.add_argument("--device", required=True, help="V4L2 video device path (e.g. /dev/video0).")
    p_cap.add_argument("--width", type=int, default=1920)
    p_cap.add_argument("--height", type=int, default=1080)
    p_cap.add_argument("--fps", type=int, default=60)
    p_cap.add_argument(
        "--pixfmt",
        choices=("rgb24", "bgr24", "yuyv422", "nv12", "mjpeg"),
        default="yuyv422",
    )
    p_cap.add_argument("--frames", type=int, default=10)
    p_cap.add_argument("--matrix", choices=("bt709", "bt601"), default="bt709")
    p_cap.add_argument("--range", choices=("limited", "full"), default="limited")
    p_cap.add_argument("--expect-bit-exact", action="store_true")
    p_cap.add_argument("--ffmpeg", default="ffmpeg")
    p_cap.add_argument("--save-raw", default=None, help="Optional path to save captured raw stream.")
    p_cap.add_argument("--ms213xtool", default=None, help="Optional ms213xtool path for live register cross-check.")
    p_cap.add_argument("--port", default=None, help="Optional USB physical port passed to ms213xtool --port.")
    p_cap.add_argument("--json", action="store_true")
    p_cap.set_defaults(func=cmd_capture)

    p_av = sub.add_parser("avsync", help="Measure exact A/V sync offset (ms) from flash + 1 kHz beep.")
    p_av.add_argument("--input", default=None, help="Single muxed video+audio file (decoded via ffmpeg).")
    p_av.add_argument("--video", default=None, help="Raw video, PNG sequence dir/glob, or container video.")
    p_av.add_argument("--audio", default=None, help="PCM WAV file (or media file decoded via ffmpeg).")
    p_av.add_argument("--video-dev", default=None, help="Live V4L2 device for synchronized capture (e.g. /dev/video0).")
    p_av.add_argument("--audio-dev", default=None, help="Live ALSA capture device (e.g. hw:2,0 or default).")
    p_av.add_argument("--duration", type=float, default=5.0, help="Live capture duration in seconds.")
    p_av.add_argument("--save-capture", default=None, help="Optional path to keep live captured MKV.")
    p_av.add_argument("--width", type=int, default=None, help="Video width (required for raw video or live capture).")
    p_av.add_argument("--height", type=int, default=None, help="Video height (required for raw video or live capture).")
    p_av.add_argument(
        "--pixfmt",
        choices=("auto", "rgb24", "bgr24", "yuyv422", "nv12", "mjpeg"),
        default="auto",
    )
    p_av.add_argument("--fps", type=float, default=None, help="Video frame rate (auto-probed for containers, else 60).")
    p_av.add_argument("--sample-rate", type=int, default=None, help="Audio sample rate in Hz (auto-read from WAV, else 48000).")
    p_av.add_argument("--tone-hz", type=float, default=1000.0, help="Sync beep frequency in Hz (default 1000).")
    p_av.add_argument("--roi", default="auto", help="Flash ROI: auto, full, web-flash, or x,y,w,h.")
    p_av.add_argument("--max-offset-ms", type=float, default=450.0, help="Max pairing window between flash and beep (ms).")
    p_av.add_argument("--matrix", choices=("bt709", "bt601"), default="bt709")
    p_av.add_argument("--range", choices=("limited", "full"), default="limited")
    p_av.add_argument("--ffmpeg", default="ffmpeg")
    p_av.add_argument("--ffprobe", default="ffprobe")
    p_av.add_argument("--json", action="store_true", help="Output machine-readable JSON result.")
    p_av.set_defaults(func=cmd_avsync)

    p_st = sub.add_parser("self-test", help="Run built-in unittest suite on synthetic frames.")
    p_st.add_argument("-v", "--verbose", action="store_true", help="Verbose unittest output.")
    p_st.set_defaults(func=cmd_self_test)

    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except Exception as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
