# Tests that return errors

## Error on a non-existent file

```scrut {output_stream: stderr}
$ $PYREFLY check $TMPDIR/does_not_exist --python-version 3.13.0
Path `*/does_not_exist` does not exist (glob)
[1]
```

## Error on a non-existent search path

```scrut {output_stream: stderr}
$ echo "" > $TMPDIR/empty.py && $PYREFLY check $TMPDIR/empty.py --search-path $TMPDIR/does_not_exist
Invalid --search-path: `*/does_not_exist` does not exist (glob)
[1]
```

## We do not report errors from imported modules by default

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> echo "x: str = 12" > $TMPDIR/shown1.py && \
> echo "import shown1; y: int = shown1.x" > $TMPDIR/shown2.py && \
> $PYREFLY check --python-version 3.13.0 $TMPDIR/shown2.py --output-format=min-text --min-severity=warn
ERROR */shown2.py:1:* (glob)
[1]
```

## We do report from nested with --check-all

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> echo "x: str = 12" > $TMPDIR/shown1.py && \
> echo "import shown1; y: int = shown1.x" > $TMPDIR/shown2.py && \
> $PYREFLY check --python-version 3.13.0 $TMPDIR/shown2.py --check-all --output-format=min-text --min-severity=warn
 WARN ast.pyi:1230:16-21: `slice` is deprecated [deprecated]
 WARN ast.pyi:1234:13-18: `slice` is deprecated [deprecated]
 WARN ast.pyi:2176:36-44: `ExtSlice` is deprecated [deprecated]
 WARN ast.pyi:2177:33-38: `Index` is deprecated [deprecated]
 WARN ast.pyi:2178:33-38: `Suite` is deprecated [deprecated]
 WARN ast.pyi:2179:35-42: `AugLoad` is deprecated [deprecated]
 WARN ast.pyi:2180:36-44: `AugStore` is deprecated [deprecated]
 WARN ast.pyi:2181:33-38: `Param` is deprecated [deprecated]
 WARN importlib/abc.pyi:96:50-64: `ResourceLoader` is deprecated [deprecated]
 WARN importlib/abc.pyi:162:9-41: `ResourceReader` is deprecated [deprecated]
 WARN importlib/machinery.pyi:14:5-51: `WindowsRegistryFinder` is deprecated [deprecated]
 WARN importlib/resources/__init__.pyi:49:9-29: `contents` is deprecated [deprecated]
 WARN importlib/resources/__init__.pyi:79:41-73: `ResourceReader` is deprecated [deprecated]
 WARN importlib/resources/_common.pyi:8:41-55: `ResourceReader` is deprecated [deprecated]
 WARN importlib/resources/_common.pyi:36:59-73: `importlib.resources.abc.ResourceReader` is deprecated [deprecated]
 WARN importlib/resources/abc.pyi:58:32-46: `ResourceReader` is deprecated [deprecated]
*/shown*.py:1:* (glob)
*/shown*.py:1:* (glob)
[1]
```

## We return an error when an entire project_includes pattern is matched by project_excludes

```scrut {output_stream: stderr}
$ $PYREFLY check --python-version 3.13.0 "$TMPDIR/*" --project-excludes="$TMPDIR/*"
`project-excludes`: * (glob)
No Python files matched patterns `*/empty.py`, * (glob)
[1]
```

## --output-format controls error verbosity

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> echo "1 + '2'" > $TMPDIR/bad.py && \
> $PYREFLY check $TMPDIR/bad.py --output-format=full-text
ERROR `+` is not supported * (glob)
 --> */bad.py:1:1 (glob)
  |
1 | 1 + '2'
  | -^^^---
  | |   |
  | |   has type `Literal['2']`
  | has type `Literal[1]`
  Argument * is not assignable * (glob)
[1]
```

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> echo "1 + '2'" > $TMPDIR/bad.py && \
> $PYREFLY check $TMPDIR/bad.py --output-format=min-text
ERROR */bad.py:1:1-8: `+` is not supported * (glob)
[1]
```

## `--output` emits multiple formats from one check

An output without a format prefix uses `--output-format`; an explicit prefix
overrides it for that destination.

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> echo "x: str = 0" > $TMPDIR/bad_multi.py && \
> $PYREFLY check $TMPDIR/bad_multi.py --summary=none --relative-to "$TMPDIR" \
>     --output-format=json --output=min-text:- \
>     --output="$TMPDIR/diagnostics.json" \
>     --output="sarif:$TMPDIR/diagnostics.sarif"; rc=$?; \
> $JQ -r '.errors[0].name' $TMPDIR/diagnostics.json; \
> $JQ -r '.runs[0].results[0].ruleId' $TMPDIR/diagnostics.sarif; \
> exit $rc
ERROR bad_multi.py:1:10-11: `Literal[0]` is not assignable to `str` [bad-assignment]
bad-assignment
bad-assignment
[1]
```

## `full-text-with-github` preserves diagnostics in GitHub Actions logs

```scrut
$ echo "x: str = 0" > $TMPDIR/bad_combined.py && \
> $PYREFLY check $TMPDIR/bad_combined.py --preset strict --output-format=full-text-with-github --summary=none
ERROR `Literal[0]` is not assignable to `str` [bad-assignment]
 --> */bad_combined.py:1:10 (glob)
  |
1 | x: str = 0
  |    ---   ^
  |    |
  |    declared type
::error file=*/bad_combined.py,line=1,col=10,endLine=1,endColumn=11,title=Pyrefly bad-assignment::`Literal[0]` is not assignable to `str` (glob)
[1]
```

## Source code snippet

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> echo -e "def f(x: str): ...\nf(0.0)" > $TMPDIR/bad_call.py && \
> $PYREFLY check $TMPDIR/bad_call.py
ERROR Argument `float` is not assignable * (glob)
 --> */bad_call.py:2:3 (glob)
  |
2 | f(0.0)
  |   ^^^
[1]
```

## Source code snippet with multi-byte character

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> echo -e "def f(x: str): ...\nλ = 0\nf(λ)" > $TMPDIR/bad_call.py && \
> $PYREFLY check $TMPDIR/bad_call.py
ERROR Argument `Literal[0]` is not assignable * (glob)
 --> */bad_call.py:3:3 (glob)
  |
3 | f(λ)
  |   ^
[1]
```

## We replace compiled modules with Any

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> mkdir $TMPDIR/compiled && touch $TMPDIR/compiled/a.pyc && \
> touch $TMPDIR/compiled/b.pyc && touch $TMPDIR/c.pyc && touch $TMPDIR/d.pyc && \
> echo "from compiled import a; import compiled.b; import c; from . import d; reveal_type((a, compiled.b, c, d))" > $TMPDIR/compiled_import.py && \
> $PYREFLY check $TMPDIR/compiled_import.py
*ERROR `reveal_type` must be imported from `typing` for runtime usage* (glob)
* (glob+)
*INFO revealed type: tuple[Unknown, Module[compiled.b], Module[c], Unknown]* (glob)
* (glob+)
[1]
```

## `--min-severity warn` causes nonzero exit on warnings

```scrut
$ echo "x: str = 0" > $TMPDIR/test.py && \
> $PYREFLY check $TMPDIR/test.py --warn=bad-assignment --min-severity=warn --output-format=min-text
 WARN */test.py:1:10-11: `Literal[0]` is not assignable to `str` [bad-assignment] (glob)
[1]
```

## `--min-severity info` causes nonzero exit on directives

```scrut
$ touch $TMPDIR/pyrefly.toml && \
> printf "from typing import reveal_type\nreveal_type(1)\n" > $TMPDIR/test.py && \
> $PYREFLY check --python-version 3.13.0 $TMPDIR/test.py --min-severity=info --output-format=min-text
 INFO */test.py:2:12-15: revealed type: Literal[1] [reveal-type] (glob)
[1]
```

## A `hint` is not shown or counted by default

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/hint && \
> printf '[errors]\nbad-assignment = "hint"\n' > $TMPDIR/hint/pyrefly.toml && \
> echo "x: str = 0" > $TMPDIR/hint/test.py && \
> $PYREFLY check $TMPDIR/hint/test.py --output-format=min-text
 INFO 0 errors
```

## `--min-severity hint` shows hints and causes nonzero exit

```scrut
$ mkdir -p $TMPDIR/hint && \
> printf '[errors]\nbad-assignment = "hint"\n' > $TMPDIR/hint/pyrefly.toml && \
> echo "x: str = 0" > $TMPDIR/hint/test.py && \
> $PYREFLY check $TMPDIR/hint/test.py --min-severity=hint --output-format=min-text
 HINT */hint/test.py:1:10-11: `Literal[0]` is not assignable to `str` [bad-assignment] (glob)
[1]
```

## A suppressed `hint` is not counted in the summary

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/hint && \
> printf '[errors]\nbad-assignment = "hint"\n' > $TMPDIR/hint/pyrefly.toml && \
> echo "x: str = 0  # pyrefly: ignore" > $TMPDIR/hint/test.py && \
> $PYREFLY check $TMPDIR/hint/test.py --output-format=min-text
 INFO 0 errors
```

## `unused-parameter` can be raised to `error`

```scrut
$ mkdir -p $TMPDIR/unused && \
> printf '[errors]\nunused-parameter = "error"\n' > $TMPDIR/unused/pyrefly.toml && \
> printf 'def f(x: int) -> int:\n    return 1\n' > $TMPDIR/unused/test.py && \
> $PYREFLY check $TMPDIR/unused/test.py --output-format=min-text
ERROR */unused/test.py:1:7-8: Parameter `x` is unused [unused-parameter] (glob)
[1]
```

## `only` in config file filters reported errors

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/only_config && \
> printf 'x: str = 1\ndef f() -> int:\n    return "a"\n' > $TMPDIR/only_config/main.py && \
> printf 'only = ["bad-assignment"]\n' > $TMPDIR/only_config/pyrefly.toml && \
> cd $TMPDIR/only_config && \
> $PYREFLY check main.py --config pyrefly.toml --summary=none --output-format=min-text
ERROR main.py:1:10-11: * [bad-assignment] (glob)
[1]
```

## `--output-format junit-xml` emits well-formed XML

```scrut {output_stream: stdout}
$ touch $TMPDIR/pyrefly.toml && \
> echo "x: str = 0" > $TMPDIR/bad.py && \
> $PYREFLY check --output-format junit-xml $TMPDIR/bad.py 2>/dev/null
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="pyrefly" tests="1" failures="1" errors="0" time="0">
    <testcase classname="*/bad.py" name="bad-assignment:L1" file="*/bad.py" line="1" time="0"> (glob)
      <failure type="bad-assignment" message="`Literal[0]` is not assignable to `str`"><![CDATA[`Literal[0]` is not assignable to `str`]]></failure>
    </testcase>
  </testsuite>
</testsuites>
[1]
```

## `--output-format junit-xml` omits warnings unless `--min-severity=warn`

The suite lists only the diagnostics that make the exit code nonzero. By default
a warning is printed but doesn't affect the exit code, so it produces an empty
suite:

```scrut {output_stream: stdout}
$ touch $TMPDIR/pyrefly.toml && \
> echo "x: str = 0" > $TMPDIR/warn.py && \
> $PYREFLY check --warn=bad-assignment --output-format junit-xml $TMPDIR/warn.py 2>/dev/null
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="pyrefly" tests="0" failures="0" errors="0" time="0">
  </testsuite>
</testsuites>
```

Lowering the threshold with `--min-severity=warn` includes it, rendered like any
other failure with `type` set to the error kind:

```scrut {output_stream: stdout}
$ touch $TMPDIR/pyrefly.toml && \
> echo "x: str = 0" > $TMPDIR/warn.py && \
> $PYREFLY check --warn=bad-assignment --min-severity=warn --output-format junit-xml $TMPDIR/warn.py 2>/dev/null
<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="pyrefly" tests="1" failures="1" errors="0" time="0">
    <testcase classname="*/warn.py" name="bad-assignment:L1" file="*/warn.py" line="1" time="0"> (glob)
      <failure type="bad-assignment" message="`Literal[0]` is not assignable to `str`"><![CDATA[`Literal[0]` is not assignable to `str`]]></failure>
    </testcase>
  </testsuite>
</testsuites>
[1]
```

## `--report-pysa` defaults `--min-severity` to `error`

Pysa treats every type error as a failure, so its file leaves warnings out unless
`--min-severity` says otherwise:

```scrut
$ mkdir -p $TMPDIR/pysa_warn && cd $TMPDIR/pysa_warn && touch pyrefly.toml && \
> echo "x: str = 0" > warn.py && \
> $PYREFLY check --warn=bad-assignment --report-pysa default --report-pysa-format json warn.py > /dev/null 2>&1; \
> $PYREFLY check --warn=bad-assignment --min-severity=warn --report-pysa warn --report-pysa-format json warn.py > /dev/null 2>&1; \
> $JQ -c '.errors | map(.kind)' default/errors.json warn/errors.json
[]
["bad-assignment"]
```

## `--output-format sarif` emits a complete SARIF report

```scrut
$ SARIF_TEST=$(dirname $TEST_PY)/test/sarif && \
> ($PYREFLY check --python-version 3.13.0 --output-format sarif --relative-to "$SARIF_TEST" \
>     "$SARIF_TEST/diagnostics.py" > $TMPDIR/diagnostics.raw.sarif 2>/dev/null; test $? -eq 1) && \
> $JQ '.runs[0].tool.driver.version = "0.0.0"' $TMPDIR/diagnostics.raw.sarif > $TMPDIR/actual.sarif && \
> $JQ . "$SARIF_TEST/diagnostics.expected.sarif" > $TMPDIR/expected.sarif && \
> diff -u $TMPDIR/expected.sarif $TMPDIR/actual.sarif
```

## Protocol variance advice includes its supporting member

```scrut
$ cat > "$TMPDIR/protocol_variance.py" <<'PY'
> from typing import ParamSpec, Protocol, TypeVar
> T = TypeVar("T")
> U = TypeVar("U", infer_variance=True)
> P = ParamSpec("P")
> 
> class FieldAdvice(Protocol[T]):
>     _value: T
> 
> class MethodAdvice(Protocol[T, U]):
>     def get(self) -> tuple[T, U]: ...
> 
> class InferredOnly[X](Protocol):
>     def get(self) -> X: ...
> 
> class ParamSpecOnly(Protocol[P]):
>     def call(self, *args: P.args, **kwargs: P.kwargs) -> None: ...
> PY
> $PYREFLY check --preset default --python-version 3.13 --skip-interpreter-query --output=json:"$TMPDIR/protocol_variance.json" "$TMPDIR/protocol_variance.py"
```

```scrut
$ "$JQ" -r '.errors[] | .name, .description' "$TMPDIR/protocol_variance.json"
variance-mismatch
Type variable `T` in class `FieldAdvice` is declared as invariant, but could be covariant based on its usage
  Data field `_value` uses this type variable in covariant position
variance-mismatch
Type variable `T` in class `MethodAdvice` is declared as invariant, but could be covariant based on its usage
  Member `get` uses this type variable in covariant position
```

## Variance diagnostics are reported at their use and independently configurable

```scrut
$ cat > "$TMPDIR/variance.py" <<'PY'
> from typing import Generic, Protocol, TypeVar, cast
> T = TypeVar("T", covariant=True)
> 
> class Both(Generic[T]):  # pyrefly: ignore[invalid-variance-data-field]
>     value: T
>     def get(self) -> T: ...
>     def put(self, value: T) -> None: ...
> 
> class Field(Generic[T]):  # pyrefly: ignore[variance-mismatch]
>     value: T
> 
> class ProtocolField(Protocol[T]):  # pyrefly: ignore[variance-mismatch]
>     value: T
> 
> class Unused(Protocol[T]): ...  # pyrefly: ignore[invalid-variance-data-field]
> 
> class Suppressed(Generic[T]):
>     value: T  # pyrefly: ignore[invalid-variance-data-field]
> 
> class RecursiveField(Generic[T]):
>     value: T
>     def put(self, value: "RecursiveField[T] | RecursiveField[object]") -> None: ...
> 
> def flag() -> bool: ...
> 
> class MixedField(Generic[T]):
>     if flag():
>         def member(self) -> T: ...
>     else:
>         member = cast(list[T], [])
> 
> class MixedMethod(Generic[T]):
>     if flag():
>         def member(self, value: T) -> None: ...
>     else:
>         member = cast(list[T], [])
> 
> class MixedObject(Generic[T]):  # pyrefly: ignore[invalid-variance-data-field]
>     value: T
>     if flag():
>         def member(self, value: T) -> None: ...
>     else:
>         member = cast(object, 0)
> 
> U = TypeVar("U", infer_variance=True)
> class Sink[X]:
>     def put(self, value: X) -> None: ...
> 
> class HiddenPeer(Generic[T]):
>     value: T
>     if flag():
>         def member(self, value: Sink[T]) -> None: ...
>     else:
>         member = cast(object, 0)
> 
> class HiddenAuto(Generic[T, U]):
>     def wrap(self) -> "HiddenAuto[T, T]": ...
>     if flag():
>         def member(self) -> U: ...
>     else:
>         member = cast(object, 0)
> PY
> $PYREFLY check --preset default --python-version 3.13 --skip-interpreter-query --output=json:"$TMPDIR/variance.json" "$TMPDIR/variance.py"
[1]
```

```scrut
$ "$JQ" -r '.errors[] | "\(.line) \(.severity) \(.name)"' "$TMPDIR/variance.json"
7 error invalid-variance
10 warn invalid-variance-data-field
13 warn invalid-variance-data-field
15 warn variance-mismatch
21 warn invalid-variance-data-field
30 warn invalid-variance-data-field
34 error invalid-variance
41 error invalid-variance
50 warn invalid-variance-data-field
57 warn invalid-variance-data-field
```

```scrut
$ "$JQ" -r '.errors[] | select(.name == "invalid-variance" and .line == 7) | .description' "$TMPDIR/variance.json"
Type variable `T` in class `Both` is declared covariant, but is used in contravariant position
  Member `put` uses this type variable in contravariant position
```

```scrut
$ $PYREFLY check --preset strict --python-version 3.13 --skip-interpreter-query --ignore unused-ignore --output-format=min-text --only invalid-variance-data-field "$TMPDIR/variance.py"
ERROR */variance.py:10:* [invalid-variance-data-field] (glob)
ERROR */variance.py:13:* [invalid-variance-data-field] (glob)
ERROR */variance.py:21:* [invalid-variance-data-field] (glob)
ERROR */variance.py:30:* [invalid-variance-data-field] (glob)
ERROR */variance.py:50:* [invalid-variance-data-field] (glob)
ERROR */variance.py:57:* [invalid-variance-data-field] (glob)
[1]
```

```scrut
$ $PYREFLY check --preset default --python-version 3.13 --skip-interpreter-query --ignore invalid-variance --output-format=min-text "$TMPDIR/variance.py"
 WARN */variance.py:15:* [variance-mismatch] (glob)
```

```scrut
$ $PYREFLY check --preset strict --python-version 3.13 --skip-interpreter-query --ignore unused-ignore --output-format=min-text --only invalid-variance "$TMPDIR/variance.py"
ERROR */variance.py:7:* [invalid-variance] (glob)
ERROR */variance.py:34:* [invalid-variance] (glob)
ERROR */variance.py:41:* [invalid-variance] (glob)
[1]
```
