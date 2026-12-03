# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

import unittest

from stubtest_filter import filter_report


class StubtestFilterTest(unittest.TestCase):
    def test_filters_to_missing_public_names_in_exact_scopes(self) -> None:
        report = filter_report(
            "\n".join(
                [
                    "\x1b[31merror:\x1b[0m numpy.example is not present in stub",
                    "Stub:",
                    "MISSING",
                    "Runtime:",
                    "<function example>",
                    "error: numpy.ndarray.example is not present in stub",
                    "error: numpy.example is not present in stub",
                    "error: numpy._private is not present in stub",
                    "error: numpy.ndarray.__something__ is not present in stub",
                    "error: numpy.linalg.example is not present in stub",
                    "error: numpy.other is not present at runtime",
                    "error: numpy.example is inconsistent, runtime argument differs",
                    "Found 8 errors (checked 5 modules)",
                ]
            ),
            ["numpy", "numpy.ndarray"],
        )
        self.assertEqual(report["status"], "complete")
        self.assertEqual(report["checked_modules"], 5)
        self.assertEqual(
            [(item["symbol"], item["line"]) for item in report["findings"]],
            [("numpy.example", 1), ("numpy.ndarray.example", 6)],
        )

    def test_separates_import_and_stub_resolution_failures(self) -> None:
        report = filter_report(
            "error: numpy failed to import. ModuleNotFoundError: No module named 'numpy'\n"
            "error: torch.nn failed to find stubs\n"
            "error: torch.tests failed to import. ImportError: missing pytest\n"
            "Found 3 errors (checked 3 modules)\n",
            ["numpy.ndarray", "torch.nn"],
        )
        self.assertEqual(report["status"], "partial")
        self.assertEqual(report["findings"], [])
        self.assertEqual(
            [(item["symbol"], item["kind"]) for item in report["run_issues"]],
            [("numpy", "import_failure"), ("torch.nn", "stub_resolution_failure")],
        )

    def test_accepts_success_footer(self) -> None:
        report = filter_report("Success: no issues found in 1 module\n", ["numpy"])
        self.assertEqual(report["status"], "complete")
        self.assertEqual(report["checked_modules"], 1)
        self.assertEqual(report["findings"], [])

    def test_rejects_incomplete_run_instead_of_returning_an_empty_queue(self) -> None:
        for text in (
            "",
            "numpy.example is not present in stub\n",
            "error: numpy.example is not present in stub\n",
            "error: not checking stubs due to failed mypy compile:\nnumpy.pyi: syntax error",
        ):
            with self.subTest(text=text):
                with self.assertRaisesRegex(ValueError, "completion summary"):
                    filter_report(text, ["numpy"])
