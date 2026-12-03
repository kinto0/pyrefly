# Filter stubtest output

`stubtest_filter.py` turns the default (verbose) stdout from `mypy.stubtest`
into a JSON list of candidate gaps. The filter does not import the runtime or
resolve stubs itself. For reproducible reports, use a dedicated environment
with pinned runtime wheels and mypy, and keep the raw log with the report.

For example, from the Pyrefly checkout, with the shape-test environment active
but **without** the shape overlay installed:

```sh
printf '[mypy]\nignore_errors = True\n' > /tmp/stubtest.ini
python -m mypy.stubtest --mypy-config-file /tmp/stubtest.ini numpy.linalg \
  > /tmp/stubtest.log
python tensor-shapes/tools/stubtest/stubtest_filter.py /tmp/stubtest.log \
  --scope numpy.linalg > /tmp/stubtest-gaps.json
```

The dedicated config lets stubtest proceed past ordinary mypy diagnostics in
some upstream stubs, but does not suppress compile failures. Stubtest exits
with status 1 on discrepancies; run the filter even then (don't use `&&`).
Do not use `--concise` or `--generate-allowlist`: the filter checks for the
normal completion summary before reporting findings.

Repeat `--scope` to select immediate children of each module or class, for
example `--scope numpy --scope numpy.ndarray` for a run against `numpy`.
Run stubtest on the requested modules first; its summary gives a total, not a
module inventory the filter can use to validate scope coverage. The filter
keeps only non-underscore names that stubtest reports as missing from the stub.
It includes the original diagnostic and its line number in the log. It skips
signature mismatches and `__all__` differences. Treat the results as candidates:
a public-looking name can be an incidental runtime re-export.

In-scope import and stub-resolution failures appear separately as `run_issues`.
A partial report or a missing completion summary exits with status 2. A
completed report exits with status 0, even if it found gaps.

This works only for stubs mypy can process. A report against an unmodified
wheel describes the upstream stubs, not the Pyrefly shape overlay; filtering
cannot recover findings from a mypy compile failure.
