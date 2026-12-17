#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Generate C headers from declarative data/*.json specs (stdlib only)."""

from __future__ import annotations

import argparse
import json
import struct
import sys
from pathlib import Path
from typing import Any

sys.dont_write_bytecode = True


def _fmt_bytes(data: bytes | list[int], indent: str = "    ", cols: int = 16) -> str:
    lines: list[str] = []
    for i in range(0, len(data), cols):
        chunk = data[i : i + cols]
        lines.append(indent + ", ".join(f"0x{b:02X}U" for b in chunk))
    return ", \\\n".join(lines)


def _utf16le_str_desc(text: str) -> bytes:
    enc = text.encode("utf-16-le")
    return bytes([len(enc) + 2, 0x03]) + enc


def _u16le(val: int) -> bytes:
    return struct.pack("<H", val)


def _u24le(val: int) -> bytes:
    return bytes((val & 0xFF, (val >> 8) & 0xFF, (val >> 16) & 0xFF))


def _u32le(val: int) -> bytes:
    return struct.pack("<I", val)


def _build_dtd(dtd: dict[str, int]) -> bytes:
    hact = dtd["hactive"]
    hblk = dtd["hblank"]
    vact = dtd["vactive"]
    vblk = dtd["vblank"]
    hso = dtd["hsync_ofs"]
    hsw = dtd["hsync_w"]
    vso = dtd["vsync_ofs"]
    vsw = dtd["vsync_w"]
    hsz = dtd["hsize_mm"]
    vsz = dtd["vsize_mm"]
    return bytes((
        dtd["pixclk_10k"] & 0xFF,
        (dtd["pixclk_10k"] >> 8) & 0xFF,
        hact & 0xFF,
        hblk & 0xFF,
        ((hact >> 8) << 4) | ((hblk >> 8) & 0x0F),
        vact & 0xFF,
        vblk & 0xFF,
        ((vact >> 8) << 4) | ((vblk >> 8) & 0x0F),
        hso & 0xFF,
        hsw & 0xFF,
        ((vso & 0x0F) << 4) | (vsw & 0x0F),
        ((hso >> 8) << 6) | (((hsw >> 8) & 0x03) << 4)
        | (((vso >> 4) & 0x03) << 2) | ((vsw >> 4) & 0x03),
        hsz & 0xFF,
        vsz & 0xFF,
        ((hsz >> 8) << 4) | ((vsz >> 8) & 0x0F),
        dtd["hborder"] & 0xFF,
        dtd["vborder"] & 0xFF,
        dtd["flags"] & 0xFF,
    ))


def _encode_pnp_id(mfg: str) -> bytes:
    if len(mfg) != 3 or not mfg.isalpha() or not mfg.isupper():
        raise ValueError(f"invalid 3-letter PNP ID: {mfg!r}")
    c0, c1, c2 = (ord(c) - 0x40 for c in mfg)
    raw = (c0 << 10) | (c1 << 5) | c2
    return bytes(((raw >> 8) & 0xFF, raw & 0xFF))


def _edid_checksum(block127: bytes) -> int:
    if len(block127) != 127:
        raise ValueError(f"expected 127 bytes before checksum, got {len(block127)}")
    return (-sum(block127)) & 0xFF


def build_edid_bytes(spec: dict[str, Any], uac_6ch: bool) -> bytes:
    base = spec["base"]
    blk0 = bytearray()
    blk0 += bytes((0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00))
    blk0 += _encode_pnp_id(base["manufacturer"])
    blk0 += _u16le(base["product_code"])
    blk0 += _u32le(base["serial"])
    blk0 += bytes((base["week"], base["year"] - 1990))
    blk0 += bytes(base["edid_version"])
    blk0 += bytes((
        base["video_input_def"],
        base["max_h_cm"],
        base["max_v_cm"],
        base["gamma_raw"],
        base["feature_support"],
    ))
    blk0 += bytes(base["chromaticity"])
    blk0 += bytes(base["established_timings"])
    std = base["standard_timings"]
    for pair in std:
        blk0 += bytes(pair)
    for _ in range(8 - len(std)):
        blk0 += bytes((0x01, 0x01))
    # Slot 0: 1080p60 DTD
    blk0 += _build_dtd(base["dtd_1080p60"])
    # Slot 1: Display Range Limits (tag 0xFD)
    rl = base["range_limits"]
    blk0 += bytes((
        0x00, 0x00, 0x00, 0xFD, 0x00,
        rl["v_min_hz"], rl["v_max_hz"], rl["h_min_khz"], rl["h_max_khz"],
        rl["max_pixclk_10mhz"], 0x00, 0x0A, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20,
    ))
    # Slot 2: Display Product Name (tag 0xFC)
    name_raw = base["monitor_name"].encode("ascii")
    if len(name_raw) > 13:
        raise ValueError("EDID monitor_name exceeds 13 bytes")
    name_pad = name_raw + (b"\x0A" if len(name_raw) < 13 else b"")
    name_pad = name_pad.ljust(13, b" ")
    blk0 += bytes((0x00, 0x00, 0x00, 0xFC, 0x00)) + name_pad
    # Slot 3: Dummy descriptor (tag 0x10)
    blk0 += bytes((0x00, 0x00, 0x00, 0x10)) + bytes(14)
    blk0.append(base["extensions"])
    blk0.append(_edid_checksum(bytes(blk0)))
    assert len(blk0) == 128

    cta = spec["cta861"]
    aud = cta["lpcm_audio_6ch"] if uac_6ch else cta["lpcm_audio_2ch"]
    vics = bytes(cta["vics"])
    dbc = bytearray()
    # Video Data Block (tag 2)
    dbc.append((2 << 5) | len(vics))
    dbc += vics
    # Audio Data Block (tag 1, 3 bytes LPCM SAD)
    sad_b0 = (1 << 3) | ((aud["max_channels"] - 1) & 0x07)
    dbc += bytes(((1 << 5) | 3, sad_b0, aud["sample_rates_mask"], aud["bit_depths_mask"]))
    # Speaker Allocation Data Block (tag 4, 3 bytes)
    dbc += bytes(((4 << 5) | 3, aud["speaker_alloc"], 0x00, 0x00))
    # HDMI 1.4 Vendor-Specific Data Block (tag 3, IEEE 0x000C03)
    vsdb_payload = bytes((0x03,)) + bytes(cta["hdmi14_vsdb"])
    dbc.append((3 << 5) | len(vsdb_payload))
    dbc += vsdb_payload
    # Extra CTA data blocks (colorimetry / Y420CMDB / etc.)
    for raw_blk in cta["extra_data_blocks"]:
        dbc += bytes(raw_blk)

    dtd_ofs = 4 + len(dbc)
    blk1 = bytearray((0x02, cta["revision"], dtd_ofs, cta["flags"]))
    blk1 += dbc
    blk1 += _build_dtd(cta["dtd_1440p60"])
    if "dtd_1440p30" in cta:
        blk1 += _build_dtd(cta["dtd_1440p30"])
    if len(blk1) > 127:
        raise ValueError(f"CTA-861 block overflow: {len(blk1)} > 127")
    blk1 += bytes(127 - len(blk1))
    blk1.append(_edid_checksum(bytes(blk1)))
    assert len(blk1) == 128
    return bytes(blk0 + blk1)


def gen_edid_fallback(data_path: Path, out_path: Path) -> None:
    spec = json.loads(data_path.read_text(encoding="utf-8"))
    edid_2ch = build_edid_bytes(spec, uac_6ch=False)
    edid_6ch = build_edid_bytes(spec, uac_6ch=True)
    text = (
        "/* SPDX-License-Identifier: GPL-2.0-only */\n"
        "/* Generated by tools/gen_fw_data.py from edid_fallback.json. */\n"
        "#ifndef EDID_FALLBACK_GEN_H\n"
        "#define EDID_FALLBACK_GEN_H\n\n"
        "#if MS_IS_S_SERIES && MS_UAC_6CH\n"
        "#define EDID_FALLBACK_BYTES \\\n"
        f"{_fmt_bytes(edid_6ch)}\n"
        "#else\n"
        "#define EDID_FALLBACK_BYTES \\\n"
        f"{_fmt_bytes(edid_2ch)}\n"
        "#endif\n\n"
        "#endif /* EDID_FALLBACK_GEN_H */\n"
    )
    out_path.write_text(text, encoding="utf-8", newline="\n")


def _ijg_scale(val: int, q: int) -> int:
    qs = (5000 // q) if q < 50 else (200 - 2 * q)
    qv = (val * qs + 50) // 100
    return max(1, min(255, qv))


def gen_mjpeg_qtab(data_path: Path, out_path: Path) -> None:
    spec = json.loads(data_path.read_text(encoding="utf-8"))
    luma_r: list[int] = spec["itu_t81_luma_raster"]
    chroma_r: list[int] = spec["itu_t81_chroma_raster"]
    zz: list[int] = spec["zigzag_order"]
    luma_zz = [luma_r[i] for i in zz]
    chroma_zz = [chroma_r[i] for i in zz]

    zz_prof = spec["zigzag_profile"]
    sep = int(zz_prof["separator_byte"])
    zz_rows: list[list[int]] = []
    for q in zz_prof["qualities"]:
        row = [_ijg_scale(v, q) for v in luma_zz]
        row.append(sep)
        row.extend(_ijg_scale(v, q) for v in chroma_zz[:63])
        assert len(row) == 128
        zz_rows.append(row)

    r_prof = spec["raster_profile"]
    r_rows: list[list[int]] = []
    for entry in r_prof["rows"]:
        luma_vals = [_ijg_scale(v, entry["luma_q"]) for v in luma_r]
        chroma_vals = [_ijg_scale(v, entry["chroma_q"]) for v in chroma_r]
        row = luma_vals + chroma_vals
        assert len(row) == 128
        r_rows.append(row)

    def _fmt_rows(rows: list[list[int]]) -> str:
        blocks = ["    { \\\n" + _fmt_bytes(r, indent="        ", cols=16) + " \\\n    }" for r in rows]
        return ", \\\n".join(blocks)

    text = (
        "/* SPDX-License-Identifier: GPL-2.0-only */\n"
        "/* Generated by tools/gen_fw_data.py from mjpeg_qtab.json. */\n"
        "#ifndef MJPEG_QTAB_GEN_H\n"
        "#define MJPEG_QTAB_GEN_H\n\n"
        "#if MS_MJPEG_QTAB_ZIGZAG\n"
        "#define MJPEG_QTAB_INIT \\\n"
        f"{_fmt_rows(zz_rows)}\n"
        "#else\n"
        "#define MJPEG_QTAB_INIT \\\n"
        f"{_fmt_rows(r_rows)}\n"
        "#endif\n\n"
        "#endif /* MJPEG_QTAB_GEN_H */\n"
    )
    out_path.write_text(text, encoding="utf-8", newline="\n")


def gen_video_modes(data_path: Path, out_path: Path) -> None:
    spec = json.loads(data_path.read_text(encoding="utf-8"))
    modes: list[dict[str, Any]] = spec["modes"]

    enum_lines = [f"    {m['id']} = {idx}," for idx, m in enumerate(modes)]
    enum_lines.append(f"    VIDEO_NUM_MODES = {len(modes)},")

    def _fmt_mode(m: dict[str, int]) -> str:
        return (
            f"    {{ {m['polarity']}U, {m['htotal']}U, {m['vtotal']}U, "
            f"{m['hactive']}U, {m['vactive']}U, {m['pixclk']}U, {m['vfreq']}U, "
            f"{m['hoffset']}U, {m['voffset']}U, {m['hsw']}U, {m['vsw']}U }}"
        )

    v2_lines = [_fmt_mode(m) for m in modes]
    v3_lines = [_fmt_mode(m.get("s_series_override", m)) for m in modes]

    uvc_v2 = ", ".join(spec["uvc_frame_modes"]["v2"])
    uvc_v3 = ", ".join(spec["uvc_frame_modes"]["v3"])

    text = (
        "/* SPDX-License-Identifier: GPL-2.0-only */\n"
        "/* Generated by tools/gen_fw_data.py from video_modes.json. */\n"
        "#ifndef VIDEO_MODES_GEN_H\n"
        "#define VIDEO_MODES_GEN_H\n\n"
        "enum video_mode_id {\n"
        + "\n".join(enum_lines)
        + "\n};\n\n"
        "#if MS_IS_S_SERIES\n"
        "#define VIDEO_MODES_INIT \\\n"
        + ", \\\n".join(v3_lines)
        + "\n"
        f"#define UVC_FRAME_MODE_IDX_INIT {uvc_v3}\n"
        "#else\n"
        "#define VIDEO_MODES_INIT \\\n"
        + ", \\\n".join(v2_lines)
        + "\n"
        f"#define UVC_FRAME_MODE_IDX_INIT {uvc_v2}\n"
        "#endif\n\n"
        "#endif /* VIDEO_MODES_GEN_H */\n"
    )
    out_path.write_text(text, encoding="utf-8", newline="\n")


def _build_config_desc(
    spec: dict[str, Any],
    cfg_key: str,
    enable_xu: bool,
    uac_6ch: bool,
    uac_6ch_24bit: bool,
    uac_out: bool = False,
    uac_48k_only: bool = False,
) -> tuple[bytes, int]:
    cfg = spec["configs"][cfg_key]
    is_ss = cfg["speed"] == "ss"
    iv_map: dict[str, int] = spec["fps_intervals_100ns"]
    fmt_defs: dict[str, dict[str, Any]] = spec["uvc_formats"]

    body = bytearray()

    # 1. UVC IAD + IF 0 (VideoControl)
    body += bytes((0x08, 0x0B, 0x00, 0x02, 0x0E, 0x03, 0x00, 0x02))
    body += bytes((0x09, 0x04, 0x00, 0x00, 0x00, 0x0E, 0x01, 0x00, 0x02))

    vc_units = bytearray()
    # Camera Input Terminal ID 1 (18 B)
    vc_units += bytes((
        0x12, 0x24, 0x02, 0x01, 0x01, 0x02, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    ))
    # Processing Unit ID 2 (11 B); V2 exposes Backlight Comp (bit 8) -> aspect_mode
    pu_bm1 = 0x01 if cfg_key.startswith("m3_") else 0x00
    vc_units += bytes((0x0B, 0x24, 0x05, 0x02, 0x01, 0x00, 0x00, 0x02, 0x1F, pu_bm1, 0x00))
    if enable_xu:
        xu = spec["uvc_xu"]
        guid_bytes = xu["guid_ascii"].encode("ascii")
        assert len(guid_bytes) == 16
        bm = bytes(xu["bm_controls"])
        xu_desc = (
            bytes((25 + len(bm), 0x24, 0x06, xu["unit_id"]))
            + guid_bytes
            + bytes((xu["num_controls"], 0x01, xu["source_id"], len(bm)))
            + bm
            + bytes((0x00,))
        )
        vc_units += xu_desc
        ot_src = xu["unit_id"]
    else:
        ot_src = 2
    # Output Terminal ID 3 (9 B)
    vc_units += bytes((0x09, 0x24, 0x03, 0x03, 0x01, 0x01, 0x00, ot_src, 0x00))

    vc_hdr_len = 13
    vc_total_len = vc_hdr_len + len(vc_units)
    body += (
        bytes((vc_hdr_len, 0x24, 0x01, 0x00, 0x01))
        + _u16le(vc_total_len)
        + _u32le(cfg["uvc_clock_hz"])
        + bytes((0x01, 0x01))
    )
    body += vc_units

    # 2. IF 1 Standard (VideoStreaming) + VS_INPUT_HEADER + Formats + Frames
    body += bytes((0x09, 0x04, 0x01, 0x00, 0x01, 0x0E, 0x02, 0x00, 0x00))

    vs_formats = bytearray()
    for fentry in cfg["formats"]:
        fdef = fmt_defs[fentry["name"]]
        frames = fentry["frames"]
        bpp = fdef["bpp"]
        if fdef["kind"] == "uncompressed":
            vs_formats += (
                bytes((0x1B, 0x24, 0x04, fdef["format_index"], len(frames)))
                + bytes(fdef["guid"])
                + bytes((bpp, 0x01, 0x00, 0x00, 0x00, 0x00))
            )
            frame_sub = 0x05
        else:
            vs_formats += bytes((0x0B, 0x24, 0x06, fdef["format_index"], len(frames), 0x01, 0x01, 0x00, 0x00, 0x00, 0x00))
            frame_sub = 0x07

        for fidx, fr in enumerate(frames, start=1):
            w = fr["w"]
            h = fr["h"]
            fps_list = fr["fps"]
            def_iv = iv_map[str(fr["def_fps"])]
            min_br = fr.get("min_bitrate", w * h * bpp * min(fps_list))
            max_br = fr.get("max_bitrate", w * h * bpp * max(fps_list))
            max_buf = w * h * bpp // 8
            fr_len = 26 + 4 * len(fps_list)
            vs_formats += bytes((fr_len, 0x24, frame_sub, fidx, 0x00))
            vs_formats += _u16le(w) + _u16le(h)
            vs_formats += _u32le(min_br) + _u32le(max_br) + _u32le(max_buf) + _u32le(def_iv)
            vs_formats.append(len(fps_list))
            for fps in fps_list:
                vs_formats += _u32le(iv_map[str(fps)])

        # VS_COLORFORMAT (BT.709 for YUV/MJPEG, matrix=0 unspecified for RGB24)
        mat = 0x00 if fentry["name"] == "RGB24" else 0x01
        vs_formats += bytes((0x06, 0x24, 0x0D, 0x01, 0x01, mat))

    n_fmts = len(cfg["formats"])
    vs_hdr_len = 13 + n_fmts
    vs_total_len = vs_hdr_len + len(vs_formats)
    body += (
        bytes((vs_hdr_len, 0x24, 0x01, n_fmts))
        + _u16le(vs_total_len)
        + bytes((0x83, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01))
        + bytes(n_fmts)
    )
    body += vs_formats

    # EP 0x83 Bulk IN (+ SS Companion)
    body += bytes((0x07, 0x05, 0x83, 0x02)) + _u16le(cfg["video_ep_mps"]) + bytes((0x00,))
    if is_ss:
        body += bytes((0x06, 0x30, cfg["video_ep_burst"], 0x00, 0x00, 0x00))

    # 3. UAC 1.0 IAD + IF 2 (AC) + IF 3 (AS IN) [+ IF 4 (AS OUT)]
    uac_ch = 2 if uac_48k_only else cfg["uac_channels"]
    uac_ch_cfg = 0x0003 if uac_48k_only else cfg["uac_ch_config"]
    fu_len = 8 + uac_ch
    ac_units = bytearray()
    # Capture path: IT 1 (0x0602) -> FU 2 (Master Mute) -> OT 3 (0x0101 USB Streaming)
    ac_units += (
        bytes((0x0C, 0x24, 0x02, 0x01, 0x02, 0x06, 0x00, uac_ch))
        + _u16le(uac_ch_cfg)
        + bytes((0x00, 0x00))
    )
    ac_units += bytes((fu_len, 0x24, 0x06, 0x02, 0x01, 0x01, 0x01)) + bytes(uac_ch) + bytes((0x00,))
    ac_units += bytes((0x09, 0x24, 0x03, 0x03, 0x01, 0x01, 0x00, 0x02, 0x00))

    if uac_out:
        # Playback path: IT 4 (0x0101 USB Streaming) -> FU 5 (Master Mute) -> OT 6 (0x0302 Headphones)
        ac_units += (
            bytes((0x0C, 0x24, 0x02, 0x04, 0x01, 0x01, 0x00, 0x02))
            + _u16le(0x0003)
            + bytes((0x00, 0x00))
        )
        ac_units += bytes((0x0A, 0x24, 0x06, 0x05, 0x04, 0x01, 0x01, 0x00, 0x00, 0x00))
        ac_units += bytes((0x09, 0x24, 0x03, 0x06, 0x02, 0x03, 0x00, 0x05, 0x00))
        ac_hdr_ifaces = bytes((0x02, 0x03, 0x04))
        ac_hdr_len = 10
        iad_if_cnt = 3
    else:
        ac_hdr_ifaces = bytes((0x01, 0x03))
        ac_hdr_len = 9
        iad_if_cnt = 2

    ac_total_len = ac_hdr_len + len(ac_units)
    body += bytes((0x08, 0x0B, 0x02, iad_if_cnt, 0x01, 0x02, 0x00, 0x04))
    body += bytes((0x09, 0x04, 0x02, 0x00, 0x00, 0x01, 0x01, 0x00, 0x04))
    body += bytes((ac_hdr_len, 0x24, 0x01, 0x00, 0x01)) + _u16le(ac_total_len) + ac_hdr_ifaces
    body += ac_units

    # IF 3 Alt 0 (zero-bandwidth)
    body += bytes((0x09, 0x04, 0x03, 0x00, 0x00, 0x01, 0x02, 0x00, 0x04))

    alts = cfg["uac_alts"]
    if uac_48k_only:
        alt48 = dict(
            next(
                a for a in alts
                if a["channels"] == 2 and a["bit_res"] == 16 and a["rate_hz"] == 48000
            )
        )
        alt48["alt"] = 1
        alts = [alt48]
    elif uac_6ch:
        alt6 = dict(next(a for a in alts if a["channels"] == 6))
        alt6["alt"] = 1
        if uac_6ch_24bit:
            alt6["subframe_sz"] = 3
            alt6["bit_res"] = 24
            alt6["mps"] = 864
        alts = [alt6]

    for a in alts:
        body += bytes((0x09, 0x04, 0x03, a["alt"], 0x01, 0x01, 0x02, 0x00, 0x04))
        body += bytes((0x07, 0x24, 0x01, 0x03, 0x00, 0x01, 0x00))
        body += (
            bytes((0x0B, 0x24, 0x02, 0x01, a["channels"], a["subframe_sz"], a["bit_res"], 0x01))
            + _u24le(a["rate_hz"])
        )
        body += bytes((0x09, 0x05, 0x82, cfg["uac_ep_attr"])) + _u16le(a["mps"]) + bytes((0x04, 0x00, 0x00))
        if is_ss:
            body += bytes((0x06, 0x30, 0x00, 0x00)) + _u16le(a["mps"])
        body += bytes((0x07, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00))

    if uac_out:
        # IF 4 Alt 0 (zero-bandwidth) + AudioStreaming OUT alts (EP 0x02 Iso Adaptive OUT)
        body += bytes((0x09, 0x04, 0x04, 0x00, 0x00, 0x01, 0x02, 0x00, 0x04))
        for a in cfg["uac_out_alts"]:
            body += bytes((0x09, 0x04, 0x04, a["alt"], 0x01, 0x01, 0x02, 0x00, 0x04))
            body += bytes((0x07, 0x24, 0x01, 0x04, 0x01, 0x01, 0x00))
            body += (
                bytes((0x0B, 0x24, 0x02, 0x01, a["channels"], a["subframe_sz"], a["bit_res"], 0x01))
                + _u24le(a["rate_hz"])
            )
            body += (
                bytes((0x09, 0x05, 0x02, cfg["uac_out_ep_attr"]))
                + _u16le(a["mps"])
                + bytes((0x04, 0x00, 0x00))
            )
            if is_ss:
                body += bytes((0x06, 0x30, 0x00, 0x00)) + _u16le(a["mps"])
            body += bytes((0x07, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00))

    # 4. HID Interface (IF 4, or IF 5 when UAC OUT occupies IF 4) + HID descriptor + EP 0x84 Intr IN
    hid_if = 5 if uac_out else 4
    num_if = 6 if uac_out else 5
    body += bytes((0x09, 0x04, hid_if, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00))
    hid_ofs = 9 + len(body)
    body += bytes((0x09, 0x21, 0x10, 0x01, 0x21, 0x01, 0x22)) + _u16le(cfg["hid_report_len"])
    body += bytes((0x07, 0x05, 0x84, 0x03, 0x40, 0x00, 0x10))
    if is_ss:
        body += bytes((0x06, 0x30, 0x00, 0x00, 0x40, 0x00))

    total_len = 9 + len(body)
    cfg_hdr = bytes((0x09, 0x02)) + _u16le(total_len) + bytes((num_if, 0x01, 0x00, 0x80, cfg["max_power"]))
    return bytes(cfg_hdr + body), hid_ofs


def gen_usb_desc(data_path: Path, out_desc: Path, out_uvc: Path) -> None:
    spec = json.loads(data_path.read_text(encoding="utf-8"))
    vid = spec["vendor_id"]
    rec_pid = spec["recovery_pid"]

    rec_cfg = spec["recovery_config"]
    cfg_recovery = (
        bytes((0x09, 0x02, 0x1B, 0x00, 0x01, 0x01, 0x00, 0x80, rec_cfg["max_power"]))
        + bytes((0x09, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00))
        + bytes((0x09, 0x21, 0x10, 0x01, 0x21, 0x01, 0x22))
        + _u16le(rec_cfg["hid_report_len"])
    )

    hid_alt = bytes(spec["hid_reports"]["alt"])
    hid_vs = bytes(spec["hid_reports"]["vs"])

    strs = spec["strings"]
    str_langid = bytes((0x04, 0x03)) + _u16le(strs["langid"])
    str_mfg = _utf16le_str_desc(strs["manufacturer"])
    str_ser_fb = strs["serial_fallback_ascii"].encode("ascii")
    str_ser_rec = _utf16le_str_desc(strs["serial_recovery"])
    str_aud_ss = _utf16le_str_desc(strs["audio_ss"])
    str_aud_hs = _utf16le_str_desc(strs["audio_hs"])

    prod_def = {k: _utf16le_str_desc(v) for k, v in strs["product_default"].items()}
    prod_rec = {k: _utf16le_str_desc(v) for k, v in strs["product_recovery"].items()}

    dev_rec_ss = (
        bytes((0x12, 0x01, 0x20, 0x03, 0x00, 0x00, 0x00, 0x09))
        + _u16le(vid) + _u16le(rec_pid)
        + bytes((0x00, 0x31, 0x01, 0x02, 0x03, 0x01))
    )
    dev_rec_hs = (
        bytes((0x12, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x40))
        + _u16le(vid) + _u16le(rec_pid)
        + bytes((0x00, 0x21, 0x01, 0x02, 0x03, 0x01))
    )

    lines: list[str] = [
        "/* SPDX-License-Identifier: GPL-2.0-only */",
        "/* Generated by tools/gen_fw_data.py from usb_descriptors.json. */",
        "#ifndef USB_DESC_GEN_H",
        "#define USB_DESC_GEN_H",
        "",
        f"#define CFG_DESC_RECOVERY_LEN       {len(cfg_recovery)}U",
        f"#define HID_REPORT_ALT_LEN          {len(hid_alt)}U",
        f"#define HID_REPORT_VS_LEN           {len(hid_vs)}U",
        f"#define STR_LANGID_LEN              {len(str_langid)}U",
        f"#define STR_MFG_LEN                 {len(str_mfg)}U",
        f"#define STR_SERIAL_FALLBACK_LEN     {len(str_ser_fb)}U",
        f"#define STR_SERIAL_RECOVERY_LEN     {len(str_ser_rec)}U",
        f"#define STR_AUDIO_SS_DEFAULT_LEN    {len(str_aud_ss)}U",
        f"#define STR_AUDIO_HS_DEFAULT_LEN    {len(str_aud_hs)}U",
        "",
        "#if MS_IS_S_SERIES",
        f"#define STR_PROD_DEFAULT_LEN        {len(prod_def['ms2130s'])}U",
        f"#define STR_PROD_RECOVERY_LEN       {len(prod_rec['ms2130s'])}U",
    ]

    # S-series combinations: optional 48k/16b/2ch-only hook + (uac_out) x (xu) x (6ch24, 6ch, default)
    m5_cases = [
        ("MS_DEMO_HOOKS && MS_DEMO_UAC_48K_ONLY && MS_ENABLE_UVC_XU", True, False, False, False, True),
        ("MS_DEMO_HOOKS && MS_DEMO_UAC_48K_ONLY", False, False, False, False, True),
        ("MS_UAC_OUT && MS_ENABLE_UVC_XU && MS_UAC_6CH_24BIT", True, True, True, True, False),
        ("MS_UAC_OUT && MS_ENABLE_UVC_XU && MS_UAC_6CH", True, True, False, True, False),
        ("MS_UAC_OUT && MS_ENABLE_UVC_XU", True, False, False, True, False),
        ("MS_UAC_OUT && MS_UAC_6CH_24BIT", False, True, True, True, False),
        ("MS_UAC_OUT && MS_UAC_6CH", False, True, False, True, False),
        ("MS_UAC_OUT", False, False, False, True, False),
        ("MS_ENABLE_UVC_XU && MS_UAC_6CH_24BIT", True, True, True, False, False),
        ("MS_ENABLE_UVC_XU && MS_UAC_6CH", True, True, False, False, False),
        ("MS_ENABLE_UVC_XU", True, False, False, False, False),
        ("MS_UAC_6CH_24BIT", False, True, True, False, False),
        ("MS_UAC_6CH", False, True, False, False, False),
        (None, False, False, False, False, False),
    ]
    for idx, (cond, xu, uac6, uac6_24, uac_out, uac_48k) in enumerate(m5_cases):
        ss_bytes, ss_hid = _build_config_desc(spec, "m5_ss", xu, uac6, uac6_24, uac_out, uac_48k)
        hs_bytes, hs_hid = _build_config_desc(spec, "m5_hs", xu, uac6, uac6_24, uac_out, uac_48k)
        if idx == 0:
            lines.append(f"#if {cond}")
        elif cond is not None:
            lines.append(f"#elif {cond}")
        else:
            lines.append("#else")
        lines.append(f"#define CFG_DESC_M5_SS_LEN          {len(ss_bytes)}U")
        lines.append(f"#define CFG_DESC_M5_HS_LEN          {len(hs_bytes)}U")
        lines.append(f"#define CFG_DESC_M5_SS_HID_OFS      {ss_hid}U")
        lines.append(f"#define CFG_DESC_M5_HS_HID_OFS      {hs_hid}U")
        lines.append("#ifdef USB_DESC_IMPL")
        lines.append("#define CFG_DESC_M5_SS_INIT \\\n" + _fmt_bytes(ss_bytes))
        lines.append("#define CFG_DESC_M5_HS_INIT \\\n" + _fmt_bytes(hs_bytes))
        lines.append("#endif")
    lines.append("#endif")

    lines.append("#else")
    lines.append(f"#define STR_PROD_DEFAULT_LEN        {len(prod_def['ms2130'])}U")
    lines.append(f"#define STR_PROD_RECOVERY_LEN       {len(prod_rec['ms2130'])}U")

    # Non-S 2 combinations: (xu in 0,1)
    for idx, (cond, xu) in enumerate([("MS_ENABLE_UVC_XU", True), (None, False)]):
        ss_bytes, ss_hid = _build_config_desc(spec, "m3_ss", xu, False, False)
        hs_bytes, hs_hid = _build_config_desc(spec, "m3_hs", xu, False, False)
        lines.append(f"#if {cond}" if idx == 0 else "#else")
        lines.append(f"#define CFG_DESC_M3_SS_LEN          {len(ss_bytes)}U")
        lines.append(f"#define CFG_DESC_M3_HS_LEN          {len(hs_bytes)}U")
        lines.append(f"#define CFG_DESC_M3_SS_HID_OFS      {ss_hid}U")
        lines.append(f"#define CFG_DESC_M3_HS_HID_OFS      {hs_hid}U")
        lines.append("#ifdef USB_DESC_IMPL")
        lines.append("#define CFG_DESC_M3_SS_INIT \\\n" + _fmt_bytes(ss_bytes))
        lines.append("#define CFG_DESC_M3_HS_INIT \\\n" + _fmt_bytes(hs_bytes))
        lines.append("#endif")
    lines.append("#endif")
    lines.append("#endif")
    lines.append("")

    # Static descriptors + strings (only expanded inside usb_desc.c)
    vid_lo = vid & 0xFF
    vid_hi = (vid >> 8) & 0xFF
    lines.extend([
        "#ifdef USB_DESC_IMPL",
        "#if MS_UAC_6CH_24BIT",
        "#define USB_BCD_DEV_BASE            0x02U",
        "#elif MS_UAC_6CH",
        "#define USB_BCD_DEV_BASE            0x01U",
        "#else",
        "#define USB_BCD_DEV_BASE            0x00U",
        "#endif",
        "#if MS_UAC_OUT",
        "#define USB_BCD_DEV_LO              (USB_BCD_DEV_BASE | 0x04U)",
        "#else",
        "#define USB_BCD_DEV_LO              USB_BCD_DEV_BASE",
        "#endif",
        "",
        "#define DEV_DESC_SS_INIT_BYTES \\",
        "    0x12U, 0x01U, 0x20U, 0x03U, 0xEFU, 0x02U, 0x01U, 0x09U, \\",
        f"    0x{vid_lo:02X}U, 0x{vid_hi:02X}U, (uint8_t)(MS_DEFAULT_PID & 0xFFU), (uint8_t)(MS_DEFAULT_PID >> 8), \\",
        "    USB_BCD_DEV_LO, 0x31U, 0x01U, 0x02U, 0x03U, 0x01U",
        "#define DEV_DESC_HS_INIT_BYTES \\",
        "    0x12U, 0x01U, 0x00U, 0x02U, 0xEFU, 0x02U, 0x01U, 0x40U, \\",
        f"    0x{vid_lo:02X}U, 0x{vid_hi:02X}U, (uint8_t)(MS_DEFAULT_PID & 0xFFU), (uint8_t)(MS_DEFAULT_PID >> 8), \\",
        "    USB_BCD_DEV_LO, 0x21U, 0x01U, 0x02U, 0x03U, 0x01U",
        "#define DEV_DESC_REC_SS_INIT \\\n" + _fmt_bytes(dev_rec_ss),
        "#define DEV_DESC_REC_HS_INIT \\\n" + _fmt_bytes(dev_rec_hs),
        "#define BOS_DESC_INIT \\\n" + _fmt_bytes(spec["bos_desc"]),
        "#define DEV_QUAL_DESC_INIT \\\n" + _fmt_bytes(spec["dev_qual"]["normal"]),
        "#define DEV_QUAL_DESC_REC_INIT \\\n" + _fmt_bytes(spec["dev_qual"]["recovery"]),
        "#define CFG_DESC_RECOVERY_INIT \\\n" + _fmt_bytes(cfg_recovery),
        "#define HID_REPORT_ALT_INIT \\\n" + _fmt_bytes(hid_alt),
        "#define HID_REPORT_VS_INIT \\\n" + _fmt_bytes(hid_vs),
        "#define STR_LANGID_INIT \\\n" + _fmt_bytes(str_langid),
        "#define STR_MFG_INIT \\\n" + _fmt_bytes(str_mfg),
        "#define STR_SERIAL_FALLBACK_INIT \\\n" + _fmt_bytes(str_ser_fb),
        "#define STR_SERIAL_RECOVERY_INIT \\\n" + _fmt_bytes(str_ser_rec),
        "#define STR_AUDIO_SS_DEFAULT_INIT \\\n" + _fmt_bytes(str_aud_ss),
        "#define STR_AUDIO_HS_DEFAULT_INIT \\\n" + _fmt_bytes(str_aud_hs),
        "#if MS_IS_S_SERIES",
        "#if MS_HAS_HDMI_TX || (MS_DEMO_HOOKS && (MS_CPU_MHZ >= 48U))",
        "#define STR_PROD_DEFAULT_INIT \\\n" + _fmt_bytes(prod_def["ms2131s"]),
        "#define STR_PROD_RECOVERY_INIT \\\n" + _fmt_bytes(prod_rec["ms2131s"]),
        "#else",
        "#define STR_PROD_DEFAULT_INIT \\\n" + _fmt_bytes(prod_def["ms2130s"]),
        "#define STR_PROD_RECOVERY_INIT \\\n" + _fmt_bytes(prod_rec["ms2130s"]),
        "#endif",
        "#else",
        "#if MS_HAS_HDMI_TX",
        "#define STR_PROD_DEFAULT_INIT \\\n" + _fmt_bytes(prod_def["ms2131"]),
        "#define STR_PROD_RECOVERY_INIT \\\n" + _fmt_bytes(prod_rec["ms2131"]),
        "#else",
        "#define STR_PROD_DEFAULT_INIT \\\n" + _fmt_bytes(prod_def["ms2130"]),
        "#define STR_PROD_RECOVERY_INIT \\\n" + _fmt_bytes(prod_rec["ms2130"]),
        "#endif",
        "#endif",
        "#endif /* USB_DESC_IMPL */",
        "",
        "#endif /* USB_DESC_GEN_H */",
        "",
    ])
    out_desc.write_text("\n".join(lines), encoding="utf-8", newline="\n")

    # Emit uvc_tables_gen.h (single source of truth for uvc.c frame sizes & intervals)
    iv_map = spec["fps_intervals_100ns"]
    v3_frames = spec["uvc_frames"]["v3"]
    v2_frames = spec["uvc_frames"]["v2"]
    m5_ss_fmts = {f["name"]: len(f["frames"]) for f in spec["configs"]["m5_ss"]["formats"]}
    v3_16 = [f"    {w * h * 2}UL" for w, h in v3_frames]
    v3_nv12 = [f"    {w * h * 3 // 2}UL" for w, h in v3_frames[: m5_ss_fmts["NV12"]]]
    v3_rgb24 = [f"    {w * h * 3}UL" for w, h in v3_frames[: m5_ss_fmts["RGB24"]]]
    v2_16 = [f"    {w * h * 2}UL" for w, h in v2_frames]

    uvc_lines = [
        "/* SPDX-License-Identifier: GPL-2.0-only */",
        "/* Generated by tools/gen_fw_data.py from usb_descriptors.json. */",
        "#ifndef UVC_TABLES_GEN_H",
        "#define UVC_TABLES_GEN_H",
        "",
        "#if MS_IS_S_SERIES",
        f"#define IV_240FPS               {iv_map['240']}UL",
        f"#define IV_144FPS               {iv_map['144']}UL",
        f"#define IV_120FPS               {iv_map['120']}UL",
        "#endif",
        f"#define IV_60FPS                {iv_map['60']}UL",
        f"#define IV_50FPS                {iv_map['50']}UL",
        f"#define IV_30FPS                {iv_map['30']}UL",
        f"#define IV_25FPS                {iv_map['25']}UL",
        f"#define IV_10FPS                {iv_map['10']}UL",
        f"#define IV_5FPS                 {iv_map['5']}UL",
        "",
        "#if MS_IS_S_SERIES",
        "#define VS_FRAME_SIZE_TBL_INIT \\\n" + ", \\\n".join(v3_16),
        "#define VS_FRAME_SIZE_NV12_INIT \\\n" + ", \\\n".join(v3_nv12),
        "#define VS_FRAME_SIZE_RGB24_INIT \\\n" + ", \\\n".join(v3_rgb24),
        "#else",
        "#define VS_FRAME_SIZE_TBL_INIT \\\n" + ", \\\n".join(v2_16),
        "#endif",
        "",
        "#endif /* UVC_TABLES_GEN_H */",
        "",
    ]
    out_uvc.write_text("\n".join(uvc_lines), encoding="utf-8", newline="\n")


def main() -> int:
    ap = argparse.ArgumentParser(description="Generate firmware C headers from JSON data.")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_usb = sub.add_parser("usb_desc")
    p_usb.add_argument("input", type=Path)
    p_usb.add_argument("out_desc", type=Path)
    p_usb.add_argument("out_uvc", type=Path)

    p_edid = sub.add_parser("edid")
    p_edid.add_argument("input", type=Path)
    p_edid.add_argument("output", type=Path)

    p_mjpeg = sub.add_parser("mjpeg")
    p_mjpeg.add_argument("input", type=Path)
    p_mjpeg.add_argument("output", type=Path)

    p_modes = sub.add_parser("video_modes")
    p_modes.add_argument("input", type=Path)
    p_modes.add_argument("output", type=Path)

    args = ap.parse_args()
    if args.cmd == "usb_desc":
        gen_usb_desc(args.input, args.out_desc, args.out_uvc)
    elif args.cmd == "edid":
        gen_edid_fallback(args.input, args.output)
    elif args.cmd == "mjpeg":
        gen_mjpeg_qtab(args.input, args.output)
    elif args.cmd == "video_modes":
        gen_video_modes(args.input, args.output)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
