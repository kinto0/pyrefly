/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use ruff_text_size::TextSize;

use crate::binding::binding::Binding;
use crate::binding::binding::Key;
use crate::state::require::Require;
use crate::test::util::TestEnv;
use crate::test::util::mk_multi_file_state;
use crate::testcase;

testcase!(
    test_for_trailing_expression_does_not_initialize_local,
    r#"
import time

def f(xs: list[int]) -> int:
    for x in xs:
        y = x
        time.sleep(1)
    return y  # E: `y` may be uninitialized
"#,
);

testcase!(
    test_loop_body_ending_in_never_keeps_local_initialized,
    r#"
from typing import Never

def stop() -> Never: ...
def log() -> None: ...
def c() -> bool: ...

def for_never(xs: list[int]) -> int:
    y = 0
    for x in xs:
        del y
        stop()
    return y

def while_never() -> int:
    y = 0
    while c():
        del y
        stop()
    return y

def for_else_never(xs: list[int]) -> int:
    y = 0
    for x in xs:
        del y
        stop()
    else:
        pass
    return y

def for_returns(xs: list[int]) -> int:
    y = 0
    for x in xs:
        del y
        log()
    return y  # E: `y` may be uninitialized

def continue_path(xs: list[int]) -> int:
    y = 0
    for x in xs:
        del y
        if c():
            continue
        stop()
    return y  # E: `y` may be uninitialized

def break_path(xs: list[int]) -> int:
    y = 0
    for x in xs:
        del y
        if c():
            break
        stop()
    return y  # E: `y` may be uninitialized
"#,
);

testcase!(
    test_loop_with_generic_pin,
    r#"
from typing import assert_type, Sequence

def condition() -> bool: ...

def f[T](x: T, y: list[T]) -> T: ...
x = 5
y: list[str] = []
while condition():
    x = f(x, y)  # E: Argument `list[str]` is not assignable to parameter `y` with type `list[int | str]` in function `f`
assert_type(x, int | str)

def g[T](x: T, y: Sequence[T]) -> T: ...
z = 5
w: list[str] = []
while condition():
    z = g(z, w)
assert_type(z, int | str)
"#,
);

// Regression test for https://github.com/pyrefly-org/pyrefly/issues/683
testcase!(
    test_loop_with_sized_in_inner_iteration,
    r#"
def f(xs: list[list]):
    for x in xs:
        for i in range(len(x)):
            x[i] = 1
"#,
);

// Regression test for https://github.com/pyrefly-org/pyrefly/issues/812
testcase!(
    test_loop_with_set_and_len,
    r#"
def f(my_set: set[int]):
    while True:
        start_size = len(my_set)
        my_set.update([])
        if len(my_set) == start_size:
            return
"#,
);

// Regression test: at one point, excessive loop recursion caused the reveal type to be `Unknown`
testcase!(
    test_loop_with_dict_get,
    r#"
from typing import assert_type
def f(keys: list[str]):
    counters: dict[str, int] = {}
    for k in keys:
        counters[k] = assert_type(counters.get(k, 0), int)
"#,
);

testcase!(
    test_while_simple,
    r#"
from typing import assert_type, Literal
def f(condition) -> None:
    x = None
    while condition():
        assert_type(x, Literal["hello world"] | None)
        x = "hello world"
        assert_type(x, Literal["hello world"])
    assert_type(x, Literal["hello world"] | None)
    "#,
);

// Regression test for https://github.com/pyrefly-org/pyrefly/issues/1701
testcase!(
    test_while_condition_is_in_loop,
    r#"
def main():
    q = 1
    while q:
        q -= 1
    "#,
);

testcase!(
    test_while_creates_recursive_type,
    r#"
from typing import assert_type, Any, Literal
def f(condition) -> None:
    x = 1
    while condition():  # E: Fixpoint iteration did not converge. Inferred type `Literal[1] | list[int | list[int | list[int | list[int]]]]`. Adding annotations may help
        x = [x]
    "#,
);

testcase!(
    test_while_noop,
    r#"
from typing import assert_type, Literal
def f(condition) -> None:
    x = 1
    while condition():
        pass
    assert_type(x, Literal[1])
    "#,
);

testcase!(
    test_while_fancy_noop,
    r#"
from typing import assert_type, Any, Literal
def f(condition) -> None:
    x = 1
    while condition():
        x = x
    assert_type(x, Literal[1])
    "#,
);

testcase!(
    test_while_if,
    r#"
from typing import assert_type, Any, Literal
def f(condition1, condition2) -> None:
    x = None
    while condition1():
        if condition2():
            x = "hello"
    assert_type(x, Literal['hello'] | None)
    "#,
);

testcase!(
    test_while_two_vars,
    r#"
from typing import assert_type, Any, Literal
def f(cond1, cond2, cond3) -> None:
    x = 1
    y = ""
    while cond1():
        if cond2():
            x = y
        if cond3():
            y = x
    assert_type(x, Literal["", 1])
    assert_type(y, Literal["", 1])
    "#,
);

testcase!(
    test_while_else,
    r#"
from typing import assert_type, Literal
def f(condition) -> None:
    x = None
    while condition():
        x = 1
    else:
        x = ""
    assert_type(x, Literal[""])
    "#,
);

testcase!(
    test_while_break_else,
    r#"
from typing import assert_type, Any, Literal
def f(cond1, cond2) -> None:
    x = None
    while cond1():
        if cond2():
            x = "value"
            break
        else:
            x = "overwritten"
    else:
        assert_type(x, Literal["overwritten"] | None)
        x = "default"
    assert_type(x, Literal["default", "value"])
    "#,
);

testcase!(
    test_while_else_while,
    r#"
while False:
    x = 0  # E: This code is unreachable
else:
    while False:
        x = 1  # E: This code is unreachable
    "#,
);

testcase!(
    test_while_infinite_implicit_return,
    r#"
def f1(b) -> int:
    while True:
        if b():
            return 1

def f2(b) -> int:  # E: Function declared to return `int` but is missing an explicit `return`
    while True:
        if b():
            break
    "#,
);

testcase!(
    test_while_reassignment_with_annotation,
    r#"
from typing import assert_type, Literal
def f(cond):
    x: int = 0
    while cond():
        x: int = 1
    assert_type(x, int)
    "#,
);

testcase!(
    test_for_simple,
    r#"
from typing import assert_type
def f(x: list[int]) -> None:
    for i in x:
        assert_type(i, int)
    assert_type(i, int)
    "#,
);

testcase!(
    test_for_tuple,
    r#"
from typing import assert_type
def f(x: tuple[int, str]) -> None:
    for i in x:
        assert_type(i, int | str)
    "#,
);

testcase!(
    test_for_literal_string,
    r#"
from typing import assert_type, LiteralString
for i in "abcd":
    assert_type(i, LiteralString)
    "#,
);

testcase!(
    test_for_any,
    r#"
from typing import Any, assert_type
def f(x: Any):
    for i in x:
        assert_type(i, Any)
    "#,
);

testcase!(
    test_for_reassign,
    r#"
from typing import assert_type
def f(x: list[int]):
    y = None
    for i in x:
        y = i
    assert_type(y, int | None)
    "#,
);

testcase!(
    test_for_else_reassign,
    r#"
from typing import assert_type, Literal
def f(x: list[int]):
    y = None
    for i in x:
        y = i
    else:
        y = 'done'
    assert_type(y, Literal['done'])
    "#,
);

testcase!(
    test_for_multiple_targets,
    r#"
from typing import assert_type
def f(x: list[tuple[int, str]]) -> None:
    for (i, j) in x:
        assert_type(i, int)
        assert_type(j, str)
    "#,
);

testcase!(
    test_for_scope,
    r#"
from typing import assert_type
def f(x: list[int]) -> None:
    for i in x:
        pass
    assert_type(i, int)
    "#,
);

testcase!(
    test_for_target_annot_compatible,
    r#"
def f(x: list[int]) -> None:
    i: int = 0
    for i in x:
        pass
    "#,
);

testcase!(
    test_for_target_annot_incompatible,
    r#"
def f(x: list[int]) -> None:
    i: str = ""
    for i in x: # E: Cannot use variable `i` with type `str` to iterate over elements of type `int`
        pass
    "#,
);

testcase!(
    test_for_implicit_return,
    r#"
def test1(match: float) -> float:
    for i in range(10):
        if i == match:
            return 3.14
    else:
        msg = "No value found"
        raise ValueError(msg)

def test2(match: float) -> float:  # E: Function declared to return `float` but is missing an explicit `return`
    for i in range(10):
        if i == match:
            break
    else:
        msg = "No value found"
        raise ValueError(msg)
    "#,
);

testcase!(
    test_for_else_return_in_body_else_reachable,
    r#"
def foo(x: list[int]) -> int:
    for _ in x:
        return 1
    else:
        return 2  # No error - reachable when x is empty
"#,
);

testcase!(
    test_for_definitely_runs_return_else_unreachable,
    r#"
def foo() -> int:
    for _ in range(3):
        return 1
    else:
        return 2  # E: This code is unreachable
"#,
);

// Only the first of these provably iterates. `range` is a parameter in the second, and
// `[*xs]` unpacks to nothing when `xs` is empty, so neither may be called dead.
testcase!(
    test_for_definitely_runs_only_when_provably_nonempty,
    r#"
from collections.abc import Callable

def literal_range() -> None:
    for _ in range(3):
        raise RuntimeError
    print("after literal range")  # E: This code is unreachable

def shadowed_range(range: Callable[[int], list[int]]) -> None:
    for _ in range(3):
        raise RuntimeError
    print("after shadowed range")

def starred_iterable(xs: list[int]) -> None:
    for _ in [*xs]:
        raise RuntimeError
    print("after starred iterable")
"#,
);

// The same guess drives definite assignment, so over-trusting it also lets an unbound name
// through.
testcase!(
    test_possibly_unbound_after_loop_over_starred_iterable,
    r#"
def starred(xs: list[int]) -> int:
    for _ in [*xs]:
        y = 1
    return y  # E: `y` may be uninitialized

def literal() -> int:
    for _ in [1, 2, 3]:
        z = 1
    return z
"#,
);

// https://github.com/pyrefly-org/pyrefly/issues/5566
testcase!(
    test_possibly_unbound_after_loop_with_conditional_break,
    r#"
def f(xs: list[int]) -> int:
    for x in xs:
        y = x
        if y == 0:
            break
    return y  # E: `y` may be uninitialized

def g(xs: list[int]) -> int:
    for x in [1, 2, 3]:
        y = x
        if y == 0:
            break
    return y
"#,
);

testcase!(
    test_for_with_reassign,
    r#"
from typing import assert_type, Literal
for i in range((y := 10)):
    assert_type(i, int)
    assert_type(y, Literal[10] | str)
    i = str()  # This doesn't actually flow back into the next iteration
    y = str()  # But this does
"#,
);

fn loop_export_env() -> TestEnv {
    TestEnv::one(
        "imported",
        r#"
exported = None

for _ in []:
    ignored = 1
"#,
    )
}

testcase!(
    test_loop_export,
    loop_export_env(),
    r#"
import imported
from typing import assert_type

assert_type(imported.exported, None)
"#,
);

testcase!(
    test_loop_increment,
    r#"
from typing import assert_type, Literal

def f(cond: bool):
    n = 1
    while cond:
        n += 1
    assert_type(n, int)
"#,
);

testcase!(
    test_loop_test_and_increment,
    r#"
from typing import assert_type, Literal

def f(cond: bool):
    n = 1
    while n < 10:
        n += 1
    assert_type(n, int)
"#,
);

testcase!(
    test_nested_loop_increment,
    r#"
from typing import assert_type, Literal
def f_toplevel(cond: bool):
    n = "n"
    if cond:
        n = 1
    else:
        n = 1.5
    while cond:
        n += 1
    assert_type(n, float | int)
while True:
    # Make sure we treat a function nested in a loop the same
    # way (i.e. that the loop in a parent scope doesn't affect
    # flow merging in function scope).
    def f_in_loop(cond: bool):
        n = "n"
        if cond:
            n = 1
        else:
            n = 1.5
        while cond:
            n += 1
        assert_type(n, float | int)
"#,
);

testcase!(
    test_loop_test_and_increment_return,
    r#"
from typing import assert_type, Literal

def f(cond: bool):
    n = 1
    while cond:
        n += 1
    return n

assert_type(f(True), int)
"#,
);

testcase!(
    test_nested_loops_simple,
    r#"
def f(cond1: bool, cond2: bool):
    n = 0
    while cond1:
        while cond2:
            n += 1
"#,
);

testcase!(
    test_nested_loops_return,
    r#"
from typing import assert_type, Literal

def f(cond1: bool, cond2: bool):
    n = 0
    while cond1:
        while cond2:
            n += 1
    return n

assert_type(f(True, True), int)
"#,
);

testcase!(
    test_augassign_in_loop_simple,
    r#"
def f(args, cond):
    n = 0
    for arg in args:
        if cond:
            n += 1
"#,
);

testcase!(
    test_augassign_in_loop_return,
    r#"
from typing import assert_type, Literal

def f(args, cond):
    n = 0
    for arg in args:
        if cond:
            n += 1
    return n

assert_type(f([1, 2, 3], True), int)
"#,
);

testcase!(
    test_loops_and_ifs_galore,
    r#"
from typing import assert_type, Literal

def f(cond1: bool, cond2: bool, cond3: bool, cond4: bool):
    i = 0
    while cond1:
        if cond2:
            if cond3:
                pass
            if cond4:
                i += 1
    return i

assert_type(f(True, True, True, True), int)
"#,
);

testcase!(
    test_loop_defaulting,
    r#"
# From https://github.com/pyrefly-org/pyrefly/issues/104
from typing import assert_type
class Foo:
    pass

def rebase(parent: Foo | int) -> Foo: ...

def test(b: bool, x: Foo) -> None:
    while b:
        x = rebase(x)
    assert_type(x, Foo)
"#,
);

testcase!(
    test_loop_enumerate,
    r#"
# From https://github.com/pyrefly-org/pyrefly/issues/267
def foo() -> list[int]:
    results: list[int] = [1, 2, 3]
    for i, x in enumerate(results):
        results[i] = x * 10
    return results
"#,
);

testcase!(
    test_loop_nested_binding,
    r#"
# This used to fail, thinking the type was Never
def f():
    class X:
        pass

    while True:
        z = "" if True else ""
        break
    else:
        exit(1)  # E: This code is unreachable

    x: X
"#,
);

testcase!(
    test_assign_result_of_call_back_to_argument,
    r#"
class Cursor:
    def finished(self) -> bool:
        ...

class Query:
    def send(self, cursor: Cursor | None) -> Cursor:
        ...

def test(q: Query) -> None:
    cursor = None
    while not cursor or not cursor.finished():
        cursor = q.send(cursor)
"#,
);

testcase!(
    test_reveal_type_in_loop,
    r#"
# This used to get confused by what reveal_type is
from typing import *
x = 1
while True:
    reveal_type(x) # E: revealed type: Literal[1]
    break
else:
    exit(1)  # E: This code is unreachable
"#,
);

// Test for https://github.com/pyrefly-org/pyrefly/issues/726
testcase!(
    test_reassign_literal_str_to_str_in_loop,
    r#"
import os

path = '/'
for x in ['home', 'other']:
    path = os.path.join(path, x)
    "#,
);

// Test for https://github.com/pyrefly-org/pyrefly/issues/747
testcase!(
    test_benign_reassign_and_narrow_in_loop,
    r#"
from typing import assert_type

def test(x: int | None, i: int):
    for _ in []:
        x = x or i
        assert_type(x, int)
"#,
);

testcase!(
    test_expand_loop_recursive_and_match_generic,
    r#"
from typing import assert_type
def f[T](x: list[T]) -> T: ...
def condition() -> bool: ...

good = [1]
while condition():
    good = [f(good)]
assert_type(good, list[int])

bad = [1]
while condition():
    if condition():
        bad = [f(bad)]  # E: Argument `list[int] | list[str]` is not assignable to parameter `x` with type `list[int]` in function `f`
    else:
        bad = [""]
"#,
);

// Test for https://github.com/pyrefly-org/pyrefly/issues/1505
testcase!(
    test_dict_get_self_assignment,
    r#"
d: dict[str, str] = {}
a: str | None = None
for i in range(10):
    a = d.get('x', a)
    "#,
);

// Test for https://github.com/pyrefly-org/pyrefly/issues/1453
testcase!(
    test_against_regression_on_1453,
    r#"
from math import gcd
from typing import assert_type
def remove_common(x: int, g: int) -> int:
    while g > 1:
        assert_type(g, int)
        assert_type(x, int)
        x //= g
        g = gcd(g, x)
        assert_type(g, int)
    return x
    "#,
);

// Regression test for https://github.com/pyrefly-org/pyrefly/issues/1565
testcase!(
    test_nested_while_int_assignment,
    r#"
def decode(s: str):
    i = 0
    while i < len(s):
        j = i
        while (
            s[j] != ""
        ):
            j += 1
        i = j + 1
    "#,
);

testcase!(
    test_break_continue_outside_of_loop,
    r#"
def test():
    break # E: `break` outside loop
    continue # E: `continue` outside loop
    "#,
);

testcase!(
    test_for_range_nonzero_literal_defines_variable,
    r#"
from typing import assert_type, Literal
def foo():
    for _ in range(3):
        x = "a"
    assert_type(x, Literal["a"])
    "#,
);

testcase!(
    test_for_range_one_defines_variable,
    r#"
from typing import assert_type, Literal
def foo():
    for _ in range(1):
        x = "a"
    assert_type(x, Literal["a"])
    "#,
);

testcase!(
    test_for_nonempty_list_defines_variable,
    r#"
from typing import assert_type, Literal
def foo():
    for _ in [1, 2, 3]:
        x = "a"
    assert_type(x, Literal["a"])
    "#,
);

testcase!(
    test_for_nonempty_tuple_defines_variable,
    r#"
from typing import assert_type, Literal
def foo():
    for _ in (1, 2, 3):
        x = "a"
    assert_type(x, Literal["a"])
    "#,
);

testcase!(
    test_for_nonempty_set_defines_variable,
    r#"
from typing import assert_type, Literal
def foo():
    for _ in {1, 2, 3}:
        x = "a"
    assert_type(x, Literal["a"])
    "#,
);

// These should still produce errors because the loop may not execute
testcase!(
    test_for_range_zero_may_not_define_variable,
    r#"
from typing import assert_type, Literal
def foo():
    for _ in range(0):
        x = "a"
    assert_type(x, Literal["a"])  # E: `x` may be uninitialized
    "#,
);

testcase!(
    test_for_empty_list_may_not_define_variable,
    r#"
from typing import assert_type, Literal
def foo():
    for _ in []:
        x = "a"
    assert_type(x, Literal["a"])  # E: `x` may be uninitialized
    "#,
);

testcase!(
    test_for_dynamic_range_may_not_define_variable,
    r#"
from typing import assert_type, Literal
def foo(n: int):
    for _ in range(n):
        x = "a"
    assert_type(x, Literal["a"])  # E: `x` may be uninitialized
    "#,
);

testcase!(
    test_for_dynamic_list_may_not_define_variable,
    r#"
from typing import assert_type, Literal
def foo(xs: list[int]):
    for _ in xs:
        x = "a"
    assert_type(x, Literal["a"])  # E: `x` may be uninitialized
    "#,
);

testcase!(
    test_for_nonempty_with_break_may_not_define_variable,
    r#"
from typing import assert_type, Literal
def foo(cond: bool):
    for _ in range(3):
        if cond:
            break
        x = "a"
    assert_type(x, Literal["a"])  # E: `x` may be uninitialized
    "#,
);

testcase!(
    test_while_true_with_break_may_not_define_variable,
    r#"
from typing import assert_type, Literal
def foo(cond: bool):
    while True:
        if cond:
            break
        x = "a"
    assert_type(x, Literal["a"])  # E: `x` is uninitialized
    "#,
);

testcase!(
    test_for_nonempty_narrow_unbound_variable,
    r#"
from typing import assert_type
def foo(cond: bool):
    for _ in range(3):
        if cond:
            if x is not None:  # E: `x` is uninitialized
                pass
    print(x)  # E: `x` may be uninitialized
    x: int | None = None
    assert_type(x, int | None)
    "#,
);

// Regression test for https://github.com/pyrefly-org/pyrefly/issues/714
testcase!(
    test_loop_variable_type_with_cross_branch_reassignment,
    r#"
lineStart: int | None = None
lineno: int = 0

def needsInt(i: int) -> None:
    ...

for part in ['a', 'b', 'c', 'd']:
    if part == 'a':
        ...
    elif part == 'b':
        lineno = lineStart if lineStart is not None else 0
    elif part == 'c':
        needsInt(lineno)
    elif part == 'd':
        lineStart = lineno
"#,
);

// https://github.com/pyrefly-org/pyrefly/issues/1561
testcase!(
    test_divmod_loop_inference,
    r#"
def process(value: int | float):
    for i in range(2):
        (v, value) = divmod(value, 7)
"#,
);

testcase!(
    test_possibly_unresolved_after_loop,
    r#"
items: list[int] = []
for item in items:
    last = item
last  # E: `last` may be uninitialized
"#,
);

testcase!(
    test_unreachable_after_breakless_while_true,
    r#"
def retry(flag: bool) -> None:
    while True:
        if flag:
            return
    raise RuntimeError("unreachable")  # E: This code is unreachable

def spin() -> None:
    while True:
        pass
    raise RuntimeError("unreachable")  # E: This code is unreachable
"#,
);

testcase!(
    test_while_environment_dependent_fallthrough,
    r#"
import sys

def configured_true() -> int:
    while sys.version_info >= (3, 0):
        pass
    return 1

def configured_false() -> int:
    while sys.version_info < (3, 0):
        pass
    return 1
"#,
);

testcase!(
    test_while_true_raise_can_be_suppressed,
    r#"
from contextlib import suppress

def f() -> int:
    with suppress(ValueError):
        while True:
            raise ValueError()
    return 1
"#,
);

// The loop-head phis of nested loops must not forward to each other.
testcase!(
    test_nested_loops_assigning_in_branch_terminate,
    r#"
def foo(bar: list[int]) -> int:
    for x in bar:
        for y in (x,):
            if y:
                z = y
        return z  # E: `z` may be uninitialized
    return 0
"#,
);

testcase!(
    test_walrus_in_and_in_loop_is_assigned_in_body,
    r#"
from typing import assert_type

class Foo:
    bar: str

class Baz:
    meta: Foo | None

def f(xs: list[Baz], k: int) -> str | None:
    for c in xs:
        if k == 1 and (m := c.meta) is not None:
            assert_type(m.bar, str)
            return m.bar
    return None
"#,
);

/// The loop-head phis a module's bindings have, as `name: binding kind`, in source order.
fn loop_head_phis(code: &str) -> Vec<String> {
    let (handles, state) = mk_multi_file_state(&[("main", code)], Require::Exports, true);
    let answers = state
        .transaction()
        .get_answers(handles.get("main").unwrap())
        .unwrap();
    let bindings = answers.bindings();
    let mut phis: Vec<(TextSize, String)> = bindings
        .keys::<Key>()
        .filter_map(|idx| match (bindings.idx_to_key(idx), bindings.get(idx)) {
            (Key::Phi(phi), binding) => {
                let kind = match binding {
                    Binding::LoopPhi(..) => "loop phi",
                    Binding::Forward(..) => "forward",
                    Binding::Phi(..) => "phi",
                    _ => "other",
                };
                Some((
                    phi.1.start(),
                    format!(
                        "{}@{}: {kind}",
                        phi.0,
                        bindings.module().display_pos(phi.1.start())
                    ),
                ))
            }
            _ => None,
        })
        .collect();
    phis.sort();
    phis.into_iter().map(|(_, phi)| phi).collect()
}

#[test]
fn test_loop_head_phis_only_for_names_the_loop_uses() {
    // `unused` is neither read nor changed in the loop, so it gets no phi; `read` is read but not
    // changed, so its phi forwards to its value before the loop; `changed` gets a loop phi.
    let phis = loop_head_phis(
        r#"
def f(xs: list[int]) -> None:
    unused = 0
    read = 0
    changed = 0
    for x in xs:
        changed = read + x
"#,
    );
    assert_eq!(phis, vec!["changed@6:5: loop phi", "read@6:5: forward"]);
}

#[test]
fn test_loop_mentions_cover_nested_scopes() {
    // A name read only inside a function, a lambda, a comprehension or a nested loop in the loop's
    // body is still one the loop mentions, so it gets its phi key when the loop starts.
    let phis = loop_head_phis(
        r#"
def f(xs: list[int]) -> None:
    in_def = 0
    in_lambda = 0
    in_comprehension = 0
    in_nested_loop = 0
    for x in xs:
        def g() -> int:
            return in_def
        h = lambda: in_lambda
        ys = [in_comprehension for _ in xs]
        for y in xs:
            print(in_nested_loop)
"#,
    );
    assert_eq!(
        phis,
        vec![
            "in_comprehension@7:5: forward",
            "in_def@7:5: forward",
            "in_lambda@7:5: forward",
            "in_nested_loop@7:5: forward",
            "xs@7:5: forward",
            "in_nested_loop@12:9: forward",
        ]
    );
}

// A `break` leaves a name the loop does not mention with its value entering the loop, and a narrow
// made before the loop still holds after it.
testcase!(
    test_break_keeps_names_the_loop_does_not_mention,
    r#"
from typing import assert_type

def f(xs: list[int], c: bool, maybe: int | None) -> None:
    plain = len(xs)
    if maybe is not None:
        for x in xs:
            if c:
                break
        assert_type(plain, int)
        assert_type(maybe, int)
"#,
);

// A `return` or `raise` that leaves a loop inside a `try` statement runs the `finally` body after
// the loop, with the values of names the loop does not mention.
testcase!(
    test_finally_after_leaving_loop_keeps_names_the_loop_does_not_mention,
    r#"
from typing import assert_type

def f(xs: list[int], c: bool) -> int:
    plain = len(xs)
    try:
        for x in xs:
            if c:
                return x
            if x:
                raise ValueError()
    finally:
        assert_type(plain, int)
    return 0
"#,
);
