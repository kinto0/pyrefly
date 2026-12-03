# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import unittest
from pathlib import Path

from resolved_compat import (
    ordinary_contract,
    Overload,
    Parameter,
    structural_witnesses,
    Symbol,
)
from stub_compat import (
    Diagnostic,
    Environment,
    Inventory,
    Probe,
    rejected,
    Target,
    validate_origin,
)


def function(*parameters: Parameter, ordinary: bool = True) -> Symbol:
    overload: Overload = {
        "parameters": list(parameters),
        "return_type": "int",
        "ordinary": ordinary,
        "parameter_list_kind": "list",
    }
    return {"kind": "callable", "type": "display only", "signatures": [overload]}


def parameter(
    name: str, kind: str = "positional_or_keyword", *, required: bool = True
) -> Parameter:
    return {"name": name, "type": "int", "kind": kind, "required": required}


class CompatibilityTest(unittest.TestCase):
    def test_only_ordinary_contracts_are_eligible_for_proof(self) -> None:
        supported = function(
            parameter("x", "positional_only"),
            parameter("y"),
            parameter("axis", "keyword_only", required=False),
        )
        opaque = function(parameter("x"), ordinary=False)
        self.assertEqual(
            ordinary_contract(supported),
            "(_receiver, _receiver_0: int, /, y: int, *, axis: int = ...) -> int",
        )
        self.assertIsNone(ordinary_contract(opaque))

    def test_structural_difference_includes_removed_keyword(self) -> None:
        old = function(
            parameter("x", "positional_only"),
            parameter("axis", "keyword_only", required=False),
        )
        new = function(parameter("x", "positional_only"))
        self.assertEqual(
            [w.expression for w in structural_witnesses(old, new, "f")],
            ["f(_dynamic, axis=_dynamic)"],
        )

    def test_unmodeled_overlay_form_blocks_structural_claim(self) -> None:
        old = function(parameter("x"))
        new = function(
            parameter("x"), {**parameter("kwargs", "kwargs"), "unpacked": True}
        )
        self.assertEqual(structural_witnesses(old, new, "f"), [])

    def test_contaminated_environment_is_not_a_comparison(self) -> None:
        data: Inventory = {
            "schema_version": 1,
            "imports": {"_api": str(Path.cwd() / "base/pkg/__init__.pyi")},
            "symbols": {},
        }
        with self.assertRaisesRegex(ValueError, "overlay: Pyrefly imported"):
            validate_origin(
                data, Environment("3.12", (), Path.cwd() / "shape"), "overlay"
            )

    def test_diagnostic_must_be_about_the_witness_not_setup(self) -> None:
        probe = Probe(Target("sample", "f"), "typed", "from sample import f\nf(1)\n", 2)
        error: Diagnostic = {
            "path": "case.py",
            "line": 2,
            "name": "bad-argument-type",
            "severity": "error",
            "description": "not accepted",
        }
        warning: Diagnostic = {**error, "severity": "warn"}
        self.assertTrue(rejected(probe, [warning], [error]))
        self.assertFalse(rejected(probe, [], [warning]))
        self.assertFalse(rejected(probe, [], [{**error, "line": 1}]))
