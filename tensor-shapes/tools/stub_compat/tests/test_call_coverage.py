# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

import ast
import inspect
import itertools
import unittest

from call_coverage import CallForm, Signature, uncovered_calls


def signatures(*sources: str) -> list[Signature]:
    results = []
    for source in sources:
        definition = ast.parse(f"def f({source}): ...").body[0]
        assert isinstance(definition, ast.FunctionDef)
        results.append(Signature.from_ast(definition.args))
    return results


def accepts(signature: inspect.Signature, form: CallForm) -> bool:
    try:
        signature.bind(*([0] * form.positional), **dict.fromkeys(form.keywords, 0))
    except TypeError:
        return False
    return True


class CallCoverageTest(unittest.TestCase):
    def test_missing_optional_keyword(self) -> None:
        self.assertEqual(
            uncovered_calls(signatures("x, /, *, axis=None"), signatures("x, /")),
            [CallForm(1, ("axis",))],
        )

    def test_union_of_overloads_can_cover_a_signature(self) -> None:
        self.assertEqual(
            uncovered_calls(
                signatures("x, /, *, axis=None"),
                signatures("x, /", "x, /, *, axis"),
            ),
            [],
        )

    def test_keywords_can_be_accepted_separately_but_not_together(self) -> None:
        self.assertEqual(
            uncovered_calls(
                signatures("*, axis=None, out=None"),
                signatures("*, axis=None", "*, out=None"),
            ),
            [CallForm(0, ("axis", "out"))],
        )

    def test_more_required_arguments_and_positional_only(self) -> None:
        self.assertEqual(
            uncovered_calls(signatures("x=None"), signatures("x, /")),
            [CallForm(0, ()), CallForm(0, ("x",))],
        )

    def test_variadics(self) -> None:
        self.assertEqual(
            uncovered_calls(signatures("x, /, *args, **kw"), signatures("x, /, **kw")),
            [CallForm(2, ()), CallForm(2, ("extra_keyword",))],
        )
        self.assertEqual(
            uncovered_calls(signatures("x, /, **kw"), signatures("x, /")),
            [CallForm(1, ("extra_keyword",))],
        )

    def test_finite_language_matches_python_binding(self) -> None:
        fixtures = ("", "x", "x, /", "x=0, *args", "x, /, **kw", "*, y=0", "**kw")
        forms = [
            CallForm(
                i,
                tuple(
                    k
                    for k, present in zip(("x", "y", "extra_keyword"), flags)
                    if present
                ),
            )
            for i in range(3)
            for flags in itertools.product((True, False), repeat=3)
        ]
        python_signatures = {}
        for source in fixtures:
            namespace = {}
            exec(f"def f({source}): ...", namespace)  # Constant fixture signatures.
            python_signatures[source] = inspect.signature(namespace["f"])
        for source, a, b in itertools.product(fixtures, repeat=3):
            with self.subTest(source=source, a=a, b=b):
                accepted = python_signatures[source]
                covers = [python_signatures[a], python_signatures[b]]
                gaps = {
                    form
                    for form in forms
                    if accepts(accepted, form)
                    and not any(accepts(sig, form) for sig in covers)
                }
                witnesses = uncovered_calls(signatures(source), signatures(a, b))
                self.assertEqual(bool(witnesses), bool(gaps))
                for witness in witnesses:
                    self.assertTrue(accepts(accepted, witness))
                    self.assertFalse(any(accepts(sig, witness) for sig in covers))
