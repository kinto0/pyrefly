/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use pyrefly_python::sys_info::PythonPlatform;
use pyrefly_python::sys_info::PythonVersion;

use crate::test::util::TestEnv;
use crate::testcase;

// A string annotation denotes an expression only the binder decodes.
testcase!(
    test_ruff_decoded_string_annotation,
    r#"
from typing import Annotated
def keywords(**kwargs) -> int: ...
x: "Annotated[int, (lambda p, p: p)]"  # E: Duplicate parameter "p"
y: "Annotated[int, keywords(k=1, k=2)]"  # E: Duplicate keyword argument `k`
z: "Annotated[int, [(q := 1) for q in ()]]"  # E: assignment expression cannot rebind comprehension variable
"#,
);

testcase!(
    test_ruff_decoded_annotation_positions,
    r#"
from typing import Annotated
class C:
    attr: "Annotated[int, (lambda p, p: p)]"  # E: Duplicate parameter "p"
def f(arg: "Annotated[int, (lambda q, q: q)]") -> "Annotated[int, (lambda r, r: r)]":  # E: Duplicate parameter "q"  # E: Duplicate parameter "r"
    local: "Annotated[int, (lambda s, s: s)]" = 0  # E: Duplicate parameter "s"
    return 0
"#,
);

testcase!(
    test_ruff_decoded_annotation_with_escape,
    r#"
from typing import Annotated
x: "Annotated[int, (lambda p,\tp: p)]"  # E: Duplicate parameter "p"
"#,
);

testcase!(
    test_ruff_undecoded_annotation_strings,
    r#"
from typing import Annotated
x: "Annotated[int, " "(lambda p, p: p)]"  # E: Expected a type form
y: "Annotated[int, '(lambda q, q: q)']"
if False:
    z: "Annotated[int, (lambda r, r: r)]"  # E: This code is unreachable
"#,
);

// Keep duplicate-keyword validation for compiled type parameter bounds, but not
// for ordinary annotations stringized by the future import.
testcase!(
    bug = "Ruff skips compiled alias bounds in pruned code",
    test_ruff_pruned_annotation_keyword_calls,
    TestEnv::new_with_version(PythonVersion::new(3, 12, 0)),
    r#"
from __future__ import annotations
import sys

if sys.version_info < (3, 0):
    def f(arg: g(x=1, x=2)): pass
    type A[T: g(x=1, x=2)] = T
"#,
);

testcase!(
    bug = "Ruff compile-time checks skip statically pruned statements",
    test_ruff_pruned_statements,
    r#"
if False:
    break  # E: This code is unreachable
    continue
    *rest = ()
    def f(x, x): pass
    duplicate = lambda x, x: x
    f(x=1, x=2)
    class C(metaclass=int, metaclass=str): pass
    def generic[T, T](): pass
    class Generic[T, T]: pass
    type Alias[T, T] = T
    [(x := 1) for x in ()]
    nonlocal missing
"#,
);

testcase!(
    bug = "Ruff match checks skip a pruned match statement",
    test_ruff_pruned_patterns,
    r#"
if False:
    match 0:  # E: This code is unreachable
        case [x, x]: pass
    match 0:
        case [x] | [y]: pass
    match 0:
        case x: pass
        case 1: pass
    match {}:
        case {"a": x, "a": y}: pass
    match 0:
        case Point(x=a, x=b): pass
"#,
);

testcase!(
    bug = "Ruff import checks skip statically pruned statements",
    test_ruff_pruned_imports,
    r#"
def f():
    if False:
        from os import *  # E: This code is unreachable
if False:
    from __future__ import annotations  # E: This code is unreachable
"#,
);

testcase!(
    bug = "Ruff skips later branches after a statically chosen branch",
    test_ruff_pruned_later_branches,
    r#"
if True:
    pass
elif unknown(x=1, x=2):
    def f(x, x): pass  # E: This code is unreachable
else:
    *rest = ()  # E: This code is unreachable
"#,
);

testcase!(
    bug = "Ruff skips inactive platform suites and ternary operands",
    test_ruff_pruned_platform,
    TestEnv::new_with_platform(PythonPlatform::linux()),
    r#"
import sys
if sys.platform == "win32":
    def f(x, x): pass
x = 0 if sys.platform == "linux" else unknown(x=1, x=2)
y = (lambda x, x: x) if sys.platform == "win32" else 0
"#,
);

testcase!(
    bug = "Ruff skips inactive version and TYPE_CHECKING suites",
    test_ruff_pruned_configuration,
    r#"
import sys
from typing import TYPE_CHECKING
if sys.version_info < (3, 0):
    def f(x, x): pass
if not TYPE_CHECKING:
    *rest = ()
"#,
);

testcase!(
    bug = "Ruff skips lazy imports in statically pruned suites",
    test_ruff_pruned_lazy_imports,
    TestEnv::new_with_version(PythonVersion::new(3, 15, 0)),
    r#"
if False:
    lazy from os import *  # E: This code is unreachable
    lazy from __future__ import annotations
    def f():
        lazy import json
        lazy from os import *
    class C:
        lazy import json
    try:
        lazy import json
    except ImportError:
        lazy import os
    else:
        lazy import sys
    finally:
        lazy import re
"#,
);

// Target-version syntax errors already cover these statements, even when pruned.
testcase!(
    test_ruff_pruned_lazy_imports_before_py315,
    TestEnv::new_with_version(PythonVersion::new(3, 14, 0)),
    r#"
if False:
    lazy from os import *  # E: Cannot use `lazy` import statement on Python 3.14 # E: This code is unreachable
    lazy from __future__ import annotations  # E: Cannot use `lazy` import statement on Python 3.14
    def f():
        lazy from os import *  # E: Cannot use `lazy` import statement on Python 3.14
"#,
);

// A loop header and its else suite are not inside that loop's body.
testcase!(
    test_ruff_loop_scope_boundaries,
    r#"
for x in ():
    break
else:
    break  # E: `break` outside loop
for x in ():
    for y in ():
        continue
    else:
        break
while False:
    continue  # E: This code is unreachable
"#,
);

testcase!(
    test_ruff_nested_function_resets_loop_scope,
    r#"
for x in ():
    def f():
        break  # E: `break` outside loop
    class C:
        continue  # E: `continue` outside loop
"#,
);

// Disabled Ruff categories must stay disabled; their native owners are unchanged.
testcase!(
    test_ruff_disabled_categories_stay_disabled,
    r#"
if False:
    __debug__ = False  # E: This code is unreachable
    x, *y, *z = ()
    [x for x in (items := ())]
    match ():
        case [*x, *y]: pass
    def f[T = int, U](): pass
"#,
);

// The decorator suppresses type checking, not compilation of the function body.
testcase!(
    bug = "Ruff body checks depend on no_type_check",
    test_ruff_unchecked_function_body,
    r#"
from typing import no_type_check
@no_type_check
def f():
    break
    *rest = ()
"#,
);

// Parse recovery drops a definition that lost its name, so nothing in its body
// reaches these checks.
testcase!(
    test_ruff_recovered_nameless_function,
    r#"
def keywords(**kwargs): pass
def (x, x):  # E: Parse error: Expected an identifier  # E: Duplicate parameter "x"
    break
    *rest = ()
def (p=keywords(k=1, k=2)): pass  # E: Parse error: Expected an identifier
"#,
);

testcase!(
    test_ruff_recovered_nameless_class,
    r#"
def keywords(**kwargs): pass
class (metaclass=int, metaclass=str):  # E: Parse error: Expected an identifier  # E: Duplicate keyword argument `metaclass`
    break
    *rest = ()
class (metaclass=keywords(k=1, k=2)): pass  # E: Parse error: Expected an identifier
"#,
);

// Recovery rewrites an annotated assignment that has a value into an assignment,
// and only that recovered form carries the starred-target diagnostic.
testcase!(
    test_ruff_recovered_starred_annotated_assignment,
    r#"
*rest: int = ()  # E: Parse error: Invalid annotated assignment target  # E: starred assignment target must be in a list or tuple
*other: int  # E: Parse error: Invalid annotated assignment target
"#,
);

// Every Ruff diagnostic that Pyrefly enables unconditionally.
testcase!(
    test_ruff_supported_allowlist,
    r#"
class Point:
    x: int
break  # E: `break` outside loop
continue  # E: `continue` outside loop
*rest = ()  # E: starred assignment target must be in a list or tuple
nonlocal missing  # E: nonlocal declaration not allowed at module level
[y := 1 for y in range(2)]  # E: assignment expression cannot rebind comprehension variable
def duplicate_parameter(p, p): pass  # E: Duplicate parameter "p"
duplicate_parameter(p=1, p=2)  # E: Duplicate keyword argument `p`  # E: Multiple values for argument `p`
def duplicate_type_parameter[T, T](): pass  # E: duplicate type parameter
def import_star(): from os import *  # E: `from os import *` only allowed at module level
match 0:  # E: Match on `0` is not exhaustive
    case [a] | [b]: pass  # E: alternative patterns bind different names
match 0:
    case first: pass  # E: name capture `first` makes remaining patterns unreachable
    case 1: pass  # E: Case pattern can never match subject of type `Literal[0]`
match 0:  # E: Match on `0` is not exhaustive
    case [c, c]: pass  # E: multiple assignments to name `c` in pattern
match {}:
    case {"k": d, "k": e}: pass  # E: mapping pattern checks duplicate key
match Point():
    case Point(x=f, x=g): pass  # E: attribute name `x` repeated in class pattern
from __future__ import annotations  # E: __future__ imports must be at the top of the file
"#,
);

// The three lazy-import diagnostics are enabled only from Python 3.15.
testcase!(
    test_ruff_supported_allowlist_lazy_imports,
    TestEnv::new_with_version(PythonVersion::new(3, 15, 0)),
    r#"
def f():
    lazy import json  # E: lazy import not allowed inside functions
lazy from os import *  # E: lazy from ... import * is not allowed
lazy from __future__ import annotations  # E: lazy from __future__ import is not allowed
"#,
);
