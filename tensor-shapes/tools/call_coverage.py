# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

"""Structural call coverage, independent of annotations and overload order."""

from __future__ import annotations

import ast
from collections.abc import Iterable
from dataclasses import dataclass


@dataclass(frozen=True)
class Signature:
    positional_only: tuple[str, ...]
    positional_or_keyword: tuple[str, ...]
    required_positional: int
    keyword_only: frozenset[str]
    required_keyword_only: frozenset[str]
    varargs: bool
    kwargs: bool

    @classmethod
    def from_ast(cls, args: ast.arguments, *, bound: bool = False) -> Signature:
        positional_only = tuple(a.arg for a in args.posonlyargs)
        positional_or_keyword = tuple(a.arg for a in args.args)
        required = (
            len(positional_only) + len(positional_or_keyword) - len(args.defaults)
        )
        if bound:
            if positional_only:
                positional_only = positional_only[1:]
            else:
                positional_or_keyword = positional_or_keyword[1:]
            required = max(0, required - 1)
        return cls(
            positional_only,
            positional_or_keyword,
            required,
            frozenset(arg.arg for arg in args.kwonlyargs),
            frozenset(
                arg.arg
                for arg, default in zip(args.kwonlyargs, args.kw_defaults, strict=True)
                if default is None
            ),
            args.vararg is not None,
            args.kwarg is not None,
        )

    @property
    def fixed_arity(self) -> int:
        return len(self.positional_only) + len(self.positional_or_keyword)

    def keywords(self, arity: int, universe: frozenset[str]) -> KeywordRange | None:
        if arity < min(self.required_positional, len(self.positional_only)):
            return None
        if arity > self.fixed_arity and not self.varargs:
            return None
        consumed = max(0, arity - len(self.positional_only))
        required_count = max(0, self.required_positional - len(self.positional_only))
        required = self.required_keyword_only | frozenset(
            self.positional_or_keyword[consumed:required_count]
        )
        if self.kwargs:
            allowed = universe.difference(self.positional_or_keyword[:consumed])
        else:
            allowed = self.keyword_only | frozenset(
                self.positional_or_keyword[consumed:]
            )
        return KeywordRange(required, allowed)


@dataclass(frozen=True)
class KeywordRange:
    """All keyword sets between `required` and `allowed` (inclusive)."""

    required: frozenset[str]
    allowed: frozenset[str]

    def subtract(self, other: KeywordRange) -> Iterable[KeywordRange]:
        if not (self.required <= other.allowed and other.required <= self.allowed):
            yield self
            return
        # Split on the first place a call violates the other signature. The
        # unsplit remainder satisfies every constraint and is therefore covered.
        required, allowed = self.required, self.allowed
        for name in sorted(other.required - required):
            yield KeywordRange(required, allowed - {name})
            required |= {name}
        for name in sorted(allowed - other.allowed):
            yield KeywordRange(required | {name}, allowed)
            allowed -= {name}


@dataclass(frozen=True, order=True)
class CallForm:
    positional: int
    keywords: tuple[str, ...]

    def render(self, value: str) -> str:
        return ", ".join(
            [value] * self.positional + [f"{k}={value}" for k in self.keywords]
        )


def uncovered_calls(
    upstream: list[Signature], overlay: list[Signature]
) -> list[CallForm]:
    """Represent uncovered regions by their smallest call and each extra keyword.

    Larger arities than the largest fixed signature + 1 behave identically.
    Likewise, one fresh keyword represents all names not mentioned by either
    overload set. The interval subtraction does not sample keyword subsets.
    """
    signatures = [*upstream, *overlay]
    if not signatures:
        return []
    names = {
        name
        for sig in signatures
        for name in (*sig.positional_or_keyword, *sig.keyword_only)
    }
    fresh = "extra_keyword"
    while fresh in names:
        fresh += "_"
    universe = frozenset(names | {fresh})
    witnesses = set()
    for arity in range(1 + max(sig.fixed_arity for sig in signatures) + 1):
        old = dict.fromkeys(
            region
            for sig in upstream
            if (region := sig.keywords(arity, universe)) is not None
        )
        new = dict.fromkeys(
            region
            for sig in overlay
            if (region := sig.keywords(arity, universe)) is not None
        )
        for region in old:
            remaining = [region]
            for cover in new:
                remaining = [
                    piece for gap in remaining for piece in gap.subtract(cover)
                ]
                if not remaining:
                    break
            for gap in remaining:
                witnesses.add(CallForm(arity, tuple(sorted(gap.required))))
                for name in gap.allowed - gap.required:
                    witnesses.add(CallForm(arity, tuple(sorted(gap.required | {name}))))
    return sorted(witnesses)
