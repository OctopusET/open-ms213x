#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Unit and negative regression tests for tools/check_static.py."""

from __future__ import annotations

import os
import shutil
import sys
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
_TOOLS_DIR = str(Path(__file__).resolve().parent.parent / "tools")
if _TOOLS_DIR not in sys.path:
    sys.path.insert(0, _TOOLS_DIR)

import check_static  # noqa: E402
from mkimage import (  # noqa: E402
    EDID_HEADER,
    HEADER_LEN,
    MSCF_BLOB_LEN,
    MSCF_MAGIC,
    MSCF_POLICY_OFFSET,
    MSCF_SCHEMA_VER,
    FwtoolError,
    crc16_ccitt_false,
    parse_map_symbols,
)


class CheckStaticHardeningTests(unittest.TestCase):
    def setUp(self) -> None:
        base = Path(os.environ.get("MESON_BUILD_ROOT") or Path.cwd())
        self._tmp = base / f".check_static_test_{os.getpid()}_{self._testMethodName}"
        if self._tmp.exists():
            shutil.rmtree(self._tmp)
        self._tmp.mkdir(parents=True, exist_ok=True)

    def tearDown(self) -> None:
        if self._tmp.exists():
            shutil.rmtree(self._tmp)

    def test_free_stack_floor_80_bytes(self) -> None:
        ok_map = "     000000B0  __start__stack                     main\n"
        self.assertEqual(check_static.check_free_stack(parse_map_symbols(ok_map)), (0xB0, 80))

        # 79 B free stack must fail under the 80 B floor.
        low_79 = "     000000B1  __start__stack                     main\n"
        with self.assertRaisesRegex(FwtoolError, r"< 80 B"):
            check_static.check_free_stack(parse_map_symbols(low_79))

        # 55 B free stack (the LLM v1 crash case) must fail.
        low_55 = "     000000C9  __start__stack                     main\n"
        with self.assertRaisesRegex(FwtoolError, r"free stack 55 B \(< 80 B\)"):
            check_static.check_free_stack(parse_map_symbols(low_55))

        # .mem reporting < 80 B must also fail.
        mem_low = "Stack starts at: 0xB0 (sp set to 0xAF) with 79 bytes available.\n"
        with self.assertRaisesRegex(FwtoolError, r"79 B stack available \(< 80 B\)"):
            check_static.check_free_stack(parse_map_symbols(ok_map), mem_low)

        # Explicit --min-free-stack override still works when requested.
        self.assertEqual(
            check_static.check_free_stack(parse_map_symbols(low_55), None, 48),
            (0xC9, 55),
        )

    def test_clean_asm_and_map_pass_reentrant_check(self) -> None:
        map_path = self._tmp / "fw.map"
        map_text = (
            "     00000070  __start__stack                     main\n"
            "     00000080  _want_bp                           video_v3\n"
        )
        (self._tmp / "t__main.asm").write_text(
            "\t.optsdcc -mmcs51 --model-huge\n"
            "\t.area CSEG (CODE)\n"
            ";want_bp Allocated with name '_want_bp'\n"
            "_main:\n"
            "\tmov sp,#__start__stack - 1\n"
            "\tmov a, r7\n"
            "\tret\n",
            encoding="utf-8",
        )
        check_static.check_no_reentrant(
            self._tmp, map_path, map_text, parse_map_symbols(map_text), "t__"
        )

    def test_rejects_bp_symbol_and_module_in_map(self) -> None:
        map_path = self._tmp / "fw.map"
        bp_sym_map = "     00000008  _bp                                _bp\n"
        with self.assertRaisesRegex(FwtoolError, r"forbidden __reentrant.*'_bp'"):
            check_static.check_no_reentrant(
                self._tmp, map_path, bp_sym_map, parse_map_symbols(bp_sym_map), "t__"
            )

        bp_rel_map = "                                          [ _bp.rel ]\n"
        with self.assertRaisesRegex(FwtoolError, r"_bp\.rel"):
            check_static.check_no_reentrant(
                self._tmp, map_path, bp_rel_map, parse_map_symbols(bp_rel_map), "t__"
            )

    def test_rejects_reentrant_in_asm_and_rst(self) -> None:
        map_path = self._tmp / "fw.map"
        clean_map = "     00000070  __start__stack                     main\n"
        syms = parse_map_symbols(clean_map)

        cases = [
            ("t__bad_bp.asm", "_foo:\n\tpush\t_bp\n\tmov\t_bp,sp\n\tpop\t_bp\n\tret\n", r"_bp"),
            (
                "t__bad_rst.rst",
                "      0000AA C0 08            [24]  197 \tpush\t_bp\n",
                r"_bp",
            ),
            (
                "t__bad_alloc.asm",
                ";x             Allocated to stack - _bp +1 +1\n_foo:\n\tret\n",
                r"Allocated to stack - _bp",
            ),
            ("t__bad_sp.asm", "_foo:\n\tdec\tsp\n\tret\n", r"SP frame adjustment"),
            (
                "t__bad_opt.asm",
                "\t.optsdcc -mmcs51 --model-huge --stack-auto\n_foo:\n\tret\n",
                r"--stack-auto",
            ),
        ]
        for fname, content, pattern in cases:
            p = self._tmp / fname
            p.write_text(content, encoding="utf-8")
            try:
                with self.assertRaisesRegex(FwtoolError, pattern):
                    check_static.check_no_reentrant(self._tmp, map_path, clean_map, syms, "t__")
            finally:
                p.unlink()

    def test_cli_flags_default_forbid_reentrant_and_80b_stack(self) -> None:
        parser = check_static.build_parser()
        args_def = parser.parse_args(["--v3", "a.code", "a.map", "a.bin"])
        self.assertFalse(args_def.allow_reentrant)
        self.assertEqual(args_def.min_free_stack, 80)

        args_ov = parser.parse_args(
            ["--v3", "--allow-reentrant", "--min-free-stack", "64", "a.code", "a.map", "a.bin"]
        )
        self.assertTrue(args_ov.allow_reentrant)
        self.assertEqual(args_ov.min_free_stack, 64)

    def test_mscf_requires_flash_save_cap_flag(self) -> None:
        edid = bytearray(256)
        edid[0:8] = EDID_HEADER
        edid[126] = 1
        edid[127] = (256 - (sum(edid[0:127]) & 0xFF)) & 0xFF
        edid[128] = 0x02
        edid[129] = 0x03
        edid[255] = (256 - (sum(edid[128:255]) & 0xFF)) & 0xFF

        def make_code_and_bin(cap_flags: int) -> tuple[bytes, bytes, dict[str, int]]:
            code = bytearray(b"\x00" * 512)
            edid_addr = 0x0040
            mscf_addr = 0x0160
            code[edid_addr : edid_addr + 256] = edid
            blob = bytearray(MSCF_BLOB_LEN)
            blob[0:4] = MSCF_MAGIC
            blob[4] = MSCF_SCHEMA_VER
            blob[5] = MSCF_BLOB_LEN
            blob[6] = check_static.TARGET_MS2131
            blob[7] = cap_flags
            blob[11] = MSCF_POLICY_OFFSET
            blob[12] = edid_addr & 0xFF
            blob[13] = (edid_addr >> 8) & 0xFF
            blob[14] = 0x00
            blob[15] = 0x01
            crc = crc16_ccitt_false(blob[0:46])
            blob[46] = crc & 0xFF
            blob[47] = (crc >> 8) & 0xFF
            code[mscf_addr : mscf_addr + MSCF_BLOB_LEN] = blob
            bin_bytes = (b"\x00" * HEADER_LEN) + bytes(code)
            syms = {
                "_ms_cfg_default": mscf_addr,
                "_fallback_edid": edid_addr,
                "_cfg_hid_cmd": 0x0010,
            }
            return bytes(code), bin_bytes, syms

        code_ok, bin_ok, syms_ok = make_code_and_bin(0x91)
        summary = check_static.check_mscf(code_ok, bin_ok, syms_ok, False)
        self.assertEqual(summary.cap_flags, 0x91)

        code_bad, bin_bad, syms_bad = make_code_and_bin(0x81)
        with self.assertRaisesRegex(FwtoolError, r"MS_CAP_FLASH_SAVE"):
            check_static.check_mscf(code_bad, bin_bad, syms_bad, False)

    def test_isr_and_cfg_hid_cmd_reject_nvs_flash_write_reachability(self) -> None:
        base_lines = [
            "\t.area CSEG (CODE)",
            "_timer0_isr:",
            "\treti",
            "_int1_isr:",
            "\treti",
            "_fps_lock_irq:",
            "\treti",
            "_usb_isr:",
            "\tlcall\t_dma_read_xdata",
            "\tlcall\t_cfg_hid_cmd",
        ]
        for idx in range(22):
            base_lines.append(f"\tlcall\t_helper_{idx}")
        base_lines.append("\treti")
        base_lines.append("_dma_read_xdata:\n\tret")
        for idx in range(22):
            base_lines.append(f"_helper_{idx}:\n\tret")
        base_asm = "\n".join(base_lines) + "\n"

        clean_asm = base_asm + "_cfg_hid_cmd:\n\tret\n"
        (self._tmp / "t__isr.asm").write_text(clean_asm, encoding="utf-8")
        self.assertGreaterEqual(check_static.check_isr_oseg_and_calls(self._tmp, False, {}, "t__"), 20)

        for bad_sym in ("_nvs_do_save", "_nvs_do_reset", "_spi_erase_4k_only"):
            bad_usb = base_asm.replace("_helper_0:\n\tret", f"_helper_0:\n\tlcall\t{bad_sym}\n\tret")
            (self._tmp / "t__isr.asm").write_text(
                bad_usb + f"_cfg_hid_cmd:\n\tret\n{bad_sym}:\n\tret\n",
                encoding="utf-8",
            )
            with self.assertRaisesRegex(FwtoolError, r"forbidden NVS/4K flash function"):
                check_static.check_isr_oseg_and_calls(self._tmp, False, {}, "t__")

        for bad_cfg_sym in (
            "_spi_write_cur",
            "_spi_erase_sector_cur",
            "_spi_erase_fw_region",
            "_spi_read_cur",
            "_spi_flash_size_bytes",
        ):
            (self._tmp / "t__isr.asm").write_text(
                base_asm + f"_cfg_hid_cmd:\n\tlcall\t{bad_cfg_sym}\n\tret\n{bad_cfg_sym}:\n\tret\n",
                encoding="utf-8",
            )
            with self.assertRaisesRegex(FwtoolError, r"forbidden.*_cfg_hid_cmd"):
                check_static.check_isr_oseg_and_calls(self._tmp, False, {}, "t__")


if __name__ == "__main__":
    unittest.main()
