# Partial stub compatibility

This pilot compares selected symbols in upstream typing and an installed
partial overlay. It uses Pyrefly's resolved callable inventory instead of
reading or importing the libraries itself. Use a Pyrefly build with
`query api`.

For NumPy, install NumPy and `pyrefly-shape-extensions` together. Install only
`pyrefly-numpy-stubs` into a separate directory (`pip install --no-deps --target`).
From the Pyrefly repository root:

```sh
python3.12 tensor-shapes/tools/stub_compat.py \
  --pyrefly /path/to/pyrefly --python-version 3.12 \
  --upstream-site "$BASE" --overlay-site "$OVERLAY" \
  --targets tensor-shapes/tools/numpy_probes.toml --output /tmp/numpy-compat.json
```

A `[[target]]` names a module and a symbol such as `sum` or `ndarray.reshape`
(an instance member). An optional `[[probe]]` provides typed Python source and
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

The pilot is not an exhaustive export scan or a shape correctness check. It
fails if either run resolves an explicitly selected module outside the expected
package directory. It is a report, not a CI gate.

To run the unit tests and the live synthetic-package test outside Buck:

```sh
PYTHONPATH=tensor-shapes/tools python3.12 -m unittest discover -s tensor-shapes/tools/tests
PYTHONPATH=tensor-shapes/tools STUB_COMPAT_PYREFLY=/path/to/pyrefly \
  python3.12 -m unittest discover -s tensor-shapes/tools/tests -p stub_compat_smoke.py
```
