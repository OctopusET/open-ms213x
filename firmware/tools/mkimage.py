#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Pack and roundtrip-verify 3C C3 V2 flat and V3/V3b banked SPI NOR containers."""

from __future__ import annotations

import argparse
import hashlib
import math
import struct
import sys
import zlib
from dataclasses import dataclass
from pathlib import Path

HEADER_LEN = 0x30
TRAILER_LEN = 4
V2_MAX_CODE_LEN = 0xFC00
V3_BANKED_CODE_LEN = 0x18000
V3_TRAILER_END = HEADER_LEN + V3_BANKED_CODE_LEN + TRAILER_LEN

V3_HOME_END = 0x8000
V3_COMMON_MIRROR_SRC = 0x7FD0
V3_BANK0_MIRROR_DST = 0xFFD0
V3_MIRROR_LEN = 0x30

OSD_SLOT0_OFFSET = 0x1A000
OSD_SLOT1_OFFSET = 0x1F000
OSD_LOGO_WIDTH = 260
OSD_LOGO_HEIGHT = 77
OSD_BYTE_LEN = 10010
OSD_SLOT0_PADDED_END = 0x1C800
OSD_SLOT1_PADDED_END = 0x21800

MSCF_MAGIC = b"MSCF"
MSCF_SCHEMA_VER = 1
MSCF_BLOB_LEN = 48
MSCF_POLICY_OFFSET = 22
MSCF_EDID_LEN = 256

EDID_HEADER = b"\x00\xFF\xFF\xFF\xFF\xFF\xFF\x00"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

DEFAULT_STAMP = bytes((26, 11, 24, 0))
DEFAULT_FLAGS = 0x80
DEFAULT_RESERVED = b"\x00\x00\x00"

HEX_UPPER = frozenset("0123456789ABCDEF")
AREA_CHARS = frozenset("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_")


class FwtoolError(Exception):
    """Error raised during firmware packing or verification."""


@dataclass(frozen=True)
class PackOptions:
    vid: int = 0xFFFF
    pid: int = 0xFFFF
    flags: int = DEFAULT_FLAGS
    reserved: bytes = DEFAULT_RESERVED
    stamp: bytes = DEFAULT_STAMP
    video_str: str | None = None
    audio_str: str | None = None


@dataclass(frozen=True)
class RoundtripReport:
    kind: str
    file_size: int
    len_field: int
    hsum: int
    csum: int
    is_v3: bool


def sum16(data: bytes | bytearray | memoryview) -> int:
    """Compute 16-bit wrapping byte sum."""
    return sum(data) & 0xFFFF


def sha256_hex(data: bytes | bytearray | memoryview) -> str:
    """Compute lowercase hexadecimal SHA-256 digest."""
    return hashlib.sha256(data).hexdigest()


def crc16_ccitt_false(data: bytes | bytearray | memoryview) -> int:
    """Compute CRC-16/CCITT-FALSE (poly 0x1021, init 0xFFFF, no reflect, xorout 0)."""
    crc = 0xFFFF
    for byte in data:
        crc ^= byte << 8
        for _ in range(8):
            if crc & 0x8000:
                crc = ((crc << 1) ^ 0x1021) & 0xFFFF
            else:
                crc = (crc << 1) & 0xFFFF
    return crc


def compute_header_sum(hdr: bytes | bytearray | memoryview, is_spi_flash: bool = True) -> int:
    """Compute 16-bit container header checksum.

    For SPI flash (3C C3 / C3 3C), sums hdr[0x02:0x0C] and hdr[0x10:0x30]
    (excluding the 4-byte build stamp at 0x0C..0x0F).
    For V1 EEPROM, sums hdr[0x02:0x30].
    """
    if is_spi_flash:
        return (sum(hdr[0x02:0x0C]) + sum(hdr[0x10:0x30])) & 0xFFFF
    return sum(hdr[0x02:0x30]) & 0xFFFF


def parse_u16_auto(text: str, name: str) -> int:
    """Parse decimal, 0x hex, 0b binary, or 0o octal u16 CLI value."""
    trimmed = text.strip()
    try:
        if trimmed.startswith(("0x", "0X")):
            val = int(trimmed[2:], 16)
        elif trimmed.startswith(("0b", "0B")):
            val = int(trimmed[2:], 2)
        elif trimmed.startswith(("0o", "0O")):
            val = int(trimmed[2:], 8)
        else:
            val = int(trimmed, 10)
    except ValueError as exc:
        raise FwtoolError(f"invalid --{name} '{text}': {exc}") from exc
    if not (0 <= val <= 0xFFFF):
        raise FwtoolError(f"invalid --{name} '{text}': value out of u16 range")
    return val


def _is_hex8_upper(tok: str) -> bool:
    return len(tok) == 8 and all(ch in HEX_UPPER for ch in tok)


def parse_map_symbols(map_text: str) -> dict[str, int]:
    """Parse SDCC .map symbol addresses matching map.rs."""
    syms: dict[str, int] = {}
    for line in map_text.splitlines():
        trimmed = line.lstrip()
        if trimmed.startswith(("C:", "D:", "X:", "I:")):
            after = trimmed[2:]
            if not after or not after[0].isspace():
                continue
            rest = after.lstrip()
        else:
            rest = trimmed
        parts = rest.split()
        if len(parts) < 2:
            continue
        hex_tok, name_tok = parts[0], parts[1]
        if _is_hex8_upper(hex_tok):
            syms[name_tok] = int(hex_tok, 16)
    return syms


def parse_map_areas(map_text: str) -> dict[str, tuple[int, int]]:
    """Parse SDCC .map area headers matching map.rs."""
    areas: dict[str, tuple[int, int]] = {}
    for line in map_text.splitlines():
        if not line or line[0].isspace():
            continue
        parts = line.split()
        if len(parts) < 4:
            continue
        name, addr_s, len_s, eq = parts[0], parts[1], parts[2], parts[3]
        if not eq.startswith("="):
            continue
        if not all(ch in AREA_CHARS for ch in name):
            continue
        if _is_hex8_upper(addr_s) and _is_hex8_upper(len_s):
            areas[name] = (int(addr_s, 16), int(len_s, 16))
    return areas


def parse_ihx_banked(ihx_text: str) -> bytearray:
    """Parse a banked SDCC Intel HEX file into a 96 KiB (0x18000 B) 0xFF-filled buffer."""
    code = bytearray(b"\xFF" * V3_BANKED_CODE_LEN)
    upper = 0

    for idx, raw in enumerate(ihx_text.splitlines()):
        lineno = idx + 1
        line = raw.strip()
        if not line:
            continue
        if not line.startswith(":"):
            raise FwtoolError(f"IHX line {lineno}: missing ':'")
        hex_str = line[1:]
        if len(hex_str) % 2 != 0:
            raise FwtoolError(f"IHX line {lineno}: odd hex digit count")
        try:
            rec = bytes.fromhex(hex_str)
        except ValueError as exc:
            raise FwtoolError(f"IHX line {lineno}: invalid hex byte: {exc}") from exc
        if len(rec) < 5:
            raise FwtoolError(f"IHX line {lineno}: record too short")
        if (sum(rec) & 0xFF) != 0:
            raise FwtoolError(f"IHX line {lineno}: bad checksum")
        n = rec[0]
        if len(rec) != n + 5:
            raise FwtoolError(
                f"IHX line {lineno}: length byte {n} disagrees with record size {len(rec)}"
            )
        addr16 = (rec[1] << 8) | rec[2]
        rtype = rec[3]
        data = rec[4 : 4 + n]

        if rtype == 0x00:
            for i, b in enumerate(data):
                a24 = upper + addr16 + i
                if a24 < 0x08000:
                    phys = a24
                elif 0x08000 <= a24 < 0x10000:
                    if a24 >= V3_BANK0_MIRROR_DST:
                        raise FwtoolError(
                            f"IHX line {lineno}: BANK0 code at 0x{a24:05X} intrudes "
                            "into reserved B0:FFD0..FFFF"
                        )
                    phys = a24
                elif 0x18000 <= a24 < 0x20000:
                    phys = 0x10000 + (a24 - 0x18000)
                else:
                    raise FwtoolError(
                        f"IHX line {lineno}: IHX byte at unmapped 24-bit address 0x{a24:06X}"
                    )
                code[phys] = b
        elif rtype == 0x01:
            break
        elif rtype == 0x04:
            if n != 2:
                raise FwtoolError(f"IHX line {lineno}: bad ELA length {n}")
            upper = ((data[0] << 8) | data[1]) << 16
        elif rtype == 0x02:
            if n != 2:
                raise FwtoolError(f"IHX line {lineno}: bad ESA length {n}")
            upper = ((data[0] << 8) | data[1]) << 4
        else:
            raise FwtoolError(f"IHX line {lineno}: unsupported record type 0x{rtype:02X}")

    return code


def find_mscf_magic_positions(code: bytes | bytearray) -> list[int]:
    """Find all MSCF magic positions in code, ignoring the V3 B0:FFD0..FFFF mirror."""
    if len(code) < len(MSCF_MAGIC):
        return []
    is_v3 = len(code) == V3_BANKED_CODE_LEN
    mirror_end = V3_BANK0_MIRROR_DST + V3_MIRROR_LEN
    positions: list[int] = []
    start = 0
    while True:
        pos = code.find(MSCF_MAGIC, start)
        if pos < 0:
            break
        if not (is_v3 and V3_BANK0_MIRROR_DST <= pos < mirror_end):
            positions.append(pos)
        start = pos + 1
    return positions


def stamp_mscf_in_code(
    code: bytearray,
    edid_code_addr: int,
    expected_mscf_addr: int | None,
    v3: bool,
) -> int:
    """Stamp MSCF edid_code_addr and CRC-16/CCITT-FALSE in code in-place."""
    matches = find_mscf_magic_positions(code)
    if not matches:
        raise FwtoolError("MSCF marker not found in CODE image")
    if len(matches) != 1:
        raise FwtoolError(f"MSCF marker must appear exactly once, found {len(matches)}")

    off = matches[0]
    limit = V3_HOME_END if v3 else len(code)
    if off + MSCF_BLOB_LEN > limit:
        raise FwtoolError(f"MSCF at 0x{off:04X}+{MSCF_BLOB_LEN} exceeds limit 0x{limit:04X}")
    if expected_mscf_addr is not None and expected_mscf_addr != off:
        raise FwtoolError(
            f"MSCF offset 0x{off:04X} does not match .map _ms_cfg_default 0x{expected_mscf_addr:04X}"
        )

    if edid_code_addr + MSCF_EDID_LEN > limit:
        raise FwtoolError(
            f"_fallback_edid at 0x{edid_code_addr:04X}+{MSCF_EDID_LEN} exceeds limit 0x{limit:04X}"
        )
    if bytes(code[edid_code_addr : edid_code_addr + 8]) != EDID_HEADER:
        raise FwtoolError(f"bad EDID header at _fallback_edid 0x{edid_code_addr:04X}")

    schema_ver = code[off + 4]
    struct_len = code[off + 5]
    policy_ofs = code[off + 11]
    edid_len = struct.unpack_from("<H", code, off + 14)[0]
    if schema_ver != MSCF_SCHEMA_VER or struct_len != MSCF_BLOB_LEN or policy_ofs != MSCF_POLICY_OFFSET:
        raise FwtoolError(
            f"invalid MSCF header: schema={schema_ver} len={struct_len} policy_ofs={policy_ofs}"
        )
    if edid_len != MSCF_EDID_LEN:
        raise FwtoolError(f"invalid MSCF edid_len={edid_len}, expected {MSCF_EDID_LEN}")

    struct.pack_into("<H", code, off + 12, edid_code_addr)
    crc = crc16_ccitt_false(code[off : off + 46])
    struct.pack_into("<H", code, off + 46, crc)
    return off


def stamp_mscf_with_map(code: bytearray, map_path: Path | None, v3: bool) -> int | None:
    """Stamp MSCF edid_code_addr and crc16 using symbols from SDCC .map."""
    matches = find_mscf_magic_positions(code)
    if not matches:
        if map_path is not None:
            raise FwtoolError("MSCF marker not found in CODE image")
        return None
    if len(matches) != 1:
        offs = ", ".join(f"0x{o:X}" for o in matches)
        raise FwtoolError(f"MSCF marker must appear exactly once, found {len(matches)} at [{offs}]")
    if map_path is None:
        raise FwtoolError("--map is required to stamp MSCF edid_code_addr and crc16")

    map_text = map_path.read_text(encoding="utf-8", errors="replace")
    syms = parse_map_symbols(map_text)
    expected_mscf = syms.get("_ms_cfg_default")
    if "_fallback_edid" not in syms:
        raise FwtoolError(f"_fallback_edid symbol missing from {map_path}")
    edid_u32 = syms["_fallback_edid"]
    if edid_u32 > 0xFFFF:
        raise FwtoolError(f"_fallback_edid 0x{edid_u32:X} exceeds 16-bit CODE address space")
    return stamp_mscf_in_code(code, edid_u32, expected_mscf, v3)


def encode_pack_string_slot(text: str | None) -> bytes:
    """Encode an optional 1..15 ASCII USB string slot into 16 bytes."""
    if text is None:
        return b"\xFF" * 16
    if not text.isascii():
        raise FwtoolError(f"string slot {text!r} must be 7-bit ASCII")
    raw = text.encode("ascii")
    if not (1 <= len(raw) <= 15):
        raise FwtoolError("string slot must be 1..15 ASCII characters")
    return bytes((len(raw) + 1,)) + raw + (b"\xFF" * (15 - len(raw)))


def decode_pack_string_slot(slot: bytes) -> str | None:
    """Decode a 16-byte USB string slot for strict roundtrip verification."""
    if len(slot) != 16:
        raise FwtoolError("string slot must be 16 bytes")
    if slot == b"\xFF" * 16:
        return None
    n = slot[0]
    if not (2 <= n <= 16):
        raise FwtoolError(f"invalid string slot length byte 0x{n:02X}")
    if any(b != 0xFF for b in slot[n:]):
        raise FwtoolError("non-0xFF padding bytes in string slot")
    raw = slot[1:n]
    if any(b >= 0x80 for b in raw):
        raise FwtoolError("non-ASCII byte in string slot")
    return raw.decode("ascii")


def build_spi_header(len_field: int, opts: PackOptions) -> bytes:
    """Build 48-byte 3C C3 SPI NOR container header."""
    if len(opts.reserved) != 3 or len(opts.stamp) != 4:
        raise FwtoolError("invalid header reserved/stamp field length")
    return (
        struct.pack(">2sHHHB", b"\x3C\xC3", len_field, opts.vid, opts.pid, opts.flags)
        + opts.reserved
        + opts.stamp
        + encode_pack_string_slot(opts.video_str)
        + encode_pack_string_slot(opts.audio_str)
    )


def pack_v2(code: bytes | bytearray, opts: PackOptions) -> bytes:
    """Pack a flat V2 3C C3 SPI NOR firmware container."""
    code_len = len(code)
    if code_len == 0 or code_len > V2_MAX_CODE_LEN:
        raise FwtoolError(f"invalid V2 code length {code_len}")
    if code_len == 0x8000:
        raise FwtoolError("code_len == 0x8000 is reserved for banked V3 containers")
    hdr = build_spi_header(code_len, opts)
    hsum = compute_header_sum(hdr, True)
    csum = sum16(code)
    return hdr + bytes(code) + struct.pack(">HH", hsum, csum)


def pack_v3(code: bytes | bytearray, opts: PackOptions, osd: bytes | None = None) -> bytes:
    """Pack a banked V3 (98,356 B) or V3b + OSD (116,736 B) 3C C3 container."""
    if len(code) != V3_BANKED_CODE_LEN:
        raise FwtoolError(f"expected {V3_BANKED_CODE_LEN} B code, got {len(code)}")
    mirror_dst_slice = code[V3_BANK0_MIRROR_DST : V3_BANK0_MIRROR_DST + V3_MIRROR_LEN]
    if any(b != 0xFF for b in mirror_dst_slice):
        raise FwtoolError("B0:FFD0..FFFF must be 0xFF before mirror copy")

    img_code = bytearray(code)
    img_code[V3_BANK0_MIRROR_DST : V3_BANK0_MIRROR_DST + V3_MIRROR_LEN] = code[
        V3_COMMON_MIRROR_SRC : V3_COMMON_MIRROR_SRC + V3_MIRROR_LEN
    ]

    hdr = build_spi_header(0x8000, opts)
    hsum = compute_header_sum(hdr, True)
    csum = sum16(img_code)
    out = bytearray(hdr)
    out.extend(img_code)
    out.extend(struct.pack(">HH", hsum, csum))

    if osd is not None:
        if len(osd) != OSD_BYTE_LEN:
            raise FwtoolError(f"expected {OSD_BYTE_LEN} B OSD bitmap, got {len(osd)}")
        out.extend(b"\xFF" * (OSD_SLOT0_OFFSET - len(out)))
        out.extend(osd)
        out.extend(b"\xFF" * (OSD_SLOT0_PADDED_END - len(out)))

    return bytes(out)


def _fmt_banked_addr(offset: int) -> str:
    if offset < 0x8000:
        return f"C:{offset:04X}"
    if offset < 0x10000:
        return f"B0:{offset:04X}"
    return f"B1:{0x8000 + (offset - 0x10000):04X}"


def roundtrip_verify(data: bytes) -> RoundtripReport:
    """Unpack a V2/V3/V3b 3C C3 container, repack from scratch, and verify equality."""
    if len(data) < HEADER_LEN + TRAILER_LEN:
        raise FwtoolError(f"image too short: {len(data)} B < {HEADER_LEN + TRAILER_LEN} B")
    if data[0:2] != b"\x3C\xC3":
        raise FwtoolError(f"unknown container magic {data[0]:02X} {data[1]:02X}")

    len_field = struct.unpack_from(">H", data, 2)[0]
    is_v3 = len_field == 0x8000
    code_len = V3_BANKED_CODE_LEN if is_v3 else len_field
    if not is_v3 and (code_len == 0 or code_len > V2_MAX_CODE_LEN):
        raise FwtoolError(f"invalid V2 code length field 0x{len_field:04X}")

    min_len = HEADER_LEN + code_len + TRAILER_LEN
    if len(data) < min_len:
        raise FwtoolError(f"image too short: {len(data)} B < {min_len} B")

    vid, pid, flags = struct.unpack_from(">HHB", data, 4)
    reserved = data[9:12]
    stamp = data[12:16]
    video_str = decode_pack_string_slot(data[0x10:0x20])
    audio_str = decode_pack_string_slot(data[0x20:0x30])
    opts = PackOptions(
        vid=vid,
        pid=pid,
        flags=flags,
        reserved=reserved,
        stamp=stamp,
        video_str=video_str,
        audio_str=audio_str,
    )

    if is_v3:
        code = bytearray(data[HEADER_LEN : HEADER_LEN + code_len])
        code[V3_BANK0_MIRROR_DST : V3_BANK0_MIRROR_DST + V3_MIRROR_LEN] = b"\xFF" * V3_MIRROR_LEN
        if len(data) == min_len:
            kind = "V3"
            osd = None
        elif len(data) == OSD_SLOT0_PADDED_END:
            kind = "V3b"
            osd = data[OSD_SLOT0_OFFSET : OSD_SLOT0_OFFSET + OSD_BYTE_LEN]
        else:
            raise FwtoolError(
                f"unexpected V3 file size {len(data)} B (expected {min_len} B or {OSD_SLOT0_PADDED_END} B)"
            )
        repacked = pack_v3(code, opts, osd)
    else:
        if len(data) != min_len:
            raise FwtoolError(f"unexpected V2 file size {len(data)} B (expected {min_len} B)")
        kind = "V2"
        repacked = pack_v2(data[HEADER_LEN : HEADER_LEN + code_len], opts)

    if repacked == data:
        tr = HEADER_LEN + code_len
        hsum, csum = struct.unpack_from(">HH", repacked, tr)
        return RoundtripReport(
            kind=kind,
            file_size=len(data),
            len_field=len_field,
            hsum=hsum,
            csum=csum,
            is_v3=is_v3,
        )

    max_len = max(len(data), len(repacked))
    diff_count = 0
    first_diff = 0
    for i in range(max_len):
        a = data[i] if i < len(data) else None
        b = repacked[i] if i < len(repacked) else None
        if a != b:
            if diff_count == 0:
                first_diff = i
            diff_count += 1
    if first_diff < HEADER_LEN:
        at = "header"
    elif first_diff < HEADER_LEN + code_len:
        at = _fmt_banked_addr(first_diff - HEADER_LEN) if is_v3 else f"0x{first_diff - HEADER_LEN:04X}"
    elif first_diff < HEADER_LEN + code_len + TRAILER_LEN:
        at = "trailer"
    else:
        at = "post-trailer/OSD pad"
    raise FwtoolError(
        f"{kind}, {len(data)} bytes, roundtrip DIFFERS in {diff_count} bytes, "
        f"first at file 0x{first_diff:X} ({at})"
    )


# ---------------------------------------------------------------------------
# Pure-stdlib PNG decoder + 4bpp OSD encoder matching ms213x-proto/src/image.rs
# ---------------------------------------------------------------------------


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


def _unfilter_pass(raw: memoryview, offset: int, width: int, height: int, bpp: int, stride: int) -> tuple[bytes, int]:
    """Unfilter one PNG image or Adam7 pass."""
    out = bytearray(height * stride)
    prev = bytearray(stride)
    pos = offset
    for y in range(height):
        if pos + 1 + stride > len(raw):
            raise FwtoolError("truncated PNG IDAT stream")
        ftype = raw[pos]
        pos += 1
        row = raw[pos : pos + stride]
        pos += stride
        recon = bytearray(stride)
        if ftype == 0:
            recon[:] = row
        elif ftype == 1:
            for i in range(stride):
                left = recon[i - bpp] if i >= bpp else 0
                recon[i] = (row[i] + left) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                recon[i] = (row[i] + prev[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                left = recon[i - bpp] if i >= bpp else 0
                recon[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                left = recon[i - bpp] if i >= bpp else 0
                up = prev[i]
                up_left = prev[i - bpp] if i >= bpp else 0
                recon[i] = (row[i] + _paeth(left, up, up_left)) & 0xFF
        else:
            raise FwtoolError(f"unsupported PNG filter type {ftype}")
        out[y * stride : (y + 1) * stride] = recon
        prev = recon
    return bytes(out), pos


def _unpack_subbyte_row(row: bytes, width: int, bit_depth: int) -> list[int]:
    """Unpack 1-, 2-, or 4-bit big-endian PNG samples from one scanline."""
    mask = (1 << bit_depth) - 1
    out: list[int] = []
    for byte in row:
        shift = 8 - bit_depth
        while shift >= 0 and len(out) < width:
            out.append((byte >> shift) & mask)
            shift -= bit_depth
    return out


def _convert_scanlines_to_rgba8(
    scanlines: bytes,
    width: int,
    height: int,
    bit_depth: int,
    color_type: int,
    palette: bytes | None,
    trns: bytes | None,
) -> bytearray:
    """Convert unfiltered PNG scanlines to tightly packed 8-bit RGBA."""
    channels_map = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}
    channels = channels_map[color_type]
    stride = (width * channels * bit_depth + 7) // 8
    out = bytearray(width * height * 4)

    trns_gray: int | None = None
    trns_rgb: tuple[int, int, int] | None = None
    if trns is not None:
        if color_type == 0 and len(trns) >= 2:
            trns_gray = struct.unpack_from(">H", trns, 0)[0]
        elif color_type == 2 and len(trns) >= 6:
            trns_rgb = struct.unpack_from(">HHH", trns, 0)

    if color_type == 3:
        if palette is None or len(palette) % 3 != 0 or len(palette) == 0:
            raise FwtoolError("indexed PNG missing valid PLTE chunk")
        pal_entries = len(palette) // 3
        pal_rgba = bytearray(pal_entries * 4)
        for idx in range(pal_entries):
            pal_rgba[idx * 4 + 0] = palette[idx * 3 + 0]
            pal_rgba[idx * 4 + 1] = palette[idx * 3 + 1]
            pal_rgba[idx * 4 + 2] = palette[idx * 3 + 2]
            pal_rgba[idx * 4 + 3] = trns[idx] if (trns is not None and idx < len(trns)) else 0xFF

    scale_map = {1: 255, 2: 85, 4: 17}

    dst = 0
    for y in range(height):
        row = scanlines[y * stride : (y + 1) * stride]
        if color_type == 6:
            if bit_depth == 8:
                out[dst : dst + width * 4] = row
                dst += width * 4
            else:
                for x in range(width):
                    off = x * 8
                    out[dst] = row[off]
                    out[dst + 1] = row[off + 2]
                    out[dst + 2] = row[off + 4]
                    out[dst + 3] = row[off + 6]
                    dst += 4
        elif color_type == 2:
            if bit_depth == 8:
                for x in range(width):
                    off = x * 3
                    r, g, b = row[off], row[off + 1], row[off + 2]
                    a = 0 if (trns_rgb is not None and (r, g, b) == trns_rgb) else 0xFF
                    out[dst] = r
                    out[dst + 1] = g
                    out[dst + 2] = b
                    out[dst + 3] = a
                    dst += 4
            else:
                for x in range(width):
                    off = x * 6
                    r16, g16, b16 = struct.unpack_from(">HHH", row, off)
                    a = 0 if (trns_rgb is not None and (r16, g16, b16) == trns_rgb) else 0xFF
                    out[dst] = r16 >> 8
                    out[dst + 1] = g16 >> 8
                    out[dst + 2] = b16 >> 8
                    out[dst + 3] = a
                    dst += 4
        elif color_type == 4:
            if bit_depth == 8:
                for x in range(width):
                    g_val = row[x * 2]
                    a_val = row[x * 2 + 1]
                    out[dst] = g_val
                    out[dst + 1] = g_val
                    out[dst + 2] = g_val
                    out[dst + 3] = a_val
                    dst += 4
            else:
                for x in range(width):
                    off = x * 4
                    g_val = row[off]
                    a_val = row[off + 2]
                    out[dst] = g_val
                    out[dst + 1] = g_val
                    out[dst + 2] = g_val
                    out[dst + 3] = a_val
                    dst += 4
        elif color_type == 0:
            if bit_depth == 8:
                for g_val in row:
                    a_val = 0 if (trns_gray is not None and g_val == trns_gray) else 0xFF
                    out[dst] = g_val
                    out[dst + 1] = g_val
                    out[dst + 2] = g_val
                    out[dst + 3] = a_val
                    dst += 4
            elif bit_depth == 16:
                for x in range(width):
                    g16 = struct.unpack_from(">H", row, x * 2)[0]
                    a_val = 0 if (trns_gray is not None and g16 == trns_gray) else 0xFF
                    g8 = g16 >> 8
                    out[dst] = g8
                    out[dst + 1] = g8
                    out[dst + 2] = g8
                    out[dst + 3] = a_val
                    dst += 4
            else:
                scale = scale_map[bit_depth]
                for sample in _unpack_subbyte_row(row, width, bit_depth):
                    a_val = 0 if (trns_gray is not None and sample == trns_gray) else 0xFF
                    g8 = sample * scale
                    out[dst] = g8
                    out[dst + 1] = g8
                    out[dst + 2] = g8
                    out[dst + 3] = a_val
                    dst += 4
        elif color_type == 3:
            indices = row if bit_depth == 8 else _unpack_subbyte_row(row, width, bit_depth)
            for idx in indices:
                if idx >= pal_entries:
                    raise FwtoolError(f"PNG palette index {idx} out of range ({pal_entries})")
                p_off = idx * 4
                out[dst : dst + 4] = pal_rgba[p_off : p_off + 4]
                dst += 4
        else:
            raise FwtoolError(f"unsupported PNG color type {color_type}")

    return out


def decode_png_to_rgba8(png_bytes: bytes) -> tuple[int, int, bytes]:
    """Decode PNG bytes into (width, height, tightly packed 8-bit RGBA)."""
    if len(png_bytes) < 8 or png_bytes[:8] != PNG_SIGNATURE:
        raise FwtoolError("failed to decode PNG: invalid signature")

    pos = 8
    width = 0
    height = 0
    bit_depth = 0
    color_type = -1
    interlace = 0
    saw_ihdr = False
    saw_iend = False
    palette: bytes | None = None
    trns: bytes | None = None
    idat_parts: list[bytes] = []

    while pos + 8 <= len(png_bytes):
        length, ctype = struct.unpack_from(">I4s", png_bytes, pos)
        pos += 8
        if pos + length + 4 > len(png_bytes):
            raise FwtoolError(f"truncated PNG chunk {ctype!r}")
        cdata = png_bytes[pos : pos + length]
        pos += length
        stored_crc = struct.unpack_from(">I", png_bytes, pos)[0]
        pos += 4
        calc_crc = zlib.crc32(ctype + cdata) & 0xFFFFFFFF
        if stored_crc != calc_crc:
            raise FwtoolError(f"PNG chunk {ctype!r} CRC mismatch")

        if ctype == b"IHDR":
            if saw_ihdr or length != 13:
                raise FwtoolError("invalid PNG IHDR chunk")
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(
                ">IIBBBBB", cdata
            )
            if width == 0 or height == 0:
                raise FwtoolError("PNG dimensions must be non-zero")
            if comp != 0 or filt != 0 or interlace not in (0, 1):
                raise FwtoolError("unsupported PNG compression/filter/interlace method")
            valid_depths = {
                0: (1, 2, 4, 8, 16),
                2: (8, 16),
                3: (1, 2, 4, 8),
                4: (8, 16),
                6: (8, 16),
            }
            if color_type not in valid_depths or bit_depth not in valid_depths[color_type]:
                raise FwtoolError(
                    f"unsupported PNG color_type={color_type} bit_depth={bit_depth}"
                )
            saw_ihdr = True
        elif ctype == b"PLTE":
            palette = cdata
        elif ctype == b"tRNS":
            trns = cdata
        elif ctype == b"IDAT":
            idat_parts.append(cdata)
        elif ctype == b"IEND":
            saw_iend = True
            break

    if not saw_ihdr or not saw_iend or not idat_parts:
        raise FwtoolError("incomplete PNG stream (missing IHDR/IDAT/IEND)")

    try:
        raw = zlib.decompress(b"".join(idat_parts))
    except zlib.error as exc:
        raise FwtoolError(f"failed to decompress PNG IDAT: {exc}") from exc

    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[color_type]
    bpp = max(1, (channels * bit_depth + 7) // 8)
    raw_view = memoryview(raw)

    if interlace == 0:
        stride = (width * channels * bit_depth + 7) // 8
        scanlines, _ = _unfilter_pass(raw_view, 0, width, height, bpp, stride)
        rgba = _convert_scanlines_to_rgba8(
            scanlines, width, height, bit_depth, color_type, palette, trns
        )
        return width, height, bytes(rgba)

    # Adam7 interlaced decoding
    adam7 = (
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    )
    rgba = bytearray(width * height * 4)
    offset = 0
    for x0, y0, dx, dy in adam7:
        pw = (width - x0 + dx - 1) // dx if width > x0 else 0
        ph = (height - y0 + dy - 1) // dy if height > y0 else 0
        if pw == 0 or ph == 0:
            continue
        stride = (pw * channels * bit_depth + 7) // 8
        scanlines, offset = _unfilter_pass(raw_view, offset, pw, ph, bpp, stride)
        pass_rgba = _convert_scanlines_to_rgba8(
            scanlines, pw, ph, bit_depth, color_type, palette, trns
        )
        for py in range(ph):
            dst_y = y0 + py * dy
            for px in range(pw):
                dst_x = x0 + px * dx
                s_off = (py * pw + px) * 4
                d_off = (dst_y * width + dst_x) * 4
                rgba[d_off : d_off + 4] = pass_rgba[s_off : s_off + 4]
    return width, height, bytes(rgba)


def _to_f32(val: float) -> float:
    return struct.unpack("<f", struct.pack("<f", val))[0]


def _rgba_pixel_to_luma(r: int, g: int, b: int, a: int) -> int:
    r_comp = (r * a + 127) // 255
    g_comp = (g * a + 127) // 255
    b_comp = (b * a + 127) // 255
    return (54 * r_comp + 183 * g_comp + 19 * b_comp + 128) >> 8


def _resample_1d(src_len: int, dst_len: int, dst_idx: int, sample_fn) -> float:
    if src_len == dst_len:
        return sample_fn(dst_idx)
    if src_len > dst_len:
        start = float(dst_idx) * float(src_len) / float(dst_len)
        end = float(dst_idx + 1) * float(src_len) / float(dst_len)
        i_start = int(math.floor(start))
        i_end = min(int(math.ceil(end)), src_len)
        total = 0.0
        weight = 0.0
        for i in range(i_start, i_end):
            lo = max(start, float(i))
            hi = min(end, float(i + 1))
            w = max(hi - lo, 0.0)
            total += float(sample_fn(i)) * w
            weight += w
        if weight > 0.0:
            return _to_f32(total / weight)
        return 0.0
    pos = (float(dst_idx) + 0.5) * float(src_len) / float(dst_len) - 0.5
    clamped = min(max(pos, 0.0), float(src_len - 1))
    i0 = int(math.floor(clamped))
    i1 = min(i0 + 1, src_len - 1)
    frac = clamped - float(i0)
    v0 = float(sample_fn(i0))
    v1 = float(sample_fn(i1))
    return _to_f32(v0 * (1.0 - frac) + v1 * frac)


def _compute_osd_rect(width: int, height: int, fit: str) -> tuple[int, int, int, int]:
    if fit == "stretch":
        return OSD_LOGO_WIDTH, OSD_LOGO_HEIGHT, 0, 0
    cw = OSD_LOGO_WIDTH
    ch = OSD_LOGO_HEIGHT
    if width * ch >= height * cw:
        scaled_h = min(max((height * cw + width // 2) // width, 1), ch)
        dst_w, dst_h = cw, scaled_h
    else:
        scaled_w = min(max((width * ch + height // 2) // height, 1), cw)
        dst_w, dst_h = scaled_w, ch
    off_x = (cw - dst_w) // 2
    off_y = (ch - dst_h) // 2
    return dst_w, dst_h, off_x, off_y


def _quantize_nibble_f32(val: float) -> int:
    # Match Rust f32: (val.clamp(0.0, 255.0) / 17.0).round().clamp(0.0, 15.0) as u8
    clamped = min(max(_to_f32(val), 0.0), 255.0)
    q_f32 = _to_f32(clamped / 17.0)
    q = int(math.floor(q_f32 + 0.5))
    return min(max(q, 0), 15)


def encode_osd_4bpp_from_rgba(
    width: int,
    height: int,
    rgba: bytes,
    fit: str = "contain",
    dither: bool = False,
) -> bytes:
    """Encode RGBA8 into 10,010-byte 260x77 4bpp OSD bitmap matching ms213x-proto."""
    if width <= 0 or height <= 0:
        raise FwtoolError("image dimensions must be non-zero")
    expected_len = width * height * 4
    if len(rgba) != expected_len:
        raise FwtoolError(
            f"RGBA buffer length mismatch for {width}x{height}: "
            f"expected {expected_len} bytes, got {len(rgba)}"
        )

    src_luma = [
        _rgba_pixel_to_luma(rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3])
        for i in range(0, expected_len, 4)
    ]

    dst_w, dst_h, off_x, off_y = _compute_osd_rect(width, height, fit)
    horiz = [0.0] * (dst_w * height)
    for y in range(height):
        src_base = y * width
        dst_base = y * dst_w
        if width == dst_w:
            for dx in range(dst_w):
                horiz[dst_base + dx] = float(src_luma[src_base + dx])
        else:
            for dx in range(dst_w):
                horiz[dst_base + dx] = _resample_1d(
                    width, dst_w, dx, lambda sx, sb=src_base: float(src_luma[sb + sx])
                )

    canvas = [0.0] * (OSD_LOGO_WIDTH * OSD_LOGO_HEIGHT)
    for dy in range(dst_h):
        cy = off_y + dy
        for dx in range(dst_w):
            cx = off_x + dx
            if height == dst_h:
                canvas[cy * OSD_LOGO_WIDTH + cx] = horiz[dy * dst_w + dx]
            else:
                canvas[cy * OSD_LOGO_WIDTH + cx] = _resample_1d(
                    height, dst_h, dy, lambda sy, d=dx: horiz[sy * dst_w + d]
                )

    nibbles = bytearray(OSD_LOGO_WIDTH * OSD_LOGO_HEIGHT)
    if dither:
        x_end = off_x + dst_w
        y_end = off_y + dst_h
        for y in range(off_y, y_end):
            for x in range(off_x, x_end):
                idx = y * OSD_LOGO_WIDTH + x
                old = min(max(_to_f32(canvas[idx]), 0.0), 255.0)
                q = _quantize_nibble_f32(old)
                nibbles[idx] = q
                err = _to_f32(old - float(q) * 17.0)
                if x + 1 < x_end:
                    canvas[idx + 1] = _to_f32(canvas[idx + 1] + _to_f32(err * (7.0 / 16.0)))
                if y + 1 < y_end:
                    next_row = (y + 1) * OSD_LOGO_WIDTH
                    if x > off_x:
                        canvas[next_row + x - 1] = _to_f32(
                            canvas[next_row + x - 1] + _to_f32(err * (3.0 / 16.0))
                        )
                    canvas[next_row + x] = _to_f32(
                        canvas[next_row + x] + _to_f32(err * (5.0 / 16.0))
                    )
                    if x + 1 < x_end:
                        canvas[next_row + x + 1] = _to_f32(
                            canvas[next_row + x + 1] + _to_f32(err * (1.0 / 16.0))
                        )
    else:
        for i, val in enumerate(canvas):
            nibbles[i] = _quantize_nibble_f32(val)

    out = bytearray(OSD_BYTE_LEN)
    row_bytes = OSD_LOGO_WIDTH // 2
    for y in range(OSD_LOGO_HEIGHT):
        nib_base = y * OSD_LOGO_WIDTH
        out_base = y * row_bytes
        for x_pair in range(row_bytes):
            hi = nibbles[nib_base + x_pair * 2] & 0x0F
            lo = nibbles[nib_base + x_pair * 2 + 1] & 0x0F
            out[out_base + x_pair] = (hi << 4) | lo
    return bytes(out)


def encode_osd_4bpp_from_png(
    png_bytes: bytes, fit: str = "contain", dither: bool = False
) -> tuple[int, int, bytes]:
    """Decode PNG bytes and encode into 10,010-byte 260x77 4bpp OSD bitmap."""
    width, height, rgba = decode_png_to_rgba8(png_bytes)
    encoded = encode_osd_4bpp_from_rgba(width, height, rgba, fit=fit, dither=dither)
    return width, height, encoded


def load_osd_bytes(path: Path) -> bytes:
    """Load raw 10,010 B 4bpp OSD file or decode+encode a PNG splash."""
    raw = path.read_bytes()
    if not raw.startswith(PNG_SIGNATURE):
        return raw
    _, _, encoded = encode_osd_4bpp_from_png(raw, fit="contain", dither=False)
    return encoded


def _write_bytes(path: Path, data: bytes | bytearray) -> None:
    if path.parent and str(path.parent) != "":
        path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def pack_v2_file(
    input_raw: Path,
    output_bin: Path,
    map_path: Path | None,
    code_out: Path | None,
    opts: PackOptions,
) -> bytes:
    code = bytearray(input_raw.read_bytes())
    stamp_mscf_with_map(code, map_path, False)
    packed = pack_v2(code, opts)
    if code_out is not None:
        _write_bytes(code_out, code)
    _write_bytes(output_bin, packed)
    return packed


def pack_v3_file(
    input_ihx: Path,
    output_bin: Path,
    map_path: Path | None,
    code_out: Path | None,
    osd: bytes | None,
    opts: PackOptions,
) -> bytes:
    ihx_text = input_ihx.read_text(encoding="utf-8")
    raw_code = parse_ihx_banked(ihx_text)
    stamp_mscf_with_map(raw_code, map_path, True)
    packed = pack_v3(raw_code, opts, osd)
    if code_out is not None:
        _write_bytes(code_out, packed[HEADER_LEN : HEADER_LEN + V3_BANKED_CODE_LEN])
    _write_bytes(output_bin, packed)
    return packed


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Pack or roundtrip-verify 3C C3 V2/V3/V3b SPI NOR firmware containers."
    )
    parser.add_argument("input", nargs="?", type=Path, help="Raw flat CODE binary (V2) or banked IHX (--v3)")
    parser.add_argument("output", nargs="?", type=Path, help="Packed V2/V3/V3b container output path")
    parser.add_argument("--roundtrip", type=Path, help="Verify V2/V3/V3b container via unpack+repack")
    parser.add_argument("--v3", action="store_true", help="Pack 98,356 B banked V3 (or 116,736 B V3b with --osd)")
    parser.add_argument("--osd", type=Path, help="PNG image or raw 10,010 B 4bpp OSD bitmap for V3b (--v3 only)")
    parser.add_argument("--map", type=Path, help="SDCC .map file for stamping MSCF edid_code_addr and crc16")
    parser.add_argument("--code-out", type=Path, help="Optional stamped CODE payload output (V2 .raw or V3 .code)")
    parser.add_argument("--vid", default="0xFFFF", help="USB VID override (hex or decimal; default 0xFFFF)")
    parser.add_argument("--pid", default="0xFFFF", help="USB PID override (hex or decimal; default 0xFFFF)")
    parser.add_argument("--video", help="Optional video USB string slot (1..15 ASCII chars)")
    parser.add_argument("--audio", help="Optional audio USB string slot (1..15 ASCII chars)")
    parser.add_argument("-v", "--verbose", action="store_true", help="Print packing summary to stdout")
    return parser


def main(argv: list[str] | None = None) -> int:
    assert crc16_ccitt_false(b"123456789") == 0x29B1
    args = build_parser().parse_args(argv)
    try:
        if args.roundtrip is not None:
            rep = roundtrip_verify(args.roundtrip.read_bytes())
            extra = ", B0:FFD0-FFFF mirror" if rep.is_v3 else ""
            if rep.kind == "V3b":
                extra += f", OSD 0x{OSD_SLOT0_OFFSET:X}..0x{OSD_SLOT0_OFFSET + OSD_BYTE_LEN - 1:X}"
            print(
                f"{args.roundtrip}: {rep.kind}, {rep.file_size} bytes, roundtrip equal; "
                f"len_field=0x{rep.len_field:04X}{extra}, hsum=0x{rep.hsum:04X} csum=0x{rep.csum:04X}"
            )
            return 0

        if args.input is None or args.output is None:
            raise FwtoolError("input and output are required unless --roundtrip is given")
        if args.osd is not None and not args.v3:
            raise FwtoolError("--osd is only supported with --v3")

        opts = PackOptions(
            vid=parse_u16_auto(args.vid, "vid"),
            pid=parse_u16_auto(args.pid, "pid"),
            video_str=args.video,
            audio_str=args.audio,
        )

        if args.v3:
            osd_bytes = load_osd_bytes(args.osd) if args.osd is not None else None
            packed = pack_v3_file(args.input, args.output, args.map, args.code_out, osd_bytes, opts)
        else:
            packed = pack_v2_file(args.input, args.output, args.map, args.code_out, opts)

        if args.verbose:
            rep = roundtrip_verify(packed)
            print(
                f"{args.output}: packed {rep.kind} ({rep.file_size} bytes), "
                f"len_field=0x{rep.len_field:04X}, hsum=0x{rep.hsum:04X} csum=0x{rep.csum:04X}"
            )
        return 0
    except (FwtoolError, OSError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
