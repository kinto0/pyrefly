/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::LazyLock;

use lsp_types::SemanticToken;
use lsp_types::SemanticTokenModifiers;
use lsp_types::SemanticTokenTypes;
use lsp_types::SemanticTokens;
use lsp_types::SemanticTokensDelta;
use lsp_types::SemanticTokensDeltaResponse;
use lsp_types::SemanticTokensEdit;
use lsp_types::SemanticTokensLegend;
use lsp_types::Uri;
use pyrefly_python::ast::Ast;
use pyrefly_python::module::Module;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::short_identifier::ShortIdentifier;
use pyrefly_python::sys_info::SysInfo;
use pyrefly_util::visit::Visit as _;
use regex::Regex;
use ruff_python_ast::AnyStringFlags;
use ruff_python_ast::Arguments;
use ruff_python_ast::Decorator;
use ruff_python_ast::ExceptHandler;
use ruff_python_ast::Expr;
use ruff_python_ast::ExprAttribute;
use ruff_python_ast::ExprContext;
use ruff_python_ast::ExprName;
use ruff_python_ast::Identifier;
use ruff_python_ast::InterpolatedElement;
use ruff_python_ast::InterpolatedStringElement;
use ruff_python_ast::ModModule;
use ruff_python_ast::Operator;
use ruff_python_ast::Pattern;
use ruff_python_ast::Stmt;
use ruff_python_ast::StmtClassDef;
use ruff_python_ast::StmtImport;
use ruff_python_ast::StmtImportFrom;
use ruff_python_ast::StringFlags as _;
use ruff_python_ast::name::Name;
use ruff_python_ast::token::TokenKind;
use ruff_python_ast::token::Tokens;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;
use ruff_text_size::TextSize;

use crate::binding::binding::Key;
use crate::state::lsp::exact_forward_ref;

const SELF_PARAMETER_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("selfParameter"));
const CLS_PARAMETER_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("clsParameter"));
const MAGIC_FUNCTION_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("magicFunction"));
const KEYWORD_ARGUMENT_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("keywordArgument"));
const DECORATOR_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("decorator"));
const BUILTIN_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("builtin"));
const INVALID_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("invalid"));
const OVERRIDDEN_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("overridden"));
const BYTE_STRING_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("byteString"));
const ESCAPE_SEQUENCE_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("escapeSequence"));
const FORMAT_PLACEHOLDER_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("formatPlaceholder"));
const FORMAT_SPECIFIER_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("formatSpecifier"));
const FORMAT_STRING_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("formatString"));
const RAW_STRING_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("rawString"));
const STRING_PREFIX_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("stringPrefix"));
const TEMPLATE_STRING_MODIFIER: SemanticTokenModifiers =
    SemanticTokenModifiers::Custom(Cow::Borrowed("templateString"));

// Mirrors the escape forms consumed by Ruff's string parser. Raw strings bypass these,
// and byte strings use the subset without Unicode escapes. Any other backslash and the
// character after it form an invalid escape, which Python keeps as written. A backslash
// before a line break continues the line, which is not an escape sequence.
static STRING_ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"\\(?:[\\'"abfnrtv]|[0-7]{1,3}|x[0-9A-Fa-f]{2}|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8}|N\{[^}\r\n]+\})|(?<invalid>\\[^\r\n])"#,
    )
    .expect("string escape regex must be valid")
});
static BYTE_STRING_ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\\(?:[\\'"abfnrtv]|[0-7]{1,3}|x[0-9A-Fa-f]{2})|(?<invalid>\\[^\r\n])"#)
        .expect("byte string escape regex must be valid")
});
static PRINTF_PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"%(?:%|(?:\([^\r\n)]*\))?[#0 +\-]*(?:\*|[0-9]+)?(?:\.(?:\*|[0-9]*))?[hlL]?[diouxXeEfFgGcrsab%])",
    )
    .expect("printf placeholder regex must be valid")
});

/// Whether the module is a standard library module that gets the DEFAULT_LIBRARY modifier
/// (builtins, typing, typing_extensions).
pub(crate) fn is_default_library(module: ModuleName) -> bool {
    ["builtins", "typing", "typing_extensions"].contains(&module.as_str())
}

/// Adds the DEFAULT_LIBRARY modifier if the module is a standard library module, and the
/// `builtin` modifier, like Pylance's, if the module is `builtins`.
pub(crate) fn maybe_add_default_library_modifier(
    module: ModuleName,
    modifiers: &mut Vec<SemanticTokenModifiers>,
) {
    if is_default_library(module) {
        modifiers.push(SemanticTokenModifiers::DefaultLibrary);
    }
    if module.as_str() == "builtins" {
        modifiers.push(BUILTIN_MODIFIER.clone());
    }
}

fn maybe_add_self_parameter_modifier(name: &str, modifiers: &mut Vec<SemanticTokenModifiers>) {
    match name {
        "self" => modifiers.push(SELF_PARAMETER_MODIFIER.clone()),
        "cls" => modifiers.push(CLS_PARAMETER_MODIFIER.clone()),
        _ => {}
    }
}

/// Adds the `magicFunction` modifier to a function or method with a dunder name, such as
/// `__init__`.
fn maybe_add_magic_function_modifier(
    name: &str,
    token_type: &SemanticTokenTypes,
    modifiers: &mut Vec<SemanticTokenModifiers>,
) {
    if matches!(
        token_type,
        SemanticTokenTypes::Function | SemanticTokenTypes::Method
    ) && name.len() > 4
        && name.starts_with("__")
        && name.ends_with("__")
    {
        modifiers.push(MAGIC_FUNCTION_MODIFIER.clone());
    }
}

pub struct SemanticTokensLegends {
    token_types_index: HashMap<SemanticTokenTypes, u32>,
    token_modifiers_index: HashMap<SemanticTokenModifiers, u32>,
}

impl SemanticTokensLegends {
    /// Canonical ordered token types, shared by the legend and the index map.
    fn token_type_order() -> Vec<SemanticTokenTypes> {
        vec![
            SemanticTokenTypes::Namespace,
            SemanticTokenTypes::Type,
            SemanticTokenTypes::Class,
            SemanticTokenTypes::Enum,
            SemanticTokenTypes::Interface,
            SemanticTokenTypes::Struct,
            SemanticTokenTypes::TypeParameter,
            SemanticTokenTypes::Parameter,
            SemanticTokenTypes::Variable,
            SemanticTokenTypes::Property,
            SemanticTokenTypes::EnumMember,
            SemanticTokenTypes::Event,
            SemanticTokenTypes::Function,
            SemanticTokenTypes::Method,
            SemanticTokenTypes::Macro,
            SemanticTokenTypes::Keyword,
            SemanticTokenTypes::Modifier,
            SemanticTokenTypes::Comment,
            SemanticTokenTypes::String,
            SemanticTokenTypes::Number,
            SemanticTokenTypes::Regexp,
            SemanticTokenTypes::Operator,
            SemanticTokenTypes::Decorator,
        ]
    }

    /// Canonical ordered token modifiers, shared by the legend and the index map.
    fn token_modifier_order() -> Vec<SemanticTokenModifiers> {
        vec![
            SemanticTokenModifiers::Declaration,
            SemanticTokenModifiers::Definition,
            SemanticTokenModifiers::Readonly,
            SemanticTokenModifiers::Static,
            SemanticTokenModifiers::Deprecated,
            SemanticTokenModifiers::Abstract,
            SemanticTokenModifiers::Async,
            SemanticTokenModifiers::Modification,
            SemanticTokenModifiers::Documentation,
            SemanticTokenModifiers::DefaultLibrary,
            SELF_PARAMETER_MODIFIER.clone(),
            BYTE_STRING_MODIFIER.clone(),
            ESCAPE_SEQUENCE_MODIFIER.clone(),
            FORMAT_PLACEHOLDER_MODIFIER.clone(),
            FORMAT_SPECIFIER_MODIFIER.clone(),
            FORMAT_STRING_MODIFIER.clone(),
            RAW_STRING_MODIFIER.clone(),
            STRING_PREFIX_MODIFIER.clone(),
            TEMPLATE_STRING_MODIFIER.clone(),
            CLS_PARAMETER_MODIFIER.clone(),
            MAGIC_FUNCTION_MODIFIER.clone(),
            KEYWORD_ARGUMENT_MODIFIER.clone(),
            DECORATOR_MODIFIER.clone(),
            BUILTIN_MODIFIER.clone(),
            INVALID_MODIFIER.clone(),
            OVERRIDDEN_MODIFIER.clone(),
        ]
    }

    pub fn lsp_semantic_token_legends() -> SemanticTokensLegend {
        SemanticTokensLegend {
            token_types: Self::token_type_order()
                .into_iter()
                .map(String::from)
                .collect(),
            token_modifiers: Self::token_modifier_order()
                .into_iter()
                .map(String::from)
                .collect(),
        }
    }

    pub fn new() -> Self {
        let mut token_types_index = HashMap::new();
        let mut token_modifiers_index = HashMap::new();
        for (i, token_type) in Self::token_type_order().into_iter().enumerate() {
            token_types_index.insert(token_type, i as u32);
        }
        for (i, token_modifier) in Self::token_modifier_order().into_iter().enumerate() {
            token_modifiers_index.insert(token_modifier, i as u32);
        }
        Self {
            token_types_index,
            token_modifiers_index,
        }
    }

    pub fn convert_tokens_into_lsp_semantic_tokens(
        &self,
        tokens: &[SemanticTokenWithFullRange],
        module_info: Module,
        limit_range: Option<TextRange>,
        limit_cell_idx: Option<usize>,
    ) -> Vec<SemanticToken> {
        let mut previous_line = 0;
        let mut previous_col = 0;
        let mut lsp_semantic_tokens = Vec::new();
        let source = module_info.contents().as_str();
        for token in tokens {
            let mut push_segment = |segment_range: TextRange| {
                if segment_range.is_empty() {
                    return;
                }
                if !range_overlaps(limit_range, segment_range) {
                    return;
                }
                let cell_idx = module_info.to_cell_for_lsp(segment_range.start());
                // Skip tokens in different cells if we're filtering for a particular cell
                if cell_idx != limit_cell_idx {
                    return;
                }
                let segment_source = &source[segment_range];
                let start_pos = module_info.to_lsp_position(segment_range.start());
                let length = segment_source.encode_utf16().count() as u32;
                let current_line = start_pos.line;
                let current_col = start_pos.character;
                let delta_line = current_line - previous_line;
                let delta_start = if previous_line == current_line {
                    current_col - previous_col
                } else {
                    current_col
                };
                previous_line = current_line;
                previous_col = current_col;
                let token_type = *self.token_types_index.get(&token.token_type).unwrap();
                let mut token_modifiers_bitset = 0;
                for modifier in &token.token_modifiers {
                    let index = *self.token_modifiers_index.get(modifier).unwrap();
                    token_modifiers_bitset |= 1 << index;
                }
                lsp_semantic_tokens.push(SemanticToken {
                    delta_line,
                    delta_start,
                    length,
                    token_type,
                    token_modifiers_bitset,
                });
            };
            let mut segment_start = token.range.start();
            let start = token.range.start().to_usize();
            let end = token.range.end().to_usize();
            let token_source = &source[start..end];
            // A lone carriage return also ends a line. A `\r\n` ending splits into a segment
            // that ends with `\r` and an empty one.
            for line in token_source.split_inclusive(['\r', '\n']) {
                let line_without_ending = line.strip_suffix(['\r', '\n']).unwrap_or(line);
                let segment_end = segment_start
                    + TextSize::try_from(line_without_ending.len())
                        .expect("semantic token segment length must fit in TextSize");
                let segment_range = TextRange::new(segment_start, segment_end);
                segment_start += TextSize::try_from(line.len())
                    .expect("semantic token line length must fit in TextSize");
                push_segment(segment_range);
            }
        }
        lsp_semantic_tokens.dedup_by(|current, previous| {
            current.delta_line == 0 && current.delta_start == 0 && current.length == previous.length
        });
        lsp_semantic_tokens
    }

    #[cfg(test)]
    pub fn get_modifiers(&self, token_modifiers_bitset: u32) -> Vec<SemanticTokenModifiers> {
        let mut modifiers = Vec::new();
        for (modifier, index) in &self.token_modifiers_index {
            let singleton_set = (1 << *index) as u32;
            if (token_modifiers_bitset & singleton_set) == singleton_set {
                modifiers.push(modifier.clone());
            }
        }
        // needed for a deterministic print ordering in tests
        modifiers.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        modifiers
    }
}

/// The semantic tokens last sent to the client for each document.
#[derive(Default)]
pub struct SentSemanticTokens {
    next_result_id: usize,
    by_uri: HashMap<Uri, SemanticTokens>,
}

impl SentSemanticTokens {
    /// Records `data` as sent for `uri` with a new result id, and returns that id.
    fn record(&mut self, uri: &Uri, data: Vec<SemanticToken>) -> String {
        let result_id = self.next_result_id.to_string();
        self.next_result_id += 1;
        self.by_uri.insert(
            uri.clone(),
            SemanticTokens {
                result_id: Some(result_id.clone()),
                data,
            },
        );
        result_id
    }

    /// Gives `data` a new result id and records it as sent for `uri`.
    pub fn send_full(&mut self, uri: &Uri, data: Vec<SemanticToken>) -> SemanticTokens {
        SemanticTokens {
            result_id: Some(self.record(uri, data.clone())),
            data,
        }
    }

    /// Sends the edits from the tokens named by `previous_result_id`, if they are the last
    /// tokens sent for `uri`, and the full tokens otherwise.
    pub fn send_delta(
        &mut self,
        uri: &Uri,
        previous_result_id: &str,
        data: Vec<SemanticToken>,
    ) -> SemanticTokensDeltaResponse {
        let edits = self
            .by_uri
            .get(uri)
            .filter(|sent| sent.result_id.as_deref() == Some(previous_result_id))
            .map(|sent| semantic_tokens_edits(&sent.data, &data));
        match edits {
            Some(edits) => SemanticTokensDelta {
                result_id: Some(self.record(uri, data)),
                edits,
            }
            .into(),
            None => self.send_full(uri, data).into(),
        }
    }

    /// Forgets the tokens sent for each document that `keep` rejects.
    pub fn retain(&mut self, keep: impl Fn(&Uri) -> bool) {
        self.by_uri.retain(|uri, _| keep(uri));
    }
}

/// The edits that turn the encoded tokens `old` into `new`.
///
/// A text edit usually changes the tokens in one region of the document, so a single edit that
/// replaces the tokens between the longest common prefix and the longest common suffix is enough.
/// The edit offsets count integers, and each token is encoded as five integers.
fn semantic_tokens_edits(old: &[SemanticToken], new: &[SemanticToken]) -> Vec<SemanticTokensEdit> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[prefix..], &new[prefix..]);
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let deleted = &old[..old.len() - suffix];
    let inserted = &new[..new.len() - suffix];
    if deleted.is_empty() && inserted.is_empty() {
        return Vec::new();
    }
    vec![SemanticTokensEdit {
        start: (prefix * 5) as u32,
        delete_count: (deleted.len() * 5) as u32,
        data: Some(
            inserted
                .iter()
                .flat_map(|token| <[u32; 5]>::from(*token))
                .collect(),
        ),
    }]
}

fn syntax_token_type(kind: TokenKind) -> Option<SemanticTokenTypes> {
    if kind.is_keyword() {
        Some(SemanticTokenTypes::Keyword)
    } else if kind.is_operator() {
        Some(SemanticTokenTypes::Operator)
    } else {
        match kind {
            TokenKind::Comment => Some(SemanticTokenTypes::Comment),
            TokenKind::Int | TokenKind::Float | TokenKind::Complex => {
                Some(SemanticTokenTypes::Number)
            }
            _ => None,
        }
    }
}

fn range_overlaps(limit_range: Option<TextRange>, range: TextRange) -> bool {
    limit_range.is_none_or(|limit| {
        limit
            .intersect(range)
            .is_some_and(|intersection| !intersection.is_empty())
    })
}

struct StringContentRange {
    range: TextRange,
    modifiers: Vec<SemanticTokenModifiers>,
}

fn text_size(value: usize) -> TextSize {
    TextSize::try_from(value).expect("string token offset must fit in TextSize")
}

fn regex_content_ranges(
    regex: &Regex,
    range: TextRange,
    source: &str,
    modifier: &SemanticTokenModifiers,
) -> Vec<StringContentRange> {
    let text = &source[range.start().to_usize()..range.end().to_usize()];
    regex
        .find_iter(text)
        .map(|found| StringContentRange {
            range: TextRange::at(
                range.start() + text_size(found.start()),
                text_size(found.len()),
            ),
            modifiers: vec![modifier.clone()],
        })
        .collect()
}

/// The escape sequences in the content of a string token. A raw string has none, and a byte
/// string uses the byte escape rules. An invalid escape also has the `invalid` modifier.
fn escape_sequence_ranges(
    flags: AnyStringFlags,
    content_range: TextRange,
    source: &str,
) -> Vec<StringContentRange> {
    if flags.is_raw_string() {
        return Vec::new();
    }
    let escape_regex: &Regex = if flags.is_byte_string() {
        &BYTE_STRING_ESCAPE
    } else {
        &STRING_ESCAPE
    };
    let text = &source[content_range.start().to_usize()..content_range.end().to_usize()];
    escape_regex
        .captures_iter(text)
        .map(|captures| {
            let found = captures
                .get(0)
                .expect("a regex match has a whole-match group");
            let mut modifiers = vec![ESCAPE_SEQUENCE_MODIFIER.clone()];
            if captures.name("invalid").is_some() {
                modifiers.push(INVALID_MODIFIER.clone());
            }
            StringContentRange {
                range: TextRange::at(
                    content_range.start() + text_size(found.start()),
                    text_size(found.len()),
                ),
                modifiers,
            }
        })
        .collect()
}

fn collect_interpolated_string_ranges(
    elements: &[InterpolatedStringElement],
    modifiers: &[SemanticTokenModifiers],
    content_ranges: &mut Vec<StringContentRange>,
    punctuation_ranges: &mut Vec<SemanticTokenWithFullRange>,
) {
    for element in elements {
        let InterpolatedStringElement::Interpolation(InterpolatedElement {
            range,
            conversion,
            format_spec,
            ..
        }) = element
        else {
            continue;
        };
        let format_spec_start = format_spec.as_ref().map(|spec| spec.start());
        if conversion.to_byte().is_some() {
            let end = format_spec_start
                .map(|start| start - text_size(1))
                .unwrap_or(range.end() - text_size(1));
            punctuation_ranges.push(SemanticTokenWithFullRange {
                range: TextRange::new(end - text_size(2), end),
                token_type: SemanticTokenTypes::String,
                token_modifiers: modifiers
                    .iter()
                    .cloned()
                    .chain([FORMAT_SPECIFIER_MODIFIER.clone()])
                    .collect(),
            });
        }
        if let Some(format_spec) = format_spec {
            punctuation_ranges.push(SemanticTokenWithFullRange {
                range: TextRange::at(format_spec.start() - text_size(1), text_size(1)),
                token_type: SemanticTokenTypes::String,
                token_modifiers: modifiers
                    .iter()
                    .cloned()
                    .chain([FORMAT_SPECIFIER_MODIFIER.clone()])
                    .collect(),
            });
            content_ranges.extend(format_spec.elements.literals().map(|literal| {
                StringContentRange {
                    range: literal.range,
                    modifiers: vec![FORMAT_SPECIFIER_MODIFIER.clone()],
                }
            }));
            collect_interpolated_string_ranges(
                &format_spec.elements,
                modifiers,
                content_ranges,
                punctuation_ranges,
            );
        }
    }
}

pub struct SemanticTokenWithFullRange {
    pub range: TextRange,
    pub token_type: SemanticTokenTypes,
    pub token_modifiers: Vec<SemanticTokenModifiers>,
}

pub struct SemanticTokenBuilder<'a> {
    source: &'a str,
    /// Whether the binding step parsed the string literal at a range as a forward reference.
    is_forward_ref: &'a dyn Fn(TextRange) -> bool,
    /// Whether a name in `Store` context rebinds a name that an earlier definition in the same
    /// scope binds. Only the first definition gets the `declaration` modifier.
    is_redefinition: &'a dyn Fn(&ExprName) -> bool,
    tokens: Vec<SemanticTokenWithFullRange>,
    limit_range: Option<TextRange>,
    disabled_ranges: Vec<TextRange>,
    /// The ranges of the names that decorators call, like `cache` in `@functools.cache`.
    decorator_names: HashSet<TextRange>,
    /// The ranges of operators that call a dunder method defined outside `builtins`.
    overridden_operators: HashSet<TextRange>,
}

impl<'a> SemanticTokenBuilder<'a> {
    pub fn new(
        source: &'a str,
        is_forward_ref: &'a dyn Fn(TextRange) -> bool,
        is_redefinition: &'a dyn Fn(&ExprName) -> bool,
        limit_range: Option<TextRange>,
        mut disabled_ranges: Vec<TextRange>,
    ) -> Self {
        disabled_ranges.sort_by(|a, b| {
            a.start()
                .cmp(&b.start())
                .then_with(|| a.end().cmp(&b.end()))
        });
        Self {
            source,
            is_forward_ref,
            is_redefinition,
            tokens: Vec::new(),
            limit_range,
            disabled_ranges,
            decorator_names: HashSet::new(),
            overridden_operators: HashSet::new(),
        }
    }

    pub(crate) fn push_if_in_range(
        &mut self,
        range: TextRange,
        token_type: SemanticTokenTypes,
        mut token_modifiers: Vec<SemanticTokenModifiers>,
    ) {
        if !range.is_empty() && range_overlaps(self.limit_range, range) {
            if self.decorator_names.contains(&range) {
                token_modifiers.push(DECORATOR_MODIFIER.clone());
            }
            self.tokens.push(SemanticTokenWithFullRange {
                range,
                token_type,
                token_modifiers,
            })
        }
    }

    fn is_disabled(&self, range: TextRange) -> bool {
        self.disabled_ranges
            .iter()
            .any(|disabled| disabled.contains_range(range))
    }

    fn push_string_range(
        &mut self,
        range: TextRange,
        modifiers: Vec<SemanticTokenModifiers>,
        content_ranges: &[StringContentRange],
    ) {
        let mut boundaries = vec![range.start(), range.end()];
        for content in content_ranges {
            if let Some(intersection) = range.intersect(content.range) {
                boundaries.push(intersection.start());
                boundaries.push(intersection.end());
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        for boundary in boundaries.windows(2) {
            let segment = TextRange::new(boundary[0], boundary[1]);
            let mut segment_modifiers = modifiers.clone();
            for content in content_ranges {
                if content.range.contains_range(segment) {
                    for modifier in &content.modifiers {
                        if !segment_modifiers.contains(modifier) {
                            segment_modifiers.push(modifier.clone());
                        }
                    }
                }
            }
            self.push_if_in_range(segment, SemanticTokenTypes::String, segment_modifiers);
        }
    }

    /// Add an `operator` token with the `overridden` modifier, like Pylance's, for each operator
    /// that calls a dunder method defined outside `builtins`. A client that augments syntax
    /// tokens colors operators itself, but it does not know which ones are overridden. Call this
    /// before `process_syntax_tokens`, which then skips these operators.
    pub fn process_overridden_operators(&mut self, ranges: impl IntoIterator<Item = TextRange>) {
        for range in ranges {
            self.overridden_operators.insert(range);
            self.push_if_in_range(
                range,
                SemanticTokenTypes::Operator,
                vec![OVERRIDDEN_MODIFIER.clone()],
            );
        }
    }

    /// Add only escape sequence tokens, for a client that augments syntax tokens. Such a
    /// client colors strings itself, but it does not know where escape sequences are.
    pub fn process_escape_sequences(&mut self, tokens: &Tokens, source: &str) {
        for token in tokens.iter() {
            let kind = token.kind();
            if !matches!(
                kind,
                TokenKind::String | TokenKind::FStringMiddle | TokenKind::TStringMiddle
            ) {
                continue;
            }
            let flags = token.unwrap_string_flags();
            let prefix_len = if kind == TokenKind::String {
                flags.prefix().text_len()
            } else {
                TextSize::default()
            };
            let content_range = TextRange::new(token.start() + prefix_len, token.end());
            for escape in escape_sequence_ranges(flags, content_range, source) {
                self.push_if_in_range(escape.range, SemanticTokenTypes::String, escape.modifiers);
            }
        }
    }

    /// Add syntax-level semantic tokens, using the AST for interpolated and printf formatting.
    pub fn process_syntax_tokens(&mut self, tokens: &Tokens, ast: &ModModule) {
        let source = self.source;
        let mut content_ranges = Vec::new();
        let mut punctuation_ranges = Vec::new();
        let mut printf_operands = Vec::new();
        ast.visit(&mut |expr| match expr {
            Expr::FString(expr) => {
                for fstring in expr.value.f_strings() {
                    let mut modifiers = vec![FORMAT_STRING_MODIFIER.clone()];
                    if fstring.flags.prefix().is_raw() {
                        modifiers.push(RAW_STRING_MODIFIER.clone());
                    }
                    collect_interpolated_string_ranges(
                        &fstring.elements,
                        &modifiers,
                        &mut content_ranges,
                        &mut punctuation_ranges,
                    );
                }
            }
            Expr::TString(expr) => {
                for tstring in expr.value.iter() {
                    let mut modifiers = vec![TEMPLATE_STRING_MODIFIER.clone()];
                    if tstring.flags.prefix().is_raw() {
                        modifiers.push(RAW_STRING_MODIFIER.clone());
                    }
                    collect_interpolated_string_ranges(
                        &tstring.elements,
                        &modifiers,
                        &mut content_ranges,
                        &mut punctuation_ranges,
                    );
                }
            }
            Expr::BinOp(binop)
                if binop.op == Operator::Mod
                    && matches!(
                        binop.left.as_ref(),
                        Expr::StringLiteral(_)
                            | Expr::BytesLiteral(_)
                            | Expr::FString(_)
                            | Expr::TString(_)
                    ) =>
            {
                printf_operands.push(binop.left.range());
            }
            _ => {}
        });

        for token in tokens.iter() {
            let kind = token.kind();
            match kind {
                TokenKind::String
                | TokenKind::FStringStart
                | TokenKind::FStringMiddle
                | TokenKind::FStringEnd
                | TokenKind::TStringStart
                | TokenKind::TStringMiddle
                | TokenKind::TStringEnd => {
                    let flags = token.unwrap_string_flags();
                    let mut modifiers = Vec::new();
                    if flags.is_byte_string() {
                        modifiers.push(BYTE_STRING_MODIFIER.clone());
                    }
                    if flags.is_raw_string() {
                        modifiers.push(RAW_STRING_MODIFIER.clone());
                    }
                    match kind {
                        TokenKind::FStringStart
                        | TokenKind::FStringMiddle
                        | TokenKind::FStringEnd => {
                            modifiers.push(FORMAT_STRING_MODIFIER.clone());
                        }
                        TokenKind::TStringStart
                        | TokenKind::TStringMiddle
                        | TokenKind::TStringEnd => {
                            modifiers.push(TEMPLATE_STRING_MODIFIER.clone());
                        }
                        _ => {}
                    }
                    let prefix_len = if matches!(
                        kind,
                        TokenKind::String | TokenKind::FStringStart | TokenKind::TStringStart
                    ) {
                        flags.prefix().text_len()
                    } else {
                        TextSize::default()
                    };
                    if prefix_len > TextSize::default() {
                        self.push_if_in_range(
                            TextRange::at(token.start(), prefix_len),
                            SemanticTokenTypes::String,
                            vec![STRING_PREFIX_MODIFIER.clone()],
                        );
                    }
                    let content_range = TextRange::new(token.start() + prefix_len, token.end());
                    let mut token_content_ranges =
                        escape_sequence_ranges(flags, content_range, source);
                    if printf_operands
                        .iter()
                        .any(|operand| operand.contains_range(token.range()))
                    {
                        token_content_ranges.extend(regex_content_ranges(
                            &PRINTF_PLACEHOLDER,
                            content_range,
                            source,
                            &FORMAT_PLACEHOLDER_MODIFIER,
                        ));
                    }
                    token_content_ranges.extend(
                        content_ranges
                            .iter()
                            .filter(|content| content.range.intersect(content_range).is_some())
                            .map(|content| StringContentRange {
                                range: content.range,
                                modifiers: content.modifiers.clone(),
                            }),
                    );
                    self.push_string_range(content_range, modifiers, &token_content_ranges);
                }
                _ => {
                    if (kind.as_binary_operator().is_some()
                        && self.overridden_operators.contains(&token.range()))
                        || punctuation_ranges
                            .iter()
                            .any(|special| special.range.contains_range(token.range()))
                    {
                        continue;
                    }
                    if let Some(token_type) = syntax_token_type(kind) {
                        self.push_if_in_range(token.range(), token_type, Vec::new());
                    }
                }
            }
        }
        self.tokens.extend(punctuation_ranges);
    }

    fn process_arguments(&mut self, args: &Arguments) {
        for keyword in &args.keywords {
            if let Some(arg) = &keyword.arg {
                self.push_if_in_range(
                    arg.range,
                    SemanticTokenTypes::Parameter,
                    vec![KEYWORD_ARGUMENT_MODIFIER.clone()],
                );
            }
        }
    }

    fn process_pattern(&mut self, pattern: &Pattern) {
        Ast::pattern_lvalue(pattern, &mut |name| {
            if !Ast::is_synthesized_empty_identifier(name) {
                self.push_if_in_range(
                    name.range(),
                    SemanticTokenTypes::Variable,
                    vec![SemanticTokenModifiers::Declaration],
                );
            }
        });
        self.process_class_pattern_keywords(pattern);
    }

    /// A keyword in a class pattern, like `x` in `case Point(x=0)`, names an attribute.
    fn process_class_pattern_keywords(&mut self, pattern: &Pattern) {
        if let Pattern::MatchClass(class_pattern) = pattern {
            for keyword in &class_pattern.arguments.keywords {
                self.push_if_in_range(keyword.attr.range, SemanticTokenTypes::Property, Vec::new());
            }
        }
        pattern.recurse(&mut |x| self.process_class_pattern_keywords(x));
    }

    fn process_expr(
        &mut self,
        x: &Expr,
        get_attribute_kind: &dyn Fn(
            &ExprAttribute,
        )
            -> Option<(SemanticTokenTypes, Vec<SemanticTokenModifiers>)>,
        get_name_kind: &dyn Fn(&Key) -> Option<(SemanticTokenTypes, Vec<SemanticTokenModifiers>)>,
    ) {
        match x {
            Expr::Name(name) => {
                // Use ExprContext to pick the right key type:
                // Store context -> Definition (name definition sites)
                // Load/Del context -> BoundName (name usages/references)
                let key = match name.ctx {
                    ExprContext::Store => Key::Definition(ShortIdentifier::expr_name(name)),
                    _ => Key::BoundName(ShortIdentifier::expr_name(name)),
                };
                if let Some((token_type, mut token_modifiers)) = get_name_kind(&key) {
                    if token_type == SemanticTokenTypes::Parameter {
                        maybe_add_self_parameter_modifier(name.id.as_str(), &mut token_modifiers);
                    }
                    maybe_add_magic_function_modifier(
                        name.id.as_str(),
                        &token_type,
                        &mut token_modifiers,
                    );
                    if name.ctx == ExprContext::Store && !(self.is_redefinition)(name) {
                        token_modifiers.push(SemanticTokenModifiers::Declaration);
                    }
                    self.push_if_in_range(name.range, token_type, token_modifiers);
                } else if name.ctx == ExprContext::Store {
                    // For Store context (variable definitions), fallback to VARIABLE
                    // even if we can't resolve the symbol kind
                    self.push_if_in_range(
                        name.range,
                        SemanticTokenTypes::Variable,
                        vec![SemanticTokenModifiers::Declaration],
                    );
                }
            }
            Expr::StringLiteral(literal) => {
                if range_overlaps(self.limit_range, literal.range)
                    && (self.is_forward_ref)(literal.range)
                    && let Some(parsed) = exact_forward_ref(literal, self.source)
                {
                    self.process_expr(&parsed, get_attribute_kind, get_name_kind);
                }
            }
            Expr::Call(call) => {
                self.process_arguments(&call.arguments);
                x.recurse(&mut |x| self.process_expr(x, get_attribute_kind, get_name_kind));
            }
            Expr::Attribute(attr) => {
                if range_overlaps(self.limit_range, attr.attr.range())
                    && let Some((kind, mut modifiers)) = get_attribute_kind(attr)
                {
                    maybe_add_magic_function_modifier(attr.attr.as_str(), &kind, &mut modifiers);
                    self.push_if_in_range(attr.attr.range(), kind, modifiers);
                }
                attr.value
                    .visit(&mut |x| self.process_expr(x, get_attribute_kind, get_name_kind));
            }
            // Comprehensions need special handling because the Visit trait doesn't visit targets
            Expr::ListComp(list_comp) => {
                for comp in &list_comp.generators {
                    comp.target
                        .visit(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
                }
                x.recurse(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
            }
            Expr::SetComp(set_comp) => {
                for comp in &set_comp.generators {
                    comp.target
                        .visit(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
                }
                x.recurse(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
            }
            Expr::DictComp(dict_comp) => {
                for comp in &dict_comp.generators {
                    comp.target
                        .visit(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
                }
                x.recurse(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
            }
            Expr::Generator(generator) => {
                for comp in &generator.generators {
                    comp.target
                        .visit(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
                }
                x.recurse(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
            }
            _ => {
                x.recurse(&mut |x| self.process_expr(x, get_attribute_kind, get_name_kind));
            }
        }
    }

    /// Push a namespace token for each component of a dotted module name that resolves.
    /// `module_exists` takes the number of leading dots and a dotted module name.
    fn push_module_name(
        &mut self,
        name: &Identifier,
        level: u32,
        modifiers: &[SemanticTokenModifiers],
        module_exists: &dyn Fn(u32, &Name) -> bool,
    ) {
        // The name can contain whitespace around the dots, for example `import a . b`.
        // Then the component offsets are unknown, so the name gets one token.
        if name.range.len() != text_size(name.id.len()) {
            if module_exists(level, &name.id) {
                self.push_if_in_range(
                    name.range,
                    SemanticTokenTypes::Namespace,
                    modifiers.to_vec(),
                );
            }
            return;
        }
        let mut end = 0;
        for component in name.id.split('.') {
            let start = end;
            end += component.len();
            if module_exists(level, &Name::new(&name.id[..end])) {
                self.push_if_in_range(
                    TextRange::at(
                        name.range.start() + text_size(start),
                        text_size(component.len()),
                    ),
                    SemanticTokenTypes::Namespace,
                    modifiers.to_vec(),
                );
            }
            end += 1;
        }
    }

    /// Record the names that a decorator calls: every name of the dotted decorator expression, or
    /// of its callee when the decorator is a call.
    fn record_decorator_names(&mut self, decorators: &[Decorator]) {
        for decorator in decorators {
            let mut expr = match &decorator.expression {
                Expr::Call(call) => call.func.as_ref(),
                expr => expr,
            };
            while let Expr::Attribute(attr) = expr {
                self.decorator_names.insert(attr.attr.range);
                expr = &attr.value;
            }
            if let Expr::Name(name) = expr {
                self.decorator_names.insert(name.range);
            }
        }
    }

    fn process_stmt(
        &mut self,
        x: &Stmt,
        class_def: Option<&StmtClassDef>,
        get_name_kind: &dyn Fn(&Key) -> Option<(SemanticTokenTypes, Vec<SemanticTokenModifiers>)>,
        module_exists: &dyn Fn(u32, &Name) -> bool,
        is_readonly_property: &dyn Fn(&StmtClassDef, &Name) -> bool,
    ) {
        match x {
            Stmt::ClassDef(class_def) => {
                self.record_decorator_names(&class_def.decorator_list);
                let (token_type, mut modifiers) =
                    get_name_kind(&Key::Definition(ShortIdentifier::new(&class_def.name)))
                        .unwrap_or((SemanticTokenTypes::Class, Vec::new()));
                // A `def` or `class` statement both declares and defines its name.
                modifiers.push(SemanticTokenModifiers::Declaration);
                modifiers.push(SemanticTokenModifiers::Definition);
                self.push_if_in_range(class_def.name.range, token_type, modifiers);
                if let Some(type_params) = &class_def.type_params {
                    for tp in &type_params.type_params {
                        self.push_if_in_range(
                            tp.name().range(),
                            SemanticTokenTypes::TypeParameter,
                            vec![SemanticTokenModifiers::Declaration],
                        );
                    }
                }
                x.recurse(&mut |x| {
                    self.process_stmt(
                        x,
                        Some(class_def),
                        get_name_kind,
                        module_exists,
                        is_readonly_property,
                    )
                });
            }
            Stmt::FunctionDef(function_def) => {
                self.record_decorator_names(&function_def.decorator_list);
                let (token_type, mut modifiers) =
                    match get_name_kind(&Key::Definition(ShortIdentifier::new(&function_def.name)))
                    {
                        Some(kind) => kind,
                        None if class_def.is_some() => (SemanticTokenTypes::Method, Vec::new()),
                        None => (SemanticTokenTypes::Function, Vec::new()),
                    };
                maybe_add_magic_function_modifier(
                    function_def.name.as_str(),
                    &token_type,
                    &mut modifiers,
                );
                if token_type == SemanticTokenTypes::Property
                    && let Some(class_def) = class_def
                    && is_readonly_property(class_def, &function_def.name.id)
                {
                    modifiers.push(SemanticTokenModifiers::Readonly);
                }
                // A `def` or `class` statement both declares and defines its name.
                modifiers.push(SemanticTokenModifiers::Declaration);
                modifiers.push(SemanticTokenModifiers::Definition);
                self.push_if_in_range(function_def.name.range, token_type, modifiers);
                if let Some(type_params) = &function_def.type_params {
                    for tp in &type_params.type_params {
                        self.push_if_in_range(
                            tp.name().range(),
                            SemanticTokenTypes::TypeParameter,
                            vec![SemanticTokenModifiers::Declaration],
                        );
                    }
                }
                // Highlight all parameters as PARAMETER
                for param in function_def.parameters.iter_non_variadic_params() {
                    let mut modifiers = vec![SemanticTokenModifiers::Declaration];
                    maybe_add_self_parameter_modifier(
                        param.parameter.name.as_str(),
                        &mut modifiers,
                    );
                    self.push_if_in_range(
                        param.parameter.name.range(),
                        SemanticTokenTypes::Parameter,
                        modifiers,
                    );
                }
                if let Some(vararg) = &function_def.parameters.vararg {
                    let mut modifiers = vec![SemanticTokenModifiers::Declaration];
                    maybe_add_self_parameter_modifier(vararg.name.as_str(), &mut modifiers);
                    self.push_if_in_range(
                        vararg.name.range(),
                        SemanticTokenTypes::Parameter,
                        modifiers,
                    );
                }
                if let Some(kwarg) = &function_def.parameters.kwarg {
                    let mut modifiers = vec![SemanticTokenModifiers::Declaration];
                    maybe_add_self_parameter_modifier(kwarg.name.as_str(), &mut modifiers);
                    self.push_if_in_range(
                        kwarg.name.range(),
                        SemanticTokenTypes::Parameter,
                        modifiers,
                    );
                }
                x.recurse(&mut |x| {
                    self.process_stmt(x, None, get_name_kind, module_exists, is_readonly_property)
                });
            }
            Stmt::TypeAlias(type_alias) => {
                self.push_if_in_range(
                    TextRange::at(type_alias.start(), text_size("type".len())),
                    SemanticTokenTypes::Keyword,
                    Vec::new(),
                );
            }
            Stmt::Assign(assign) => {
                if self.is_disabled(assign.range()) {
                    for target in &assign.targets {
                        if let Expr::Name(name) = target {
                            self.push_if_in_range(
                                name.range,
                                SemanticTokenTypes::Variable,
                                vec![SemanticTokenModifiers::Declaration],
                            );
                        }
                    }
                }
                x.recurse(&mut |x| {
                    self.process_stmt(
                        x,
                        class_def,
                        get_name_kind,
                        module_exists,
                        is_readonly_property,
                    )
                });
            }
            Stmt::Try(stmt_try) => {
                for ExceptHandler::ExceptHandler(handler) in stmt_try.handlers.iter() {
                    if let Some(name) = &handler.name {
                        self.push_if_in_range(
                            name.range(),
                            SemanticTokenTypes::Variable,
                            vec![SemanticTokenModifiers::Declaration],
                        );
                    }
                }
                x.recurse(&mut |x| {
                    self.process_stmt(
                        x,
                        class_def,
                        get_name_kind,
                        module_exists,
                        is_readonly_property,
                    )
                });
            }
            Stmt::With(with) => {
                for with_item in with.items.iter() {
                    if let Some(name) = &with_item.optional_vars {
                        self.push_if_in_range(
                            name.range(),
                            SemanticTokenTypes::Variable,
                            vec![SemanticTokenModifiers::Declaration],
                        );
                    }
                }
                x.recurse(&mut |x| {
                    self.process_stmt(
                        x,
                        class_def,
                        get_name_kind,
                        module_exists,
                        is_readonly_property,
                    )
                });
            }
            Stmt::Match(stmt_match) => {
                for case in &stmt_match.cases {
                    self.process_pattern(&case.pattern);
                }
                x.recurse(&mut |x| {
                    self.process_stmt(
                        x,
                        class_def,
                        get_name_kind,
                        module_exists,
                        is_readonly_property,
                    )
                });
            }
            Stmt::Import(StmtImport { names, .. }) => {
                for alias in names {
                    // For `import X`, look up the import to get defaultLibrary modifier.
                    // For dotted imports like `import x.y`, the key uses just the first component,
                    // but we can't easily extract that from the AST here, so skip the lookup.
                    let modifiers = if alias.name.id.contains('.') {
                        Vec::new()
                    } else {
                        let import_key =
                            Key::Import(Box::new((Name::new(&alias.name.id), alias.name.range)));
                        get_name_kind(&import_key).map_or(Vec::new(), |(_, modifiers)| modifiers)
                    };
                    self.push_module_name(&alias.name, 0, &modifiers, module_exists);
                    // If there's an alias, also highlight that as NAMESPACE
                    if let Some(asname) = &alias.asname
                        && module_exists(0, &alias.name.id)
                    {
                        self.push_if_in_range(
                            asname.range,
                            SemanticTokenTypes::Namespace,
                            modifiers,
                        );
                    }
                }
            }
            Stmt::ImportFrom(StmtImportFrom {
                module,
                names,
                level,
                ..
            }) => {
                if let Some(module) = module {
                    self.push_module_name(module, *level, &[], module_exists);
                }
                for alias in names {
                    // Look up the symbol kind using the bound name's key
                    let bound_name = alias.asname.as_ref().unwrap_or(&alias.name);
                    let def_key = Key::Definition(ShortIdentifier::new(bound_name));
                    if let Some((token_type, token_modifiers)) = get_name_kind(&def_key) {
                        // If there's an alias, highlight the original name with the resolved type
                        if alias.asname.is_some() {
                            self.push_if_in_range(
                                alias.name.range,
                                token_type.clone(),
                                token_modifiers.clone(),
                            );
                        }
                        self.push_if_in_range(bound_name.range, token_type, token_modifiers);
                    }
                }
            }
            _ => x.recurse(&mut |x| {
                self.process_stmt(
                    x,
                    class_def,
                    get_name_kind,
                    module_exists,
                    is_readonly_property,
                )
            }),
        }
    }

    pub fn process_ast(
        &mut self,
        ast: &ModModule,
        get_attribute_kind: &dyn Fn(
            &ExprAttribute,
        )
            -> Option<(SemanticTokenTypes, Vec<SemanticTokenModifiers>)>,
        get_name_kind: &dyn Fn(&Key) -> Option<(SemanticTokenTypes, Vec<SemanticTokenModifiers>)>,
        module_exists: &dyn Fn(u32, &Name) -> bool,
        is_readonly_property: &dyn Fn(&StmtClassDef, &Name) -> bool,
    ) {
        for s in &ast.body {
            self.process_stmt(s, None, get_name_kind, module_exists, is_readonly_property);
        }
        ast.visit(&mut |e| self.process_expr(e, get_attribute_kind, get_name_kind));
    }

    /// Sort the tokens by start. Tokens must not overlap, so a string token is split around the
    /// tokens inside it, such as the names in a forward reference.
    pub fn all_tokens_sorted(self) -> Vec<SemanticTokenWithFullRange> {
        let (strings, mut tokens): (Vec<_>, Vec<_>) = self
            .tokens
            .into_iter()
            .partition(|token| token.token_type == SemanticTokenTypes::String);
        tokens.sort_by_key(|token| token.range.start());
        let strings: Vec<_> = strings
            .into_iter()
            .flat_map(|string| {
                let first =
                    tokens.partition_point(|token| token.range.start() < string.range.start());
                let mut start = string.range.start();
                let mut segments = Vec::new();
                for inner in tokens[first..]
                    .iter()
                    .take_while(|token| token.range.end() <= string.range.end())
                {
                    segments.push(TextRange::new(start, inner.range.start()));
                    start = inner.range.end();
                }
                segments.push(TextRange::new(start, string.range.end()));
                segments
                    .into_iter()
                    .filter(|range| !range.is_empty())
                    .map(move |range| SemanticTokenWithFullRange {
                        range,
                        token_type: SemanticTokenTypes::String,
                        token_modifiers: string.token_modifiers.clone(),
                    })
            })
            .collect();
        tokens.extend(strings);
        tokens.sort_by_key(|token| token.range.start());
        tokens
    }
}

fn collect_disabled_ranges_from_block(
    stmts: &[Stmt],
    sys_info: SysInfo,
    reachable: bool,
    ranges: &mut Vec<TextRange>,
) {
    for stmt in stmts {
        collect_disabled_ranges_from_stmt(stmt, sys_info, reachable, ranges);
    }
}

fn collect_disabled_ranges_from_stmt(
    stmt: &Stmt,
    sys_info: SysInfo,
    reachable: bool,
    ranges: &mut Vec<TextRange>,
) {
    if !reachable {
        ranges.push(stmt.range());
        return;
    }

    match stmt {
        Stmt::If(if_stmt) => {
            let mut prior_true_branch = false;
            for (_, test, body) in Ast::if_branches(if_stmt) {
                let eval = test.and_then(|expr| sys_info.evaluate_bool(expr));
                let branch_reachable = if prior_true_branch {
                    false
                } else {
                    !matches!(eval, Some(false))
                };
                collect_disabled_ranges_from_block(body, sys_info, branch_reachable, ranges);
                if !prior_true_branch && matches!(eval, Some(true)) {
                    prior_true_branch = true;
                }
            }
        }
        Stmt::FunctionDef(func) => {
            collect_disabled_ranges_from_block(&func.body, sys_info, reachable, ranges);
        }
        Stmt::ClassDef(class_def) => {
            collect_disabled_ranges_from_block(&class_def.body, sys_info, reachable, ranges);
        }
        Stmt::With(with_stmt) => {
            collect_disabled_ranges_from_block(&with_stmt.body, sys_info, reachable, ranges);
        }
        Stmt::For(for_stmt) => {
            collect_disabled_ranges_from_block(&for_stmt.body, sys_info, reachable, ranges);
            collect_disabled_ranges_from_block(&for_stmt.orelse, sys_info, reachable, ranges);
        }
        Stmt::While(while_stmt) => {
            let condition = sys_info.evaluate_bool(&while_stmt.test);
            let body_reachable = reachable && condition != Some(false);
            collect_disabled_ranges_from_block(&while_stmt.body, sys_info, body_reachable, ranges);
            collect_disabled_ranges_from_block(&while_stmt.orelse, sys_info, reachable, ranges);
        }
        Stmt::Try(try_stmt) => {
            collect_disabled_ranges_from_block(&try_stmt.body, sys_info, reachable, ranges);
            for handler in &try_stmt.handlers {
                let ExceptHandler::ExceptHandler(handler) = handler;
                collect_disabled_ranges_from_block(&handler.body, sys_info, reachable, ranges);
            }
            collect_disabled_ranges_from_block(&try_stmt.orelse, sys_info, reachable, ranges);
            collect_disabled_ranges_from_block(&try_stmt.finalbody, sys_info, reachable, ranges);
        }
        Stmt::Match(match_stmt) => {
            for case in &match_stmt.cases {
                collect_disabled_ranges_from_block(&case.body, sys_info, reachable, ranges);
            }
        }
        _ => {}
    }
}

pub(crate) fn disabled_ranges_for_module(ast: &ModModule, sys_info: SysInfo) -> Vec<TextRange> {
    let mut ranges = Vec::new();
    collect_disabled_ranges_from_block(&ast.body, sys_info, true, &mut ranges);
    ranges
}
