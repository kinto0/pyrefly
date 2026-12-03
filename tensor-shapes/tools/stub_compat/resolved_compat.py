# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

"""Proofs and candidate witnesses over Pyrefly's resolved callable inventory."""

from __future__ import annotations

import ast
from dataclasses import dataclass
from itertools import islice, product
from typing import Literal, NotRequired, TypedDict

from call_coverage import Signature, uncovered_calls


class Parameter(TypedDict):
    kind: str
    name: str | None
    required: bool
    type: str
    unpacked: NotRequired[bool]


class Overload(TypedDict):
    parameters: list[Parameter] | None
    return_type: str
    ordinary: NotRequired[bool]
    parameter_list_kind: NotRequired[str]


class Member(TypedDict):
    class_var: bool


class Symbol(TypedDict):
    kind: str
    type: str
    signatures: list[Overload]
    members: NotRequired[dict[str, Member]]
    ordinary_value: NotRequired[str]


Verdict = Literal["good", "bad", "ambiguous"]


@dataclass(frozen=True)
class Witness:
    kind: Literal["binding", "typed", "result", "missing"]
    expression: str


def binding(overload: Overload) -> Signature | None:
    params = overload["parameters"]
    if params is None or overload.get("parameter_list_kind") != "list":
        return None
    positional_only = []
    positional_or_keyword = []
    required = 0
    keyword_only = set()
    required_keyword_only = set()
    mode = set()
    for p in params:
        if p.get("unpacked"):
            return None
        kind, name = p["kind"], p["name"]
        match kind:
            case "positional_only":
                positional_only.append(name or "_")
                required += int(p["required"])
            case "positional_or_keyword" if name is not None:
                positional_or_keyword.append(name)
                required += int(p["required"])
            case "keyword_only" if name is not None:
                keyword_only.add(name)
                if p["required"]:
                    required_keyword_only.add(name)
            case "varargs" | "kwargs":
                # Only accept variadics the schema explicitly marks as ordinary.
                mode.add(kind)
            case _:
                return None
    return Signature(
        tuple(positional_only),
        tuple(positional_or_keyword),
        required,
        frozenset(keyword_only),
        frozenset(required_keyword_only),
        "varargs" in mode,
        "kwargs" in mode,
    )


def structural_witnesses(old: Symbol, new: Symbol, target: str) -> list[Witness]:
    overlays = [binding(o) for o in new["signatures"]]
    if new["kind"] != "callable" or not overlays or None in overlays:
        return []
    upstream = [form for o in old["signatures"] if (form := binding(o)) is not None]
    gaps = uncovered_calls(upstream, [form for form in overlays if form is not None])
    # The checker still has to accept the baseline witness; the first few
    # include the smallest binding gaps without replaying every optional superset.
    minimal = sorted(
        gaps, key=lambda form: (form.positional + len(form.keywords), form)
    )
    return [
        Witness("binding", f"{target}({form.render('_dynamic')})")
        for form in minimal[:12]
    ]


def ordinary_contract(symbol: Symbol) -> str | None:
    """Render a protocol signature only for checker-certified scalar types."""
    signatures = symbol["signatures"]
    if len(signatures) != 1 or symbol["kind"] != "callable":
        return None
    signature = signatures[0]
    params = signature["parameters"]
    shape = binding(signature)
    if not signature.get("ordinary") or params is None or shape is None:
        return None
    if shape.varargs or shape.kwargs:
        return None
    ret = scalar_annotation(signature["return_type"])
    if ret is None:
        return None
    names = {p["name"] for p in params}
    self_name = "_receiver"
    while self_name in names:
        self_name += "_"
    rendered = [self_name]
    for i, p in enumerate(params):
        annotation = scalar_annotation(p["type"])
        if annotation is None:
            return None
        name = f"{self_name}_{i}" if p["kind"] == "positional_only" else p["name"]
        if i == len(shape.positional_only):
            rendered.append("/")
        if i == shape.fixed_arity:
            rendered.append("*")
        rendered.append(
            f"{name}: {annotation}" + (" = ..." if not p["required"] else "")
        )
    if len(params) == len(shape.positional_only):
        rendered.append("/")
    return f"({', '.join(rendered)}) -> {ret}"


def scalar_annotation(annotation: str) -> str | None:
    name = annotation.removeprefix("builtins.")
    return name if name in SAMPLES else None


# These are sample values, not a type algebra. Every generated call is
# replayed in both environments; a clean sample never proves coverage.
SAMPLES: dict[str, str] = {
    "None": "None",
    "bool": "False",
    "int": "1",
    "float": "1.0",
    "complex": "1j",
    "str": "'x'",
    "bytes": "b'x'",
    "object": "object()",
}


def samples(annotation: str) -> list[str]:
    if (
        annotation.startswith("builtins.")
        and annotation.removeprefix("builtins.") in SAMPLES
    ):
        annotation = annotation.removeprefix("builtins.")
    if annotation in SAMPLES:
        return [SAMPLES[annotation]]
    if annotation.startswith("Literal["):
        try:
            value = ast.literal_eval(annotation[len("Literal[") : -1])
        except (SyntaxError, ValueError):
            return []
        values = value if isinstance(value, tuple) else (value,)
        return [
            repr(v)
            for v in values
            if v is None or isinstance(v, (bool, int, str, bytes))
        ]
    if " | " in annotation and "[" not in annotation:
        return list(
            dict.fromkeys(v for item in annotation.split(" | ") for v in samples(item))
        )
    return []


def sample_calls(overload: Overload, target: str) -> list[Witness]:
    params = overload["parameters"]
    if params is None or binding(overload) is None:
        return []
    fixed = [p for p in params if p["kind"] not in {"varargs", "kwargs"}]
    required = [p for p in fixed if p["required"]]
    calls = []
    for selected in [required, fixed]:
        values = [samples(p["type"]) for p in selected]
        for combination in islice(product(*values), 8):
            args = [
                f"{p['name']}={value}" if p["kind"] == "keyword_only" else value
                for p, value in zip(selected, combination, strict=True)
            ]
            call = f"{target}({', '.join(args)})"
            if (ret := scalar_annotation(overload["return_type"])) is None:
                calls.append(Witness("typed", call))
            else:
                calls.append(Witness("result", f"_result: {ret} = {call}"))
    return list(dict.fromkeys(calls))
