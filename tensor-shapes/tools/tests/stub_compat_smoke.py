# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

"""Integration test; run explicitly with STUB_COMPAT_PYREFLY set."""

from __future__ import annotations

import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from stub_compat import compare, Environment, Probe, Target


class CompatibilityIntegrationTest(unittest.TestCase):
    def test_compares_partial_overlay_with_live_checker(self) -> None:
        with TemporaryDirectory() as scratch:
            root = Path(scratch)
            base, overlay = root / "base", root / "overlay"
            upstream_package, stub_package = base / "sample", overlay / "sample-stubs"
            for package in (upstream_package, stub_package):
                package.mkdir(parents=True)
            (upstream_package / "py.typed").touch()
            (stub_package / "py.typed").write_text("partial\n", encoding="utf-8")
            (upstream_package / "__init__.pyi").write_text(
                "def f(x: int, *, axis: int = ...) -> int: ...\n"
                "def unchanged(x: str) -> int: ...\n"
                "def typed(x: int | str) -> int: ...\n"
                "def broader(x: int) -> int: ...\n"
                "def narrower(x: float) -> float: ...\n"
                "def opaque(x: list[str]) -> list[str]: ...\n"
                "class _Base:\n    def bound(self, x: int) -> int: ...\n"
                "class C(_Base): ...\n",
                encoding="utf-8",
            )
            (stub_package / "__init__.pyi").write_text(
                "def f(x: int) -> int: ...\n"
                "def unchanged(x: str) -> int: ...\n"
                "def typed(x: int) -> int: ...\n"
                "def broader(x: object) -> int: ...\n"
                "def narrower(x: int) -> float: ...\n"
                "def opaque(x: list[str]) -> list[str]: ...\n"
                "class C: ...\n",
                encoding="utf-8",
            )
            targets = [
                Target("sample", name)
                for name in (
                    "f",
                    "unchanged",
                    "typed",
                    "C.bound",
                    "broader",
                    "narrower",
                    "opaque",
                )
            ]
            typed = Probe(
                targets[2], "typed", 'from sample import typed\ntyped("hello")\n', 2
            )
            report = compare(
                os.environ["STUB_COMPAT_PYREFLY"],
                (
                    Environment("3.12", (base,), base),
                    Environment("3.12", (overlay, base), overlay),
                ),
                targets,
                [typed],
                root,
            )
        self.assertEqual(report["outcomes"], {"good": 2, "bad": 4, "ambiguous": 1})
