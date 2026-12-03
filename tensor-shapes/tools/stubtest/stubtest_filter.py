# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

"""Extract candidate public API gaps from a completed mypy.stubtest log."""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections.abc import Iterable
from pathlib import Path
from typing import Literal, TypedDict

ANSI_STYLE = re.compile(r"\x1b\[[0-9;]*m")
SUMMARY = re.compile(
    r"(?:Found \d+ errors? \(checked ([1-9]\d*) modules?\)"
    r"|Success: no issues found in ([1-9]\d*) modules?)"
)
DIAGNOSTIC = re.compile(r"error: (\w+(?:\.\w+)*) (.+)")


class Entry(TypedDict):
    kind: Literal["missing_in_stub", "import_failure", "stub_resolution_failure"]
    symbol: str
    diagnostic: str
    line: int


class Report(TypedDict):
    schema_version: int
    status: Literal["complete", "partial"]
    scopes: list[str]
    checked_modules: int
    findings: list[Entry]
    run_issues: list[Entry]


def filter_report(text: str, scopes: Iterable[str]) -> Report:
    """Keep immediate public children of the requested modules or classes."""
    selected = sorted(set(scopes))
    if not selected or any(
        not all(part.isidentifier() for part in scope.split(".")) for scope in selected
    ):
        raise ValueError("Expected at least one dotted module or class scope")
    lines = ANSI_STYLE.sub("", text).rstrip().splitlines()
    summary = SUMMARY.fullmatch(lines[-1]) if lines else None
    if summary is None:
        compile_error = next(
            (line for line in lines if line.startswith("error: not checking stubs")),
            "",
        )
        raise ValueError(
            f"Missing stubtest completion summary; use a completed default-mode log. {compile_error}".rstrip()
        )

    findings: dict[str, Entry] = {}
    run_issues: list[Entry] = []
    for number, line in enumerate(lines[:-1], start=1):
        match = DIAGNOSTIC.fullmatch(line)
        if match is None:
            continue
        symbol, message = match.groups()
        parent, _, name = symbol.rpartition(".")
        if message == "is not present in stub":
            if parent in selected and not name.startswith("_"):
                findings.setdefault(
                    symbol,
                    Entry(
                        kind="missing_in_stub",
                        symbol=symbol,
                        diagnostic=line,
                        line=number,
                    ),
                )
        elif any(
            scope == symbol or scope.startswith(symbol + ".") for scope in selected
        ):
            if message.startswith("failed to import."):
                kind: Literal["import_failure", "stub_resolution_failure"] = (
                    "import_failure"
                )
            elif message == "failed to find stubs":
                kind = "stub_resolution_failure"
            else:
                continue
            run_issues.append(
                Entry(kind=kind, symbol=symbol, diagnostic=line, line=number)
            )

    return {
        "schema_version": 1,
        "status": "partial" if run_issues else "complete",
        "scopes": selected,
        "checked_modules": int(summary[1] or summary[2]),
        "findings": [findings[symbol] for symbol in sorted(findings)],
        "run_issues": run_issues,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "log", type=Path, help="stdout from stubtest (default output mode)"
    )
    parser.add_argument(
        "--scope",
        action="append",
        required=True,
        help="module or class whose direct public names to keep (repeatable)",
    )
    args = parser.parse_args()
    try:
        report = filter_report(args.log.read_text(encoding="utf-8"), args.scope)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    sys.stdout.write(json.dumps(report, indent=2) + "\n")
    return 2 if report["status"] == "partial" else 0


if __name__ == "__main__":
    sys.exit(main())
