# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

"""Compare a resolved API against an installed partial stub overlay."""

from __future__ import annotations

import argparse
import json
import keyword
import subprocess
import sys
import tomllib
from collections import Counter
from collections.abc import Sequence
from dataclasses import dataclass, field
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import cast, NotRequired, TypedDict

from resolved_compat import (
    ordinary_contract,
    sample_calls,
    samples,
    scalar_annotation,
    structural_witnesses,
    Symbol,
    Verdict,
    Witness,
)


class Inventory(TypedDict):
    schema_version: int
    imports: dict[str, str | None]
    symbols: dict[str, Symbol]
    exports: NotRequired[dict[str, ModuleExports | None]]


class Diagnostic(TypedDict):
    path: str
    line: int
    name: str
    severity: str
    description: str


class Export(TypedDict):
    public: bool
    from_module: str | None
    from_name: str | None


class ModuleExports(TypedDict):
    direct: dict[str, Export]
    wildcard: list[str]
    wildcard_complete: bool


class ExportGap(TypedDict):
    name: str
    kind: str
    upstream_export: Export
    source: str
    upstream_diagnostics: NotRequired[list[Diagnostic]]
    overlay_diagnostics: NotRequired[list[Diagnostic]]
    verdict: NotRequired[Verdict]


class ModuleAudit(TypedDict):
    upstream_origin: str
    overlay_origin: str
    uses_upstream_fallback: bool
    upstream_public_names: int
    upstream_wildcard_names: int
    wildcard_complete: bool
    gaps: list[ExportGap]
    shared_public_names: list[str]
    symbol_outcomes: dict[str, int]


@dataclass(frozen=True)
class Target:
    module: str
    name: str
    class_access: bool = False

    @property
    def id(self) -> str:
        return f"{self.module}.{self.name}"

    def setup(self, receiver: str = "_receiver") -> tuple[str, str]:
        if any(
            not part.isidentifier() or keyword.iskeyword(part)
            for part in self.id.split(".")
        ):
            raise ValueError(f"Invalid target: {self.id}")
        owner, dot, member = self.name.rpartition(".")
        if not dot or self.class_access:
            return "", f"_api.{self.name}"
        return f"{receiver}: _api.{owner}\n", f"{receiver}.{member}"


@dataclass(frozen=True)
class Probe:
    target: Target
    kind: str
    source: str
    line: int


@dataclass
class Finding:
    verdict: Verdict = "ambiguous"
    reason: str = "type coverage not established"
    evidence: list[dict[str, object]] = field(default_factory=list)


@dataclass(frozen=True)
class Environment:
    python_version: str
    site_packages: tuple[Path, ...]
    expected_root: Path


def config_args(env: Environment, config: Path) -> list[str]:
    args = [
        "--config",
        str(config),
        "--preset",
        "default",
        "--skip-interpreter-query",
        "--python-version",
        env.python_version,
    ]
    for site in env.site_packages:
        args.extend(("--site-packages-path", str(site.resolve())))
    return args


def run_json(
    command: list[str], workdir: Path, *, diagnostic_exit: bool = False
) -> object:
    process = subprocess.run(
        command,
        cwd=workdir,
        text=True,
        encoding="utf-8",
        capture_output=True,
        timeout=180,
    )
    if process.returncode != 0 and not (diagnostic_exit and process.returncode == 1):
        raise ValueError(
            f"Pyrefly exited {process.returncode}: {process.stderr.strip()}"
        )
    return json.loads(process.stdout)


def inventory_source(module: str, targets: list[Target]) -> str:
    lines = [f"import {module} as _api"]
    for index, target in enumerate(targets):
        setup, expression = target.setup(f"_receiver_{index}")
        if setup:
            lines.append(setup.rstrip())
        lines.append(f"api_{index} = {expression}")
    return "\n".join(lines) + "\n"


def inventory(
    pyrefly: str, env: Environment, source: Path, config: Path, *, exports: bool = False
) -> Inventory:
    command = [pyrefly, "query", "api", str(source), *config_args(env, config)]
    if exports:
        command.append("--exports")
    payload = run_json(command, source.parent)
    if not isinstance(payload, dict) or payload.get("schema_version") != 1:
        raise ValueError(
            "Unsupported Pyrefly inventory schema; use the matching Pyrefly build"
        )
    if not isinstance(payload.get("imports"), dict) or not isinstance(
        payload.get("symbols"), dict
    ):
        raise ValueError("Pyrefly inventory did not return imports and symbols")
    return cast(Inventory, payload)


def validate_origin(data: Inventory, env: Environment, side: str) -> str:
    origin = data["imports"].get("_api")
    if origin is None or not Path(origin).resolve().is_relative_to(
        env.expected_root.resolve()
    ):
        raise ValueError(
            f"{side}: Pyrefly imported {origin!r}; expected a module under {env.expected_root}"
        )
    return origin


def generated_probe(target: Target, witness: Witness) -> Probe:
    setup, _ = target.setup()
    lines = [f"import {target.module} as _api"]
    params = [setup.strip()] if setup else []
    if witness.kind == "binding":
        lines.append("from typing import Any")
        params.append("_dynamic: Any")
    lines.extend(
        (f"def _check({', '.join(params)}) -> None:", f"    {witness.expression}")
    )
    return Probe(target, witness.kind, "\n".join(lines) + "\n", len(lines))


def check_probes(
    pyrefly: str, env: Environment, paths: list[Path], config: Path
) -> list[list[Diagnostic]]:
    if not paths:
        return []
    args = [
        pyrefly,
        "check",
        *config_args(env, config),
        "--output-format",
        "json",
        "--summary=none",
        "--min-severity",
        "info",
        "--relative-to",
        str(config.parent),
    ]
    payload = run_json(
        [*args, *(str(p) for p in paths)], config.parent, diagnostic_exit=True
    )
    if not isinstance(payload, dict) or not isinstance(payload.get("errors"), list):
        raise ValueError("Pyrefly did not return an errors array")
    groups: dict[str, list[Diagnostic]] = {path.name: [] for path in paths}
    for item in payload["errors"]:
        if item["path"] not in groups:
            raise ValueError(
                f"Unexpected diagnostic from {item['path']}: {item['description']}"
            )
        groups[item["path"]].append(item)
    return [groups[p.name] for p in paths]


BINDING_ERRORS: frozenset[str] = frozenset(
    {
        "bad-argument-count",
        "bad-keyword-argument",
        "missing-argument",
        "no-matching-overload",
        "unexpected-keyword",
        "unexpected-positional-argument",
    }
)
MISSING_ERRORS: frozenset[str] = frozenset(
    {"missing-attribute", "missing-module-attribute"}
)
TYPED_ERRORS: frozenset[str] = (
    BINDING_ERRORS
    | MISSING_ERRORS
    | frozenset(
        {
            "bad-argument-type",
            "bad-assignment",
            "bad-return",
            "bad-specialization",
            "read-only",
            "not-callable",
        }
    )
)


def rejected(
    probe: Probe, baseline: list[Diagnostic], overlay: list[Diagnostic]
) -> bool:
    if probe.kind == "coverage":
        return False
    if any(item["severity"] == "error" for item in baseline):
        return False
    errors = [item for item in overlay if item["severity"] == "error"]
    expected = (
        BINDING_ERRORS
        if probe.kind == "binding"
        else MISSING_ERRORS
        if probe.kind == "missing"
        else TYPED_ERRORS
    )
    return bool(errors) and all(
        item["line"] == probe.line and item["name"] in expected for item in errors
    )


def suggested_probes(target: Target, old: Symbol, new: Symbol) -> list[Probe]:
    _, expression = target.setup()
    if old["kind"] == "unresolved":
        return []
    if new["kind"] == "unresolved":
        return [generated_probe(target, Witness("missing", expression))]
    forms = structural_witnesses(old, new, expression)
    if (scalar := old.get("ordinary_value")) and (
        annotation := scalar_annotation(scalar)
    ):
        if scalar != new.get("ordinary_value"):
            forms.append(Witness("result", f"_result: {annotation} = {expression}"))
        if "." in target.name and (values := samples(annotation)):
            forms.append(Witness("result", f"{expression} = {values[0]}"))
    formulas_are_ordinary = all(o.get("ordinary", False) for o in new["signatures"])
    typed = (
        w
        for overload in old["signatures"]
        if formulas_are_ordinary and overload.get("ordinary", False)
        for w in sample_calls(overload, expression)
    )
    witnesses = list(dict.fromkeys([*forms, *typed]))
    return [generated_probe(target, witness) for witness in witnesses[:24]]


def coverage_probe(target: Target, old: Symbol, new: Symbol) -> Probe | None:
    signature = ordinary_contract(old)
    if signature is None or ordinary_contract(new) is None:
        return None
    setup, expression = target.setup()
    lines = [
        "from typing import Protocol",
        f"import {target.module} as _api",
        "class _Upstream(Protocol):",
        f"    def __call__{signature}: ...",
        f"def _check({setup.strip()}) -> None:",
        f"    _implementation: _Upstream = {expression}",
    ]
    return Probe(target, "coverage", "\n".join(lines) + "\n", len(lines))


def evaluate(
    pyrefly: str,
    envs: tuple[Environment, Environment],
    probes: list[Probe],
    config: Path,
    findings: dict[Target, Finding],
) -> None:
    paths = []
    for index, probe in enumerate(probes):
        path = config.parent / f"witness_{index}.py"
        path.write_text(probe.source, encoding="utf-8")
        paths.append(path)

    def check_in_batches(env: Environment) -> list[list[Diagnostic]]:
        return [
            group
            for start in range(0, len(paths), 512)
            for group in check_probes(pyrefly, env, paths[start : start + 512], config)
        ]

    baseline, overlay = (check_in_batches(env) for env in envs)
    for probe, old, new in zip(probes, baseline, overlay, strict=True):
        finding = findings[probe.target]
        disproved = rejected(probe, old, new)
        proved = probe.kind == "coverage" and not any(
            item["severity"] == "error" for item in [*old, *new]
        )
        if proved and finding.verdict != "bad":
            finding.verdict = "good"
            finding.reason = (
                "Pyrefly checked the overlay against the upstream callable contract"
            )
        if disproved:
            finding.verdict = "bad"
            finding.reason = "an upstream-accepted witness is rejected by the overlay"
        finding.evidence.append(
            {
                "kind": probe.kind,
                "source": probe.source,
                "line": probe.line,
                "upstream": old,
                "overlay": new,
                "disproves_coverage": disproved,
                "proves_coverage": proved,
            }
        )


def export_gap_evidence(
    module: str, upstream: ModuleExports, overlay: ModuleExports
) -> list[ExportGap]:
    """Find losses in the checker-provided surfaces without interpreting types."""
    old, new = upstream["direct"], overlay["direct"]
    gaps: list[ExportGap] = []
    for name, origin in sorted(old.items()):
        if not origin["public"]:
            continue
        if name not in new:
            kind = (
                "missing-name" if origin["from_module"] is None else "missing-reexport"
            )
        elif not new[name]["public"]:
            kind = "no-longer-public"
        else:
            continue
        gaps.append(
            {
                "name": name,
                "kind": kind,
                "upstream_export": origin,
                "source": (
                    f"from {module} import {name}\n"
                    if kind == "no-longer-public"
                    else f"import {module} as _api\n_api.{name}\n"
                ),
            }
        )
    if upstream["wildcard_complete"] and overlay["wildcard_complete"]:
        for name in sorted(set(upstream["wildcard"]) - set(overlay["wildcard"])):
            if name in old:
                gaps.append(
                    {
                        "name": name,
                        "kind": "missing-wildcard-export",
                        "upstream_export": old[name],
                        "source": f"from {module} import *\n{name}\n",
                    }
                )
    return gaps


def audit_module(
    pyrefly: str, envs: tuple[Environment, Environment], module: str, config: Path
) -> ModuleAudit:
    Target(module, "placeholder").setup()  # Validate before embedding in source.
    source = config.parent / "exports.py"
    source.write_text(f"import {module} as _api\n", encoding="utf-8")
    upstream, overlay = (
        inventory(pyrefly, env, source, config, exports=True) for env in envs
    )
    old_origin = validate_origin(upstream, envs[0], "upstream")
    new_origin = overlay["imports"].get("_api")
    fallback = (
        new_origin is not None
        and Path(new_origin).resolve() == Path(old_origin).resolve()
    )
    if new_origin is None or not fallback:
        new_origin = validate_origin(overlay, envs[1], "overlay")
    old_exports, new_exports = upstream["exports"]["_api"], overlay["exports"]["_api"]
    if old_exports is None or new_exports is None:
        raise ValueError(f"{module}: Pyrefly could not inventory both export surfaces")
    gaps = export_gap_evidence(module, old_exports, new_exports)
    paths = []
    for i, gap in enumerate(gaps):
        path = config.parent / f"export_gap_{i}.py"
        path.write_text(gap["source"], encoding="utf-8")
        paths.append(path)
    base, shaped = (check_probes(pyrefly, env, paths, config) for env in envs)
    for gap, before, after in zip(gaps, base, shaped, strict=True):
        gap["upstream_diagnostics"] = before
        gap["overlay_diagnostics"] = after
        old_errors = {d["name"] for d in before if d["severity"] == "error"}
        new_errors = {d["name"] for d in after if d["severity"] == "error"}
        # A binding that is still available as an implicit import has lost its
        # public contract even if the current checker permits the import.
        expected = (
            {"unknown-name"}
            if gap["kind"] == "missing-wildcard-export"
            else {
                "missing-import",
                "missing-attribute",
                "missing-module-attribute",
                "implicit-import",
                "implicit-reexport",
            }
        )
        lost_public = gap["kind"] == "no-longer-public" and not new_errors
        gap["verdict"] = (
            "bad"
            if not old_errors
            and (lost_public or bool(new_errors) and new_errors <= expected)
            else "ambiguous"
        )
    return {
        "upstream_origin": old_origin,
        "overlay_origin": new_origin,
        "uses_upstream_fallback": fallback,
        "upstream_public_names": sum(
            e["public"] for e in old_exports["direct"].values()
        ),
        "upstream_wildcard_names": len(old_exports["wildcard"]),
        "wildcard_complete": old_exports["wildcard_complete"]
        and new_exports["wildcard_complete"],
        "gaps": gaps,
        "shared_public_names": sorted(
            name
            for name, entry in old_exports["direct"].items()
            if entry["public"]
            and name in new_exports["direct"]
            and new_exports["direct"][name]["public"]
        ),
        "symbol_outcomes": {},
    }


def discover_targets(
    pyrefly: str, upstream: Environment, module: str, audit: ModuleAudit, config: Path
) -> list[Target]:
    exports = [
        Target(module, name)
        for name in audit["shared_public_names"]
        if name.isidentifier() and not keyword.iskeyword(name)
    ]
    if not exports:
        return []
    source = config.parent / "surface.py"
    source.write_text(inventory_source(module, exports), encoding="utf-8")
    data = inventory(pyrefly, upstream, source, config)
    validate_audit_origins(module, (data,), (audit["upstream_origin"],))
    members = [
        Target(module, f"{target.name}.{name}", class_access=info["class_var"])
        for index, target in enumerate(exports)
        for name, info in data["symbols"][f"api_{index}"].get("members", {}).items()
        if name.isidentifier()
        and not keyword.iskeyword(name)
        and (not name.startswith("_") or name.startswith("__") and name.endswith("__"))
        and name not in {"__init__", "__new__"}
    ]
    return [*exports, *members]


def validate_audit_origins(
    module: str, inventories: Sequence[Inventory], expected_paths: Sequence[str]
) -> list[str]:
    paths = []
    for data, expected in zip(inventories, expected_paths, strict=True):
        origin = data["imports"].get("_api")
        if origin is None or Path(origin).resolve() != Path(expected).resolve():
            raise ValueError(
                f"{module}: expected {expected!r}, got {origin!r} during symbol comparison"
            )
        paths.append(origin)
    return paths


def compare(
    pyrefly: str,
    envs: tuple[Environment, Environment],
    targets: list[Target],
    curated: list[Probe],
    tmp: Path,
    *,
    modules: Sequence[str] = (),
    exports_only: bool = False,
) -> dict[str, object]:
    config = tmp / "pyrefly.toml"
    config.touch()
    audits = {
        module: audit_module(pyrefly, envs, module, config)
        for module in dict.fromkeys(modules)
    }
    if not exports_only:
        # Preserve explicit targets, but use the discovered access style for
        # overlapping names (in particular, ClassVars).
        discovered = {
            target.id: target
            for module, audit in audits.items()
            for target in discover_targets(pyrefly, envs[0], module, audit, config)
        }
        targets = list(
            {**{target.id: target for target in targets}, **discovered}.values()
        )
    curated_by_name: dict[str, list[Probe]] = {}
    for probe in curated:
        curated_by_name.setdefault(probe.target.id, []).append(probe)
    findings = {target: Finding() for target in targets}
    origins = {}
    facts = {}
    for module in sorted({target.module for target in targets}):
        group = [target for target in targets if target.module == module]
        source = tmp / "surface.py"
        source.write_text(inventory_source(module, group), encoding="utf-8")
        upstream, overlay = (inventory(pyrefly, env, source, config) for env in envs)
        origins[module] = (
            [
                validate_origin(data, env, side)
                for data, env, side in zip(
                    (upstream, overlay), envs, ("upstream", "overlay"), strict=True
                )
            ]
            if module not in audits
            else validate_audit_origins(
                module,
                (upstream, overlay),
                (audits[module]["upstream_origin"], audits[module]["overlay_origin"]),
            )
        )
        all_probes = []
        for index, target in enumerate(group):
            old, new = (data["symbols"][f"api_{index}"] for data in (upstream, overlay))
            facts[target.id] = {"upstream": old, "overlay": new}
            if proof := coverage_probe(target, old, new):
                all_probes.append(proof)
            all_probes.extend(suggested_probes(target, old, new))
            if old["kind"] != "unresolved":
                all_probes.extend(
                    Probe(target, probe.kind, probe.source, probe.line)
                    for probe in curated_by_name.get(target.id, [])
                )
            else:
                findings[target].reason = "the upstream symbol could not be resolved"
        evaluate(pyrefly, envs, all_probes, config, findings)
    for target, finding in findings.items():
        if (audit := audits.get(target.module)) is not None:
            counts = audit["symbol_outcomes"]
            counts[finding.verdict] = counts.get(finding.verdict, 0) + 1
    return {
        "schema_version": 1,
        "origins": origins,
        "module_outcomes": {
            module: dict(
                Counter(gap.get("verdict", "ambiguous") for gap in audit["gaps"])
            )
            for module, audit in audits.items()
        },
        "modules": audits,
        "outcomes": dict(Counter(f.verdict for f in findings.values())),
        "symbols": {
            target.id: {
                "verdict": f.verdict,
                "reason": f.reason,
                "witnesses": f.evidence,
                **facts[target.id],
            }
            for target, f in findings.items()
        },
    }


def load_targets(path: Path) -> tuple[list[Target], list[Probe]]:
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    targets = list(
        dict.fromkeys(Target(item["module"], item["name"]) for item in data["target"])
    )
    by_id = {target.id: target for target in targets}
    probes = []
    for item in data.get("probe", []):
        source = item["source"].strip() + "\n"
        anchors = [
            i
            for i, line in enumerate(source.splitlines(), 1)
            if line.rstrip().endswith("# witness")
        ]
        if len(anchors) != 1:
            raise ValueError(
                f"{item['target']}: expected exactly one '# witness' diagnostic anchor"
            )
        probes.append(Probe(by_id[item["target"]], "typed", source, anchors[0]))
    return targets, probes


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pyrefly", type=Path, required=True)
    parser.add_argument("--python-version", required=True)
    parser.add_argument("--upstream-site", type=Path, required=True)
    parser.add_argument("--overlay-site", type=Path, required=True)
    parser.add_argument("--targets", type=Path)
    parser.add_argument(
        "--module",
        action="append",
        default=[],
        help="audit a module’s public names and resolved types; repeat to audit several",
    )
    parser.add_argument(
        "--exports-only",
        action="store_true",
        help="skip automatic signature and member comparison",
    )
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        baseline = Environment(
            args.python_version, (args.upstream_site,), args.upstream_site
        )
        overlay = Environment(
            args.python_version,
            (args.overlay_site, args.upstream_site),
            args.overlay_site,
        )
        targets, probes = (
            load_targets(args.targets) if args.targets is not None else ([], [])
        )
        if not targets and not args.module:
            raise ValueError("Specify --module or --targets")
        pyrefly = str(args.pyrefly.resolve(strict=True))
        with TemporaryDirectory(prefix="stub-compat-") as tmp:
            report = compare(
                pyrefly,
                (baseline, overlay),
                targets,
                probes,
                Path(tmp),
                modules=args.module,
                exports_only=args.exports_only,
            )
        report["pyrefly"] = subprocess.check_output(
            [pyrefly, "--version"], text=True, timeout=15
        ).strip()
        report["python_version"] = args.python_version
        args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as exc:
        parser.exit(2, f"stub_compat: {exc}\n")
    summary = (
        report["outcomes"]
        if not args.module
        else {
            "export_gaps": report["module_outcomes"],
            "symbols": report["outcomes"],
        }
    )
    print(json.dumps(summary, sort_keys=True), file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
