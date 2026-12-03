# Partial stub compatibility

Audit each module a partial overlay replaces, or compare selected signatures.
The tool uses Pyrefly's resolved callable inventory instead of reading or
importing the libraries itself. Use a Pyrefly build with `query api`.
The report is generated from the stubs supplied at run time; regenerate it
with the current stubs rather than keeping a snapshot.

For NumPy, install NumPy and `pyrefly-shape-extensions` together. Install only
`pyrefly-numpy-stubs` into a separate directory (`pip install --no-deps --target`).
From the Pyrefly repository root:

```sh
python3.12 tensor-shapes/tools/stub_compat/stub_compat.py \
  --pyrefly /path/to/pyrefly --python-version 3.12 \
  --upstream-site "$BASE" --overlay-site "$OVERLAY" \
  --module numpy --module numpy.linalg --module numpy.random \
  --output /tmp/numpy-compat.json
```

Each module report separates missing definitions, missing re-exports, names
that are still accessible but no longer public, and losses from `import *`.
Reports include the resolved paths (including upstream fallback) and a small
repro plus diagnostics for each candidate. An unresolved `__all__` is not
scored for wildcard losses. By default, the audit also compares shared public
symbols and discovers public members of exported classes, including inherited
members and protocol dunders. It checks callable signatures and looks for
incompatible reads or writes of scalar attributes. Unsupported contracts are
reported as ambiguous; constructor contracts, synthesized members, and nested
classes are not recursively inventoried. Use `--exports-only` to skip the
automatically discovered symbol and member checks.

Use `--targets tensor-shapes/tools/stub_compat/numpy_probes.toml` with or without
`--module` for focused signature comparisons. A `[[target]]` names a module and
a symbol such as `sum` or `ndarray.reshape` (an instance member). An optional
`[[probe]]` provides typed Python source and
one `# witness` line. Use ordinary types or shape-gradual inputs and retain
non-shape information such as dtype. The checker type-checks, but does not run,
those files. Add probes for downstream uses as needed.

The JSON report records resolved module paths, checker version and one verdict
per symbol:

- `good`: Pyrefly verifies assignment to the upstream callable contract in
  the supported ordinary single-signature fragment.
- `bad`: an upstream-accepted witness failed with the overlay. The report
  includes the source and both diagnostics.
- `ambiguous`: the tool could not establish coverage. Clean samples alone do
  not count as proof. This includes many overloaded, generic, and shape-aware
  signatures in this pilot.

Neither mode checks shape correctness. Module mode allows upstream fallback;
selected-symbol mode requires an overlay. The tool is a report, not a CI gate.

To run the unit tests and the live synthetic-package test outside Buck:

```sh
tool=tensor-shapes/tools/stub_compat
PYTHONPATH="$tool" python3.12 -m unittest discover -s "$tool/tests"
PYTHONPATH="$tool" STUB_COMPAT_PYREFLY=/path/to/pyrefly \
  python3.12 -m unittest discover -s "$tool/tests" -p stub_compat_smoke.py
```
