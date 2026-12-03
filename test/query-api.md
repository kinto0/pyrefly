# API inventory CLI tests

## Explicit expressions use the selected module and bind inherited receivers

```scrut
$ mkdir -p "$TMPDIR/api query" && cd "$TMPDIR/api query" && root=$(pwd -P) && \
> printf 'project-includes = ["unrelated/**/*.py"]\nskip-interpreter-query = true\n' > pyrefly.toml && \
> printf 'class Base:\n    def method(self, x: int, /, *, flag: bool = ...) -> str: ...\nclass Child(Base): ...\nclass Ufunc:\n    def __call__(self, x: int, /) -> bool: ...\nufunc: Ufunc\nvalue: int\n' > library.pyi && \
> printf 'import library as _api\n_receiver: _api.Child\napi_0 = _receiver.method\napi_1 = _api.ufunc\napi_2 = _api.value\napi_3 = _api.missing\n' > probe.py && \
> "$PYREFLY" --threads 1 query api probe.py > api.json && \
> "$JQ" -e --arg origin "$root/library.pyi" '.schema_version == 1 and .imports._api == $origin' api.json && \
> "$JQ" -c '[.symbols[].kind], .symbols.api_0.signatures, .symbols.api_1.signatures' api.json
true
["callable","callable","other","unresolved"]
[{"ordinary":true,"parameter_list_kind":"list","parameters":[{"kind":"positional_only","name":"x","required":true,"type":"int","unpacked":false},{"kind":"keyword_only","name":"flag","required":false,"type":"bool","unpacked":false}],"return_type":"str"}]
[{"ordinary":true,"parameter_list_kind":"list","parameters":[{"kind":"positional_only","name":"x","required":true,"type":"int","unpacked":false}],"return_type":"bool"}]
[0]
```

## Overrides work on either side of the subcommand and replaced imports fail closed

```scrut
$ cd "$TMPDIR/api query" && \
> "$PYREFLY" --threads 1 query api probe.py --replace-imports-with-any library > after.json && \
> "$PYREFLY" --threads 1 query --replace-imports-with-any library api probe.py > before.json && \
> cmp before.json after.json && \
> "$JQ" -e '.imports._api == null and all(.symbols[]; .kind == "unresolved")' after.json
true
[0]
```

## Duplicate probe names fail with no partial JSON

```scrut
$ cd "$TMPDIR/api query" && \
> printf 'api_0 = 1\napi_0 = 2\n' > duplicate.py && \
> if "$PYREFLY" --threads 1 query api duplicate.py > failed.json 2> error.txt; then exit 1; fi && \
> test ! -s failed.json && grep -q 'duplicate probe variable' error.txt
[0]
```
