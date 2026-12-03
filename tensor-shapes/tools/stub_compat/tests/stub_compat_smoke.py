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
from typing import cast

from stub_compat import compare, Environment, ModuleAudit, Probe, Target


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

    def test_module_audit_distinguishes_exports_and_partial_fallback(self) -> None:
        with TemporaryDirectory() as scratch:
            root = Path(scratch)
            base, overlay = root / "base", root / "overlay"
            original, shaped = base / "sample", overlay / "sample-stubs"
            for package in (original, shaped):
                package.mkdir(parents=True)
            (original / "py.typed").touch()
            (shaped / "py.typed").write_text("partial\n", encoding="utf-8")
            (original / "detail.pyi").write_text(
                "lost: int\nformer_public: int\n", encoding="utf-8"
            )
            (original / "__init__.pyi").write_text(
                "from .detail import lost as lost, former_public as former_public\n"
                "vanished: int\nkept: int\n__all__ = ['kept']\n",
                encoding="utf-8",
            )
            (shaped / "__init__.pyi").write_text(
                "from .detail import former_public\nkept: int\n__all__ = []\n",
                encoding="utf-8",
            )
            report = compare(
                os.environ["STUB_COMPAT_PYREFLY"],
                (
                    Environment("3.12", (base,), base),
                    Environment("3.12", (overlay, base), overlay),
                ),
                [],
                [],
                root,
                modules=["sample", "sample.detail"],
            )
        audits = cast(dict[str, ModuleAudit], report["modules"])
        self.assertFalse(audits["sample"]["uses_upstream_fallback"])
        self.assertEqual(
            [(g["name"], g["kind"], g["verdict"]) for g in audits["sample"]["gaps"]],
            [
                ("former_public", "no-longer-public", "bad"),
                ("lost", "missing-reexport", "bad"),
                ("vanished", "missing-name", "bad"),
                ("kept", "missing-wildcard-export", "bad"),
            ],
        )
        self.assertTrue(audits["sample.detail"]["uses_upstream_fallback"])
        self.assertEqual(audits["sample.detail"]["gaps"], [])

    def test_module_discovers_callable_and_inherited_members_by_default(self) -> None:
        with TemporaryDirectory() as scratch:
            root = Path(scratch)
            base, overlay = root / "base", root / "overlay"
            original, shaped = base / "sample", overlay / "sample-stubs"
            for package in (original, shaped):
                package.mkdir(parents=True)
            (original / "py.typed").touch()
            (shaped / "py.typed").write_text("partial\n", encoding="utf-8")
            (original / "__init__.pyi").write_text(
                "from typing import ClassVar\n"
                "def f(x: int, *, axis: int = ...) -> int: ...\n"
                "def unchanged(x: str) -> int: ...\n"
                "class _Base:\n"
                "    def method(self, *, flag: bool = ...) -> str: ...\n"
                "    vanished: int\n"
                "    version: ClassVar[int]\n"
                "    @property\n    def size(self) -> int: ...\n"
                "class Child(_Base): ...\n",
                encoding="utf-8",
            )
            (shaped / "__init__.pyi").write_text(
                "def f(x: int) -> int: ...\n"
                "def unchanged(x: str) -> int: ...\n"
                "class Child:\n"
                "    def method(self) -> str: ...\n"
                "    @property\n    def size(self) -> str: ...\n",
                encoding="utf-8",
            )
            envs = (
                Environment("3.12", (base,), base),
                Environment("3.12", (overlay, base), overlay),
            )
            report = compare(
                os.environ["STUB_COMPAT_PYREFLY"],
                envs,
                [],
                [],
                root,
                modules=["sample"],
            )
            only_exports = compare(
                os.environ["STUB_COMPAT_PYREFLY"],
                envs,
                [],
                [],
                root,
                modules=["sample"],
                exports_only=True,
            )
        self.assertEqual(only_exports["symbols"], {})
        results = cast(dict[str, dict[str, object]], report["symbols"])
        self.assertEqual(results["sample.unchanged"]["verdict"], "good")
        for name in (
            "f",
            "Child.method",
            "Child.vanished",
            "Child.version",
            "Child.size",
        ):
            with self.subTest(name=name):
                self.assertEqual(results[f"sample.{name}"]["verdict"], "bad")
        self.assertIn(
            "_api.Child.version", str(results["sample.Child.version"]["witnesses"])
        )
