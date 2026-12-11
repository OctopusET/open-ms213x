# SPDX-License-Identifier: GPL-2.0-only
"""Firmware-agnostic hardware test and validation suite for MacroSilicon MS213x."""

from __future__ import annotations

__version__ = "0.1.0"
SCHEMA_VERSION = "ms213x-hw-report.v1"

STATUS_PASS = "PASS"
STATUS_FAIL = "FAIL"
STATUS_WARN = "WARN"
STATUS_SKIP = "SKIP"
STATUS_XFAIL_STOCK = "XFAIL-STOCK"

VALID_STATUSES = frozenset(
    {
        STATUS_PASS,
        STATUS_FAIL,
        STATUS_WARN,
        STATUS_SKIP,
        STATUS_XFAIL_STOCK,
    }
)


def make_check(
    name: str,
    status: str,
    detail: str = "",
    metrics: dict | None = None,
) -> dict:
    """Create a normalized check result entry."""
    if status not in VALID_STATUSES:
        raise ValueError(f"invalid check status: {status}")
    entry: dict = {
        "name": name,
        "status": status,
        "detail": detail,
    }
    if metrics is not None:
        entry["metrics"] = metrics
    return entry
