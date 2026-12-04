/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use itertools::Itertools;
use lsp_types::ActiveParameter;
use lsp_types::Documentation;
use lsp_types::ParameterInformationLabel;
use lsp_types::SignatureHelp;
use lsp_types::SignatureInformation;
use pretty_assertions::assert_eq;
use pyrefly_build::handle::Handle;
use ruff_text_size::TextSize;

use crate::state::require::Require;
use crate::state::state::State;
use crate::test::util::extract_cursors_for_test;
use crate::test::util::get_batched_lsp_operations_report_allow_error;
use crate::test::util::mk_multi_file_state;

fn get_test_report(state: &State, handle: &Handle, position: TextSize) -> String {
    if let Some(SignatureHelp {
        signatures,
        active_signature,
        active_parameter: _,
    }) = state.transaction().get_signature_help_at(handle, position)
    {
        let active_signature_result = if let Some(active) = active_signature {
            format!(" active={active}")
        } else {
            "".to_owned()
        };
        let signatures_result = signatures
            .into_iter()
            .map(
                |SignatureInformation {
                     label,
                     documentation: _,
                     parameters,
                     active_parameter,
                 }| {
                    format!(
                        "- {}{}{}",
                        label,
                        if let Some(params) = parameters {
                            format!(
                                ", parameters=[{}]",
                                params
                                    .into_iter()
                                    .map(|p| match p.label {
                                        ParameterInformationLabel::String(s) => s,
                                        _ => unreachable!(),
                                    })
                                    .join(", ")
                            )
                        } else {
                            "".to_owned()
                        },
                        if let Some(active) = active_parameter {
                            let active = match active {
                                ActiveParameter::Int(i) => i.to_string(),
                                ActiveParameter::Null => "null".to_owned(),
                            };
                            format!(", active parameter = {active}")
                        } else {
                            "".to_owned()
                        }
                    )
                },
            )
            .join("\n");
        format!("Signature Help Result:{active_signature_result}\n{signatures_result}")
    } else {
        "Signature Help: None".to_owned()
    }
}

#[test]
fn simple_function_test() {
    let code = r#"
def f(a: str, b: int, c: bool) -> None: ...

f()
# ^
f("", )
#    ^
f("",3, )
#      ^
f("",3,True)
#      ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
4 | f()
      ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 0

6 | f("", )
         ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 1

8 | f("",3, )
           ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 2

10 | f("",3,True)
            ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 2
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn nested_commas_do_not_affect_active_parameter_test() {
    let code = r#"
def foo(a: str, b: int, c: bool) -> None: ...
def max(x: str, y: str) -> str: ...

foo(max("a", "b"), )
#                  ^
foo(("a", "b"), )
#              ^
foo("a,b", )
#         ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, false);
    let handle = handles.get("main").unwrap();

    for position in extract_cursors_for_test(code) {
        let signature = state
            .transaction()
            .get_signature_help_at(handle, position)
            .expect("signature help available");
        assert_eq!(signature.active_parameter, Some(ActiveParameter::Int(1)));
        assert_eq!(
            signature.signatures[0].active_parameter,
            Some(ActiveParameter::Int(1))
        );
    }
}

#[test]
fn argument_separator_gaps_test() {
    for line_ending in ["\n", "\r\n", "\r"] {
        for (name, call, expected) in [
            ("lambda parameters", "foo(lambda x, y: x, |)", 1),
            ("keyword lambda parameters", "foo(a=lambda x, y: x, |)", 1),
            ("same-quote f-string", r#"foo(f"{")"}", |)"#, 1),
            ("unterminated string", "foo(\"unfinished\n    , |)", 1),
            (
                "escaped newline in string",
                "foo(\"continued\\\n    , value\", |)",
                1,
            ),
            (
                "escaped newline in unterminated string",
                "foo(\"unfinished\\\n    , |)",
                0,
            ),
            (
                "comment before separator",
                "foo(\"a\" # comment, )\n    , |)",
                1,
            ),
            ("cursor inside comment", "foo(\"a\", # co|mment, )\n)", 1),
            (
                "keyword before starred argument",
                "foo(a=\"a,b\", *(\"x\", \"y\"), |)",
                2,
            ),
        ] {
            let code = format!(
                "def foo(a: object, b: object = None, c: object = None) -> None: ...\n{call}\n"
            )
            .replace('\n', line_ending);
            let position = TextSize::try_from(code.find('|').expect("cursor marker present"))
                .expect("test source fits in TextSize");
            let code = code.replace('|', "");
            let (handles, state) = mk_multi_file_state(&[("main", &code)], Require::Exports, false);
            let signature = state
                .transaction()
                .get_signature_help_at(handles.get("main").unwrap(), position)
                .unwrap_or_else(|| panic!("signature help available for {name}, {line_ending:?}"));
            assert_eq!(
                signature.active_parameter,
                Some(ActiveParameter::Int(expected)),
                "{name}, line ending {line_ending:?}"
            );
            assert_eq!(
                signature.signatures[0].active_parameter,
                Some(ActiveParameter::Int(expected)),
                "{name}, line ending {line_ending:?}"
            );
        }
    }
}

#[test]
fn positional_arguments_test() {
    let code = r#"
def f(x: int, y: int, z: int) -> None: ...

f(1,,)
#   ^
f(1,,)
#    ^
f(1,,3)
#   ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
4 | f(1,,)
        ^
Signature Help Result: active=0
- def f(x: int, y: int, z: int) -> None: ..., parameters=[x: int, y: int, z: int], active parameter = 1

6 | f(1,,)
         ^
Signature Help Result: active=0
- def f(x: int, y: int, z: int) -> None: ..., parameters=[x: int, y: int, z: int], active parameter = 2

8 | f(1,,3)
        ^
Signature Help Result: active=0
- def f(x: int, y: int, z: int) -> None: ..., parameters=[x: int, y: int, z: int], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn keyword_arguments_test() {
    let code = r#"
def f(a: str, b: int) -> None: ...

f(a)
# ^
f(a=)
#  ^
f(b=)
#  ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
4 | f(a)
      ^
Signature Help Result: active=0
- def f(a: str, b: int) -> None: ..., parameters=[a: str, b: int], active parameter = 0

6 | f(a=)
       ^
Signature Help Result: active=0
- def f(a: str, b: int) -> None: ..., parameters=[a: str, b: int], active parameter = 0

8 | f(b=)
       ^
Signature Help Result: active=0
- def f(a: str, b: int) -> None: ..., parameters=[a: str, b: int], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn parameter_documentation_test() {
    let code = r#"
def foo(a: int, b: str) -> None:
    """
    Args:
        a: first line
            second line
        b: final
    """
    pass

foo(a=1, b="")
#      ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, true);
    let handle = handles.get("main").unwrap();
    let position = extract_cursors_for_test(code)[0];
    let signature = state
        .transaction()
        .get_signature_help_at(handle, position)
        .expect("signature help available");
    let params = signature.signatures[0]
        .parameters
        .as_ref()
        .expect("parameters available");
    let param_doc = params
        .iter()
        .find(
            |param| matches!(&param.label, ParameterInformationLabel::String(label) if label.starts_with("a")),
        )
        .and_then(|param| param.documentation.as_ref())
        .expect("parameter documentation");
    if let Documentation::MarkupContent(content) = param_doc {
        assert_eq!(content.value, "first line\nsecond line");
    } else {
        panic!("unexpected documentation variant");
    }
}

#[test]
fn simple_incomplete_function_call_test() {
    let code = r#"
def f(a: str) -> None: ...

f(
# ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
4 | f(
      ^
Signature Help Result: active=0
- def f(a: str) -> None: ..., parameters=[a: str], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn signature_help_for_callable_instance() {
    let code = r#"
class Greeter:
    def __call__(self, name: str, times: int = 1) -> str: ...

g = Greeter()
g(
#^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert!(
        report.contains("def __call__(name: str, times: int = 1) -> str: ..."),
        "Expected signature help to show __call__ signature, got: {report}"
    );
    assert!(
        report.contains("parameters=[name: str, times: int = 1]"),
        "Expected signature help parameters, got: {report}"
    );
}

#[test]
fn signature_help_separates_overloaded_callable_instance_signatures() {
    let code = r#"
from typing import Any, overload

class Ufunc:
    @overload
    def __call__(self, x: int) -> int: ...
    @overload
    def __call__(self, x: str, y: str) -> str: ...
    def __call__(self, *args: Any, **kwargs: Any) -> Any: ...

power = Ufunc()
power()
#     ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, false);
    let signature = state
        .transaction()
        .get_signature_help_at(
            handles.get("main").unwrap(),
            extract_cursors_for_test(code)[0],
        )
        .expect("signature help available");

    assert_eq!(signature.signatures.len(), 2);
    assert!(signature.signatures[0].label.contains("x: int"));
    assert!(signature.signatures[1].label.contains("x: str, y: str"));
}

#[test]
fn simple_function_nested_test() {
    let code = r#"
def f(a: str) -> None: ...
def g(b: int) -> None: ...

f()
# ^
f(g())
#   ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
5 | f()
      ^
Signature Help Result: active=0
- def f(a: str) -> None: ..., parameters=[a: str], active parameter = 0

7 | f(g())
        ^
Signature Help Result: active=0
- def g(b: int) -> None: ..., parameters=[b: int], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn simple_method_test() {
    let code = r#"
class Foo:
  def f(self, a: str, b: int, c: bool) -> None: ...

foo = Foo()
foo.f()
#     ^
foo.f("", )
#        ^
foo.f("",3, )
#          ^
foo.f("",3,True)
#          ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
6 | foo.f()
          ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 0

8 | foo.f("", )
             ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 1

10 | foo.f("",3, )
                ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 2

12 | foo.f("",3,True)
                ^
Signature Help Result: active=0
- def f(a: str, b: int, c: bool) -> None: ..., parameters=[a: str, b: int, c: bool], active parameter = 2
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn bound_and_unbound_method_parameters_test() {
    let definitions = r#"
from typing import Self

class Foo:
    def method(self, value: int) -> None: ...
    def empty(self) -> None: ...
    def renamed(receiver, /, value: int) -> None: ...
    def explicit_self(receiver, self: int) -> None: ...
    @classmethod
    def class_method(cls, value: int) -> None: ...
    @staticmethod
    def static_method(self: int) -> None: ...

class Callback:
    def __call__(receiver, value: int) -> None: ...

class GenericFoo[T]:
    def method(self, value: T) -> None: ...

class Constructed:
    def __init__(self, x: int) -> None: ...

def function(self: int) -> None: ...

bound = Foo().method
"#;
    for (call, label, parameters, active_parameter) in [
        (
            "Foo().method(|)",
            "def method(value: int) -> None: ...",
            vec!["value: int"],
            Some(0),
        ),
        (
            "bound(|)",
            "def method(value: int) -> None: ...",
            vec!["value: int"],
            Some(0),
        ),
        (
            "Foo.method(|)",
            "def method(self: Foo, value: int) -> None: ...",
            vec!["self: Foo", "value: int"],
            Some(0),
        ),
        (
            "Foo.method(Foo(), |)",
            "def method(self: Foo, value: int) -> None: ...",
            vec!["self: Foo", "value: int"],
            Some(1),
        ),
        ("Foo().empty(|)", "def empty() -> None: ...", vec![], None),
        (
            "Foo().renamed(|)",
            "def renamed(value: int) -> None: ...",
            vec!["value: int"],
            Some(0),
        ),
        (
            "Foo().explicit_self(|)",
            "def explicit_self(self: int) -> None: ...",
            vec!["self: int"],
            Some(0),
        ),
        (
            "Foo.class_method(|)",
            "def class_method(value: int) -> None: ...",
            vec!["value: int"],
            Some(0),
        ),
        (
            "Foo().class_method(|)",
            "def class_method(value: int) -> None: ...",
            vec!["value: int"],
            Some(0),
        ),
        (
            "Foo.static_method(|)",
            "def static_method(self: int) -> None: ...",
            vec!["self: int"],
            Some(0),
        ),
        (
            "function(|)",
            "def function(self: int) -> None: ...",
            vec!["self: int"],
            Some(0),
        ),
        (
            "Callback()(|)",
            "def __call__(value: int) -> None: ...",
            vec!["value: int"],
            Some(0),
        ),
        (
            "GenericFoo[int]().method(|)",
            "def method(value: int) -> None: ...",
            vec!["value: int"],
            Some(0),
        ),
        (
            "class Factory(Constructed):\n    @classmethod\n    def make(cls) -> None:\n        cls(|)",
            "(x: int) -> Factory",
            vec!["x: int"],
            Some(0),
        ),
        (
            "class Factory(Constructed):\n    @classmethod\n    def make(cls: type[Self]) -> None:\n        cls(|)",
            "(x: int) -> Factory",
            vec!["x: int"],
            Some(0),
        ),
        (
            "def make[T: Constructed](cls: type[T]) -> None:\n    cls(|)",
            "(x: int) -> Constructed",
            vec!["x: int"],
            Some(0),
        ),
        (
            "def make(cls: type[Constructed]) -> None:\n    cls(|)",
            "(x: int) -> Constructed",
            vec!["x: int"],
            Some(0),
        ),
    ] {
        let code = format!("{definitions}\n{call}\n");
        let position = TextSize::try_from(code.find('|').expect("cursor marker present"))
            .expect("test source fits in TextSize");
        let code = code.replace('|', "");
        let (handles, state) = mk_multi_file_state(&[("main", &code)], Require::Exports, false);
        let signature = state
            .transaction()
            .get_signature_help_at(handles.get("main").unwrap(), position)
            .expect("signature help available");
        assert_eq!(signature.signatures.len(), 1, "{call}");
        let signature = &signature.signatures[0];
        assert_eq!(signature.label, label, "{call}");
        assert_eq!(
            signature
                .parameters
                .as_ref()
                .expect("parameters available")
                .iter()
                .map(|param| param.label.clone())
                .collect_vec(),
            parameters
                .into_iter()
                .map(|label| ParameterInformationLabel::String(label.to_owned()))
                .collect_vec(),
            "{call}"
        );
        assert_eq!(
            signature.active_parameter,
            active_parameter.map(ActiveParameter::Int),
            "{call}"
        );
    }
}

#[test]
fn rejected_receiver_overload_parameters_test() {
    let definitions = r#"
from typing import overload

class C[T]:
    @overload
    def method(self: C[int], value: int) -> int: ...
    @overload
    def method(self: C[str], value: str) -> str: ...
    def method(self, value: object) -> object:
        return value

def use(obj: C[bytes]) -> None:
"#;
    for (call, chosen) in [
        ("obj.method(|)", 0),
        ("obj.method(|1)", 0),
        ("obj.method(|'x')", 1),
    ] {
        let code = format!("{definitions}    {call}\n");
        let position = TextSize::try_from(code.find('|').expect("cursor marker present"))
            .expect("test source fits in TextSize");
        let code = code.replace('|', "");
        let (handles, state) = mk_multi_file_state(&[("main", &code)], Require::Exports, false);
        let signature = state
            .transaction()
            .get_signature_help_at(handles.get("main").unwrap(), position)
            .expect("signature help available");
        assert_eq!(signature.active_signature, Some(chosen), "{call}");
        assert_eq!(
            signature
                .signatures
                .iter()
                .map(|sig| sig.label.as_str())
                .collect_vec(),
            vec!["(value: int) -> int", "(value: str) -> str"],
            "{call}"
        );
        for (signature, parameter) in signature
            .signatures
            .iter()
            .zip(["value: int", "value: str"])
        {
            assert_eq!(
                signature
                    .parameters
                    .as_ref()
                    .expect("parameters available")
                    .iter()
                    .map(|parameter| parameter.label.clone())
                    .collect_vec(),
                vec![ParameterInformationLabel::String(parameter.to_owned())],
                "{call}"
            );
            assert_eq!(
                signature.active_parameter,
                Some(ActiveParameter::Int(0)),
                "{call}"
            );
        }
    }
}

#[test]
fn overloaded_function_test() {
    let code = r#"
from typing import overload


@overload
def overloaded_func(a: str) -> bool: ...
@overload
def overloaded_func(a: int, b: bool) -> str: ...
def overloaded_func():
    pass


overloaded_func()
#               ^
overloaded_func(1, )
#                 ^
overloaded_func(1, T)
#                  ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
13 | overloaded_func()
                     ^
Signature Help Result: active=0
- (a: str) -> bool, parameters=[a: str], active parameter = 0
- (a: int, b: bool) -> str, parameters=[a: int, b: bool], active parameter = 0

15 | overloaded_func(1, )
                       ^
Signature Help Result: active=0
- (a: str) -> bool, parameters=[a: str]
- (a: int, b: bool) -> str, parameters=[a: int, b: bool], active parameter = 1

17 | overloaded_func(1, T)
                        ^
Signature Help Result: active=1
- (a: str) -> bool, parameters=[a: str]
- (a: int, b: bool) -> str, parameters=[a: int, b: bool], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn overloaded_method_test() {
    let code = r#"
from typing import overload


class Foo:
    @overload
    def overloaded_meth(self, a: str) -> bool: ...
    @overload
    def overloaded_meth(self, a: int, b: bool) -> str: ...
    def overloaded_meth(self):
        pass


foo = Foo()
foo.overloaded_meth()
#                   ^
foo.overloaded_meth(1, )
#                      ^
foo.overloaded_meth(1, F)
#                      ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
15 | foo.overloaded_meth()
                         ^
Signature Help Result: active=0
- (a: str) -> bool, parameters=[a: str], active parameter = 0
- (a: int, b: bool) -> str, parameters=[a: int, b: bool], active parameter = 0

17 | foo.overloaded_meth(1, )
                            ^
Signature Help Result: active=0
- (a: str) -> bool, parameters=[a: str]
- (a: int, b: bool) -> str, parameters=[a: int, b: bool], active parameter = 1

19 | foo.overloaded_meth(1, F)
                            ^
Signature Help Result: active=1
- (a: str) -> bool, parameters=[a: str]
- (a: int, b: bool) -> str, parameters=[a: int, b: bool], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn receiver_selected_overload_test() {
    let code = r#"
from typing import overload

class C[T]:
    @overload
    def f(self: C[int], x: int) -> int: ...
    @overload
    def f(self: C[str], x: str) -> str: ...
    def f(self, x: int | str) -> int | str:
        return x

def test(ci: C[int]):
    ci.f()
#        ^
    ci.f(1)
#         ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
13 |     ci.f()
              ^
Signature Help Result: active=0
- (x: int) -> int, parameters=[x: int], active parameter = 0

15 |     ci.f(1)
               ^
Signature Help Result: active=0
- (x: int) -> int, parameters=[x: int], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn function_with_default_argument_test() {
    let code = r#"
def f(a: str = "default") -> None: ...

f()
# ^
f("")
#   ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
4 | f()
      ^
Signature Help Result: active=0
- def f(a: str = 'default') -> None: ..., parameters=[a: str = 'default'], active parameter = 0

6 | f("")
        ^
Signature Help Result: active=0
- def f(a: str = 'default') -> None: ..., parameters=[a: str = 'default'], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn parameter_documentation_only_some_params_documented_test() {
    let code = r#"
def foo(a: int, b: str, c: bool) -> None:
    """
    Args:
        a: only a is documented
    """
    pass

foo(a=1, b="", c=True)
#      ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, true);
    let handle = handles.get("main").unwrap();
    let position = extract_cursors_for_test(code)[0];
    let signature = state
        .transaction()
        .get_signature_help_at(handle, position)
        .expect("signature help available");
    let params = signature.signatures[0]
        .parameters
        .as_ref()
        .expect("parameters available");

    // Parameter 'a' should have documentation
    let param_a_doc = params
        .iter()
        .find(
            |param| matches!(&param.label, ParameterInformationLabel::String(label) if label.starts_with("a")),
        )
        .and_then(|param| param.documentation.as_ref())
        .expect("parameter a documentation");
    if let Documentation::MarkupContent(content) = param_a_doc {
        assert_eq!(content.value, "only a is documented");
    } else {
        panic!("unexpected documentation variant");
    }

    // Parameter 'b' should not have documentation
    let param_b = params
        .iter()
        .find(
            |param| matches!(&param.label, ParameterInformationLabel::String(label) if label.starts_with("b")),
        )
        .expect("parameter b should exist");
    assert!(
        param_b.documentation.is_none(),
        "parameter b should not have documentation"
    );
}

#[test]
fn parameter_documentation_overloaded_function_test() {
    let code = r#"
from typing import overload

@overload
def foo(a: str) -> bool:
    """
    Args:
        a: string argument
    """
    ...

@overload
def foo(a: int, b: bool) -> str:
    """
    Args:
        a: integer argument
        b: boolean argument
    """
    ...

def foo(a, b=None):
    pass

foo(1, True)
#      ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, false);
    let handle = handles.get("main").unwrap();
    let position = extract_cursors_for_test(code)[0];
    let signature = state
        .transaction()
        .get_signature_help_at(handle, position)
        .expect("signature help available");

    // Should have multiple signatures
    assert!(
        signature.signatures.len() >= 2,
        "Expected at least 2 overloaded signatures"
    );

    // Each signature should have valid structure
    // Parameter docs are optional but when present should be valid
    for sig in &signature.signatures {
        if let Some(params) = &sig.parameters {
            for param in params {
                // Documentation is optional but should be valid if present
                if let Some(doc) = &param.documentation {
                    assert!(matches!(doc, Documentation::MarkupContent(_)));
                }
            }
        }
    }
}

#[test]
fn parameter_documentation_method_test() {
    let code = r#"
class Foo:
    def method(self, x: int, y: str) -> None:
        """
        Args:
            x: the x parameter
            y: the y parameter
        """
        pass

foo = Foo()
foo.method(x=1, y="test")
#             ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, true);
    let handle = handles.get("main").unwrap();
    let position = extract_cursors_for_test(code)[0];
    let signature = state
        .transaction()
        .get_signature_help_at(handle, position)
        .expect("signature help available");
    let params = signature.signatures[0]
        .parameters
        .as_ref()
        .expect("parameters available");

    // Should not include 'self' in parameters
    let has_self = params.iter().any(
        |param| matches!(&param.label, ParameterInformationLabel::String(label) if label.contains("self")),
    );
    assert!(
        !has_self,
        "self parameter should not be in the parameters list"
    );

    // Check if parameter x exists (documentation may or may not be present depending on implementation)
    let param_x = params
        .iter()
        .find(
            |param| matches!(&param.label, ParameterInformationLabel::String(label) if label.starts_with("x")),
        )
        .expect("parameter x should exist");

    // If documentation is present, verify it's correct
    if let Some(Documentation::MarkupContent(content)) = &param_x.documentation {
        assert_eq!(content.value, "the x parameter");
    }
}

#[test]
fn parameter_documentation_mixed_style_test() {
    let code = r#"
def foo(a: int, b: str, c: bool) -> None:
    """
    :param a: sphinx style

    Args:
        b: google style
        c: also google style
    """
    pass

foo(a=1, b="", c=True)
#      ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, true);
    let handle = handles.get("main").unwrap();
    let position = extract_cursors_for_test(code)[0];
    let signature = state
        .transaction()
        .get_signature_help_at(handle, position)
        .expect("signature help available");
    let params = signature.signatures[0]
        .parameters
        .as_ref()
        .expect("parameters available");

    // Should have documentation for all three parameters (mixed style should work)
    let param_a_doc = params
        .iter()
        .find(
            |param| matches!(&param.label, ParameterInformationLabel::String(label) if label.starts_with("a")),
        )
        .and_then(|param| param.documentation.as_ref())
        .expect("parameter a documentation");
    if let Documentation::MarkupContent(content) = param_a_doc {
        assert_eq!(content.value, "sphinx style");
    }

    let param_b_doc = params
        .iter()
        .find(
            |param| matches!(&param.label, ParameterInformationLabel::String(label) if label.starts_with("b")),
        )
        .and_then(|param| param.documentation.as_ref())
        .expect("parameter b documentation");
    if let Documentation::MarkupContent(content) = param_b_doc {
        assert_eq!(content.value, "google style");
    }
}

#[test]
fn union_type_alias_in_callable_test() {
    let code = r#"
from typing import TypeAlias, Callable, overload
KylesInt: TypeAlias = int | str
def foo(a: KylesInt) -> None:
    pass
foo()
#   ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        "
# main.py
6 | foo()
        ^
Signature Help Result: active=0
- def foo(a: KylesInt) -> None: ..., parameters=[a: KylesInt], active parameter = 0"
            .trim(),
        report.trim(),
    );
}

#[test]
fn function_docstring_test() {
    let code = r#"
def greet(name: str, age: int) -> None:
    """
    Greet a person with their name and age.

    This function prints a friendly greeting message.

    Args:
        name: The person's name
        age: The person's age
    """
    pass

greet()
#     ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, false);
    let handle = handles.get("main").unwrap();
    let cursors = extract_cursors_for_test(code);

    let signature = state
        .transaction()
        .get_signature_help_at(handle, cursors[0])
        .expect("signature help available");

    assert_eq!(signature.signatures.len(), 1);
    let sig_info = &signature.signatures[0];

    // Check that function-level documentation is present
    assert!(
        sig_info.documentation.is_some(),
        "function-level documentation should be present"
    );

    if let Some(Documentation::MarkupContent(content)) = &sig_info.documentation {
        assert!(
            content.value.contains("Greet a person"),
            "docstring should contain summary text"
        );
        assert!(
            content.value.contains("friendly greeting"),
            "docstring should contain description text"
        );
    } else {
        panic!("unexpected documentation variant");
    }

    // Also verify parameters still have their documentation
    let params = sig_info
        .parameters
        .as_ref()
        .expect("parameters should be present");

    let name_param = params
        .iter()
        .find(|p| matches!(&p.label, ParameterInformationLabel::String(label) if label.starts_with("name")))
        .expect("name parameter should exist");

    if let Some(Documentation::MarkupContent(content)) = &name_param.documentation {
        assert_eq!(content.value, "The person's name");
    }
}

#[test]
fn function_docstring_without_param_docs_test() {
    let code = r#"
def calculate(x: int, y: int) -> int:
    """
    Calculate the sum of two numbers.

    This is a simple addition function.
    """
    return x + y

calculate(1, 2)
#            ^
"#;
    let files = [("main", code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, false);
    let handle = handles.get("main").unwrap();
    let cursors = extract_cursors_for_test(code);

    let signature = state
        .transaction()
        .get_signature_help_at(handle, cursors[0])
        .expect("signature help available");

    assert_eq!(signature.signatures.len(), 1);
    let sig_info = &signature.signatures[0];

    // Function-level documentation should be present
    assert!(
        sig_info.documentation.is_some(),
        "function-level documentation should be present even without param docs"
    );

    if let Some(Documentation::MarkupContent(content)) = &sig_info.documentation {
        assert!(content.value.contains("Calculate the sum"));
        assert!(content.value.contains("simple addition"));
    }

    // Parameters should not have individual documentation
    let params = sig_info
        .parameters
        .as_ref()
        .expect("parameters should be present");

    for param in params {
        assert!(
            param.documentation.is_none(),
            "parameters should not have individual docs when not specified"
        );
    }
}

#[test]
fn function_docstring_for_attribute_call_test() {
    let lib_code = r#"
"""module docstring that should not be returned"""

def func(x: int) -> None:
    """
    function-specific docstring
    """
    pass
"#;

    let main_code = r#"
import lib

lib.func(
#       ^
"#;

    let files = [("lib", lib_code), ("main", main_code)];
    let (handles, state) = mk_multi_file_state(&files, Require::Exports, false);
    let handle = handles.get("main").unwrap();
    let position = extract_cursors_for_test(main_code)[0];

    let signature = state
        .transaction()
        .get_signature_help_at(handle, position)
        .expect("signature help available");
    let sig_info = &signature.signatures[0];

    let Documentation::MarkupContent(content) = sig_info
        .documentation
        .as_ref()
        .expect("function-level documentation present")
    else {
        panic!("unexpected documentation variant");
    };

    assert!(
        content.value.contains("function-specific docstring"),
        "expected function docstring, got {}",
        content.value
    );
    assert!(
        !content.value.contains("module docstring"),
        "module docstring should not be used for attribute call"
    );
}

#[test]
fn typing_cast_shows_all_overloads_test() {
    let code = r#"
from typing import cast

cast()
#    ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    // typing.cast has 3 overloads - all should appear as separate signature entries
    assert_eq!(
        r#"
# main.py
4 | cast()
         ^
Signature Help Result: active=0
- def cast[_T](typ: type[_T], val: Any) -> _T: ...
- def cast(typ: str, val: Any) -> Any: ..., parameters=[typ: str, val: Any], active parameter = 0
- def cast(typ: object, val: Any) -> Any: ..., parameters=[typ: object, val: Any], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn constructor_signature_shows_instance_type() {
    let code = r#"
class Person:
    def __init__(self, name: str, age: int) -> None: ...

Person()
#      ^
Person("Alice", )
#              ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
5 | Person()
           ^
Signature Help Result: active=0
- (name: str, age: int) -> Person, parameters=[name: str, age: int], active parameter = 0

7 | Person("Alice", )
                   ^
Signature Help Result: active=0
- (name: str, age: int) -> Person, parameters=[name: str, age: int], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn namedtuple_constructor_signature_shows_namedtuple_fields() {
    let code = r#"
from typing import NamedTuple

class Test(NamedTuple):
    a: str
    b: int

Test()
#    ^
Test(a="", )
#          ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
8 | Test()
         ^
Signature Help Result: active=0
- (a: str, b: int) -> Test, parameters=[a: str, b: int], active parameter = 0

10 | Test(a="", )
                ^
Signature Help Result: active=0
- (a: str, b: int) -> Test, parameters=[a: str, b: int], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn direct_init_call_shows_none() {
    let code = r#"
class Person:
    def __init__(self, name: str) -> None: ...

p = Person.__new__(Person)
Person.__init__(p, )
#                 ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
6 | Person.__init__(p, )
                      ^
Signature Help Result: active=0
- def __init__(self: Person, name: str) -> None: ..., parameters=[self: Person, name: str], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn generic_constructor_signature() {
    let code = r#"
from typing import Generic, TypeVar

T = TypeVar("T")

class Box(Generic[T]):
    def __init__(self, value: T) -> None: ...

Box[str]()
#        ^
Box[int](42)
#        ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
9 | Box[str]()
             ^
Signature Help Result: active=0
- (value: str) -> Box[str], parameters=[value: str], active parameter = 0

11 | Box[int](42)
              ^
Signature Help Result: active=0
- (value: int) -> Box[int], parameters=[value: int], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn method_call_signature_omits_receiver() {
    let code = r#"
class Foo:
    def method(self, x: int) -> str: ...

foo = Foo()
foo.method()
#          ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
6 | foo.method()
               ^
Signature Help Result: active=0
- def method(x: int) -> str: ..., parameters=[x: int], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

/// When one overload has more params than another, signature help should
/// show all overloads regardless of which one matches the provided args.
/// The active_signature should point to the best match.
#[test]
fn overloaded_function_active_signature_tracks_best_match() {
    let code = r#"
from typing import overload
@overload
def foo(x: int, y: str) -> int: ...
@overload
def foo(x: str) -> str: ...
def foo(*args, **kwargs): ...

foo("")
#   ^
foo(1, )
#      ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
9 | foo("")
        ^
Signature Help Result: active=1
- (x: int, y: str) -> int, parameters=[x: int, y: str], active parameter = 0
- (x: str) -> str, parameters=[x: str], active parameter = 0

11 | foo(1, )
            ^
Signature Help Result: active=1
- (x: int, y: str) -> int, parameters=[x: int, y: str], active parameter = 1
- (x: str) -> str, parameters=[x: str]
"#
        .trim(),
        report.trim(),
    );
}

/// Signature help for overloads with keyword arguments should highlight
/// the correct overload and parameter.
#[test]
fn overloaded_function_keyword_arg_test() {
    let code = r#"
from typing import overload
@overload
def bar(x: int, y: str) -> int: ...
@overload
def bar(x: int, z: bool) -> bool: ...
def bar(*args, **kwargs): ...

bar(1, y=)
#      ^
bar(1, z=)
#      ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
9 | bar(1, y=)
           ^
Signature Help Result: active=0
- (x: int, y: str) -> int, parameters=[x: int, y: str], active parameter = 1
- (x: int, z: bool) -> bool, parameters=[x: int, z: bool]

11 | bar(1, z=)
            ^
Signature Help Result: active=1
- (x: int, y: str) -> int, parameters=[x: int, y: str]
- (x: int, z: bool) -> bool, parameters=[x: int, z: bool], active parameter = 1
"#
        .trim(),
        report.trim(),
    );
}

/// All overloads should be shown even when three or more exist,
/// with the active signature pointing to the resolved overload.
#[test]
fn overloaded_function_three_overloads_test() {
    let code = r#"
from typing import overload
@overload
def baz(x: int) -> int: ...
@overload
def baz(x: str) -> str: ...
@overload
def baz(x: bool) -> bool: ...
def baz(x): ...

baz()
#   ^
baz(1)
#   ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
11 | baz()
         ^
Signature Help Result: active=0
- (x: int) -> int, parameters=[x: int], active parameter = 0
- (x: str) -> str, parameters=[x: str], active parameter = 0
- (x: bool) -> bool, parameters=[x: bool], active parameter = 0

13 | baz(1)
         ^
Signature Help Result: active=0
- (x: int) -> int, parameters=[x: int], active parameter = 0
- (x: str) -> str, parameters=[x: str], active parameter = 0
- (x: bool) -> bool, parameters=[x: bool], active parameter = 0
"#
        .trim(),
        report.trim(),
    );
}

/// Reports each parameter of the active signature with its documentation.
fn get_parameter_documentation_report(
    state: &State,
    handle: &Handle,
    position: TextSize,
) -> String {
    let Some(SignatureHelp {
        signatures,
        active_signature,
        ..
    }) = state.transaction().get_signature_help_at(handle, position)
    else {
        return "Signature Help: None".to_owned();
    };
    let active_signature = active_signature.expect("signature help sets the active signature");
    let signature = &signatures[active_signature as usize];
    signature
        .parameters
        .iter()
        .flatten()
        .map(|param| {
            let ParameterInformationLabel::String(label) = &param.label else {
                unreachable!("signature help uses string labels")
            };
            let doc = match &param.documentation {
                Some(Documentation::MarkupContent(content)) => content.value.as_str(),
                Some(Documentation::String(s)) => s.as_str(),
                None => "<none>",
            };
            format!("- {label}: {doc}")
        })
        .join("\n")
}

const ANNOTATED_DOC: &str = r#"
class Doc:
    def __init__(self, documentation: str, /) -> None: ...
"#;

#[test]
fn annotated_doc_parameter_documentation_test() {
    let code = r#"
from typing import Annotated
from annotated_doc import Doc
import annotated_doc

def greet(
    name: Annotated[str, Doc("Who to greet")],
    times: Annotated[int, annotated_doc.Doc(
        """
        How many times
        to greet.
        """
    )],
    loud: bool,
) -> None:
    """
    Args:
        name: docstring text for name
        loud: shout
    """

greet()
#     ^

class App:
    def get(self, path: Annotated[str, Doc("The URL path")]) -> None: ...

class Item:
    def __init__(self, price: Annotated[float, Doc("The price")]) -> None: ...

App().get()
#         ^
Item()
#    ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(
        &[("annotated_doc", ANNOTATED_DOC), ("main", code)],
        get_parameter_documentation_report,
    );
    assert_eq!(
        r#"
# annotated_doc.py

# main.py
22 | greet()
           ^
- name: str: Who to greet
- times: int: How many times
to greet.
- loud: bool: shout

31 | App().get()
               ^
- path: str: The URL path

33 | Item()
          ^
- price: float: The price
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn annotated_doc_parameter_documentation_from_other_module_test() {
    let lib = r#"
from typing import Annotated
from annotated_doc import Doc

def greet(name: Annotated[str, Doc("Who to greet")]) -> None: ...

class App:
    def get(self, path: Annotated[str, Doc("The URL path")]) -> None: ...

class Item:
    def __init__(self, price: Annotated[float, Doc("The price")]) -> None: ...
"#;
    let code = r#"
from lib import App, Item, greet

greet()
#     ^
App().get()
#         ^
Item()
#    ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(
        &[
            ("annotated_doc", ANNOTATED_DOC),
            ("lib", lib),
            ("main", code),
        ],
        get_parameter_documentation_report,
    );
    assert_eq!(
        r#"
# annotated_doc.py

# lib.py

# main.py
4 | greet()
          ^
- name: str: Who to greet

6 | App().get()
              ^
- path: str: The URL path

8 | Item()
         ^
- price: float: The price
"#
        .trim(),
        report.trim(),
    );
}

/// The documentation of every signature and of its parameters.
fn get_documentation_report(state: &State, handle: &Handle, position: TextSize) -> String {
    let Some(SignatureHelp { signatures, .. }) =
        state.transaction().get_signature_help_at(handle, position)
    else {
        return "Signature Help: None".to_owned();
    };
    let text = |documentation: &Option<Documentation>| match documentation {
        Some(Documentation::MarkupContent(content)) => content.value.trim().to_owned(),
        Some(Documentation::String(s)) => s.trim().to_owned(),
        None => "<none>".to_owned(),
    };
    signatures
        .iter()
        .map(|signature| {
            let parameters = signature
                .parameters
                .iter()
                .flatten()
                .map(|param| {
                    let ParameterInformationLabel::String(label) = &param.label else {
                        unreachable!("signature help uses string labels")
                    };
                    format!("  - {label}: {}", text(&param.documentation))
                })
                .join("\n");
            format!(
                "- {}\n  {}\n{parameters}",
                signature.label,
                text(&signature.documentation)
            )
        })
        .join("\n")
}

#[test]
fn overload_and_alias_documentation_test() {
    let lib = r#"
from typing import overload

@overload
def own(x: int) -> int:
    """Int overload."""
@overload
def own(x: str) -> str:
    """Str overload."""
def own(x):
    """Implementation.

    Args:
        x: The value.
    """
    return x

@overload
def shared(x: int) -> int: ...
@overload
def shared(x: str) -> str: ...
def shared(x):
    """Implementation.

    Args:
        x: The value.
    """
    return x

def greet(name: str) -> None:
    """Greets.

    Args:
        name: The name.
    """

alias = greet
"#;
    let code = r#"
from lib import own, shared, alias
from lib import own as renamed
own()
#   ^
shared()
#      ^
renamed()
#       ^
alias()
#     ^
"#;
    let report = get_batched_lsp_operations_report_allow_error(
        &[("lib", lib), ("main", code)],
        get_documentation_report,
    );
    assert_eq!(
        r#"
# lib.py

# main.py
4 | own()
        ^
- (x: int) -> int
  Int overload.
  - x: int: The value.
- (x: str) -> str
  Str overload.
  - x: str: The value.

6 | shared()
           ^
- (x: int) -> int
  Implementation.  
  
Args:  
&nbsp;&nbsp;&nbsp;&nbsp;x: The value.
  - x: int: The value.
- (x: str) -> str
  Implementation.  
  
Args:  
&nbsp;&nbsp;&nbsp;&nbsp;x: The value.
  - x: str: The value.

8 | renamed()
            ^
- (x: int) -> int
  Int overload.
  - x: int: The value.
- (x: str) -> str
  Str overload.
  - x: str: The value.

10 | alias()
           ^
- def greet(name: str) -> None: ...
  Greets.  
  
Args:  
&nbsp;&nbsp;&nbsp;&nbsp;name: The name.
  - name: str: The name.
"#
        .trim(),
        report.trim(),
    );
}
