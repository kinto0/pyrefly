/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::mem;

use pyrefly_python::ast::Ast;
use pyrefly_python::sys_info::PythonVersion as TargetVersion;
use ruff_python_ast::Expr;
use ruff_python_ast::ModModule;
use ruff_python_ast::PythonVersion;
use ruff_python_ast::Stmt;
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::visitor::walk_expr;
use ruff_python_ast::visitor::walk_stmt;
use ruff_python_parser::semantic_errors::LazyImportContext;
use ruff_python_parser::semantic_errors::SemanticSyntaxChecker;
use ruff_python_parser::semantic_errors::SemanticSyntaxContext;
use ruff_python_parser::semantic_errors::SemanticSyntaxError;
use ruff_python_parser::semantic_errors::SemanticSyntaxErrorKind;
use ruff_text_size::TextRange;

use super::emit;
use crate::error::collector::ErrorCollector;
use crate::module::parse::expression_depth_error;

pub(in crate::module) fn check(
    module: &ModModule,
    source: &str,
    version: TargetVersion,
    errors: &ErrorCollector,
) {
    emit(collect(module, source, version), errors);
}

/// Validate a forward reference after the type parser has decoded the string.
pub(crate) fn check_decoded_annotation(
    expr: &Expr,
    version: TargetVersion,
    errors: &ErrorCollector,
) {
    if !errors.is_active() || expression_depth_error(expr).is_some() {
        return;
    }
    // Decoded expressions still have ranges relative to the original module.
    let mut visitor = SourceSyntax::new(errors.module().contents(), version);
    visitor.visit_expr(expr);
    emit(visitor.context.errors.into_inner(), errors);
}

fn collect(module: &ModModule, source: &str, version: TargetVersion) -> Vec<SemanticSyntaxError> {
    let mut visitor = SourceSyntax::new(source, version);
    visitor.postponed_annotations = module
        .body
        .iter()
        .skip(usize::from(Ast::has_docstring(module)))
        .map_while(|stmt| match stmt {
            Stmt::ImportFrom(import)
                if !import.is_lazy && import.is_future_import(visitor.context.version) =>
            {
                Some(import)
            }
            _ => None,
        })
        .any(|import| {
            import
                .names
                .iter()
                .any(|alias| alias.name.as_str() == "annotations")
        });
    visitor.visit_body(&module.body);
    visitor.context.errors.into_inner()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Module,
    Function,
    Class,
}

#[derive(Clone, Copy)]
struct Lexical {
    scope: Scope,
    in_loop: bool,
    in_try: bool,
}

impl Lexical {
    fn new(scope: Scope) -> Self {
        Self {
            scope,
            in_loop: false,
            in_try: false,
        }
    }
}

struct SourceSyntax<'a> {
    checker: SemanticSyntaxChecker,
    context: Context<'a>,
    postponed_annotations: bool,
}

impl<'a> SourceSyntax<'a> {
    fn new(source: &'a str, version: TargetVersion) -> Self {
        Self {
            checker: SemanticSyntaxChecker::new(),
            context: Context {
                source,
                version: PythonVersion {
                    major: version.major as u8,
                    minor: version.minor as u8,
                },
                lexical: Lexical::new(Scope::Module),
                unevaluated: false,
                errors: RefCell::new(Vec::new()),
            },
            postponed_annotations: false,
        }
    }

    fn with_lexical(&mut self, lexical: Lexical, visit: impl FnOnce(&mut Self)) {
        let enclosing = mem::replace(&mut self.context.lexical, lexical);
        visit(self);
        self.context.lexical = enclosing;
    }

    fn annotation<'ast>(&mut self, expr: &'ast Expr, unevaluated: bool) {
        let enclosing = self.context.unevaluated;
        self.context.unevaluated |= unevaluated;
        self.visit_expr(expr);
        self.context.unevaluated = enclosing;
    }
}

impl<'ast> Visitor<'ast> for SourceSyntax<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.checker.visit_stmt(stmt, &self.context);
        let enclosing = self.context.lexical;
        match stmt {
            Stmt::FunctionDef(def) => {
                for decorator in &def.decorator_list {
                    self.visit_decorator(decorator);
                }
                // Match binding recovery: keep checks on the statement itself
                // but not on the rest of a definition with a missing name.
                if def.name.id.is_empty() {
                    return;
                }
                if let Some(params) = &def.type_params {
                    self.visit_type_params(params);
                }
                self.visit_parameters(&def.parameters);
                if let Some(returns) = &def.returns {
                    self.visit_annotation(returns);
                }
                self.with_lexical(Lexical::new(Scope::Function), |this| {
                    this.visit_body(&def.body)
                });
            }
            Stmt::ClassDef(def) => {
                for decorator in &def.decorator_list {
                    self.visit_decorator(decorator);
                }
                if def.name.id.is_empty() {
                    return;
                }
                if let Some(params) = &def.type_params {
                    self.visit_type_params(params);
                }
                if let Some(arguments) = &def.arguments {
                    self.visit_arguments(arguments);
                }
                self.with_lexical(Lexical::new(Scope::Class), |this| {
                    this.visit_body(&def.body)
                });
            }
            Stmt::For(stmt) => {
                self.visit_expr(&stmt.iter);
                self.visit_expr(&stmt.target);
                self.with_lexical(
                    Lexical {
                        in_loop: true,
                        ..enclosing
                    },
                    |this| this.visit_body(&stmt.body),
                );
                self.visit_body(&stmt.orelse);
            }
            Stmt::While(stmt) => {
                self.visit_expr(&stmt.test);
                self.with_lexical(
                    Lexical {
                        in_loop: true,
                        ..enclosing
                    },
                    |this| this.visit_body(&stmt.body),
                );
                self.visit_body(&stmt.orelse);
            }
            Stmt::Try(_) => {
                self.with_lexical(
                    Lexical {
                        in_try: true,
                        ..enclosing
                    },
                    |this| walk_stmt(this, stmt),
                );
            }
            Stmt::AnnAssign(stmt) => {
                if let Some(value) = &stmt.value {
                    self.visit_expr(value);
                    // Binding recovers a valued annotated assignment as a plain
                    // assignment; Ruff only checks starred targets on the latter.
                    if let Expr::Starred(target) = stmt.target.as_ref() {
                        self.context.report_semantic_error(SemanticSyntaxError {
                            kind: SemanticSyntaxErrorKind::SingleStarredAssignment,
                            range: target.range,
                            python_version: self.context.version,
                        });
                    }
                }
                let unevaluated = self.postponed_annotations
                    || enclosing.scope == Scope::Function
                    || (self.context.version >= PythonVersion::PY314 && !stmt.simple);
                self.annotation(&stmt.annotation, unevaluated);
                self.visit_expr(&stmt.target);
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_annotation(&mut self, expr: &'ast Expr) {
        self.annotation(expr, self.postponed_annotations);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.checker.visit_expr(expr, &self.context);
        walk_expr(self, expr);
    }
}

struct Context<'a> {
    source: &'a str,
    version: PythonVersion,
    lexical: Lexical,
    unevaluated: bool,
    errors: RefCell<Vec<SemanticSyntaxError>>,
}

impl SemanticSyntaxContext for Context<'_> {
    fn python_version(&self) -> PythonVersion {
        self.version
    }
    fn source(&self) -> &str {
        self.source
    }

    fn report_semantic_error(&self, error: SemanticSyntaxError) {
        // CPython checks duplicate keywords when compiling a call, even in a
        // dead branch, but not when the entire annotation remains unevaluated.
        // Symbol-table checks such as duplicate parameters still apply.
        if self.unevaluated
            && matches!(
                error.kind,
                SemanticSyntaxErrorKind::DuplicateKeywordArgument(_)
            )
        {
            return;
        }
        self.errors.borrow_mut().push(error);
    }

    fn in_module_scope(&self) -> bool {
        self.lexical.scope == Scope::Module
    }
    fn in_loop_context(&self) -> bool {
        self.lexical.in_loop
    }
    fn lazy_import_context(&self) -> Option<LazyImportContext> {
        if self.lexical.in_try {
            Some(LazyImportContext::TryExceptBlocks)
        } else {
            match self.lexical.scope {
                Scope::Module => None,
                Scope::Function => Some(LazyImportContext::Function),
                Scope::Class => Some(LazyImportContext::Class),
            }
        }
    }

    // Ruff can ask these questions, but their answers feed only disabled rules.
    fn in_function_scope(&self) -> bool {
        false
    }
    fn in_async_context(&self) -> bool {
        false
    }
    fn in_notebook(&self) -> bool {
        false
    }
    fn in_await_allowed_context(&self) -> bool {
        false
    }
    fn in_yield_allowed_context(&self) -> bool {
        false
    }
    fn future_annotations_or_stub(&self) -> bool {
        false
    }
    fn global(&self, _name: &str) -> Option<TextRange> {
        None
    }
    fn has_nonlocal_binding(&self, _name: &str) -> bool {
        false
    }
    fn is_bound_parameter(&self, _name: &str) -> bool {
        false
    }
    fn in_sync_comprehension(&self) -> bool {
        false
    }
    fn in_generator_context(&self) -> bool {
        false
    }
    fn in_class_body_comprehension(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use ruff_python_ast::PySourceType;

    use super::*;
    use crate::module::ruff_syntax::should_emit_semantic_syntax_error;

    fn reported(source: &str, minor: u32) -> Vec<String> {
        let version = TargetVersion::new(3, minor, 0);
        let (parsed, parse_errors, _) =
            Ast::parse_with_version(source, version, PySourceType::Python);
        assert!(parse_errors.is_empty(), "{parse_errors:?}");
        collect(&parsed.into_syntax(), source, version)
            .iter()
            .filter(|error| should_emit_semantic_syntax_error(error))
            .map(SemanticSyntaxError::to_string)
            .collect()
    }

    #[test]
    fn loop_context_does_not_cross_definition_or_else_boundaries() {
        assert_eq!(
            reported(
                "for x in (): \n    def f(): break\n    class C: continue\n    break\nelse:\n    break\n",
                13
            ),
            [
                "`break` outside loop",
                "`continue` outside loop",
                "`break` outside loop"
            ],
        );
        assert!(reported("while True:\n    for x in (): pass\n    else: break\n", 13).is_empty());
    }

    #[test]
    fn try_context_precedes_but_does_not_cross_definition_scope() {
        assert_eq!(
            reported(
                "try:\n    def f():\n        lazy import os\n    try:\n        lazy import sys\n    finally: pass\nexcept: pass\nelse: lazy import json\nfinally: lazy import math\n",
                15
            ),
            [
                "lazy import not allowed inside functions",
                "lazy import not allowed inside try/except blocks",
                "lazy import not allowed inside try/except blocks",
                "lazy import not allowed inside try/except blocks"
            ],
        );
    }

    #[test]
    fn keyword_validation_distinguishes_postponed_annotations_and_compiled_expressions() {
        assert_eq!(
            reported(
                "from __future__ import annotations\ndef f[T: g(bound=1, bound=2)](arg: g(x=1, x=2), value=g(default=1, default=2)):\n    local: g(local=1, local=2)\ntype A = g(alias=1, alias=2)\n",
                13
            ),
            [
                "Duplicate keyword argument `bound`",
                "Duplicate keyword argument `default`",
                "Duplicate keyword argument `alias`"
            ]
        );
        assert_eq!(
            reported(
                "def f(arg: g(header=1, header=2)):\n    local: g(local=1, local=2)\nx: g(module=1, module=2)\n",
                14
            ),
            [
                "Duplicate keyword argument `header`",
                "Duplicate keyword argument `module`"
            ]
        );
    }

    #[test]
    fn postponed_annotations_keep_symbol_table_checks() {
        let messages = reported(
            "from __future__ import annotations\ndef f(arg: (lambda x, x: x), other: [(x := 1) for x in ()]): pass\n",
            13,
        );
        assert_eq!(messages.len(), 2);
        assert!(messages[0].contains("Duplicate parameter"));
        assert!(messages[1].contains("cannot rebind comprehension"));
    }
}
