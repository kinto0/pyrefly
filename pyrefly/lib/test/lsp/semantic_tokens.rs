/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::collections::BTreeSet;

use lsp_types::SemanticToken;
use lsp_types::SemanticTokenTypes;
use lsp_types::SemanticTokensDeltaResponse;
use lsp_types::SemanticTokensEdit;
use lsp_types::Uri;
use pretty_assertions::assert_eq;
use pyrefly_python::ast::Ast;
use pyrefly_python::sys_info::PythonVersion;
use ruff_python_ast::PySourceType;
use ruff_text_size::TextRange;
use ruff_text_size::TextSize;

use crate::state::require::Require;
use crate::state::semantic_tokens::SemanticTokenBuilder;
use crate::state::semantic_tokens::SemanticTokensLegends;
use crate::state::semantic_tokens::SentSemanticTokens;
use crate::test::util::TestEnv;
use crate::test::util::mk_multi_file_state_with_env;

fn utf16_to_byte_index(line: &str, utf16_offset: usize) -> usize {
    if utf16_offset == 0 {
        return 0;
    }
    let mut seen = 0;
    for (byte_idx, ch) in line.char_indices() {
        if seen == utf16_offset {
            return byte_idx;
        }
        seen += ch.len_utf16();
        if seen == utf16_offset {
            return byte_idx + ch.len_utf8();
        }
    }
    line.len()
}

fn assert_full_semantic_tokens(files: &[(&'static str, &str)], expected: &str) {
    assert_full_semantic_tokens_with_syntax(files, false, expected);
}

fn assert_full_semantic_tokens_with_syntax(
    files: &[(&'static str, &str)],
    include_syntax_tokens: bool,
    expected: &str,
) {
    assert_full_semantic_tokens_with_syntax_and_env(
        files,
        include_syntax_tokens,
        TestEnv::new(),
        expected,
    );
}

fn assert_full_semantic_tokens_with_syntax_and_env(
    files: &[(&'static str, &str)],
    include_syntax_tokens: bool,
    test_env: TestEnv,
    expected: &str,
) {
    let (handles, state) = mk_multi_file_state_with_env(test_env, files, Require::Exports, true);
    let mut report = String::new();
    for (name, code) in files {
        report.push_str("# ");
        report.push_str(name);
        report.push_str(".py\n");
        let handle = handles.get(name).unwrap();
        let tokens = state
            .transaction()
            .semantic_tokens(handle, None, None, include_syntax_tokens)
            .unwrap();

        // LSP lines also end at a lone carriage return.
        let lines: Vec<&str> = code
            .split("\r\n")
            .flat_map(|x| x.split(['\r', '\n']))
            .collect();
        let mut start_line: usize = 0;
        let mut start_col: usize = 0;
        let lsp_semantic_token_legends = SemanticTokensLegends::lsp_semantic_token_legends();
        let semantic_token_legends = SemanticTokensLegends::new();
        for token in tokens {
            start_col = match token.delta_line {
                0 => start_col + token.delta_start as usize,
                _ => token.delta_start as usize,
            };
            start_line += token.delta_line as usize;
            let line = lines[start_line];
            let token_length = token.length as usize;
            let end_utf16 = start_col + token_length;
            let line_utf16_len = line.encode_utf16().count();
            let text = if end_utf16 <= line_utf16_len {
                let start_byte = utf16_to_byte_index(line, start_col);
                let end_byte = utf16_to_byte_index(line, end_utf16);
                line[start_byte..end_byte].to_owned()
            } else {
                let start_byte = utf16_to_byte_index(line, start_col.min(line_utf16_len));
                format!(
                    "{}... (continues {} characters)",
                    &line[start_byte..],
                    end_utf16 - line_utf16_len
                )
            };
            report.push_str(&format!(
                "line: {}, column: {}, length: {}, text: {}\n",
                start_line, start_col, token.length, text
            ));
            report.push_str(&format!(
                "token-type: {}",
                lsp_semantic_token_legends.token_types[token.token_type as usize].as_str()
            ));
            let modifiers = semantic_token_legends.get_modifiers(token.token_modifiers_bitset);
            if !modifiers.is_empty() {
                report.push_str(&format!(
                    ", token-modifiers: [{}]",
                    modifiers
                        .iter()
                        .map(|modifier| modifier.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            report.push_str("\n\n");
        }
        report.push('\n');
    }
    assert_eq!(expected.trim(), report.trim(), "actual:\n{}", report.trim());
}

#[test]
fn module_name_test() {
    let code = r#"
from json import decoder
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 4, text: json
token-type: namespace

line: 1, column: 17, length: 7, text: decoder
token-type: namespace
"#,
    );
}

#[test]
fn variable_and_constant_test() {
    let code = r#"
foo = 3
ALL_CAPS = "foo"
str(foo) + ALL_CAPS
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 3, text: foo
token-type: variable, token-modifiers: [declaration]

line: 2, column: 0, length: 8, text: ALL_CAPS
token-type: variable, token-modifiers: [declaration, readonly]

line: 3, column: 0, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 4, length: 3, text: foo
token-type: variable

line: 3, column: 11, length: 8, text: ALL_CAPS
token-type: variable, token-modifiers: [readonly]
"#,
    );
}

#[test]
fn assignment_forms_test() {
    let code = r#"
multi_a = multi_b = 1
multi_a, multi_b
if (walrus := 1):  # pyrefly: ignore[redundant-condition]
    walrus
declared: int
declared  # pyrefly: ignore[unbound-name]
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 7, text: multi_a
token-type: variable, token-modifiers: [declaration]

line: 1, column: 10, length: 7, text: multi_b
token-type: variable, token-modifiers: [declaration]

line: 2, column: 0, length: 7, text: multi_a
token-type: variable

line: 2, column: 9, length: 7, text: multi_b
token-type: variable

line: 3, column: 4, length: 6, text: walrus
token-type: variable, token-modifiers: [declaration]

line: 4, column: 4, length: 6, text: walrus
token-type: variable

line: 5, column: 0, length: 8, text: declared
token-type: variable, token-modifiers: [declaration]

line: 5, column: 10, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 0, length: 8, text: declared
token-type: variable
"#,
    );
}

#[test]
fn type_aware_assignment_forms_test() {
    let code = r#"
def fun(): pass
multi_a = multi_b = fun
multi_a(), multi_b()
if (walrus := fun):  # pyrefly: ignore[redundant-condition]
    walrus()
declared: type[int]
declared  # pyrefly: ignore[unbound-name]
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 3, text: fun
token-type: function, token-modifiers: [declaration, definition]

line: 2, column: 0, length: 7, text: multi_a
token-type: function, token-modifiers: [declaration]

line: 2, column: 10, length: 7, text: multi_b
token-type: function, token-modifiers: [declaration]

line: 2, column: 20, length: 3, text: fun
token-type: function

line: 3, column: 0, length: 7, text: multi_a
token-type: function

line: 3, column: 11, length: 7, text: multi_b
token-type: function

line: 4, column: 4, length: 6, text: walrus
token-type: function, token-modifiers: [declaration]

line: 4, column: 14, length: 3, text: fun
token-type: function

line: 5, column: 4, length: 6, text: walrus
token-type: function

line: 6, column: 0, length: 8, text: declared
token-type: class, token-modifiers: [declaration]

line: 6, column: 10, length: 4, text: type
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 15, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 0, length: 8, text: declared
token-type: class
"#,
    );
}

#[test]
fn syntax_tokens_test() {
    let code = r#"# comment
def foo(x):
    if x == 1:
        return "yes"
"#;
    assert_full_semantic_tokens_with_syntax(
        &[("main", code)],
        true,
        r#"
# main.py
line: 0, column: 0, length: 9, text: # comment
token-type: comment

line: 1, column: 0, length: 3, text: def
token-type: keyword

line: 1, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 1, column: 7, length: 1, text: (
token-type: operator

line: 1, column: 8, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 1, column: 9, length: 1, text: )
token-type: operator

line: 1, column: 10, length: 1, text: :
token-type: operator

line: 2, column: 4, length: 2, text: if
token-type: keyword

line: 2, column: 7, length: 1, text: x
token-type: parameter

line: 2, column: 9, length: 2, text: ==
token-type: operator

line: 2, column: 12, length: 1, text: 1
token-type: number

line: 2, column: 13, length: 1, text: :
token-type: operator

line: 3, column: 8, length: 6, text: return
token-type: keyword

line: 3, column: 15, length: 5, text: "yes"
token-type: string
"#,
    );
}

#[test]
fn string_kind_syntax_tokens_test() {
    let code = r#"b"bytes"
r"raw"
br"raw bytes"
u"unicode"
f"value:{1}"
rf"raw value:{1}"
"plain" "concatenated"
f"""first
{1}
last"""
"#;
    assert_full_semantic_tokens_with_syntax(
        &[("main", code)],
        true,
        r#"
# main.py
line: 0, column: 0, length: 1, text: b
token-type: string, token-modifiers: [stringPrefix]

line: 0, column: 1, length: 7, text: "bytes"
token-type: string, token-modifiers: [byteString]

line: 1, column: 0, length: 1, text: r
token-type: string, token-modifiers: [stringPrefix]

line: 1, column: 1, length: 5, text: "raw"
token-type: string, token-modifiers: [rawString]

line: 2, column: 0, length: 2, text: br
token-type: string, token-modifiers: [stringPrefix]

line: 2, column: 2, length: 11, text: "raw bytes"
token-type: string, token-modifiers: [byteString, rawString]

line: 3, column: 0, length: 1, text: u
token-type: string, token-modifiers: [stringPrefix]

line: 3, column: 1, length: 9, text: "unicode"
token-type: string

line: 4, column: 0, length: 1, text: f
token-type: string, token-modifiers: [stringPrefix]

line: 4, column: 1, length: 1, text: "
token-type: string, token-modifiers: [formatString]

line: 4, column: 2, length: 6, text: value:
token-type: string, token-modifiers: [formatString]

line: 4, column: 8, length: 1, text: {
token-type: operator

line: 4, column: 9, length: 1, text: 1
token-type: number

line: 4, column: 10, length: 1, text: }
token-type: operator

line: 4, column: 11, length: 1, text: "
token-type: string, token-modifiers: [formatString]

line: 5, column: 0, length: 2, text: rf
token-type: string, token-modifiers: [stringPrefix]

line: 5, column: 2, length: 1, text: "
token-type: string, token-modifiers: [formatString, rawString]

line: 5, column: 3, length: 10, text: raw value:
token-type: string, token-modifiers: [formatString, rawString]

line: 5, column: 13, length: 1, text: {
token-type: operator

line: 5, column: 14, length: 1, text: 1
token-type: number

line: 5, column: 15, length: 1, text: }
token-type: operator

line: 5, column: 16, length: 1, text: "
token-type: string, token-modifiers: [formatString, rawString]

line: 6, column: 0, length: 7, text: "plain"
token-type: string

line: 6, column: 8, length: 14, text: "concatenated"
token-type: string

line: 7, column: 0, length: 1, text: f
token-type: string, token-modifiers: [stringPrefix]

line: 7, column: 1, length: 3, text: """
token-type: string, token-modifiers: [formatString]

line: 7, column: 4, length: 5, text: first
token-type: string, token-modifiers: [formatString]

line: 8, column: 0, length: 1, text: {
token-type: operator

line: 8, column: 1, length: 1, text: 1
token-type: number

line: 8, column: 2, length: 1, text: }
token-type: operator

line: 9, column: 0, length: 4, text: last
token-type: string, token-modifiers: [formatString]

line: 9, column: 4, length: 3, text: """
token-type: string, token-modifiers: [formatString]
"#,
    );
}

#[test]
fn template_string_kind_syntax_tokens_test() {
    let code = r#"t"value:{1}"
tr"raw:{1}"
"#;
    assert_full_semantic_tokens_with_syntax_and_env(
        &[("main", code)],
        true,
        TestEnv::new_with_version(PythonVersion::new(3, 14, 0)),
        r#"
# main.py
line: 0, column: 0, length: 1, text: t
token-type: string, token-modifiers: [stringPrefix]

line: 0, column: 1, length: 1, text: "
token-type: string, token-modifiers: [templateString]

line: 0, column: 2, length: 6, text: value:
token-type: string, token-modifiers: [templateString]

line: 0, column: 8, length: 1, text: {
token-type: operator

line: 0, column: 9, length: 1, text: 1
token-type: number

line: 0, column: 10, length: 1, text: }
token-type: operator

line: 0, column: 11, length: 1, text: "
token-type: string, token-modifiers: [templateString]

line: 1, column: 0, length: 2, text: tr
token-type: string, token-modifiers: [stringPrefix]

line: 1, column: 2, length: 1, text: "
token-type: string, token-modifiers: [rawString, templateString]

line: 1, column: 3, length: 4, text: raw:
token-type: string, token-modifiers: [rawString, templateString]

line: 1, column: 7, length: 1, text: {
token-type: operator

line: 1, column: 8, length: 1, text: 1
token-type: number

line: 1, column: 9, length: 1, text: }
token-type: operator

line: 1, column: 10, length: 1, text: "
token-type: string, token-modifiers: [rawString, templateString]
"#,
    );
}

#[test]
fn multi_byte_and_carriage_return_syntax_tokens_test() {
    // The emoji is outside the Basic Multilingual Plane: two UTF-16 code units. The second
    // string spans a lone carriage return, which ends a line.
    let code = "x = '\u{1F600}'\ny = \"\"\"a\rb\"\"\"\n";
    assert_full_semantic_tokens_with_syntax(
        &[("main", code)],
        true,
        r#"
# main.py
line: 0, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 0, column: 2, length: 1, text: =
token-type: operator

line: 0, column: 4, length: 4, text: '😀'
token-type: string

line: 1, column: 0, length: 1, text: y
token-type: variable, token-modifiers: [declaration]

line: 1, column: 2, length: 1, text: =
token-type: operator

line: 1, column: 4, length: 4, text: """a
token-type: string

line: 2, column: 0, length: 4, text: b"""
token-type: string
"#,
    );
}

#[test]
fn string_content_syntax_tokens_test() {
    let code = r#""\N{HANGUL JUNGSEONG O-E}\n"
b"\x41\u1234\n"
r"\n"
"progress is 100% done"
"%(user-name)-08.2f" % {"user-name": 1.5}
f"""{1!r:
>{2}.2f
}"""
t"{1!s:>{2}}"
"#;
    assert_full_semantic_tokens_with_syntax_and_env(
        &[("main", code)],
        true,
        TestEnv::new_with_version(PythonVersion::new(3, 14, 0)),
        r#"
# main.py
line: 0, column: 0, length: 1, text: "
token-type: string

line: 0, column: 1, length: 24, text: \N{HANGUL JUNGSEONG O-E}
token-type: string, token-modifiers: [escapeSequence]

line: 0, column: 25, length: 2, text: \n
token-type: string, token-modifiers: [escapeSequence]

line: 0, column: 27, length: 1, text: "
token-type: string

line: 1, column: 0, length: 1, text: b
token-type: string, token-modifiers: [stringPrefix]

line: 1, column: 1, length: 1, text: "
token-type: string, token-modifiers: [byteString]

line: 1, column: 2, length: 4, text: \x41
token-type: string, token-modifiers: [byteString, escapeSequence]

line: 1, column: 6, length: 2, text: \u
token-type: string, token-modifiers: [byteString, escapeSequence, invalid]

line: 1, column: 8, length: 4, text: 1234
token-type: string, token-modifiers: [byteString]

line: 1, column: 12, length: 2, text: \n
token-type: string, token-modifiers: [byteString, escapeSequence]

line: 1, column: 14, length: 1, text: "
token-type: string, token-modifiers: [byteString]

line: 2, column: 0, length: 1, text: r
token-type: string, token-modifiers: [stringPrefix]

line: 2, column: 1, length: 4, text: "\n"
token-type: string, token-modifiers: [rawString]

line: 3, column: 0, length: 23, text: "progress is 100% done"
token-type: string

line: 4, column: 0, length: 1, text: "
token-type: string

line: 4, column: 1, length: 18, text: %(user-name)-08.2f
token-type: string, token-modifiers: [formatPlaceholder]

line: 4, column: 19, length: 1, text: "
token-type: string

line: 4, column: 21, length: 1, text: %
token-type: operator

line: 4, column: 23, length: 1, text: {
token-type: operator

line: 4, column: 24, length: 11, text: "user-name"
token-type: string

line: 4, column: 35, length: 1, text: :
token-type: operator

line: 4, column: 37, length: 3, text: 1.5
token-type: number

line: 4, column: 40, length: 1, text: }
token-type: operator

line: 5, column: 0, length: 1, text: f
token-type: string, token-modifiers: [stringPrefix]

line: 5, column: 1, length: 3, text: """
token-type: string, token-modifiers: [formatString]

line: 5, column: 4, length: 1, text: {
token-type: operator

line: 5, column: 5, length: 1, text: 1
token-type: number

line: 5, column: 6, length: 2, text: !r
token-type: string, token-modifiers: [formatSpecifier, formatString]

line: 5, column: 8, length: 1, text: :
token-type: string, token-modifiers: [formatSpecifier, formatString]

line: 6, column: 0, length: 1, text: >
token-type: string, token-modifiers: [formatSpecifier, formatString]

line: 6, column: 1, length: 1, text: {
token-type: operator

line: 6, column: 2, length: 1, text: 2
token-type: number

line: 6, column: 3, length: 1, text: }
token-type: operator

line: 6, column: 4, length: 3, text: .2f
token-type: string, token-modifiers: [formatSpecifier, formatString]

line: 7, column: 0, length: 1, text: }
token-type: operator

line: 7, column: 1, length: 3, text: """
token-type: string, token-modifiers: [formatString]

line: 8, column: 0, length: 1, text: t
token-type: string, token-modifiers: [stringPrefix]

line: 8, column: 1, length: 1, text: "
token-type: string, token-modifiers: [templateString]

line: 8, column: 2, length: 1, text: {
token-type: operator

line: 8, column: 3, length: 1, text: 1
token-type: number

line: 8, column: 4, length: 2, text: !s
token-type: string, token-modifiers: [formatSpecifier, templateString]

line: 8, column: 6, length: 1, text: :
token-type: string, token-modifiers: [formatSpecifier, templateString]

line: 8, column: 7, length: 1, text: >
token-type: string, token-modifiers: [formatSpecifier, templateString]

line: 8, column: 8, length: 1, text: {
token-type: operator

line: 8, column: 9, length: 1, text: 2
token-type: number

line: 8, column: 10, length: 1, text: }
token-type: operator

line: 8, column: 11, length: 1, text: }
token-type: operator

line: 8, column: 12, length: 1, text: "
token-type: string, token-modifiers: [templateString]
"#,
    );
}

#[test]
fn soft_keyword_syntax_tokens_test() {
    let code = r#"match = 1
case = match
type = case
match match:
    case _:
        pass
"#;
    assert_full_semantic_tokens_with_syntax(
        &[("main", code)],
        true,
        r#"
# main.py
line: 0, column: 0, length: 5, text: match
token-type: variable, token-modifiers: [declaration]

line: 0, column: 6, length: 1, text: =
token-type: operator

line: 0, column: 8, length: 1, text: 1
token-type: number

line: 1, column: 0, length: 4, text: case
token-type: variable, token-modifiers: [declaration]

line: 1, column: 5, length: 1, text: =
token-type: operator

line: 1, column: 7, length: 5, text: match
token-type: variable

line: 2, column: 0, length: 4, text: type
token-type: variable, token-modifiers: [declaration]

line: 2, column: 5, length: 1, text: =
token-type: operator

line: 2, column: 7, length: 4, text: case
token-type: variable

line: 3, column: 0, length: 5, text: match
token-type: keyword

line: 3, column: 6, length: 5, text: match
token-type: variable

line: 3, column: 11, length: 1, text: :
token-type: operator

line: 4, column: 4, length: 4, text: case
token-type: keyword

line: 4, column: 10, length: 1, text: :
token-type: operator

line: 5, column: 8, length: 4, text: pass
token-type: keyword
"#,
    );
}

#[test]
fn pattern_capture_test() {
    let code = r#"
class Foo:
    child: int
def unpack(value):
    match value:
        case [head, *tail]:
            return head, tail
        case Foo(child=c):
            return c
        case [_, *_]:
            return value
"#;
    // Capture names (`head`, `tail`, `c`) are plain variables. The class-pattern keyword
    // `child` (the matched attribute name) and the wildcards `_` / `*_` produce no tokens,
    // while the class name `Foo` in a pattern is tokenized as a class.
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 3, text: Foo
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 4, length: 5, text: child
token-type: variable, token-modifiers: [declaration]

line: 2, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 4, length: 6, text: unpack
token-type: function, token-modifiers: [declaration, definition]

line: 3, column: 11, length: 5, text: value
token-type: parameter, token-modifiers: [declaration]

line: 4, column: 10, length: 5, text: value
token-type: parameter

line: 5, column: 14, length: 4, text: head
token-type: variable, token-modifiers: [declaration]

line: 5, column: 21, length: 4, text: tail
token-type: variable, token-modifiers: [declaration]

line: 6, column: 19, length: 4, text: head
token-type: variable

line: 6, column: 25, length: 4, text: tail
token-type: variable

line: 7, column: 13, length: 3, text: Foo
token-type: class

line: 7, column: 17, length: 5, text: child
token-type: property

line: 7, column: 23, length: 1, text: c
token-type: variable, token-modifiers: [declaration]

line: 8, column: 19, length: 1, text: c
token-type: variable

line: 10, column: 19, length: 5, text: value
token-type: parameter
"#,
    );
}

#[test]
fn multiline_syntax_token_test() {
    let code = r##"x = """one
two"""
"##;
    assert_full_semantic_tokens_with_syntax(
        &[("main", code)],
        true,
        r##"
# main.py
line: 0, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 0, column: 2, length: 1, text: =
token-type: operator

line: 0, column: 4, length: 6, text: """one
token-type: string

line: 1, column: 0, length: 6, text: two"""
token-type: string
"##,
    );
}

#[test]
fn type_aware_variables_test() {
    let code = r#"
from typing import Literal

class Foo:
  def bar(self):
    return 3
Bar = Foo

def fun():
  return 3

fun2 = fun
meth = Bar().bar
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 7, text: Literal
token-type: class, token-modifiers: [defaultLibrary]

line: 3, column: 6, length: 3, text: Foo
token-type: class, token-modifiers: [declaration, definition]

line: 4, column: 6, length: 3, text: bar
token-type: method, token-modifiers: [declaration, definition]

line: 4, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 6, column: 0, length: 3, text: Bar
token-type: class, token-modifiers: [declaration]

line: 6, column: 6, length: 3, text: Foo
token-type: class

line: 8, column: 4, length: 3, text: fun
token-type: function, token-modifiers: [declaration, definition]

line: 11, column: 0, length: 4, text: fun2
token-type: function, token-modifiers: [declaration]

line: 11, column: 7, length: 3, text: fun
token-type: function

line: 12, column: 0, length: 4, text: meth
token-type: function, token-modifiers: [declaration]

line: 12, column: 7, length: 3, text: Bar
token-type: class

line: 12, column: 13, length: 3, text: bar
token-type: method
"#,
    );
}

#[test]
fn type_aware_union_method_test() {
    let code = r#"
class A:
    def foo(self) -> None:
        pass

class B:
    def foo(self) -> None:
        pass

def f(x: A | B) -> None:
    x.foo()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 3, text: foo
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 12, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 5, column: 6, length: 1, text: B
token-type: class, token-modifiers: [declaration, definition]

line: 6, column: 8, length: 3, text: foo
token-type: method, token-modifiers: [declaration, definition]

line: 6, column: 12, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 9, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 9, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 9, column: 9, length: 1, text: A
token-type: class

line: 9, column: 13, length: 1, text: B
token-type: class

line: 10, column: 4, length: 1, text: x
token-type: parameter

line: 10, column: 6, length: 3, text: foo
token-type: method
"#,
    );
}

#[test]
fn type_aware_union_mixed_method_attribute_test() {
    // `foo` is a method on `A` but a plain attribute on `B`; the union members
    // disagree, so the access should fall back to `property`, not `method`.
    let code = r#"
class A:
    def foo(self) -> None:
        pass

class B:
    foo: int = 0

def f(x: A | B) -> None:
    x.foo
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 3, text: foo
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 12, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 5, column: 6, length: 1, text: B
token-type: class, token-modifiers: [declaration, definition]

line: 6, column: 4, length: 3, text: foo
token-type: variable, token-modifiers: [declaration]

line: 6, column: 9, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 8, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 8, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 8, column: 9, length: 1, text: A
token-type: class

line: 8, column: 13, length: 1, text: B
token-type: class

line: 9, column: 4, length: 1, text: x
token-type: parameter

line: 9, column: 6, length: 3, text: foo
token-type: property
"#,
    );
}

#[test]
fn deprecated_token_for_disabled_branch() {
    let code = r#"
import sys

if sys.version_info < (3, 9):
    class Legacy:
        value = 1
else:
    class Modern:
        value = 2
"#;

    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 3, text: sys
token-type: namespace

line: 3, column: 3, length: 3, text: sys
token-type: namespace

line: 3, column: 7, length: 12, text: version_info
token-type: property

line: 4, column: 10, length: 6, text: Legacy
token-type: class, token-modifiers: [declaration, definition]

line: 5, column: 8, length: 5, text: value
token-type: variable, token-modifiers: [declaration]

line: 7, column: 10, length: 6, text: Modern
token-type: class, token-modifiers: [declaration, definition]

line: 8, column: 8, length: 5, text: value
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

#[test]
fn function_test() {
    let code = r#"
def foo(v: int) -> int: ...
bar = 3

foo
foo(foo(3))
foo(bar)
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 1, column: 8, length: 1, text: v
token-type: parameter, token-modifiers: [declaration]

line: 1, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 1, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 0, length: 3, text: bar
token-type: variable, token-modifiers: [declaration]

line: 4, column: 0, length: 3, text: foo
token-type: function

line: 5, column: 0, length: 3, text: foo
token-type: function

line: 5, column: 4, length: 3, text: foo
token-type: function

line: 6, column: 0, length: 3, text: foo
token-type: function

line: 6, column: 4, length: 3, text: bar
token-type: variable
"#,
    );
}

#[test]
fn method_and_property_test() {
    let code = r#"
class Test:
    def foo(self) -> int: ...
    def bar(self, x: int) -> int: ...
    x: int
Test.foo
Test().foo()
Test().x
Test().bar(Test().x)
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 4, text: Test
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 3, text: foo
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 12, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 2, column: 21, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 8, length: 3, text: bar
token-type: method, token-modifiers: [declaration, definition]

line: 3, column: 12, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 18, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 3, column: 21, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 29, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 4, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 4, column: 7, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 0, length: 4, text: Test
token-type: class

line: 5, column: 5, length: 3, text: foo
token-type: method

line: 6, column: 0, length: 4, text: Test
token-type: class

line: 6, column: 7, length: 3, text: foo
token-type: method

line: 7, column: 0, length: 4, text: Test
token-type: class

line: 7, column: 7, length: 1, text: x
token-type: property

line: 8, column: 0, length: 4, text: Test
token-type: class

line: 8, column: 7, length: 3, text: bar
token-type: method

line: 8, column: 11, length: 4, text: Test
token-type: class

line: 8, column: 18, length: 1, text: x
token-type: property
"#,
    );
}

#[test]
fn enum_member_attribute_test() {
    let code = r#"
from enum import Enum

class Color(Enum):
    RED = 1
    CRIMSON = RED

Color.RED
import enum
enum.Enum
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 4, text: enum
token-type: namespace

line: 1, column: 17, length: 4, text: Enum
token-type: enum

line: 3, column: 6, length: 5, text: Color
token-type: enum, token-modifiers: [declaration, definition]

line: 3, column: 12, length: 4, text: Enum
token-type: enum

line: 4, column: 4, length: 3, text: RED
token-type: enumMember, token-modifiers: [declaration]

line: 5, column: 4, length: 7, text: CRIMSON
token-type: enumMember, token-modifiers: [declaration]

line: 5, column: 14, length: 3, text: RED
token-type: enumMember

line: 7, column: 0, length: 5, text: Color
token-type: enum

line: 7, column: 6, length: 3, text: RED
token-type: enumMember

line: 8, column: 7, length: 4, text: enum
token-type: namespace

line: 9, column: 0, length: 4, text: enum
token-type: namespace

line: 9, column: 5, length: 4, text: Enum
token-type: enum
"#,
    );
}

#[test]
fn enum_member_definition_test() {
    let mut env = TestEnv::new();
    // A single-member enum normalizes Literal[E.A] to E. The literal-union fixtures
    // therefore have a second member.
    env.add(
        "fixtures",
        r#"
from enum import Enum
from typing import ClassVar, Literal

class E(Enum):
    A = 1
    B = 2
    ALIAS = A

    @property
    def kind(self) -> Literal[E.A]:
        return E.A

class F(Enum):
    A = 1
    B = 2

class X(str, Enum):
    title = "title"
    other = "other"

class Y(str, Enum):
    title = "other"
    other = "title"

class SingletonE(Enum):
    A = 1

    @property
    def me(self) -> SingletonE:
        return self

class SingletonF(Enum):
    A = 1

class Holder:
    kind: ClassVar[Literal[E.A]] = E.A
    A: ClassVar[Literal[E.A]] = E.A
    title: ClassVar[Literal[X.title]] = X.title
    single: ClassVar[SingletonE] = SingletonE.A

holder: Holder
e: E
single_e: SingletonE
enum_class: type[E]
union_class: type[E] | type[F]
mixed_class: type[E] | type[Holder]
x: X
str_enum_class: type[X] | type[Y]
mixed_str_enum_class: type[X] | type[Holder]
normalized_union_class: type[SingletonE] | type[SingletonF]
"#,
    );
    for (expression, receiver_kind, attribute_kind) in [
        ("E.A", "enum", "enumMember"),
        ("E.ALIAS", "enum", "enumMember"),
        ("e.A", "variable", "enumMember"),
        ("enum_class.A", "class", "enumMember"),
        ("union_class.A", "class", "enumMember"),
        (
            "mixed_class.A",
            "class",
            "property, token-modifiers: [readonly]",
        ),
        ("Holder.kind", "class", "property"),
        ("Holder.A", "class", "property, token-modifiers: [readonly]"),
        ("holder.kind", "variable", "property"),
        (
            "e.kind",
            "variable",
            "property, token-modifiers: [readonly]",
        ),
        ("X.title", "enum", "enumMember"),
        ("x.title", "variable", "enumMember"),
        ("str_enum_class.title", "class", "enumMember"),
        ("mixed_str_enum_class.title", "class", "property"),
        ("Holder.title", "class", "property"),
        ("normalized_union_class.A", "class", "enumMember"),
        ("Holder.single", "class", "property"),
        (
            "single_e.me",
            "variable",
            "property, token-modifiers: [readonly]",
        ),
    ] {
        let (receiver, attribute) = expression.split_once('.').unwrap();
        let code = format!("from fixtures import *\n{expression}\n");
        let expected = format!(
            "# main.py
line: 0, column: 5, length: 8, text: fixtures
token-type: namespace

line: 1, column: 0, length: {}, text: {receiver}
token-type: {receiver_kind}

line: 1, column: {}, length: {}, text: {attribute}
token-type: {attribute_kind}",
            receiver.len(),
            receiver.len() + 1,
            attribute.len(),
        );
        assert_full_semantic_tokens_with_syntax_and_env(
            &[("main", &code)],
            false,
            env.clone(),
            &expected,
        );
    }
}

#[test]
fn narrowed_enum_instance_attribute_test() {
    let code = r#"
from enum import Enum

class E(Enum):
    A = 1
    B = 2

class Holder:
    kind: E

def f(holder: Holder) -> None:
    if holder.kind is E.A:
        pass
    elif holder.kind is E.B:
        pass
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 4, text: enum
token-type: namespace

line: 1, column: 17, length: 4, text: Enum
token-type: enum

line: 3, column: 6, length: 1, text: E
token-type: enum, token-modifiers: [declaration, definition]

line: 3, column: 8, length: 4, text: Enum
token-type: enum

line: 4, column: 4, length: 1, text: A
token-type: enumMember, token-modifiers: [declaration]

line: 5, column: 4, length: 1, text: B
token-type: enumMember, token-modifiers: [declaration]

line: 7, column: 6, length: 6, text: Holder
token-type: class, token-modifiers: [declaration, definition]

line: 8, column: 4, length: 4, text: kind
token-type: variable, token-modifiers: [declaration]

line: 8, column: 10, length: 1, text: E
token-type: enum

line: 10, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 10, column: 6, length: 6, text: holder
token-type: parameter, token-modifiers: [declaration]

line: 10, column: 14, length: 6, text: Holder
token-type: class

line: 11, column: 7, length: 6, text: holder
token-type: parameter

line: 11, column: 14, length: 4, text: kind
token-type: property

line: 11, column: 22, length: 1, text: E
token-type: enum

line: 11, column: 24, length: 1, text: A
token-type: enumMember

line: 13, column: 9, length: 6, text: holder
token-type: parameter

line: 13, column: 16, length: 4, text: kind
token-type: property

line: 13, column: 24, length: 1, text: E
token-type: enum

line: 13, column: 26, length: 1, text: B
token-type: enumMember
"#,
    );
}

#[test]
fn type_alias_test() {
    let code = r#"
type A = int
def foo(v: A) -> int:
  return 3

type A2 = A
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 4, text: type
token-type: keyword

line: 1, column: 5, length: 1, text: A
token-type: type, token-modifiers: [declaration]

line: 1, column: 9, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 1, text: v
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 11, length: 1, text: A
token-type: type

line: 2, column: 17, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 0, length: 4, text: type
token-type: keyword

line: 5, column: 5, length: 2, text: A2
token-type: type, token-modifiers: [declaration]

line: 5, column: 10, length: 1, text: A
token-type: type
"#,
    );
}

#[test]
fn type_alias_attribute_test() {
    let lib = r#"
type MyAlias = int | str
"#;
    let code = r#"
import lib
lib.MyAlias
"#;
    assert_full_semantic_tokens(
        &[("main", code), ("lib", lib)],
        r#"
# main.py
line: 1, column: 7, length: 3, text: lib
token-type: namespace

line: 2, column: 0, length: 3, text: lib
token-type: namespace

line: 2, column: 4, length: 7, text: MyAlias
token-type: type


# lib.py
line: 1, column: 0, length: 4, text: type
token-type: keyword

line: 1, column: 5, length: 7, text: MyAlias
token-type: type, token-modifiers: [declaration]

line: 1, column: 15, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 1, column: 21, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]
"#,
    );
}

#[test]
fn for_name_test() {
    let code = r#"
for x in range(1):
    [(y, z) for y, z in {x: 0}.items()]
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 1, column: 9, length: 5, text: range
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 6, length: 1, text: y
token-type: variable

line: 2, column: 9, length: 1, text: z
token-type: variable

line: 2, column: 16, length: 1, text: y
token-type: variable, token-modifiers: [declaration]

line: 2, column: 19, length: 1, text: z
token-type: variable, token-modifiers: [declaration]

line: 2, column: 25, length: 1, text: x
token-type: variable

line: 2, column: 31, length: 5, text: items
token-type: method, token-modifiers: [builtin, defaultLibrary]
"#,
    );
}

// An inherited method of a builtin class has the library modifiers. A field that holds a builtin
// function does not, because its class declares it.
#[test]
fn library_method_test() {
    let code = r#"
class C(list[int]):
    def __init__(self) -> None:
        self.handler = print
C().append(1)
C().handler()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: C
token-type: class, token-modifiers: [declaration, definition]

line: 1, column: 8, length: 4, text: list
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 1, column: 13, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 8, length: 8, text: __init__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 2, column: 17, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 3, column: 13, length: 7, text: handler
token-type: function, token-modifiers: [declaration]

line: 3, column: 23, length: 5, text: print
token-type: function, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 0, length: 1, text: C
token-type: class

line: 4, column: 4, length: 6, text: append
token-type: method, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 0, length: 1, text: C
token-type: class

line: 5, column: 4, length: 7, text: handler
token-type: function
"#,
    );
}

#[test]
fn with_name_test() {
    let code = r#"
with open("foo.txt") as f1, open("bar.txt") as f2:
    f1.read()
    f2.read()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 4, text: open
token-type: function, token-modifiers: [builtin, defaultLibrary]

line: 1, column: 24, length: 2, text: f1
token-type: variable, token-modifiers: [declaration]

line: 1, column: 28, length: 4, text: open
token-type: function, token-modifiers: [builtin, defaultLibrary]

line: 1, column: 47, length: 2, text: f2
token-type: variable, token-modifiers: [declaration]

line: 2, column: 4, length: 2, text: f1
token-type: variable

line: 2, column: 7, length: 4, text: read
token-type: method

line: 3, column: 4, length: 2, text: f2
token-type: variable

line: 3, column: 7, length: 4, text: read
token-type: method
"#,
    );
}

#[test]
fn exception_handler_name_test() {
    let code = r#"
try:
    pass
except Exception as e:
    e
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 3, column: 7, length: 9, text: Exception
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 20, length: 1, text: e
token-type: variable, token-modifiers: [declaration]

line: 4, column: 4, length: 1, text: e
token-type: variable
"#,
    );
}

#[test]
fn type_param_test() {
    let code = r#"
def foo[T](v: T) -> T:
  return v
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 1, column: 8, length: 1, text: T
token-type: typeParameter, token-modifiers: [declaration]

line: 1, column: 11, length: 1, text: v
token-type: parameter, token-modifiers: [declaration]

line: 1, column: 14, length: 1, text: T
token-type: typeParameter

line: 1, column: 20, length: 1, text: T
token-type: typeParameter

line: 2, column: 9, length: 1, text: v
token-type: parameter
"#,
    );
}

#[test]
fn control_flow_merge_test_try() {
    let code = r#"
import typing
try:
    print("hello")
except:
    print("world")
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 3, column: 4, length: 5, text: print
token-type: function, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 4, length: 5, text: print
token-type: function, token-modifiers: [builtin, defaultLibrary]
"#,
    );
}

#[test]
fn control_flow_merge_test_def() {
    let code = r#"
b: bool = True

if b:
    def f() -> int:
        return 1
else:
    def f() -> bool:
        return False

f()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 1, text: b
token-type: variable, token-modifiers: [declaration]

line: 1, column: 3, length: 4, text: bool
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 3, length: 1, text: b
token-type: variable

line: 4, column: 8, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 4, column: 15, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 8, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 7, column: 15, length: 4, text: bool
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 10, column: 0, length: 1, text: f
token-type: function
"#,
    );
}

#[test]
fn kwargs() {
    let code = r#"
class Foo:
    def foo(self, a: int): ...
def foo(a: int): ...
foo(a=1)
Foo().foo(a=1)
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 3, text: Foo
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 3, text: foo
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 12, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 2, column: 18, length: 1, text: a
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 21, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 3, column: 8, length: 1, text: a
token-type: parameter, token-modifiers: [declaration]

line: 3, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 0, length: 3, text: foo
token-type: function

line: 4, column: 4, length: 1, text: a
token-type: parameter, token-modifiers: [keywordArgument]

line: 5, column: 0, length: 3, text: Foo
token-type: class

line: 5, column: 6, length: 3, text: foo
token-type: method

line: 5, column: 10, length: 1, text: a
token-type: parameter, token-modifiers: [keywordArgument]
"#,
    );
}

#[test]
fn assignment_first_line() {
    let code = r#"foo = 3"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 0, column: 0, length: 3, text: foo
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

#[test]
fn reassignment() {
    let code = r#"
foo = 3
foo += 1
foo"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 3, text: foo
token-type: variable, token-modifiers: [declaration]

line: 2, column: 0, length: 3, text: foo
token-type: variable

line: 3, column: 0, length: 3, text: foo
token-type: variable
"#,
    );
}

#[test]
fn unassigned_attribute() {
    let code = r#"
class Test:
    x: int
    x: int = 5"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 4, text: Test
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 4, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 2, column: 7, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 4, length: 1, text: x
token-type: variable

line: 3, column: 7, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]
"#,
    );
}

#[test]
fn nested_class() {
    let code = r#"
from typing import SupportsFloat
class Test:
    class nested: pass
Test.nested"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 13, text: SupportsFloat
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 6, length: 4, text: Test
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 10, length: 6, text: nested
token-type: class, token-modifiers: [declaration, definition]

line: 4, column: 0, length: 4, text: Test
token-type: class

line: 4, column: 5, length: 6, text: nested
token-type: class
"#,
    );
}

#[test]
fn module_dot_access() {
    let code = r#"
import typing
from typing import SupportsFloat
typing.SupportsFloat
SupportsFloat"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
    # main.py
line: 1, column: 7, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 2, column: 5, length: 6, text: typing
token-type: namespace

line: 2, column: 19, length: 13, text: SupportsFloat
token-type: class, token-modifiers: [defaultLibrary]

line: 3, column: 0, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 3, column: 7, length: 13, text: SupportsFloat
token-type: class, token-modifiers: [defaultLibrary]

line: 4, column: 0, length: 13, text: SupportsFloat
token-type: class, token-modifiers: [defaultLibrary]"#,
    );
}

#[test]
fn module_overloaded_function_dot_access() {
    let lib = r#"
from typing import overload

@overload
def foo(a: str) -> None: ...
@overload
def foo(a: int) -> None: ...
def foo(a: str | int) -> None: ...
"#;
    let code = r#"
import lib
lib.foo
"#;
    assert_full_semantic_tokens(
        &[("main", code), ("lib", lib)],
        r#"
# main.py
line: 1, column: 7, length: 3, text: lib
token-type: namespace

line: 2, column: 0, length: 3, text: lib
token-type: namespace

line: 2, column: 4, length: 3, text: foo
token-type: function


# lib.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 8, text: overload
token-type: function, token-modifiers: [defaultLibrary]

line: 3, column: 1, length: 8, text: overload
token-type: function, token-modifiers: [decorator, defaultLibrary]

line: 4, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 4, column: 8, length: 1, text: a
token-type: parameter, token-modifiers: [declaration]

line: 4, column: 11, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 1, length: 8, text: overload
token-type: function, token-modifiers: [decorator, defaultLibrary]

line: 6, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 6, column: 8, length: 1, text: a
token-type: parameter, token-modifiers: [declaration]

line: 6, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 4, length: 3, text: foo
token-type: function, token-modifiers: [declaration, definition]

line: 7, column: 8, length: 1, text: a
token-type: parameter, token-modifiers: [declaration]

line: 7, column: 11, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 17, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]
"#,
    );
}

#[test]
fn highlights_multibyte_identifiers() {
    let code = r#"
名字 = "值"
print(名字)
"#;

    // NOTE: The identifier "名字" is 2 characters long
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 2, text: 名字
token-type: variable, token-modifiers: [declaration]

line: 2, column: 0, length: 5, text: print
token-type: function, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 6, length: 2, text: 名字
token-type: variable
"#,
    );
}

#[test]
fn import_with_same_name_alias_test() {
    let lib = r#"
def func():
    pass
"#;
    let code = r#"
from lib import func as func
"#;
    assert_full_semantic_tokens(
        &[("main", code), ("lib", lib)],
        r#"
# main.py
line: 1, column: 5, length: 3, text: lib
token-type: namespace

line: 1, column: 16, length: 4, text: func
token-type: function

line: 1, column: 24, length: 4, text: func
token-type: function


# lib.py
line: 1, column: 4, length: 4, text: func
token-type: function, token-modifiers: [declaration, definition]
"#,
    );
}

#[test]
fn import_with_renamed_alias_test() {
    let foo = r#"
def bar():
    pass
"#;
    let code = r#"
from foo import bar as baz
"#;
    assert_full_semantic_tokens(
        &[("main", code), ("foo", foo)],
        r#"
# main.py
line: 1, column: 5, length: 3, text: foo
token-type: namespace

line: 1, column: 16, length: 3, text: bar
token-type: function

line: 1, column: 23, length: 3, text: baz
token-type: function


# foo.py
line: 1, column: 4, length: 3, text: bar
token-type: function, token-modifiers: [declaration, definition]
"#,
    );
}

#[test]
fn submodule_attribute_namespace() {
    let mymod_init = r#"# mymod/__init__.py
def version() -> str: ...
"#;
    let mymod_submod_init = r#"# mymod/submod/__init__.py
class Foo: ...
"#;
    let code = r#"
import mymod.submod
mymod.submod.Foo
"#;
    assert_full_semantic_tokens(
        &[
            ("main", code),
            ("mymod", mymod_init),
            ("mymod.submod", mymod_submod_init),
        ],
        r#"
# main.py
line: 1, column: 7, length: 5, text: mymod
token-type: namespace

line: 1, column: 13, length: 6, text: submod
token-type: namespace

line: 2, column: 0, length: 5, text: mymod
token-type: namespace

line: 2, column: 6, length: 6, text: submod
token-type: namespace

line: 2, column: 13, length: 3, text: Foo
token-type: class


# mymod.py
line: 1, column: 4, length: 7, text: version
token-type: function, token-modifiers: [declaration, definition]

line: 1, column: 17, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]


# mymod.submod.py
line: 1, column: 6, length: 3, text: Foo
token-type: class, token-modifiers: [declaration, definition]
"#,
    );
}

#[test]
fn submodule_attribute_namespace_when_intermediate_module_missing() {
    // Only mymod.submod exists, not mymod itself
    let mymod_submod_init = r#"# mymod/submod/__init__.py
class Foo: ...
"#;
    let code = r#"
import mymod.submod
mymod.submod.Foo
"#;
    assert_full_semantic_tokens(
        &[("main", code), ("mymod.submod", mymod_submod_init)],
        r#"
# main.py
line: 1, column: 13, length: 6, text: submod
token-type: namespace

line: 2, column: 6, length: 6, text: submod
token-type: namespace

line: 2, column: 13, length: 3, text: Foo
token-type: class


# mymod.submod.py
line: 1, column: 6, length: 3, text: Foo
token-type: class, token-modifiers: [declaration, definition]
"#,
    );
}

#[test]
fn try_nested_statements_test() {
    let code = r#"
try:
    class TryClass:
        def method(self): ...
except Exception as e:
    class ExceptClass: ...
else:
    def else_func(): ...
finally:
    def finally_func(): ...
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 2, column: 10, length: 8, text: TryClass
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 12, length: 6, text: method
token-type: method, token-modifiers: [declaration, definition]

line: 3, column: 19, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 4, column: 7, length: 9, text: Exception
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 20, length: 1, text: e
token-type: variable, token-modifiers: [declaration]

line: 5, column: 10, length: 11, text: ExceptClass
token-type: class, token-modifiers: [declaration, definition]

line: 7, column: 8, length: 9, text: else_func
token-type: function, token-modifiers: [declaration, definition]

line: 9, column: 8, length: 12, text: finally_func
token-type: function, token-modifiers: [declaration, definition]
"#,
    );
}

#[test]
fn with_nested_statements_test() {
    let code = r#"
with open("foo.txt") as f:
    class WithClass:
        x: int
    def with_func(): ...
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 4, text: open
token-type: function, token-modifiers: [builtin, defaultLibrary]

line: 1, column: 24, length: 1, text: f
token-type: variable, token-modifiers: [declaration]

line: 2, column: 10, length: 9, text: WithClass
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 8, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 3, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 8, length: 9, text: with_func
token-type: function, token-modifiers: [declaration, definition]
"#,
    );
}

#[test]
fn list_comprehension_variable_test() {
    let code = r#"
items = [1, 2, 3]
result = [x for x in items]
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 5, text: items
token-type: variable, token-modifiers: [declaration]

line: 2, column: 0, length: 6, text: result
token-type: variable, token-modifiers: [declaration]

line: 2, column: 10, length: 1, text: x
token-type: variable

line: 2, column: 16, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 2, column: 21, length: 5, text: items
token-type: variable
"#,
    );
}

/// Decodes the delta-encoded tokens of `main` into `(line, column, text, token type)` tuples.
fn decoded_semantic_tokens(
    code: &str,
    include_syntax_tokens: bool,
    limit_range: Option<TextRange>,
) -> Vec<(usize, usize, String, String)> {
    let (handles, state) =
        mk_multi_file_state_with_env(TestEnv::new(), &[("main", code)], Require::Exports, false);
    let tokens = state
        .transaction()
        .semantic_tokens(
            handles.get("main").unwrap(),
            limit_range,
            None,
            include_syntax_tokens,
        )
        .unwrap();
    let legend = SemanticTokensLegends::lsp_semantic_token_legends();
    let mut line = 0;
    let mut col = 0;
    tokens
        .into_iter()
        .map(|token| {
            col = match token.delta_line {
                0 => col + token.delta_start as usize,
                _ => token.delta_start as usize,
            };
            line += token.delta_line as usize;
            let text = code.lines().nth(line).unwrap()[col..col + token.length as usize].to_owned();
            let token_type = legend.token_types[token.token_type as usize]
                .as_str()
                .to_owned();
            (line, col, text, token_type)
        })
        .collect()
}

/// Clients that do not augment syntax tokens rely on the full token stream for keyword
/// highlighting, so every keyword must get a `keyword` token, and the stream must contain
/// exactly the augmenting stream plus syntax tokens. The `type` alias keyword appears
/// in both streams.
#[test]
fn full_stream_covers_keywords_and_extends_augmenting_stream_test() {
    let code = r#"import os.path as osp
from typing import Any
lazy import json
lazy from typing import Final


async def coro(x: int) -> None:
    await coro(x)
    async for item in aiter([]):
        pass
    async with open("f") as c:
        pass


def gen():
    yield 1
    yield from range(3)


class Foo:
    attr = None

    def __init__(self, a=True, b=False):
        self.a = a


def control(x):
    global G
    holder = 0

    def inner():
        nonlocal holder
        holder += 1

    if x and not x or x is None:
        pass
    elif x in [1] or x is not None or x not in []:
        pass
    else:
        pass
    for i in range(3):
        if i:
            continue
        break
    while False:
        pass
    try:
        raise ValueError("e") from None
    except ValueError as e:
        del e
    except* TypeError:
        pass
    finally:
        assert True, "msg"
    return lambda y: y


def soft(command):
    match command:
        case [x, y]:
            pass
        case _:
            pass


type Alias = list[int]
"#;
    let full = decoded_semantic_tokens(code, true, None);
    let keywords: BTreeSet<&str> = full
        .iter()
        .filter(|(_, _, _, token_type)| token_type == "keyword")
        .map(|(_, _, text, _)| text.as_str())
        .collect();
    let expected_keywords: BTreeSet<&str> = [
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "case", "class",
        "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "lazy", "match", "nonlocal", "not", "or", "pass",
        "raise", "return", "try", "type", "while", "with", "yield",
    ]
    .into_iter()
    .collect();
    assert_eq!(expected_keywords, keywords);

    let syntax_token_types = ["comment", "keyword", "number", "operator", "string"];
    let expected_augmenting: Vec<_> = full
        .into_iter()
        .filter(|(_, _, text, token_type)| {
            !syntax_token_types.contains(&token_type.as_str())
                || (token_type == "keyword" && text == "type")
        })
        .collect();
    assert_eq!(
        decoded_semantic_tokens(code, false, None),
        expected_augmenting
    );
}

#[test]
fn type_alias_keyword_test() {
    let code = r#"type Alias = int
type Generic[T] = list[T]
class Container:
    type Nested = str
type First = int; type Second = str
type(0)
def shadow():
    type = 0
    type
"#;
    for include_syntax_tokens in [false, true] {
        let tokens: Vec<_> = decoded_semantic_tokens(code, include_syntax_tokens, None)
            .into_iter()
            .filter(|(_, _, text, _)| text == "type")
            .collect();
        let expected = [
            (0, 0, "type", "keyword"),
            (1, 0, "type", "keyword"),
            (3, 4, "type", "keyword"),
            (4, 0, "type", "keyword"),
            (4, 18, "type", "keyword"),
            (5, 0, "type", "class"),
            (7, 4, "type", "variable"),
            (8, 4, "type", "variable"),
        ];
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(line, col, text, kind)| (line, col, text.to_owned(), kind.to_owned()))
            .collect();
        assert_eq!(tokens, expected);
    }
}

#[test]
fn type_alias_keyword_range_test() {
    let code = "type Alias = int";
    for include_syntax_tokens in [false, true] {
        let expected = vec![(0, 0, "type".to_owned(), "keyword".to_owned())];
        assert_eq!(
            decoded_semantic_tokens(
                code,
                include_syntax_tokens,
                Some(TextRange::new(TextSize::new(0), TextSize::new(4))),
            ),
            expected,
        );
        assert!(
            decoded_semantic_tokens(
                code,
                include_syntax_tokens,
                Some(TextRange::new(TextSize::new(4), TextSize::new(5))),
            )
            .is_empty()
        );
    }
}

#[test]
fn attribute_range_skips_classification_but_visits_receiver() {
    let code = "a.b.c";
    let (ast, errors, _) = Ast::parse(code, PySourceType::Python);
    assert!(errors.is_empty());
    for (start, end, expected_attributes, expected_tokens) in [
        (0, 1, vec![], vec!["a"]),
        (2, 3, vec!["b"], vec!["b"]),
        (4, 5, vec!["c"], vec!["c"]),
        (1, 2, vec![], vec![]),
        (2, 2, vec![], vec![]),
    ] {
        let classified = RefCell::new(Vec::new());
        let mut builder = SemanticTokenBuilder::new(
            code,
            &|_| false,
            &|_| false,
            Some(TextRange::new(TextSize::new(start), TextSize::new(end))),
            Vec::new(),
        );
        builder.process_ast(
            &ast,
            &|attr| {
                classified.borrow_mut().push(attr.attr.id.to_string());
                Some((SemanticTokenTypes::Property, Vec::new()))
            },
            &|_| Some((SemanticTokenTypes::Variable, Vec::new())),
            &|_, _| true,
            &|_, _| false,
        );
        assert_eq!(*classified.borrow(), expected_attributes);
        let tokens: Vec<_> = builder
            .all_tokens_sorted()
            .iter()
            .map(|token| &code[token.range.start().to_usize()..token.range.end().to_usize()])
            .collect();
        assert_eq!(tokens, expected_tokens);
    }
}

#[test]
fn enum_member_on_expression_receiver_test() {
    let code = r#"
from enum import Enum

class E(Enum):
    A = 1
    B = 2

def make() -> E: ...
es: list[E] = []
make().A
es[0].A
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 4, text: enum
token-type: namespace

line: 1, column: 17, length: 4, text: Enum
token-type: enum

line: 3, column: 6, length: 1, text: E
token-type: enum, token-modifiers: [declaration, definition]

line: 3, column: 8, length: 4, text: Enum
token-type: enum

line: 4, column: 4, length: 1, text: A
token-type: enumMember, token-modifiers: [declaration]

line: 5, column: 4, length: 1, text: B
token-type: enumMember, token-modifiers: [declaration]

line: 7, column: 4, length: 4, text: make
token-type: function, token-modifiers: [declaration, definition]

line: 7, column: 14, length: 1, text: E
token-type: enum

line: 8, column: 0, length: 2, text: es
token-type: variable, token-modifiers: [declaration]

line: 8, column: 4, length: 4, text: list
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 8, column: 9, length: 1, text: E
token-type: enum

line: 9, column: 0, length: 4, text: make
token-type: function

line: 9, column: 7, length: 1, text: A
token-type: enumMember

line: 10, column: 0, length: 2, text: es
token-type: variable

line: 10, column: 6, length: 1, text: A
token-type: enumMember
"#,
    );
}

// `属性` has no letter case, so it is not a constant name.
#[test]
fn caseless_name_is_not_constant_test() {
    let code = r#"
属性 = 1
CONST = 2
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 2, text: 属性
token-type: variable, token-modifiers: [declaration]

line: 2, column: 0, length: 5, text: CONST
token-type: variable, token-modifiers: [declaration, readonly]
"#,
    );
}

// Names declared `Final` are readonly.
#[test]
fn final_name_is_readonly_test() {
    let code = r#"
from typing import Final
module_final: Final = 1
parametrized_final: Final[int] = 2
class C:
    class_final: Final = 3
    def __init__(self) -> None:
        self.instance_final: Final = 4
module_final
C.class_final
C().instance_final
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 0, length: 12, text: module_final
token-type: variable, token-modifiers: [declaration, readonly]

line: 2, column: 14, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 3, column: 0, length: 18, text: parametrized_final
token-type: variable, token-modifiers: [declaration, readonly]

line: 3, column: 20, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 3, column: 26, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 6, length: 1, text: C
token-type: class, token-modifiers: [declaration, definition]

line: 5, column: 4, length: 11, text: class_final
token-type: variable, token-modifiers: [declaration, readonly]

line: 5, column: 17, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 6, column: 8, length: 8, text: __init__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 6, column: 17, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 7, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 7, column: 13, length: 14, text: instance_final
token-type: property, token-modifiers: [declaration, readonly]

line: 7, column: 29, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 8, column: 0, length: 12, text: module_final
token-type: variable, token-modifiers: [readonly]

line: 9, column: 0, length: 1, text: C
token-type: class

line: 9, column: 2, length: 11, text: class_final
token-type: property, token-modifiers: [readonly]

line: 10, column: 0, length: 1, text: C
token-type: class

line: 10, column: 4, length: 14, text: instance_final
token-type: property, token-modifiers: [readonly]
"#,
    );
}

// A `@final` decoration forbids overrides, but it does not make a property readonly.
#[test]
fn final_decorated_property_is_not_readonly_test() {
    let code = r#"
from typing import final
class C:
    @final
    @property
    def p(self) -> int: ...
    @p.setter
    def p(self, value: int) -> None: ...
C().p
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 5, text: final
token-type: function, token-modifiers: [defaultLibrary]

line: 2, column: 6, length: 1, text: C
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 5, length: 5, text: final
token-type: function, token-modifiers: [decorator, defaultLibrary]

line: 4, column: 5, length: 8, text: property
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 5, column: 8, length: 1, text: p
token-type: property, token-modifiers: [declaration, definition]

line: 5, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 5, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 5, length: 1, text: p
token-type: property, token-modifiers: [decorator]

line: 6, column: 7, length: 6, text: setter
token-type: method, token-modifiers: [decorator]

line: 7, column: 8, length: 1, text: p
token-type: property, token-modifiers: [declaration, definition]

line: 7, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 7, column: 16, length: 5, text: value
token-type: parameter, token-modifiers: [declaration]

line: 7, column: 23, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 8, column: 0, length: 1, text: C
token-type: class

line: 8, column: 4, length: 1, text: p
token-type: property
"#,
    );
}

// An import alias of a constant stays readonly.
#[test]
fn renamed_import_of_constant_is_readonly_test() {
    let lib = r#"
from typing import Final
MAX_SIZE = 1
module_final: Final = 2
ANNOTATED_MAX: int = 3
"#;
    let code = r#"
from lib import MAX_SIZE as max_size, module_final as renamed_final
from lib import ANNOTATED_MAX as annotated_max
max_size
renamed_final
annotated_max
"#;
    assert_full_semantic_tokens(
        &[("lib", lib), ("main", code)],
        r#"
# lib.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 0, length: 8, text: MAX_SIZE
token-type: variable, token-modifiers: [declaration, readonly]

line: 3, column: 0, length: 12, text: module_final
token-type: variable, token-modifiers: [declaration, readonly]

line: 3, column: 14, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 4, column: 0, length: 13, text: ANNOTATED_MAX
token-type: variable, token-modifiers: [declaration, readonly]

line: 4, column: 15, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]


# main.py
line: 1, column: 5, length: 3, text: lib
token-type: namespace

line: 1, column: 16, length: 8, text: MAX_SIZE
token-type: variable, token-modifiers: [readonly]

line: 1, column: 28, length: 8, text: max_size
token-type: variable, token-modifiers: [readonly]

line: 1, column: 38, length: 12, text: module_final
token-type: variable, token-modifiers: [readonly]

line: 1, column: 54, length: 13, text: renamed_final
token-type: variable, token-modifiers: [readonly]

line: 2, column: 5, length: 3, text: lib
token-type: namespace

line: 2, column: 16, length: 13, text: ANNOTATED_MAX
token-type: variable, token-modifiers: [readonly]

line: 2, column: 33, length: 13, text: annotated_max
token-type: variable, token-modifiers: [readonly]

line: 3, column: 0, length: 8, text: max_size
token-type: variable, token-modifiers: [readonly]

line: 4, column: 0, length: 13, text: renamed_final
token-type: variable, token-modifiers: [readonly]

line: 5, column: 0, length: 13, text: annotated_max
token-type: variable, token-modifiers: [readonly]
"#,
    );
}

// An attribute access of a constant is readonly.
#[test]
fn constant_attribute_is_readonly_test() {
    let code = r#"
class C:
    CONST = 1
    def __init__(self) -> None:
        self.INSTANCE_CONST = 2
        self.regular = 3
C.CONST
C().INSTANCE_CONST
C().regular
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: C
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 4, length: 5, text: CONST
token-type: variable, token-modifiers: [declaration, readonly]

line: 3, column: 8, length: 8, text: __init__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 3, column: 17, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 4, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 4, column: 13, length: 14, text: INSTANCE_CONST
token-type: property, token-modifiers: [declaration, readonly]

line: 5, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 5, column: 13, length: 7, text: regular
token-type: property, token-modifiers: [declaration]

line: 6, column: 0, length: 1, text: C
token-type: class

line: 6, column: 2, length: 5, text: CONST
token-type: property, token-modifiers: [readonly]

line: 7, column: 0, length: 1, text: C
token-type: class

line: 7, column: 4, length: 14, text: INSTANCE_CONST
token-type: property, token-modifiers: [readonly]

line: 8, column: 0, length: 1, text: C
token-type: class

line: 8, column: 4, length: 7, text: regular
token-type: property
"#,
    );
}

// The declaration of a property is a property, not a method.
#[test]
fn property_declaration_test() {
    let code = r#"
from functools import cached_property
class C:
    @property
    def p(self) -> int: ...
    @p.setter
    def p(self, value: int) -> None: ...
    @cached_property
    def q(self) -> int: ...
    def m(self) -> int: ...
C().p
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 9, text: functools
token-type: namespace

line: 1, column: 22, length: 15, text: cached_property
token-type: class

line: 2, column: 6, length: 1, text: C
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 5, length: 8, text: property
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 4, column: 8, length: 1, text: p
token-type: property, token-modifiers: [declaration, definition]

line: 4, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 4, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 5, length: 1, text: p
token-type: property, token-modifiers: [decorator]

line: 5, column: 7, length: 6, text: setter
token-type: method, token-modifiers: [decorator]

line: 6, column: 8, length: 1, text: p
token-type: property, token-modifiers: [declaration, definition]

line: 6, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 6, column: 16, length: 5, text: value
token-type: parameter, token-modifiers: [declaration]

line: 6, column: 23, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 5, length: 15, text: cached_property
token-type: class, token-modifiers: [decorator]

line: 8, column: 8, length: 1, text: q
token-type: property, token-modifiers: [declaration, definition, readonly]

line: 8, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 8, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 9, column: 8, length: 1, text: m
token-type: method, token-modifiers: [declaration, definition]

line: 9, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 9, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 10, column: 0, length: 1, text: C
token-type: class

line: 10, column: 4, length: 1, text: p
token-type: property
"#,
    );
}

#[test]
fn readonly_property_test() {
    let code = r#"
from functools import cached_property

class Box:
    field: int

    @property
    def label(self) -> str:
        return "box"

    @property
    def size(self) -> int:
        return 1

    @size.setter
    def size(self, value: int) -> None: ...

    @cached_property
    def area(self) -> int:
        return 1

box = Box()
box.field
box.label
box.size
box.area
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 9, text: functools
token-type: namespace

line: 1, column: 22, length: 15, text: cached_property
token-type: class

line: 3, column: 6, length: 3, text: Box
token-type: class, token-modifiers: [declaration, definition]

line: 4, column: 4, length: 5, text: field
token-type: variable, token-modifiers: [declaration]

line: 4, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 5, length: 8, text: property
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 7, column: 8, length: 5, text: label
token-type: property, token-modifiers: [declaration, definition, readonly]

line: 7, column: 14, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 7, column: 23, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 10, column: 5, length: 8, text: property
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 11, column: 8, length: 4, text: size
token-type: property, token-modifiers: [declaration, definition]

line: 11, column: 13, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 11, column: 22, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 14, column: 5, length: 4, text: size
token-type: property, token-modifiers: [decorator]

line: 14, column: 10, length: 6, text: setter
token-type: method, token-modifiers: [decorator]

line: 15, column: 8, length: 4, text: size
token-type: property, token-modifiers: [declaration, definition]

line: 15, column: 13, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 15, column: 19, length: 5, text: value
token-type: parameter, token-modifiers: [declaration]

line: 15, column: 26, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 17, column: 5, length: 15, text: cached_property
token-type: class, token-modifiers: [decorator]

line: 18, column: 8, length: 4, text: area
token-type: property, token-modifiers: [declaration, definition, readonly]

line: 18, column: 13, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 18, column: 22, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 21, column: 0, length: 3, text: box
token-type: variable, token-modifiers: [declaration]

line: 21, column: 6, length: 3, text: Box
token-type: class

line: 22, column: 0, length: 3, text: box
token-type: variable

line: 22, column: 4, length: 5, text: field
token-type: property

line: 23, column: 0, length: 3, text: box
token-type: variable

line: 23, column: 4, length: 5, text: label
token-type: property, token-modifiers: [readonly]

line: 24, column: 0, length: 3, text: box
token-type: variable

line: 24, column: 4, length: 4, text: size
token-type: property

line: 25, column: 0, length: 3, text: box
token-type: variable

line: 25, column: 4, length: 4, text: area
token-type: property, token-modifiers: [readonly]
"#,
    );
}

#[test]
fn readonly_property_renamed_import_test() {
    let code = r#"
from functools import cached_property as cp

class Box:
    @cp
    def area(self) -> int:
        return 1
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 9, text: functools
token-type: namespace

line: 1, column: 22, length: 15, text: cached_property
token-type: class

line: 1, column: 41, length: 2, text: cp
token-type: class

line: 3, column: 6, length: 3, text: Box
token-type: class, token-modifiers: [declaration, definition]

line: 4, column: 5, length: 2, text: cp
token-type: class, token-modifiers: [decorator]

line: 5, column: 8, length: 4, text: area
token-type: property, token-modifiers: [declaration, definition, readonly]

line: 5, column: 13, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 5, column: 22, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]
"#,
    );
}

#[test]
fn readonly_property_setter_in_if_test() {
    let code = r#"
class Box:
    @property
    def value(self) -> int:
        return 1

    if True:
        @value.setter
        def value(self, v: int) -> None:
            pass

box = Box()
box.value
box.value = 2
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 3, text: Box
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 5, length: 8, text: property
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 3, column: 8, length: 5, text: value
token-type: property, token-modifiers: [declaration, definition]

line: 3, column: 14, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 23, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 9, length: 5, text: value
token-type: property, token-modifiers: [decorator]

line: 7, column: 15, length: 6, text: setter
token-type: method, token-modifiers: [decorator]

line: 8, column: 12, length: 5, text: value
token-type: property, token-modifiers: [declaration, definition]

line: 8, column: 18, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 8, column: 24, length: 1, text: v
token-type: parameter, token-modifiers: [declaration]

line: 8, column: 27, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 11, column: 0, length: 3, text: box
token-type: variable, token-modifiers: [declaration]

line: 11, column: 6, length: 3, text: Box
token-type: class

line: 12, column: 0, length: 3, text: box
token-type: variable

line: 12, column: 4, length: 5, text: value
token-type: property

line: 13, column: 0, length: 3, text: box
token-type: variable

line: 13, column: 4, length: 5, text: value
token-type: property
"#,
    );
}

#[test]
fn readonly_property_edge_cases_test() {
    let code = r#"
import functools

class Box:
    @property
    def label(self) -> str:
        return "box"

class Big(Box):
    pass

class Writable(Box):
    @Box.label.setter
    def label(self, value: str) -> None: ...

class Crate:
    label: str

class Cached:
    @functools.cached_property
    def area(self) -> int:
        return 1

def f(big: Big, writable: Writable, x: Box | Crate, cached: Cached) -> None:
    big.label
    writable.label
    x.label
    cached.area
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 9, text: functools
token-type: namespace

line: 3, column: 6, length: 3, text: Box
token-type: class, token-modifiers: [declaration, definition]

line: 4, column: 5, length: 8, text: property
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 5, column: 8, length: 5, text: label
token-type: property, token-modifiers: [declaration, definition, readonly]

line: 5, column: 14, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 5, column: 23, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 8, column: 6, length: 3, text: Big
token-type: class, token-modifiers: [declaration, definition]

line: 8, column: 10, length: 3, text: Box
token-type: class

line: 11, column: 6, length: 8, text: Writable
token-type: class, token-modifiers: [declaration, definition]

line: 11, column: 15, length: 3, text: Box
token-type: class

line: 12, column: 5, length: 3, text: Box
token-type: class, token-modifiers: [decorator]

line: 12, column: 9, length: 5, text: label
token-type: method, token-modifiers: [decorator]

line: 12, column: 15, length: 6, text: setter
token-type: method, token-modifiers: [decorator]

line: 13, column: 8, length: 5, text: label
token-type: property, token-modifiers: [declaration, definition]

line: 13, column: 14, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 13, column: 20, length: 5, text: value
token-type: parameter, token-modifiers: [declaration]

line: 13, column: 27, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 15, column: 6, length: 5, text: Crate
token-type: class, token-modifiers: [declaration, definition]

line: 16, column: 4, length: 5, text: label
token-type: variable, token-modifiers: [declaration]

line: 16, column: 11, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 18, column: 6, length: 6, text: Cached
token-type: class, token-modifiers: [declaration, definition]

line: 19, column: 5, length: 9, text: functools
token-type: namespace, token-modifiers: [decorator]

line: 19, column: 15, length: 15, text: cached_property
token-type: class, token-modifiers: [decorator]

line: 20, column: 8, length: 4, text: area
token-type: property, token-modifiers: [declaration, definition, readonly]

line: 20, column: 13, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 20, column: 22, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 23, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 23, column: 6, length: 3, text: big
token-type: parameter, token-modifiers: [declaration]

line: 23, column: 11, length: 3, text: Big
token-type: class

line: 23, column: 16, length: 8, text: writable
token-type: parameter, token-modifiers: [declaration]

line: 23, column: 26, length: 8, text: Writable
token-type: class

line: 23, column: 36, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 23, column: 39, length: 3, text: Box
token-type: class

line: 23, column: 45, length: 5, text: Crate
token-type: class

line: 23, column: 52, length: 6, text: cached
token-type: parameter, token-modifiers: [declaration]

line: 23, column: 60, length: 6, text: Cached
token-type: class

line: 24, column: 4, length: 3, text: big
token-type: parameter

line: 24, column: 8, length: 5, text: label
token-type: property, token-modifiers: [readonly]

line: 25, column: 4, length: 8, text: writable
token-type: parameter

line: 25, column: 13, length: 5, text: label
token-type: property

line: 26, column: 4, length: 1, text: x
token-type: parameter

line: 26, column: 6, length: 5, text: label
token-type: property

line: 27, column: 4, length: 6, text: cached
token-type: parameter

line: 27, column: 11, length: 4, text: area
token-type: property, token-modifiers: [readonly]
"#,
    );
}

#[test]
fn readonly_property_access_paths_test() {
    let code = r#"
from collections.abc import Callable

class Base:
    @property
    def callback(self) -> Callable[[], int]:
        return lambda: 1

    @property
    def factory(self) -> type[int]:
        return int

    @property
    def label(self) -> str:
        return "base"

    @property
    def writable(self) -> int:
        return 1

    @writable.setter
    def writable(self, value: int) -> None:
        pass

class Child(Base):
    @Base.label.setter
    def label(self, value: str) -> None:
        pass

    def read(self) -> None:
        super().label
        super().writable
        super().callback

class Field:
    callback: Callable[[], int]
    factory: type[int]

def read(base: Base, mixed: Base | Field, child: Child) -> None:
    base.callback
    base.factory
    base.label
    mixed.callback
    mixed.factory
    child.label
"#;
    let (handles, state) =
        mk_multi_file_state_with_env(TestEnv::new(), &[("main", code)], Require::Exports, true);
    let legend = SemanticTokensLegends::lsp_semantic_token_legends();
    let modifier_legend = SemanticTokensLegends::new();
    for (access, kind, readonly) in [
        ("base.callback", "property", true),
        ("base.factory", "property", true),
        ("base.label", "property", true),
        ("mixed.callback", "method", false),
        ("mixed.factory", "class", false),
        ("child.label", "property", false),
        ("super().label", "property", true),
        ("super().writable", "property", false),
        ("super().callback", "property", true),
    ] {
        let attribute = access.rsplit('.').next().unwrap();
        let start = code.rfind(access).unwrap() + access.len() - attribute.len();
        let range = TextRange::at(
            TextSize::new(start as u32),
            TextSize::new(attribute.len() as u32),
        );
        let tokens = state
            .transaction()
            .semantic_tokens(handles.get("main").unwrap(), Some(range), None, false)
            .unwrap();
        assert_eq!(tokens.len(), 1, "{access}");
        assert_eq!(
            legend.token_types[tokens[0].token_type as usize].as_str(),
            kind,
            "{access}",
        );
        assert_eq!(
            modifier_legend
                .get_modifiers(tokens[0].token_modifiers_bitset)
                .iter()
                .any(|modifier| modifier.as_str() == "readonly"),
            readonly,
            "{access}",
        );
    }
}

// An explicit `TypeAlias` is a type, like other type aliases.
#[test]
fn explicit_type_alias_test() {
    let code = r#"
from typing import TypeAlias
Alias: TypeAlias = int | str
x: Alias
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 9, text: TypeAlias
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 0, length: 5, text: Alias
token-type: type, token-modifiers: [declaration]

line: 2, column: 7, length: 9, text: TypeAlias
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 25, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 3, column: 3, length: 5, text: Alias
token-type: type
"#,
    );
}

// An alias of an overloaded or generic function is a function, like an alias of a plain function.
#[test]
fn overloaded_function_alias_test() {
    let code = r#"
from typing import overload
@overload
def f(x: int) -> int: ...
@overload
def f(x: str) -> str: ...
def f(x: int | str) -> int | str: return x
def g() -> None: ...
f_alias = f
g_alias = g
def h[T](x: T) -> T: return x
h_alias = h
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 8, text: overload
token-type: function, token-modifiers: [defaultLibrary]

line: 2, column: 1, length: 8, text: overload
token-type: function, token-modifiers: [decorator, defaultLibrary]

line: 3, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 3, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 3, column: 9, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 17, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 1, length: 8, text: overload
token-type: function, token-modifiers: [decorator, defaultLibrary]

line: 5, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 5, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 5, column: 9, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 17, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 6, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 6, column: 9, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 15, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 23, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 29, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 41, length: 1, text: x
token-type: parameter

line: 7, column: 4, length: 1, text: g
token-type: function, token-modifiers: [declaration, definition]

line: 8, column: 0, length: 7, text: f_alias
token-type: function, token-modifiers: [declaration]

line: 8, column: 10, length: 1, text: f
token-type: function

line: 9, column: 0, length: 7, text: g_alias
token-type: function, token-modifiers: [declaration]

line: 9, column: 10, length: 1, text: g
token-type: function

line: 10, column: 4, length: 1, text: h
token-type: function, token-modifiers: [declaration, definition]

line: 10, column: 6, length: 1, text: T
token-type: typeParameter, token-modifiers: [declaration]

line: 10, column: 9, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 10, column: 12, length: 1, text: T
token-type: typeParameter

line: 10, column: 18, length: 1, text: T
token-type: typeParameter

line: 10, column: 28, length: 1, text: x
token-type: parameter

line: 11, column: 0, length: 7, text: h_alias
token-type: function, token-modifiers: [declaration]

line: 11, column: 10, length: 1, text: h
token-type: function
"#,
    );
}

// A module-level variable accessed through its module is a variable, not a property.
#[test]
fn module_variable_attribute_test() {
    let lib = r#"
from typing import Final
value = 1
CONST = 2
final_value: Final = 3
"#;
    let code = r#"
import lib
lib.value
lib.CONST
lib.final_value
"#;
    assert_full_semantic_tokens(
        &[("lib", lib), ("main", code)],
        r#"
# lib.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 0, length: 5, text: value
token-type: variable, token-modifiers: [declaration]

line: 3, column: 0, length: 5, text: CONST
token-type: variable, token-modifiers: [declaration, readonly]

line: 4, column: 0, length: 11, text: final_value
token-type: variable, token-modifiers: [declaration, readonly]

line: 4, column: 13, length: 5, text: Final
token-type: class, token-modifiers: [defaultLibrary]


# main.py
line: 1, column: 7, length: 3, text: lib
token-type: namespace

line: 2, column: 0, length: 3, text: lib
token-type: namespace

line: 2, column: 4, length: 5, text: value
token-type: variable

line: 3, column: 0, length: 3, text: lib
token-type: namespace

line: 3, column: 4, length: 5, text: CONST
token-type: variable, token-modifiers: [readonly]

line: 4, column: 0, length: 3, text: lib
token-type: namespace

line: 4, column: 4, length: 11, text: final_value
token-type: variable, token-modifiers: [readonly]
"#,
    );
}

// Names that do not resolve get no token.
#[test]
fn unresolved_names_test() {
    let code = r#"
from typing import Any
from not_module import a as b
from typing import not_exist
class C: ...
def f(x: Any, y) -> None:
    x.attr
    y.attr
    C().missing
import missing.mod as m
"#;
    let tokens: Vec<_> = decoded_semantic_tokens(code, false, None)
        .into_iter()
        .map(|(line, _, text, token_type)| format!("{line} {text}: {token_type}"))
        .collect();
    assert_eq!(
        tokens,
        [
            "1 typing: namespace",
            "1 Any: class",
            "3 typing: namespace",
            "4 C: class",
            "5 f: function",
            "5 x: parameter",
            "5 Any: class",
            "5 y: parameter",
            "6 x: parameter",
            "7 y: parameter",
            "8 C: class",
        ]
    );
}

// Each component of a dotted module name gets its own token.
#[test]
fn dotted_module_name_test() {
    let code = r#"
import os.path
from os.path import join
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 2, text: os
token-type: namespace

line: 1, column: 10, length: 4, text: path
token-type: namespace

line: 2, column: 5, length: 2, text: os
token-type: namespace

line: 2, column: 8, length: 4, text: path
token-type: namespace

line: 2, column: 20, length: 4, text: join
token-type: function
"#,
    );
}

// Each component of a relative or aliased module name gets its own token. A dotted name with
// whitespace around a dot gets one token.
#[test]
fn module_name_resolution_test() {
    let code = r#"
from .sub import x
import os.path as p
import os . path
"#;
    assert_full_semantic_tokens(
        &[("pkg", ""), ("pkg.sub", "x = 1\n"), ("pkg.main", code)],
        r#"
# pkg.py

# pkg.sub.py
line: 0, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]


# pkg.main.py
line: 1, column: 6, length: 3, text: sub
token-type: namespace

line: 1, column: 17, length: 1, text: x
token-type: variable

line: 2, column: 7, length: 2, text: os
token-type: namespace

line: 2, column: 10, length: 4, text: path
token-type: namespace

line: 2, column: 18, length: 1, text: p
token-type: namespace

line: 3, column: 7, length: 9, text: os . path
token-type: namespace
"#,
    );
}

// Names inside string annotations and `cast` type strings get tokens. Names inside other
// strings do not.
#[test]
fn string_annotation_test() {
    let code = r#"
from typing import cast
class Box: ...
x: "Box" = Box()
y: "list[Box]" = []
z = cast("Box", object())
logger = "Box.attr"
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 4, text: cast
token-type: function, token-modifiers: [defaultLibrary]

line: 2, column: 6, length: 3, text: Box
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 3, column: 4, length: 3, text: Box
token-type: class

line: 3, column: 11, length: 3, text: Box
token-type: class

line: 4, column: 0, length: 1, text: y
token-type: variable, token-modifiers: [declaration]

line: 4, column: 4, length: 4, text: list
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 9, length: 3, text: Box
token-type: class

line: 5, column: 0, length: 1, text: z
token-type: variable, token-modifiers: [declaration]

line: 5, column: 4, length: 4, text: cast
token-type: function, token-modifiers: [defaultLibrary]

line: 5, column: 10, length: 3, text: Box
token-type: class

line: 5, column: 16, length: 6, text: object
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 0, length: 6, text: logger
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

// Attributes in a forward reference get the same tokens as in an annotation without quotes.
#[test]
fn string_annotation_attribute_test() {
    let code = r#"
import mod
import collections.abc
from typing import cast
x: "mod.Box"
y: "list[mod.Box]"
z = cast("mod.Box", object())
w: "collections.abc.Sequence[int]"
u: mod.Box
"#;
    assert_full_semantic_tokens(
        &[("main", code), ("mod", "class Box: ...\n")],
        r#"
# main.py
line: 1, column: 7, length: 3, text: mod
token-type: namespace

line: 2, column: 7, length: 11, text: collections
token-type: namespace

line: 2, column: 19, length: 3, text: abc
token-type: namespace

line: 3, column: 5, length: 6, text: typing
token-type: namespace

line: 3, column: 19, length: 4, text: cast
token-type: function, token-modifiers: [defaultLibrary]

line: 4, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 4, column: 4, length: 3, text: mod
token-type: namespace

line: 4, column: 8, length: 3, text: Box
token-type: class

line: 5, column: 0, length: 1, text: y
token-type: variable, token-modifiers: [declaration]

line: 5, column: 4, length: 4, text: list
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 9, length: 3, text: mod
token-type: namespace

line: 5, column: 13, length: 3, text: Box
token-type: class

line: 6, column: 0, length: 1, text: z
token-type: variable, token-modifiers: [declaration]

line: 6, column: 4, length: 4, text: cast
token-type: function, token-modifiers: [defaultLibrary]

line: 6, column: 10, length: 3, text: mod
token-type: namespace

line: 6, column: 14, length: 3, text: Box
token-type: class

line: 6, column: 20, length: 6, text: object
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 0, length: 1, text: w
token-type: variable, token-modifiers: [declaration]

line: 7, column: 4, length: 11, text: collections
token-type: namespace

line: 7, column: 16, length: 3, text: abc
token-type: namespace

line: 7, column: 20, length: 8, text: Sequence
token-type: class, token-modifiers: [defaultLibrary]

line: 7, column: 29, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 8, column: 0, length: 1, text: u
token-type: variable, token-modifiers: [declaration]

line: 8, column: 3, length: 3, text: mod
token-type: namespace

line: 8, column: 7, length: 3, text: Box
token-type: class


# mod.py
line: 0, column: 6, length: 3, text: Box
token-type: class, token-modifiers: [declaration, definition]
"#,
    );
}

// Tokens must not overlap, so the string token is split around the names in a forward reference.
#[test]
fn string_annotation_with_syntax_tokens_test() {
    let code = r#"
class Box: ...
x: "list[Box]"
"#;
    let tokens: Vec<_> = decoded_semantic_tokens(code, true, None)
        .into_iter()
        .filter(|(line, ..)| *line == 2)
        .map(|(_, _, text, token_type)| format!("{text}: {token_type}"))
        .collect();
    assert_eq!(
        tokens,
        [
            "x: variable",
            ":: operator",
            "\": string",
            "list: class",
            "[: string",
            "Box: class",
            "]\": string",
        ]
    );
}

// A string inside a string annotation is also a forward reference, so its names get tokens.
#[test]
fn nested_string_annotation_test() {
    let code = r#"
class Box: ...
x: "list['Box']"
"#;
    let tokens: Vec<_> = decoded_semantic_tokens(code, true, None)
        .into_iter()
        .filter(|(line, ..)| *line == 2)
        .map(|(_, _, text, token_type)| format!("{text}: {token_type}"))
        .collect();
    assert_eq!(
        tokens,
        [
            "x: variable",
            ":: operator",
            "\": string",
            "list: class",
            "[': string",
            "Box: class",
            "']\": string",
        ]
    );
}

// A dictionary key in a type position is a field name, not a forward reference, so it gets no
// token.
#[test]
fn inline_typed_dict_key_test() {
    let code = r#"
from typing import TypedDict
as_var = 2
td: TypedDict[{"as_var": int}]
"#;
    let tokens: Vec<_> = decoded_semantic_tokens(code, false, None)
        .into_iter()
        .filter(|(line, ..)| *line == 3)
        .map(|(_, _, text, token_type)| format!("{text}: {token_type}"))
        .collect();
    assert_eq!(tokens, ["td: variable", "TypedDict: class", "int: class"]);
}

// Implicit module globals such as `__debug__` and `__name__` are constants. A string with the
// same text is not a name, so it gets no token.
#[test]
fn implicit_module_global_test() {
    let code = r#"
__debug__
__name__
__file__
if __name__ == "__main__":
    print(__name__, "__name__")
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 9, text: __debug__
token-type: variable, token-modifiers: [builtin, defaultLibrary, readonly]

line: 2, column: 0, length: 8, text: __name__
token-type: variable, token-modifiers: [builtin, defaultLibrary, readonly]

line: 3, column: 0, length: 8, text: __file__
token-type: variable, token-modifiers: [builtin, defaultLibrary, readonly]

line: 4, column: 3, length: 8, text: __name__
token-type: variable, token-modifiers: [builtin, defaultLibrary, readonly]

line: 5, column: 4, length: 5, text: print
token-type: function, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 10, length: 8, text: __name__
token-type: variable, token-modifiers: [builtin, defaultLibrary, readonly]
"#,
    );
}

// Keyword attributes in class patterns are properties.
#[test]
fn class_pattern_keyword_test() {
    let code = r#"
from dataclasses import dataclass
@dataclass
class P:
    x: int
def f(p: P) -> None:
    match p:
        case P(x=1):
            pass
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 11, text: dataclasses
token-type: namespace

line: 1, column: 24, length: 9, text: dataclass
token-type: function

line: 2, column: 1, length: 9, text: dataclass
token-type: function, token-modifiers: [decorator]

line: 3, column: 6, length: 1, text: P
token-type: class, token-modifiers: [declaration, definition]

line: 4, column: 4, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 4, column: 7, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 5, column: 6, length: 1, text: p
token-type: parameter, token-modifiers: [declaration]

line: 5, column: 9, length: 1, text: P
token-type: class

line: 6, column: 10, length: 1, text: p
token-type: parameter

line: 7, column: 13, length: 1, text: P
token-type: class

line: 7, column: 15, length: 1, text: x
token-type: property
"#,
    );
}

// Escape sequences get tokens when the client augments syntax tokens. A raw string has none.
#[test]
fn escape_sequence_with_augmenting_client_test() {
    let code = r#"
s = "a\tb"
r = r"a\tb"
b = b"\x00"
f = f"{s}\n"
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 1, text: s
token-type: variable, token-modifiers: [declaration]

line: 1, column: 6, length: 2, text: \t
token-type: string, token-modifiers: [escapeSequence]

line: 2, column: 0, length: 1, text: r
token-type: variable, token-modifiers: [declaration]

line: 3, column: 0, length: 1, text: b
token-type: variable, token-modifiers: [declaration]

line: 3, column: 6, length: 4, text: \x00
token-type: string, token-modifiers: [escapeSequence]

line: 4, column: 0, length: 1, text: f
token-type: variable, token-modifiers: [declaration]

line: 4, column: 7, length: 1, text: s
token-type: variable

line: 4, column: 9, length: 2, text: \n
token-type: string, token-modifiers: [escapeSequence]
"#,
    );
}

// A function that the solver special-cases is a function when accessed through its module.
#[test]
fn special_cased_module_function_test() {
    let code = r#"
import dataclasses
dataclasses.field()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 11, text: dataclasses
token-type: namespace

line: 2, column: 0, length: 11, text: dataclasses
token-type: namespace

line: 2, column: 12, length: 5, text: field
token-type: function
"#,
    );
}

// A method whose decorator returns a callable object is a method.
#[test]
fn decorated_method_call_test() {
    let code = r#"
from functools import lru_cache
class A:
    @lru_cache
    def m(self) -> int: return 1
A().m()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 9, text: functools
token-type: namespace

line: 1, column: 22, length: 9, text: lru_cache
token-type: function

line: 2, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 5, length: 9, text: lru_cache
token-type: function, token-modifiers: [decorator]

line: 4, column: 8, length: 1, text: m
token-type: method, token-modifiers: [declaration, definition]

line: 4, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 4, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 0, length: 1, text: A
token-type: class

line: 5, column: 4, length: 1, text: m
token-type: method
"#,
    );
}

// A parameter stays a parameter after the body assigns to it.
#[test]
fn reassigned_parameter_test() {
    let code = r#"
def f(x):
    x = str(x)
    return x
def g(x):
    [x for x in "ab"]
    def h():
        x = 1
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 1, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 4, length: 1, text: x
token-type: parameter

line: 2, column: 8, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 12, length: 1, text: x
token-type: parameter

line: 3, column: 11, length: 1, text: x
token-type: parameter

line: 4, column: 4, length: 1, text: g
token-type: function, token-modifiers: [declaration, definition]

line: 4, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 5, column: 5, length: 1, text: x
token-type: variable

line: 5, column: 11, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 6, column: 8, length: 1, text: h
token-type: function, token-modifiers: [declaration, definition]

line: 7, column: 8, length: 1, text: x
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

// `cls` has its own modifier, like Pylance's `clsParameter` token type.
#[test]
fn cls_parameter_test() {
    let code = r#"
class A:
    @classmethod
    def create(cls) -> None:
        cls
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 5, length: 11, text: classmethod
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 3, column: 8, length: 6, text: create
token-type: method, token-modifiers: [declaration, definition]

line: 3, column: 15, length: 3, text: cls
token-type: parameter, token-modifiers: [clsParameter, declaration]

line: 4, column: 8, length: 3, text: cls
token-type: parameter, token-modifiers: [clsParameter]
"#,
    );
}

// Every kind of type alias is a type.
#[test]
fn type_alias_kind_test() {
    let code = r#"
from typing import Literal
Mode = Literal["a", "b"]
IntOrStr = int | str
type New = int
def f(m: Mode, i: IntOrStr, n: New) -> None: ...
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 7, text: Literal
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 0, length: 4, text: Mode
token-type: type, token-modifiers: [declaration]

line: 2, column: 7, length: 7, text: Literal
token-type: class, token-modifiers: [defaultLibrary]

line: 3, column: 0, length: 8, text: IntOrStr
token-type: type, token-modifiers: [declaration]

line: 3, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 17, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 0, length: 4, text: type
token-type: keyword

line: 4, column: 5, length: 3, text: New
token-type: type, token-modifiers: [declaration]

line: 4, column: 11, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 5, column: 6, length: 1, text: m
token-type: parameter, token-modifiers: [declaration]

line: 5, column: 9, length: 4, text: Mode
token-type: type

line: 5, column: 15, length: 1, text: i
token-type: parameter, token-modifiers: [declaration]

line: 5, column: 18, length: 8, text: IntOrStr
token-type: type

line: 5, column: 28, length: 1, text: n
token-type: parameter, token-modifiers: [declaration]

line: 5, column: 31, length: 3, text: New
token-type: type
"#,
    );
}

// A dunder method has the `magicFunction` modifier, like Pylance's `magicFunction` token type.
#[test]
fn dunder_method_test() {
    let code = r#"
class A:
    def __str__(self) -> str:
        return ""
A().__str__()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 7, text: __str__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 2, column: 16, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 2, column: 25, length: 3, text: str
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 4, column: 0, length: 1, text: A
token-type: class

line: 4, column: 4, length: 7, text: __str__
token-type: method, token-modifiers: [magicFunction]
"#,
    );
}

// A keyword at a call site has the `keywordArgument` modifier.
#[test]
fn keyword_argument_test() {
    let code = r#"
def f(x: int) -> None: ...
f(x=1)
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 1, column: 6, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 1, column: 9, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 0, length: 1, text: f
token-type: function

line: 2, column: 2, length: 1, text: x
token-type: parameter, token-modifiers: [keywordArgument]
"#,
    );
}

// A name used as a decorator has the `decorator` modifier.
#[test]
fn decorator_name_test() {
    let code = r#"
import functools
from dataclasses import dataclass
@dataclass(frozen=True)
class A:
    @staticmethod
    @functools.cache
    def f() -> None: ...
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 9, text: functools
token-type: namespace

line: 2, column: 5, length: 11, text: dataclasses
token-type: namespace

line: 2, column: 24, length: 9, text: dataclass
token-type: function

line: 3, column: 1, length: 9, text: dataclass
token-type: function, token-modifiers: [decorator]

line: 3, column: 11, length: 6, text: frozen
token-type: parameter, token-modifiers: [keywordArgument]

line: 4, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 5, column: 5, length: 12, text: staticmethod
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 6, column: 5, length: 9, text: functools
token-type: namespace, token-modifiers: [decorator]

line: 6, column: 15, length: 5, text: cache
token-type: function, token-modifiers: [decorator]

line: 7, column: 8, length: 1, text: f
token-type: method, token-modifiers: [declaration, definition]
"#,
    );
}

// A definition site has the `declaration` modifier.
#[test]
fn declaration_modifier_test() {
    let code = r#"
class A[T]:
    def f(self, x: int) -> None:
        y = x
        y
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 1, column: 8, length: 1, text: T
token-type: typeParameter, token-modifiers: [declaration]

line: 2, column: 8, length: 1, text: f
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 2, column: 16, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 8, length: 1, text: y
token-type: variable, token-modifiers: [declaration]

line: 3, column: 12, length: 1, text: x
token-type: parameter

line: 4, column: 8, length: 1, text: y
token-type: variable
"#,
    );
}

// An async, static, or abstract function has the `async`, `static`, or `abstract` modifier.
#[test]
fn function_modifiers_test() {
    let code = r#"
from abc import ABC, abstractmethod
class A(ABC):
    @staticmethod
    def s() -> None: ...
    @abstractmethod
    async def a(self) -> None: ...
async def f(x: A) -> None:
    await f(x)
    A.s()
    await x.a()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 3, text: abc
token-type: namespace

line: 1, column: 16, length: 3, text: ABC
token-type: class

line: 1, column: 21, length: 14, text: abstractmethod
token-type: function

line: 2, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 3, text: ABC
token-type: class

line: 3, column: 5, length: 12, text: staticmethod
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 4, column: 8, length: 1, text: s
token-type: method, token-modifiers: [declaration, definition, static]

line: 5, column: 5, length: 14, text: abstractmethod
token-type: function, token-modifiers: [decorator]

line: 6, column: 14, length: 1, text: a
token-type: method, token-modifiers: [abstract, async, declaration, definition]

line: 6, column: 16, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 7, column: 10, length: 1, text: f
token-type: function, token-modifiers: [async, declaration, definition]

line: 7, column: 12, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 7, column: 15, length: 1, text: A
token-type: class

line: 8, column: 10, length: 1, text: f
token-type: function, token-modifiers: [async]

line: 8, column: 12, length: 1, text: x
token-type: parameter

line: 9, column: 4, length: 1, text: A
token-type: class

line: 9, column: 6, length: 1, text: s
token-type: method, token-modifiers: [static]

line: 10, column: 10, length: 1, text: x
token-type: parameter

line: 10, column: 12, length: 1, text: a
token-type: method, token-modifiers: [abstract, async]
"#,
    );
}

// The first assignment to `self.x` declares the attribute, so it has the `declaration` modifier.
#[test]
fn attribute_declaration_test() {
    let code = r#"
class A:
    def __init__(self) -> None:
        self.x = 1
    def f(self) -> None:
        self.x = 2
        self.x
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 8, text: __init__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 2, column: 17, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 3, column: 13, length: 1, text: x
token-type: property, token-modifiers: [declaration]

line: 4, column: 8, length: 1, text: f
token-type: method, token-modifiers: [declaration, definition]

line: 4, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 5, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 5, column: 13, length: 1, text: x
token-type: property

line: 6, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 6, column: 13, length: 1, text: x
token-type: property
"#,
    );
}

// `a_long_name_14.x` in `main` has the same offset as the declaring `self.x` in `lib`, but it
// assigns an attribute that `lib` declares, so it has no `declaration` modifier.
#[test]
fn attribute_declaration_in_other_module_test() {
    let lib = r#"
class A:
    def __init__(self) -> None:
        self.x = 1
"#;
    let code = r#"
from lib import A
a_long_name_14 = A()
a_long_name_14.x = 2
"#;
    assert_full_semantic_tokens(
        &[("main", code), ("lib", lib)],
        r#"
# main.py
line: 1, column: 5, length: 3, text: lib
token-type: namespace

line: 1, column: 16, length: 1, text: A
token-type: class

line: 2, column: 0, length: 14, text: a_long_name_14
token-type: variable, token-modifiers: [declaration]

line: 2, column: 17, length: 1, text: A
token-type: class

line: 3, column: 0, length: 14, text: a_long_name_14
token-type: variable

line: 3, column: 15, length: 1, text: x
token-type: property


# lib.py
line: 1, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 8, text: __init__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 2, column: 17, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 8, length: 4, text: self
token-type: parameter, token-modifiers: [selfParameter]

line: 3, column: 13, length: 1, text: x
token-type: property, token-modifiers: [declaration]
"#,
    );
}

// Only the first definition of a name in its scope has the `declaration` modifier.
#[test]
fn redefinition_declaration_test() {
    let code = r#"
x: int
x = 1
y = z = 1
y = z = 2
def f() -> None:
    a = 1
    a = 2
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]

line: 1, column: 3, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 0, length: 1, text: x
token-type: variable

line: 3, column: 0, length: 1, text: y
token-type: variable, token-modifiers: [declaration]

line: 3, column: 4, length: 1, text: z
token-type: variable, token-modifiers: [declaration]

line: 4, column: 0, length: 1, text: y
token-type: variable

line: 4, column: 4, length: 1, text: z
token-type: variable

line: 5, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 6, column: 4, length: 1, text: a
token-type: variable, token-modifiers: [declaration]

line: 7, column: 4, length: 1, text: a
token-type: variable
"#,
    );
}

// Every name in a dotted decorator has the `decorator` modifier.
#[test]
fn dotted_decorator_test() {
    let code = r#"
import functools
class A:
    @property
    def p(self) -> int: return 1
    @p.setter
    def p(self, v: int) -> None: ...
def outer(deco) -> None:
    @deco.method
    def h() -> None: ...
@functools.cache
def k() -> None: ...
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 9, text: functools
token-type: namespace

line: 2, column: 6, length: 1, text: A
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 5, length: 8, text: property
token-type: class, token-modifiers: [builtin, decorator, defaultLibrary]

line: 4, column: 8, length: 1, text: p
token-type: property, token-modifiers: [declaration, definition]

line: 4, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 4, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 5, length: 1, text: p
token-type: property, token-modifiers: [decorator]

line: 5, column: 7, length: 6, text: setter
token-type: method, token-modifiers: [decorator]

line: 6, column: 8, length: 1, text: p
token-type: property, token-modifiers: [declaration, definition]

line: 6, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 6, column: 16, length: 1, text: v
token-type: parameter, token-modifiers: [declaration]

line: 6, column: 19, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 4, length: 5, text: outer
token-type: function, token-modifiers: [declaration, definition]

line: 7, column: 10, length: 4, text: deco
token-type: parameter, token-modifiers: [declaration]

line: 8, column: 5, length: 4, text: deco
token-type: parameter, token-modifiers: [decorator]

line: 9, column: 8, length: 1, text: h
token-type: function, token-modifiers: [declaration, definition]

line: 10, column: 1, length: 9, text: functools
token-type: namespace, token-modifiers: [decorator]

line: 10, column: 11, length: 5, text: cache
token-type: function, token-modifiers: [decorator]

line: 11, column: 4, length: 1, text: k
token-type: function, token-modifiers: [declaration, definition]
"#,
    );
}

// An alias of a class with a constant name is a class. An explicit `TypeAlias` of a `Literal` is a
// type.
#[test]
fn class_alias_test() {
    let code = r#"
from typing import Literal, TypeAlias
class _W: ...
WIDGET = _W
X = int
Mode: TypeAlias = Literal["r", "w"]
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 6, text: typing
token-type: namespace

line: 1, column: 19, length: 7, text: Literal
token-type: class, token-modifiers: [defaultLibrary]

line: 1, column: 28, length: 9, text: TypeAlias
token-type: class, token-modifiers: [defaultLibrary]

line: 2, column: 6, length: 2, text: _W
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 0, length: 6, text: WIDGET
token-type: class, token-modifiers: [declaration]

line: 3, column: 9, length: 2, text: _W
token-type: class

line: 4, column: 0, length: 1, text: X
token-type: class, token-modifiers: [declaration]

line: 4, column: 4, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 5, column: 0, length: 4, text: Mode
token-type: type, token-modifiers: [declaration]

line: 5, column: 6, length: 9, text: TypeAlias
token-type: class, token-modifiers: [defaultLibrary]

line: 5, column: 18, length: 7, text: Literal
token-type: class, token-modifiers: [defaultLibrary]
"#,
    );
}

// Before Python 3.11, `value` and `name` of an enum member are `types.DynamicClassAttribute`
// descriptors. They are properties, not methods.
#[test]
fn enum_value_test() {
    let code = r#"
from enum import Enum
class E(Enum):
    A = 1
E.A.value
E.A.name
"#;
    assert_full_semantic_tokens_with_syntax_and_env(
        &[("main", code)],
        false,
        TestEnv::new_with_version(PythonVersion::new(3, 10, 0)),
        r#"
# main.py
line: 1, column: 5, length: 4, text: enum
token-type: namespace

line: 1, column: 17, length: 4, text: Enum
token-type: enum

line: 2, column: 6, length: 1, text: E
token-type: enum, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 4, text: Enum
token-type: enum

line: 3, column: 4, length: 1, text: A
token-type: enumMember, token-modifiers: [declaration]

line: 4, column: 0, length: 1, text: E
token-type: enum

line: 4, column: 2, length: 1, text: A
token-type: enumMember

line: 4, column: 4, length: 5, text: value
token-type: property

line: 5, column: 0, length: 1, text: E
token-type: enum

line: 5, column: 2, length: 1, text: A
token-type: enumMember

line: 5, column: 4, length: 4, text: name
token-type: property
"#,
    );
}

fn token(delta_line: u32) -> SemanticToken {
    SemanticToken {
        delta_line,
        delta_start: 0,
        length: 1,
        token_type: 0,
        token_modifiers_bitset: 0,
    }
}

/// The edits of a delta response from `old` to `new`.
fn delta_edits(old: &[SemanticToken], new: &[SemanticToken]) -> Vec<SemanticTokensEdit> {
    let uri = Uri::parse("file:///test.py").unwrap();
    let mut sent = SentSemanticTokens::default();
    let result_id = sent.send_full(&uri, old.to_vec()).result_id.unwrap();
    match sent.send_delta(&uri, &result_id, new.to_vec()) {
        SemanticTokensDeltaResponse::SemanticTokensDelta(delta) => delta.edits,
        SemanticTokensDeltaResponse::SemanticTokens(_) => {
            panic!("A delta request with the latest result id should get edits")
        }
    }
}

#[test]
fn test_semantic_tokens_edits() {
    let (a, b, c) = (token(0), token(1), token(2));
    assert_eq!(delta_edits(&[a, b], &[a, b]), Vec::new());
    assert_eq!(
        delta_edits(&[a, b, c], &[a, c]),
        vec![SemanticTokensEdit {
            start: 5,
            delete_count: 5,
            data: Some(Vec::new()),
        }]
    );
    assert_eq!(
        delta_edits(&[a, c], &[a, b, c]),
        vec![SemanticTokensEdit {
            start: 5,
            delete_count: 0,
            data: Some(vec![1, 0, 1, 0, 0]),
        }]
    );
    // The common prefix and suffix overlap, so the suffix stops where the prefix ends.
    assert_eq!(
        delta_edits(&[a, a], &[a]),
        vec![SemanticTokensEdit {
            start: 5,
            delete_count: 5,
            data: Some(Vec::new()),
        }]
    );
}

#[test]
fn test_semantic_tokens_delta_from_older_result() {
    let uri = Uri::parse("file:///test.py").unwrap();
    let mut sent = SentSemanticTokens::default();
    let older = sent.send_full(&uri, vec![token(0)]).result_id.unwrap();
    sent.send_full(&uri, vec![token(1)]);
    assert!(
        matches!(
            sent.send_delta(&uri, &older, vec![token(1)]),
            SemanticTokensDeltaResponse::SemanticTokens(_)
        ),
        "A delta request from tokens that are not the last tokens sent should get the full tokens"
    );
}

// The callee of a special form read through its module, like `typing.TypeVar(...)`, is a class,
// like `TypeVar` imported by name.
#[test]
fn special_form_callee_test() {
    let code = r#"
import enum
import typing
T = typing.TypeVar("T")
P = typing.ParamSpec("P")
N = typing.NewType("N", int)
NT = typing.NamedTuple("NT", [("x", int)])
TD = typing.TypedDict("TD", {"x": int})
E = enum.Enum("E", "A B")
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 7, length: 4, text: enum
token-type: namespace

line: 2, column: 7, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 3, column: 0, length: 1, text: T
token-type: typeParameter, token-modifiers: [declaration]

line: 3, column: 4, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 3, column: 11, length: 7, text: TypeVar
token-type: class, token-modifiers: [defaultLibrary]

line: 4, column: 0, length: 1, text: P
token-type: typeParameter, token-modifiers: [declaration]

line: 4, column: 4, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 4, column: 11, length: 9, text: ParamSpec
token-type: class, token-modifiers: [defaultLibrary]

line: 5, column: 0, length: 1, text: N
token-type: class, token-modifiers: [declaration]

line: 5, column: 4, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 5, column: 11, length: 7, text: NewType
token-type: class, token-modifiers: [defaultLibrary]

line: 5, column: 24, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 6, column: 0, length: 2, text: NT
token-type: class, token-modifiers: [declaration]

line: 6, column: 5, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 6, column: 12, length: 10, text: NamedTuple
token-type: class, token-modifiers: [defaultLibrary]

line: 6, column: 36, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 7, column: 0, length: 2, text: TD
token-type: class, token-modifiers: [declaration]

line: 7, column: 5, length: 6, text: typing
token-type: namespace, token-modifiers: [defaultLibrary]

line: 7, column: 12, length: 9, text: TypedDict
token-type: class, token-modifiers: [defaultLibrary]

line: 7, column: 34, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 8, column: 0, length: 1, text: E
token-type: enum, token-modifiers: [declaration]

line: 8, column: 4, length: 4, text: enum
token-type: namespace

line: 8, column: 9, length: 4, text: Enum
token-type: enum
"#,
    );
}

// A method that an untyped decorator wraps is a method at its definition and at `Foo().d()`.
#[test]
fn decorated_method_reference_test() {
    let code = r#"
def method_dec(func):
    def inner(self, *args, **kwargs):
        return 1
    return inner
class Foo:
    @method_dec
    def d(self) -> None: ...
Foo().d()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 10, text: method_dec
token-type: function, token-modifiers: [declaration, definition]

line: 1, column: 15, length: 4, text: func
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 8, length: 5, text: inner
token-type: function, token-modifiers: [declaration, definition]

line: 2, column: 14, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 2, column: 21, length: 4, text: args
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 29, length: 6, text: kwargs
token-type: parameter, token-modifiers: [declaration]

line: 4, column: 11, length: 5, text: inner
token-type: function

line: 5, column: 6, length: 3, text: Foo
token-type: class, token-modifiers: [declaration, definition]

line: 6, column: 5, length: 10, text: method_dec
token-type: function, token-modifiers: [decorator]

line: 7, column: 8, length: 1, text: d
token-type: method, token-modifiers: [declaration, definition]

line: 7, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 8, column: 0, length: 3, text: Foo
token-type: class

line: 8, column: 6, length: 1, text: d
token-type: method
"#,
    );
}

// An alias of a method in a class body is a method at its definition and at `Foo().alias()`.
#[test]
fn class_body_method_alias_test() {
    let code = r#"
class Foo:
    def m(self) -> None: ...
    alias = m
Foo().alias()
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 3, text: Foo
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 1, text: m
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 4, length: 5, text: alias
token-type: method, token-modifiers: [declaration]

line: 3, column: 12, length: 1, text: m
token-type: method

line: 4, column: 0, length: 3, text: Foo
token-type: class

line: 4, column: 6, length: 5, text: alias
token-type: method
"#,
    );
}

// Every `def` and `class` statement has the `declaration` modifier, like Pylance's, so that every
// overload and property setter is a declaration. An assignment has it only when it is the first
// definition of the name in its scope.
#[test]
fn function_redefinition_declaration_test() {
    let code = r#"
def f() -> None: ...
f = lambda: None
g = lambda: None
def g() -> None: ...
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 2, column: 0, length: 1, text: f
token-type: function

line: 3, column: 0, length: 1, text: g
token-type: function, token-modifiers: [declaration]

line: 4, column: 4, length: 1, text: g
token-type: function, token-modifiers: [declaration, definition]
"#,
    );
}

// An invalid escape sequence, like `\P` in `"C:\Program Files"`, gets a token with an `invalid`
// modifier, like Pylance's, so that a theme can flag it. A byte string has no `\N`, `\u`, or `\U`
// escapes, and a raw string has no escapes.
#[test]
fn invalid_escape_sequence_test() {
    let code = r#"
s = "C:\Program Files\n"
b = b"\N{DASH}\x00"
r = r"C:\Program Files"
f = f"\d{s}"
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 1, text: s
token-type: variable, token-modifiers: [declaration]

line: 1, column: 7, length: 2, text: \P
token-type: string, token-modifiers: [escapeSequence, invalid]

line: 1, column: 21, length: 2, text: \n
token-type: string, token-modifiers: [escapeSequence]

line: 2, column: 0, length: 1, text: b
token-type: variable, token-modifiers: [declaration]

line: 2, column: 6, length: 2, text: \N
token-type: string, token-modifiers: [escapeSequence, invalid]

line: 2, column: 14, length: 4, text: \x00
token-type: string, token-modifiers: [escapeSequence]

line: 3, column: 0, length: 1, text: r
token-type: variable, token-modifiers: [declaration]

line: 4, column: 0, length: 1, text: f
token-type: variable, token-modifiers: [declaration]

line: 4, column: 6, length: 2, text: \d
token-type: string, token-modifiers: [escapeSequence, invalid]

line: 4, column: 9, length: 1, text: s
token-type: variable
"#,
    );
}

// Like `invalid_escape_sequence_test`, for a client that does not augment syntax tokens.
#[test]
fn invalid_escape_sequence_with_syntax_tokens_test() {
    let code = r#"
s = "C:\Program\n"
"#;
    assert_full_semantic_tokens_with_syntax(
        &[("main", code)],
        true,
        r#"
# main.py
line: 1, column: 0, length: 1, text: s
token-type: variable, token-modifiers: [declaration]

line: 1, column: 2, length: 1, text: =
token-type: operator

line: 1, column: 4, length: 3, text: "C:
token-type: string

line: 1, column: 7, length: 2, text: \P
token-type: string, token-modifiers: [escapeSequence, invalid]

line: 1, column: 9, length: 6, text: rogram
token-type: string

line: 1, column: 15, length: 2, text: \n
token-type: string, token-modifiers: [escapeSequence]

line: 1, column: 17, length: 1, text: "
token-type: string
"#,
    );
}

// A module-level name bound to a bound method, like `random.choice` (`choice = _inst.choice`), is a
// function, since it is called like one (pylance-release#6866).
#[test]
fn module_bound_method_test() {
    let lib = r#"
class Random:
    def choice(self, x: list[int]) -> int: ...
_inst = Random()
choice = _inst.choice
"#;
    let code = r#"
import lib
from lib import choice
choice([1])
lib.choice([1])
"#;
    assert_full_semantic_tokens(
        &[("lib", lib), ("main", code)],
        r#"
# lib.py
line: 1, column: 6, length: 6, text: Random
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 6, text: choice
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 15, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 2, column: 21, length: 1, text: x
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 24, length: 4, text: list
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 29, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 38, length: 3, text: int
token-type: class, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 0, length: 5, text: _inst
token-type: variable, token-modifiers: [declaration]

line: 3, column: 8, length: 6, text: Random
token-type: class

line: 4, column: 0, length: 6, text: choice
token-type: function, token-modifiers: [declaration]

line: 4, column: 9, length: 5, text: _inst
token-type: variable

line: 4, column: 15, length: 6, text: choice
token-type: method


# main.py
line: 1, column: 7, length: 3, text: lib
token-type: namespace

line: 2, column: 5, length: 3, text: lib
token-type: namespace

line: 2, column: 16, length: 6, text: choice
token-type: function

line: 3, column: 0, length: 6, text: choice
token-type: function

line: 4, column: 0, length: 3, text: lib
token-type: namespace

line: 4, column: 4, length: 6, text: choice
token-type: function
"#,
    );
}

// A `def` or `class` statement has the standard `definition` modifier beside `declaration`
// (pylance-release#8052).
#[test]
fn definition_modifier_test() {
    let code = r#"
class C:
    def m(self) -> None: ...
def f() -> None: ...
x = 1
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 6, length: 1, text: C
token-type: class, token-modifiers: [declaration, definition]

line: 2, column: 8, length: 1, text: m
token-type: method, token-modifiers: [declaration, definition]

line: 2, column: 10, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 4, column: 0, length: 1, text: x
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

// A name in an `__all__` string gets the token of the name it exports (pylance-release#2290).
#[test]
fn dunder_all_names_test() {
    let code = r#"
__all__ = ["func", "SomeClass"]
__all__ += ["CONST"]
def func() -> None: ...
class SomeClass: ...
CONST = 1
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 7, text: __all__
token-type: variable, token-modifiers: [declaration]

line: 1, column: 12, length: 4, text: func
token-type: function

line: 1, column: 20, length: 9, text: SomeClass
token-type: class

line: 2, column: 0, length: 7, text: __all__
token-type: variable

line: 2, column: 13, length: 5, text: CONST
token-type: variable, token-modifiers: [readonly]

line: 3, column: 4, length: 4, text: func
token-type: function, token-modifiers: [declaration, definition]

line: 4, column: 6, length: 9, text: SomeClass
token-type: class, token-modifiers: [declaration, definition]

line: 5, column: 0, length: 5, text: CONST
token-type: variable, token-modifiers: [declaration, readonly]
"#,
    );
}

// An operator that calls a dunder method defined outside `builtins`, like `/` on a `Path`, gets an
// `operator` token with an `overridden` modifier, like Pylance's, even when the client augments
// syntax tokens.
#[test]
fn overridden_operator_test() {
    let code = r#"
from pathlib import Path
class V:
    def __add__(self, other: "V") -> "V": ...
p = Path(".") / "x"
v = V() + V()
n = 1 + 2
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 5, length: 7, text: pathlib
token-type: namespace

line: 1, column: 20, length: 4, text: Path
token-type: class

line: 2, column: 6, length: 1, text: V
token-type: class, token-modifiers: [declaration, definition]

line: 3, column: 8, length: 7, text: __add__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 3, column: 16, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 3, column: 22, length: 5, text: other
token-type: parameter, token-modifiers: [declaration]

line: 3, column: 30, length: 1, text: V
token-type: class

line: 3, column: 38, length: 1, text: V
token-type: class

line: 4, column: 0, length: 1, text: p
token-type: variable, token-modifiers: [declaration]

line: 4, column: 4, length: 4, text: Path
token-type: class

line: 4, column: 14, length: 1, text: /
token-type: operator, token-modifiers: [overridden]

line: 5, column: 0, length: 1, text: v
token-type: variable, token-modifiers: [declaration]

line: 5, column: 4, length: 1, text: V
token-type: class

line: 5, column: 8, length: 1, text: +
token-type: operator, token-modifiers: [overridden]

line: 5, column: 10, length: 1, text: V
token-type: class

line: 6, column: 0, length: 1, text: n
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

// A backslash that continues a line inside a string is not an escape sequence, so it gets no token.
#[test]
fn string_line_continuation_test() {
    let code = "s = f\"\"\"\\\n{1}\n\"\"\"\nt = \"a\\\nb\"\n";
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 0, column: 0, length: 1, text: s
token-type: variable, token-modifiers: [declaration]

line: 3, column: 0, length: 1, text: t
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

// An assignment to an implicit module global, like `__package__ = ...`, has the `builtin` and
// `defaultLibrary` modifiers, like a read of it. A local of the same name in a function does not.
#[test]
fn implicit_global_assignment_test() {
    let code = r#"
__package__ = None
__doc__ = "x"
def f() -> None:
    __doc__ = "y"
"#;
    assert_full_semantic_tokens(
        &[("main", code)],
        r#"
# main.py
line: 1, column: 0, length: 11, text: __package__
token-type: variable, token-modifiers: [builtin, defaultLibrary]

line: 2, column: 0, length: 7, text: __doc__
token-type: variable, token-modifiers: [builtin, defaultLibrary]

line: 3, column: 4, length: 1, text: f
token-type: function, token-modifiers: [declaration, definition]

line: 4, column: 4, length: 7, text: __doc__
token-type: variable, token-modifiers: [declaration]
"#,
    );
}

// With syntax tokens, an overridden operator gets one `operator` token, with the `overridden`
// modifier.
#[test]
fn overridden_operator_with_syntax_tokens_test() {
    let code = r#"
class V:
    def __add__(self, other: "V") -> "V": ...
v = V() + V()
"#;
    assert_full_semantic_tokens_with_syntax(
        &[("main", code)],
        true,
        r#"
# main.py
line: 1, column: 0, length: 5, text: class
token-type: keyword

line: 1, column: 6, length: 1, text: V
token-type: class, token-modifiers: [declaration, definition]

line: 1, column: 7, length: 1, text: :
token-type: operator

line: 2, column: 4, length: 3, text: def
token-type: keyword

line: 2, column: 8, length: 7, text: __add__
token-type: method, token-modifiers: [declaration, definition, magicFunction]

line: 2, column: 15, length: 1, text: (
token-type: operator

line: 2, column: 16, length: 4, text: self
token-type: parameter, token-modifiers: [declaration, selfParameter]

line: 2, column: 20, length: 1, text: ,
token-type: operator

line: 2, column: 22, length: 5, text: other
token-type: parameter, token-modifiers: [declaration]

line: 2, column: 27, length: 1, text: :
token-type: operator

line: 2, column: 29, length: 1, text: "
token-type: string

line: 2, column: 30, length: 1, text: V
token-type: class

line: 2, column: 31, length: 1, text: "
token-type: string

line: 2, column: 32, length: 1, text: )
token-type: operator

line: 2, column: 34, length: 2, text: ->
token-type: operator

line: 2, column: 37, length: 1, text: "
token-type: string

line: 2, column: 38, length: 1, text: V
token-type: class

line: 2, column: 39, length: 1, text: "
token-type: string

line: 2, column: 40, length: 1, text: :
token-type: operator

line: 2, column: 42, length: 3, text: ...
token-type: operator

line: 3, column: 0, length: 1, text: v
token-type: variable, token-modifiers: [declaration]

line: 3, column: 2, length: 1, text: =
token-type: operator

line: 3, column: 4, length: 1, text: V
token-type: class

line: 3, column: 5, length: 1, text: (
token-type: operator

line: 3, column: 6, length: 1, text: )
token-type: operator

line: 3, column: 8, length: 1, text: +
token-type: operator, token-modifiers: [overridden]

line: 3, column: 10, length: 1, text: V
token-type: class

line: 3, column: 11, length: 1, text: (
token-type: operator

line: 3, column: 12, length: 1, text: )
token-type: operator
"#,
    );
}
