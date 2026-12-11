# SPDX-License-Identifier: GPL-2.0-only
"""Unified v1 JSON report schema and self-contained offline HTML A/B scorecard."""

from __future__ import annotations

from datetime import datetime, timezone
import html
import json
import os
import uuid
from typing import Any

from . import (
    SCHEMA_VERSION,
    STATUS_FAIL,
    STATUS_PASS,
    STATUS_SKIP,
    STATUS_WARN,
    STATUS_XFAIL_STOCK,
)


def summarize_tiers(tiers: dict[str, Any]) -> dict[str, Any]:
    """Roll up check counts across all executed tiers."""
    counts = {
        "pass": 0,
        "fail": 0,
        "warn": 0,
        "skip": 0,
        "xfail_stock": 0,
    }
    for tier_data in tiers.values():
        if not isinstance(tier_data, dict):
            continue
        for chk in tier_data.get("checks") or []:
            st = chk.get("status", "")
            if st == STATUS_PASS:
                counts["pass"] += 1
            elif st == STATUS_FAIL:
                counts["fail"] += 1
            elif st == STATUS_WARN:
                counts["warn"] += 1
            elif st == STATUS_SKIP:
                counts["skip"] += 1
            elif st == STATUS_XFAIL_STOCK:
                counts["xfail_stock"] += 1

    if counts["fail"] > 0:
        overall = STATUS_FAIL
    elif counts["warn"] > 0:
        overall = STATUS_WARN
    elif counts["pass"] > 0:
        overall = STATUS_PASS
    else:
        overall = STATUS_SKIP

    return {**counts, "overall": overall}


def build_report(
    dut: dict[str, Any],
    host: dict[str, Any],
    tiers: dict[str, Any],
    profile_name: str = "custom",
    run_id: str | None = None,
) -> dict[str, Any]:
    """Construct a unified ms213x-hw-report.v1 JSON report dict."""
    return {
        "schema_version": SCHEMA_VERSION,
        "run_id": run_id or uuid.uuid4().hex[:12],
        "timestamp_utc": datetime.now(timezone.utc).isoformat(),
        "profile": profile_name,
        "host": host,
        "dut": dut,
        "summary": summarize_tiers(tiers),
        "tiers": tiers,
    }


def validate_report_schema(report: dict[str, Any]) -> list[str]:
    """Validate required fields of a ms213x-hw-report.v1 document."""
    errs: list[str] = []
    if report.get("schema_version") != SCHEMA_VERSION:
        errs.append(f"unexpected schema_version: {report.get('schema_version')!r}")
    for key in ("run_id", "timestamp_utc", "host", "dut", "summary", "tiers"):
        if key not in report:
            errs.append(f"missing top-level key: {key}")
    summary = report.get("summary")
    if isinstance(summary, dict):
        for k in ("pass", "fail", "warn", "skip", "overall"):
            if k not in summary:
                errs.append(f"missing summary.{k}")
    else:
        errs.append("summary must be an object")
    if not isinstance(report.get("tiers"), dict):
        errs.append("tiers must be an object")
    return errs


def save_report_json(report: dict[str, Any], out_path: str) -> None:
    parent = os.path.dirname(os.path.abspath(out_path))
    if parent:
        os.makedirs(parent, exist_ok=True)
    with open(out_path, "w", encoding="utf-8") as fh:
        json.dump(report, fh, indent=2)
        fh.write("\n")


def load_report_json(path: str) -> dict[str, Any]:
    with open(path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    if not isinstance(data, dict):
        raise ValueError(f"report {path} is not a JSON object")
    return data


def _esc(val: Any) -> str:
    return html.escape(str(val), quote=True)


def _badge(text: str, kind: str) -> str:
    cls = {
        "pass": "b-pass",
        "fail": "b-fail",
        "warn": "b-warn",
        "skip": "b-skip",
        "info": "b-info",
    }.get(kind, "b-info")
    return f'<span class="badge {cls}">{_esc(text)}</span>'


def _status_kind(status: str) -> str:
    s = status.upper()
    if s == STATUS_PASS:
        return "pass"
    if s == STATUS_FAIL:
        return "fail"
    if s in (STATUS_WARN, STATUS_XFAIL_STOCK):
        return "warn"
    return "skip"


def _render_esf_svg(
    stock_fmt: dict[str, Any] | None,
    open_fmt: dict[str, Any] | None,
    fmt_label: str,
) -> str:
    """Render inline SVG slanted-edge step-response profile comparing Stock vs Open."""
    w, h = 560, 220
    pad_l, pad_r, pad_t, pad_b = 46, 20, 24, 34
    pw = w - pad_l - pad_r
    ph = h - pad_t - pad_b

    def to_xy(x_px: float, y_val: float) -> tuple[float, float]:
        # X range: -8..+8 px, Y range: 0..260 luma
        xn = (max(-8.0, min(8.0, x_px)) + 8.0) / 16.0
        yn = max(0.0, min(260.0, y_val)) / 260.0
        return pad_l + xn * pw, pad_t + (1.0 - yn) * ph

    def polyline(fmt_obj: dict[str, Any] | None, color: str, dash: str = "") -> str:
        if not fmt_obj:
            return ""
        sl = fmt_obj.get("slanted_edge") or {}
        xs = sl.get("esf_x") or []
        ys = sl.get("esf_y") or []
        if len(xs) < 2 or len(xs) != len(ys):
            return ""
        pts = " ".join(f"{to_xy(float(x), float(y))[0]:.1f},{to_xy(float(x), float(y))[1]:.1f}" for x, y in zip(xs, ys))
        da = f' stroke-dasharray="{dash}"' if dash else ""
        return f'<polyline fill="none" stroke="{color}" stroke-width="2.2"{da} points="{pts}"/>'

    # Ideal 40 -> 215 step guide line.
    x_lo, y_40 = to_xy(-8.0, 40.0)
    x_mid, _ = to_xy(0.0, 40.0)
    _, y_215 = to_xy(0.0, 215.0)
    x_hi, _ = to_xy(8.0, 215.0)
    ideal_pts = f"{x_lo:.1f},{y_40:.1f} {x_mid:.1f},{y_40:.1f} {x_mid:.1f},{y_215:.1f} {x_hi:.1f},{y_215:.1f}"

    grid_lines: list[str] = []
    for y_tick in (0, 40, 128, 215, 255):
        _, gy = to_xy(0.0, float(y_tick))
        grid_lines.append(
            f'<line x1="{pad_l}" y1="{gy:.1f}" x2="{w - pad_r}" y2="{gy:.1f}" stroke="#2d3748" stroke-width="1"/>'
            f'<text x="{pad_l - 6}" y="{gy + 4:.1f}" text-anchor="end" fill="#94a3b8" font-size="10">{y_tick}</text>'
        )

    for x_tick in (-8, -4, 0, 4, 8):
        gx, _ = to_xy(float(x_tick), 0.0)
        grid_lines.append(
            f'<line x1="{gx:.1f}" y1="{pad_t}" x2="{gx:.1f}" y2="{h - pad_b}" stroke="#1e293b" stroke-width="1"/>'
            f'<text x="{gx:.1f}" y="{h - 12}" text-anchor="middle" fill="#94a3b8" font-size="10">{x_tick:+d}px</text>'
        )

    return (
        f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="ESF step response {fmt_label}">'
        f'<rect x="0" y="0" width="{w}" height="{h}" rx="6" fill="#0f172a"/>'
        f'<text x="{pad_l}" y="15" fill="#e2e8f0" font-size="12" font-weight="600">'
        f'Slanted-Edge Step Response ({_esc(fmt_label.upper())}, 40 -&gt; 215)</text>'
        + "".join(grid_lines)
        + f'<polyline fill="none" stroke="#64748b" stroke-width="1.2" stroke-dasharray="4,3" points="{ideal_pts}"/>'
        + polyline(stock_fmt, "#f59e0b", "6,3")
        + polyline(open_fmt, "#22c55e", "")
        + f'<rect x="{w - 205}" y="6" width="10" height="10" fill="#f59e0b"/>'
        + f'<text x="{w - 190}" y="15" fill="#cbd5e1" font-size="10">Stock</text>'
        + f'<rect x="{w - 140}" y="6" width="10" height="10" fill="#22c55e"/>'
        + f'<text x="{w - 125}" y="15" fill="#cbd5e1" font-size="10">Open</text>'
        + f'<line x1="{w - 82}" y1="11" x2="{w - 68}" y2="11" stroke="#64748b" stroke-dasharray="3,2"/>'
        + f'<text x="{w - 64}" y="15" fill="#94a3b8" font-size="10">Ideal</text>'
        + "</svg>"
    )


def _render_de76_svg(
    stock_fmt: dict[str, Any] | None,
    open_fmt: dict[str, Any] | None,
    fmt_label: str,
) -> str:
    """Render inline SVG per-patch CIE76 dE76 grouped bar chart."""
    s_patches = (stock_fmt or {}).get("patches") or {}
    o_patches = (open_fmt or {}).get("patches") or {}
    names = list(o_patches.keys() or s_patches.keys())
    if not names:
        return ""

    w, h = 560, 220
    pad_l, pad_r, pad_t, pad_b = 42, 16, 26, 54
    pw = w - pad_l - pad_r
    ph = h - pad_t - pad_b

    max_de = 1.0
    for nm in names:
        max_de = max(
            max_de,
            float((s_patches.get(nm) or {}).get("de76", 0.0)),
            float((o_patches.get(nm) or {}).get("de76", 0.0)),
        )
    scale_max = max(5.0, float(int(max_de) + 1))

    bars: list[str] = []
    grp_w = pw / max(1, len(names))
    bw = max(4.0, (grp_w - 8.0) / 2.0)
    for idx, nm in enumerate(names):
        gx = pad_l + idx * grp_w + 4.0
        sv = float((s_patches.get(nm) or {}).get("de76", 0.0))
        ov = float((o_patches.get(nm) or {}).get("de76", 0.0))
        sh = (sv / scale_max) * ph
        oh = (ov / scale_max) * ph
        bars.append(
            f'<rect x="{gx:.1f}" y="{pad_t + ph - sh:.1f}" width="{bw:.1f}" height="{sh:.1f}" fill="#f59e0b"/>'
            f'<rect x="{gx + bw + 1:.1f}" y="{pad_t + ph - oh:.1f}" width="{bw:.1f}" height="{oh:.1f}" fill="#22c55e"/>'
            f'<text x="{gx + bw:.1f}" y="{h - 36}" text-anchor="end" fill="#94a3b8" font-size="9" '
            f'transform="rotate(-35 {gx + bw:.1f} {h - 36})">{_esc(nm)}</text>'
        )

    y_axis: list[str] = []
    for frac in (0.0, 0.5, 1.0):
        val = scale_max * frac
        yy = pad_t + ph * (1.0 - frac)
        y_axis.append(
            f'<line x1="{pad_l}" y1="{yy:.1f}" x2="{w - pad_r}" y2="{yy:.1f}" stroke="#2d3748" stroke-width="1"/>'
            f'<text x="{pad_l - 6}" y="{yy + 3:.1f}" text-anchor="end" fill="#94a3b8" font-size="10">{val:.1f}</text>'
        )

    return (
        f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="Patch dE76 {fmt_label}">'
        f'<rect x="0" y="0" width="{w}" height="{h}" rx="6" fill="#0f172a"/>'
        f'<text x="{pad_l}" y="16" fill="#e2e8f0" font-size="12" font-weight="600">'
        f'Per-Patch Color Error CIE76 dE76 ({_esc(fmt_label.upper())}, lower is better)</text>'
        + "".join(y_axis)
        + "".join(bars)
        + "</svg>"
    )


def _render_6ch_heatmap_svg(title: str, pcm_6ch: dict[str, Any] | None) -> str:
    """Render inline SVG 6x6 audio channel-slot vs injected-tone energy heatmap."""
    mat = (pcm_6ch or {}).get("matrix_db") or []
    if len(mat) != 6:
        return ""
    labels = ["FL", "FR", "FC", "LFE", "BL", "BR"]
    cell = 34
    pad_l, pad_t = 52, 42
    w = pad_l + 6 * cell + 16
    h = pad_t + 6 * cell + 26

    cells: list[str] = []
    for r in range(6):
        cy = pad_t + r * cell
        cells.append(f'<text x="{pad_l - 6}" y="{cy + 21}" text-anchor="end" fill="#cbd5e1" font-size="10">Slot {r}</text>')
        for c in range(6):
            cx = pad_l + c * cell
            val = float(mat[r][c])
            # Color scale: strong signal (> -30 dB) highlighted green on diagonal or red off-diagonal.
            if val > -30.0:
                fill = "#16a34a" if r == c else "#dc2626"
                txt_col = "#ffffff"
            elif val > -65.0:
                fill = "#854d0e"
                txt_col = "#fef08a"
            else:
                fill = "#1e293b"
                txt_col = "#64748b"
            cells.append(
                f'<rect x="{cx}" y="{cy}" width="{cell - 2}" height="{cell - 2}" rx="3" fill="{fill}"/>'
                f'<text x="{cx + cell / 2 - 1:.1f}" y="{cy + 20}" text-anchor="middle" fill="{txt_col}" font-size="9">{val:.0f}</text>'
            )

    col_hdr = "".join(
        f'<text x="{pad_l + c * cell + cell / 2 - 1:.1f}" y="{pad_t - 8}" text-anchor="middle" fill="#cbd5e1" font-size="10">{labels[c]}</text>'
        for c in range(6)
    )
    order = (pcm_6ch or {}).get("detected_order", "UNKNOWN")
    return (
        f'<svg viewBox="0 0 {w} {h}" class="heat-svg" role="img" aria-label="{_esc(title)}">'
        f'<rect x="0" y="0" width="{w}" height="{h}" rx="6" fill="#0f172a"/>'
        f'<text x="12" y="18" fill="#e2e8f0" font-size="11" font-weight="600">{_esc(title)}: {_esc(order)}</text>'
        + col_hdr
        + "".join(cells)
        + "</svg>"
    )


def _delta_badge(stock_val: float | None, open_val: float | None, lower_better: bool = True, unit: str = "") -> str:
    if stock_val is None or open_val is None:
        return _badge("n/a", "skip")
    diff = open_val - stock_val
    improved = (diff < -1e-6) if lower_better else (diff > 1e-6)
    regressed = (diff > 1e-6) if lower_better else (diff < -1e-6)
    kind = "pass" if improved else ("fail" if regressed else "info")
    return _badge(f"{diff:+.2f}{unit}", kind)


def render_comparison_html(
    stock_report: dict[str, Any],
    open_report: dict[str, Any],
    title: str = "MS213x Hardware Validation Scorecard (Stock vs Open)",
) -> str:
    """Render a zero-CDN self-contained HTML A/B comparison scorecard."""
    s_dut = stock_report.get("dut") or {}
    o_dut = open_report.get("dut") or {}
    s_sum = stock_report.get("summary") or {}
    o_sum = open_report.get("summary") or {}
    s_tiers = stock_report.get("tiers") or {}
    o_tiers = open_report.get("tiers") or {}

    # Video fidelity comparison rows.
    s_vfmts = (s_tiers.get("tier1_video") or {}).get("formats") or {}
    o_vfmts = (o_tiers.get("tier1_video") or {}).get("formats") or {}
    fmt_names = list(dict.fromkeys(list(o_vfmts.keys()) + list(s_vfmts.keys())))

    video_rows: list[str] = []
    proof_cards: list[str] = []
    for fn in fmt_names:
        sf = s_vfmts.get(fn) or {}
        of = o_vfmts.get(fn) or {}
        s_flip = "FLIP-V" if sf.get("flipped_v") else ("BGR-SWAP" if sf.get("bgr_swapped") else "OK")
        o_flip = "FLIP-V" if of.get("flipped_v") else ("BGR-SWAP" if of.get("bgr_swapped") else "OK")
        s_de = sf.get("mean_de76")
        o_de = of.get("mean_de76")
        s_ov = sf.get("overshoot_pct")
        o_ov = of.get("overshoot_pct")
        s_rg = sf.get("rg1_mod")
        o_rg = of.get("rg1_mod")
        video_rows.append(
            "<tr>"
            f"<td><strong>{_esc(fn.upper())}</strong></td>"
            f"<td>{_badge(s_flip, 'fail' if s_flip != 'OK' else 'pass')}</td>"
            f"<td>{_badge(o_flip, 'fail' if o_flip != 'OK' else 'pass')}</td>"
            f"<td>{_esc(s_de)} / <strong>{_esc(o_de)}</strong> {_delta_badge(s_de, o_de, True)}</td>"
            f"<td>{_esc(s_ov)}% / <strong>{_esc(o_ov)}%</strong> {_delta_badge(s_ov, o_ov, True, '%')}</td>"
            f"<td>{_esc(s_rg)}% / <strong>{_esc(o_rg)}%</strong> {_delta_badge(s_rg, o_rg, False, '%')}</td>"
            f"<td>{_esc(sf.get('esf_10_90_px'))} / <strong>{_esc(of.get('esf_10_90_px'))}</strong></td>"
            "</tr>"
        )
        # Embed proof strips if present.
        s_strip = ((sf.get("proof_strips") or {}).get("text_1px")) or ""
        o_strip = ((of.get("proof_strips") or {}).get("text_1px")) or ""
        if s_strip or o_strip:
            proof_cards.append(
                f'<div class="proof-card"><h4>{_esc(fn.upper())} 1:1 Text Strip</h4>'
                + (f'<div><span>Stock</span><img src="{_esc(s_strip)}" alt="Stock {_esc(fn)}"/></div>' if s_strip else "")
                + (f'<div><span>Open</span><img src="{_esc(o_strip)}" alt="Open {_esc(fn)}"/></div>' if o_strip else "")
                + "</div>"
            )

    primary_fmt = "rgb24" if ("rgb24" in o_vfmts or "rgb24" in s_vfmts) else (fmt_names[0] if fmt_names else "rgb24")
    esf_svg = _render_esf_svg(s_vfmts.get(primary_fmt), o_vfmts.get(primary_fmt), primary_fmt)
    de_svg = _render_de76_svg(s_vfmts.get(primary_fmt), o_vfmts.get(primary_fmt), primary_fmt)

    # Audio 6ch heatmaps & 2ch summary.
    s_aud = s_tiers.get("tier3_audio") or {}
    o_aud = o_tiers.get("tier3_audio") or {}
    heat_stock = _render_6ch_heatmap_svg("Stock 5.1 Matrix", s_aud.get("pcm_6ch"))
    heat_open = _render_6ch_heatmap_svg("Open 5.1 Matrix", o_aud.get("pcm_6ch"))

    # Mode-switch summary.
    s_t2 = s_tiers.get("tier2_modes") or {}
    o_t2 = o_tiers.get("tier2_modes") or {}
    s_relock = s_t2.get("relock_ms") or {}
    o_relock = o_t2.get("relock_ms") or {}

    # All check rows side by side.
    all_checks: dict[str, tuple[dict[str, Any] | None, dict[str, Any] | None]] = {}
    for tier_key in sorted(set(list(s_tiers.keys()) + list(o_tiers.keys()))):
        for chk in (s_tiers.get(tier_key) or {}).get("checks") or []:
            k = f"{tier_key}.{chk.get('name', '?')}"
            all_checks[k] = (chk, all_checks.get(k, (None, None))[1])
        for chk in (o_tiers.get(tier_key) or {}).get("checks") or []:
            k = f"{tier_key}.{chk.get('name', '?')}"
            all_checks[k] = (all_checks.get(k, (None, None))[0], chk)

    check_rows: list[str] = []
    for k, (sc, oc) in all_checks.items():
        s_st = sc.get("status", "SKIP") if sc else "SKIP"
        o_st = oc.get("status", "SKIP") if oc else "SKIP"
        s_dt = sc.get("detail", "") if sc else "-"
        o_dt = oc.get("detail", "") if oc else "-"
        check_rows.append(
            "<tr>"
            f"<td><code>{_esc(k)}</code></td>"
            f"<td>{_badge(s_st, _status_kind(s_st))} <span class=\"muted\">{_esc(s_dt)}</span></td>"
            f"<td>{_badge(o_st, _status_kind(o_st))} <span class=\"muted\">{_esc(o_dt)}</span></td>"
            "</tr>"
        )

    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<title>{_esc(title)}</title>
<style>
  :root {{
    --bg: #0b1120; --card: #111827; --border: #1f2937;
    --text: #e5e7eb; --muted: #9ca3af;
  }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0; padding: 24px; background: var(--bg); color: var(--text);
    font-family: ui-sans-serif, system-ui, -apple-system, Segoe UI, Roboto, sans-serif;
    line-height: 1.45;
  }}
  h1, h2, h3, h4 {{ margin: 0 0 12px 0; color: #f8fafc; }}
  .container {{ max-width: 1200px; margin: 0 auto; }}
  .grid-2 {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(460px, 1fr)); gap: 16px; margin-bottom: 20px; }}
  .card {{
    background: var(--card); border: 1px solid var(--border);
    border-radius: 10px; padding: 16px; margin-bottom: 18px;
  }}
  table {{ width: 100%; border-collapse: collapse; font-size: 13px; }}
  th, td {{ padding: 8px 10px; border-bottom: 1px solid var(--border); text-align: left; vertical-align: top; }}
  th {{ color: #94a3b8; font-weight: 600; text-transform: uppercase; font-size: 11px; letter-spacing: 0.04em; }}
  .badge {{
    display: inline-block; padding: 2px 7px; border-radius: 999px;
    font-size: 11px; font-weight: 600; letter-spacing: 0.02em;
  }}
  .b-pass {{ background: #14532d; color: #86efac; }}
  .b-fail {{ background: #7f1d1d; color: #fca5a5; }}
  .b-warn {{ background: #78350f; color: #fde68a; }}
  .b-skip {{ background: #1e293b; color: #94a3b8; }}
  .b-info {{ background: #1e3a8a; color: #bfdbfe; }}
  .muted {{ color: var(--muted); font-size: 12px; }}
  .chart-svg {{ width: 100%; height: auto; display: block; }}
  .heat-svg {{ width: 100%; max-width: 310px; height: auto; display: inline-block; }}
  .heat-wrap {{ display: flex; flex-wrap: wrap; gap: 18px; align-items: flex-start; }}
  .proof-wrap {{ display: flex; flex-wrap: wrap; gap: 14px; margin-top: 12px; }}
  .proof-card {{ background: #0f172a; border: 1px solid var(--border); border-radius: 8px; padding: 10px; }}
  .proof-card img {{ image-rendering: pixelated; border: 1px solid #334155; display: block; margin-top: 4px; }}
  code {{ font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; color: #93c5fd; }}
</style>
</head>
<body>
<div class="container">
  <h1>{_esc(title)}</h1>
  <p class="muted">Schema: <code>{_esc(SCHEMA_VERSION)}</code> | Self-contained offline report (zero external CDN)</p>

  <div class="card">
    <h2>DUT and Summary Comparison</h2>
    <table>
      <thead><tr><th>Metric</th><th>Stock Firmware</th><th>Open Firmware</th></tr></thead>
      <tbody>
        <tr><td>Overall Result</td>
          <td>{_badge(s_sum.get('overall', 'SKIP'), _status_kind(str(s_sum.get('overall', 'SKIP'))))}</td>
          <td>{_badge(o_sum.get('overall', 'SKIP'), _status_kind(str(o_sum.get('overall', 'SKIP'))))}</td></tr>
        <tr><td>Checks (Pass / Fail / Warn / Skip)</td>
          <td>{s_sum.get('pass', 0)} / {s_sum.get('fail', 0)} / {s_sum.get('warn', 0)} / {s_sum.get('skip', 0)}</td>
          <td>{o_sum.get('pass', 0)} / {o_sum.get('fail', 0)} / {o_sum.get('warn', 0)} / {o_sum.get('skip', 0)}</td></tr>
        <tr><td>Chip / Family / Port</td>
          <td>{_esc(s_dut.get('model', '?'))} ({_esc(s_dut.get('family', '?'))}) @ {_esc(s_dut.get('port', '?'))}</td>
          <td>{_esc(o_dut.get('model', '?'))} ({_esc(o_dut.get('family', '?'))}) @ {_esc(o_dut.get('port', '?'))}</td></tr>
        <tr><td>Firmware Version</td>
          <td>{_esc(s_dut.get('fw_version', 'stock'))}</td>
          <td>{_esc(o_dut.get('fw_version', 'open'))}</td></tr>
        <tr><td>USB Speed / EDID SHA-256</td>
          <td>{_esc(s_dut.get('usb_speed_mbps', 0))} Mbps / <code>{_esc(str(s_dut.get('edid_sha256', ''))[:12])}</code></td>
          <td>{_esc(o_dut.get('usb_speed_mbps', 0))} Mbps / <code>{_esc(str(o_dut.get('edid_sha256', ''))[:12])}</code></td></tr>
        <tr><td>Mode Relock p50 / p95 / max (ms)</td>
          <td>{_esc(s_relock.get('p50', '-'))} / {_esc(s_relock.get('p95', '-'))} / {_esc(s_relock.get('max', '-'))}</td>
          <td>{_esc(o_relock.get('p50', '-'))} / {_esc(o_relock.get('p95', '-'))} / {_esc(o_relock.get('max', '-'))}</td></tr>
        <tr><td>SD Mute OK / Kernel USB Errors</td>
          <td>{_esc(s_t2.get('sd_mute_ok', '-'))} / {_esc(s_t2.get('dmesg_usb_errors', '-'))}</td>
          <td>{_esc(o_t2.get('sd_mute_ok', '-'))} / {_esc(o_t2.get('dmesg_usb_errors', '-'))}</td></tr>
      </tbody>
    </table>
  </div>

  <div class="card">
    <h2>Tier 1: Video Fidelity and Geometry</h2>
    <table>
      <thead>
        <tr>
          <th>Format</th><th>Stock Orient</th><th>Open Orient</th>
          <th>Mean dE76 (S / O)</th><th>Halo Overshoot (S / O)</th>
          <th>1px R-G Mod (S / O)</th><th>ESF 10-90% px (S / O)</th>
        </tr>
      </thead>
      <tbody>
        {"".join(video_rows) if video_rows else '<tr><td colspan="7" class="muted">No Tier 1 video measurements present.</td></tr>'}
      </tbody>
    </table>
    <div class="grid-2" style="margin-top:16px;">
      <div>{esf_svg}</div>
      <div>{de_svg}</div>
    </div>
    {f'<div class="proof-wrap">{"".join(proof_cards)}</div>' if proof_cards else ''}
  </div>

  <div class="card">
    <h2>Tier 3: Audio Fidelity and 5.1 Channel Order</h2>
    <table>
      <thead><tr><th>Metric</th><th>Stock</th><th>Open</th></tr></thead>
      <tbody>
        <tr><td>2ch Min SNR / Max THD / Worst Crosstalk</td>
          <td>{_esc((s_aud.get('pcm_2ch') or {}).get('min_snr_db', '-'))} dB / {_esc((s_aud.get('pcm_2ch') or {}).get('max_thd_db', '-'))} dB / {_esc(((s_aud.get('pcm_2ch') or {}).get('crosstalk_db') or {}).get('worst', '-'))} dB</td>
          <td>{_esc((o_aud.get('pcm_2ch') or {}).get('min_snr_db', '-'))} dB / {_esc((o_aud.get('pcm_2ch') or {}).get('max_thd_db', '-'))} dB / {_esc(((o_aud.get('pcm_2ch') or {}).get('crosstalk_db') or {}).get('worst', '-'))} dB</td></tr>
        <tr><td>6ch Detected Channel Order</td>
          <td>{_esc((s_aud.get('pcm_6ch') or {}).get('detected_order', '-'))}</td>
          <td>{_esc((o_aud.get('pcm_6ch') or {}).get('detected_order', '-'))}</td></tr>
        <tr><td>Sample-Rate Clock Drift (ppm)</td>
          <td>{_esc(s_aud.get('drift_ppm', '-'))}</td>
          <td>{_esc(o_aud.get('drift_ppm', '-'))}</td></tr>
      </tbody>
    </table>
    <div class="heat-wrap" style="margin-top:14px;">
      {heat_stock}
      {heat_open}
    </div>
  </div>

  <div class="card">
    <h2>Detailed Check Matrix</h2>
    <table>
      <thead><tr><th>Check</th><th>Stock</th><th>Open</th></tr></thead>
      <tbody>
        {"".join(check_rows) if check_rows else '<tr><td colspan="3" class="muted">No checks recorded.</td></tr>'}
      </tbody>
    </table>
  </div>
</div>
</body>
</html>
"""
