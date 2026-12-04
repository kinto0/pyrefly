# Tests for checking the projects of a workspace

## Set up a workspace

The root config excludes every `vendor` directory. `packages/a` has no Pyrefly
config, so the root config governs it. `packages/b` has its own config, which
does not exclude `vendor` and makes `bad-assignment` a warning. Each file has
one `bad-assignment`, so the output shows which files are checked, and `WARN`
shows that a file is checked with the config of `packages/b`.

```scrut
$ mkdir -p $TMPDIR/workspace/packages/a/vendor $TMPDIR/workspace/packages/b/vendor && \
> cd $TMPDIR/workspace && \
> printf '[tool.pyrefly]\nproject-excludes = ["**/vendor"]\n' > pyproject.toml && \
> printf '[project]\nname = "a"\n' > packages/a/pyproject.toml && \
> printf '[project]\nname = "b"\n\n[tool.pyrefly.errors]\nbad-assignment = "warn"\n' > packages/b/pyproject.toml && \
> for d in . packages/a packages/a/vendor packages/b packages/b/vendor; do echo "x: int = ''" > $d/m.py; done
[0]
```

## `--project-excludes` replaces the excludes of the config

The root config excludes `vendor`, but `packages/a/vendor/m.py` is checked.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check --project-excludes=packages/b --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
*packages/a/m.py:1:* (glob)
*packages/a/vendor/m.py:1:* (glob)
[1]
```

## `--extend-project-excludes` adds to the excludes of the config

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check --extend-project-excludes=packages/b --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
*packages/a/m.py:1:* (glob)
[1]
```

## A directory runs project mode for the files under it

The root config governs `packages/a`, so its `vendor` directory is excluded.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
[1]
```

## A directory uses its own config if it has one

The config of `packages/b` does not exclude `vendor`.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/b --python-version 3.13.0 --output-format=min-text
 WARN packages/b/m.py:1:* (glob)
 WARN packages/b/vendor/m.py:1:* (glob)
[0]
```

A directory under `packages/b` uses the config of `packages/b`.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/b/vendor --python-version 3.13.0 --output-format=min-text
 WARN packages/b/vendor/m.py:1:* (glob)
[0]
```

## A directory that the config excludes is checked

The root config excludes `vendor`, but an exclude that matches a given
directory does not apply to it.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a/vendor --python-version 3.13.0 --output-format=min-text
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

## `--force-exclude` skips a given path that its config excludes

The root config excludes `vendor`, so `--force-exclude` skips
`packages/a/vendor` without an error.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check --force-exclude packages/a/vendor --python-version 3.13.0 --output-format=min-text
[0]
```

Each file gets the excludes of its own config. The config of `packages/b`
does not exclude `vendor`.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check --force-exclude packages/a/vendor/m.py packages/b/vendor/m.py --python-version 3.13.0 --output-format=min-text
 WARN packages/b/vendor/m.py:1:* (glob)
[0]
```

`--force-exclude` skips a given file that the includes of its config do not
match, as `pyrefly check` with no paths does.

```scrut
$ mkdir -p $TMPDIR/includes/src $TMPDIR/includes/tests && cd $TMPDIR/includes && \
> printf 'project-includes = ["src"]\n' > pyrefly.toml && \
> for d in src tests; do echo "x: int = ''" > $d/m.py; done && \
> $PYREFLY check --force-exclude src/m.py tests/m.py --python-version 3.13.0 --output-format=min-text
ERROR src/m.py:1:* (glob)
[1]
```

## A directory that the config does not include matches no files

The includes of the config still apply to the files under a given directory.
`tests` is not in `project-includes`, so no file matches, and the error says how
to check its files.

```scrut {output_stream: stderr}
$ cd $TMPDIR/includes && $PYREFLY check tests --python-version 3.13.0 --output-format=min-text
No Python files in `*/includes/tests` match the `project-includes` and `project-excludes` of its config. To check them, add the directory to `project-includes`, or pass `'*/includes/tests/**'` to check each file in single-file mode. (glob)
No Python files matched pattern `*/includes/tests` (glob)
[1]
```

A recursive glob checks each file under the directory in single-file mode.

```scrut
$ cd $TMPDIR/includes && $PYREFLY check 'tests/**' --python-version 3.13.0 --output-format=min-text
ERROR tests/m.py:1:* (glob)
[1]
```

## `pyrefly check .` checks the same files as `pyrefly check`

`packages/b` is below `.`, so the root config governs it, the same as in
`pyrefly check`: the config of `packages/b` is not used.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check . --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
ERROR packages/a/m.py:1:* (glob)
ERROR packages/b/m.py:1:* (glob)
[1]
```

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
ERROR packages/a/m.py:1:* (glob)
ERROR packages/b/m.py:1:* (glob)
[1]
```

## `--config` gives every directory the same config

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check --config pyproject.toml packages/b --python-version 3.13.0 --output-format=min-text
ERROR packages/b/m.py:1:* (glob)
[1]
```

## Directories with different configs are different projects

`packages/b` has its own config, so it is a different project from `.`. A file
belongs to the project whose config is nearest to it, so the files of
`packages/b` are checked with the config of `packages/b`, which does not
exclude `vendor`.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check . packages/b --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
 WARN packages/b/m.py:1:* (glob)
ERROR packages/a/m.py:1:* (glob)
 WARN packages/b/vendor/m.py:1:* (glob)
[1]
```

`app` imports `mylib` from `lib`, and each directory has its own copy of
`dep`. `lib` is checked with its own environment, and `mylib` is also checked
with the environment of `app` when `app` imports it, so `app` sees one copy of
`Frame`.

```scrut
$ mkdir -p $TMPDIR/envs/app/env $TMPDIR/envs/lib/env && cd $TMPDIR/envs && \
> printf 'site-package-path = ["env", "../lib"]\nskip-interpreter-query = true\n' > app/pyrefly.toml && \
> printf 'site-package-path = ["env"]\nskip-interpreter-query = true\n' > lib/pyrefly.toml && \
> echo 'class Frame: ...' > app/env/dep.py && \
> echo 'class Frame: ...' > lib/env/dep.py && \
> printf 'from dep import Frame\ndef width(frame: Frame) -> int:\n    return 0\n' > lib/mylib.py && \
> printf 'from dep import Frame\nfrom mylib import width\nwidth(Frame())\n' > app/main.py && \
> $PYREFLY check app lib --output-format=min-text
[0]
```

A path that matches no files is not an error when another path has files:

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a missing --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
[1]
```

## A file runs single-file mode

A file is checked even if the config excludes it.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a/vendor/m.py --python-version 3.13.0 --output-format=min-text
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

A file uses the config that an upward search finds from it.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/b/vendor/m.py --python-version 3.13.0 --output-format=min-text
 WARN packages/b/vendor/m.py:1:* (glob)
[0]
```

## A file given with a directory runs single-file mode

The directory still runs project mode, and the file is checked even if the
config excludes it.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a packages/a/vendor/m.py --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

The file keeps the config that an upward search finds from it.

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a packages/b/m.py --python-version 3.13.0 --output-format=min-text
 WARN packages/b/m.py:1:* (glob)
ERROR packages/a/m.py:1:* (glob)
[1]
```

## A glob is checked the same as the paths that it matches

Pyrefly expands a glob as a shell does, so a quoted glob and an unquoted glob
give the same result. A glob that matches a directory runs project mode for it:

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check 'packages/a*' --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
[1]
```

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a* --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
[1]
```

A glob that matches a file runs single-file mode for it, so the file is checked
even if the config excludes it:

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check 'packages/a/vendor/*.py' --python-version 3.13.0 --output-format=min-text
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a/vendor/*.py --python-version 3.13.0 --output-format=min-text
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

A glob that matches directories with different configs checks each directory
with its own config:

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check 'packages/*' --python-version 3.13.0 --output-format=min-text
 WARN packages/b/m.py:1:* (glob)
ERROR packages/a/m.py:1:* (glob)
 WARN packages/b/vendor/m.py:1:* (glob)
[1]
```

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/* --python-version 3.13.0 --output-format=min-text
 WARN packages/b/m.py:1:* (glob)
ERROR packages/a/m.py:1:* (glob)
 WARN packages/b/vendor/m.py:1:* (glob)
[1]
```

A recursive glob matches every file under a directory, so each file is checked
even if the config excludes it:

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check 'packages/a/**' --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

A glob matches no files that are not Python files, but a shell passes them:

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check 'packages/a/*' --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

```scrut
$ cd $TMPDIR/workspace && $PYREFLY check packages/a/* --python-version 3.13.0 --output-format=min-text
ERROR packages/a/m.py:1:* (glob)
ERROR packages/a/pyproject.toml:1:* (glob)
ERROR packages/a/vendor/m.py:1:* (glob)
[1]
```

A glob that matches nothing is an error:

```scrut {output_stream: stderr}
$ cd $TMPDIR/workspace && $PYREFLY check 'missing/*.py' --python-version 3.13.0 --output-format=min-text
No Python files matched pattern `*/workspace/missing/*.py` (glob)
[1]
```

## A directory with no config runs single-file mode

```scrut
$ mkdir -p $TMPDIR/loose/sub && echo 'x =' > $TMPDIR/loose/sub/m.py && \
> cd $TMPDIR/loose && $PYREFLY check sub --python-version 3.13.0 --output-format=min-text
ERROR sub/m.py:1:* (glob)
[1]
```

With no config, `--force-exclude` skips no file.

```scrut
$ cd $TMPDIR/loose && $PYREFLY check --force-exclude sub/m.py --python-version 3.13.0 --output-format=min-text
ERROR sub/m.py:1:* (glob)
[1]
```

## A glob that matches a PEP 723 script checks it with `--exclude-scripts`

`--exclude-scripts` skips the scripts in a directory, but checks a file that is
given explicitly. A glob gives the files that it matches, as a shell does, so
it checks a script that it matches.

```scrut
$ mkdir -p $TMPDIR/scripts && cd $TMPDIR/scripts && touch pyrefly.toml && \
> printf '# /// script\n# dependencies = []\n# ///\nx: int = ""\n' > tool.py && \
> echo "x: int = ''" > m.py && \
> $PYREFLY check --exclude-scripts '*.py' --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
ERROR tool.py:4:* (glob)
[1]
```

```scrut
$ cd $TMPDIR/scripts && $PYREFLY check --exclude-scripts *.py --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
ERROR tool.py:4:* (glob)
[1]
```

```scrut
$ cd $TMPDIR/scripts && $PYREFLY check --exclude-scripts . --python-version 3.13.0 --output-format=min-text
ERROR m.py:1:* (glob)
[1]
```
