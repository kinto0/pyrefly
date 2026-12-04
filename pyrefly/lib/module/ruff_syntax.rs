/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;

use ruff_python_ast::Expr;
use ruff_python_ast::PythonVersion;
use ruff_python_ast::Stmt;
use ruff_python_parser::semantic_errors::SemanticSyntaxChecker;
use ruff_python_parser::semantic_errors::SemanticSyntaxContext;
use ruff_python_parser::semantic_errors::SemanticSyntaxError;
use ruff_python_parser::semantic_errors::SemanticSyntaxErrorKind;
use ruff_text_size::TextRange;
use starlark_map::small_set::SmallSet;

use crate::config::error_kind::ErrorKind;
use crate::error::collector::ErrorCollector;

#[cfg(test)]
pub(super) mod source;

/// Runs Ruff's semantic syntax checks over the nodes a caller hands it, collects
/// everything Ruff reports, and emits the diagnostics Pyrefly enables.
///
/// The caller supplies the lexical facts through `SemanticSyntaxContext`, so the
/// caller also owns the traversal that drives these checks.
pub(crate) struct RuffSyntaxChecks {
    /// Ruff visits through `&mut` and reports through the shared context, and
    /// the value that reports is the value driving the visit, so both sides are
    /// interior-mutable. Ruff reports from inside a visit and never visits from
    /// inside a report, so the `checker` borrow never overlaps itself.
    checker: RefCell<SemanticSyntaxChecker>,
    errors: RefCell<Vec<SemanticSyntaxError>>,
}

impl RuffSyntaxChecks {
    pub(crate) fn new() -> Self {
        Self {
            checker: RefCell::new(SemanticSyntaxChecker::new()),
            errors: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn visit_stmt(&self, stmt: &Stmt, context: &impl SemanticSyntaxContext) {
        self.checker.borrow_mut().visit_stmt(stmt, context);
    }

    pub(crate) fn visit_expr(&self, expr: &Expr, context: &impl SemanticSyntaxContext) {
        self.checker.borrow_mut().visit_expr(expr, context);
    }

    pub(crate) fn report(&self, error: SemanticSyntaxError) {
        self.errors.borrow_mut().push(error);
    }

    /// Emit everything collected so far.
    pub(crate) fn finish(&self, errors: &ErrorCollector) {
        emit(self.errors.take(), errors);
    }
}

fn emit(collected: Vec<SemanticSyntaxError>, errors: &ErrorCollector) {
    // Ruff also reports `NonModuleImportStar` for a `lazy from x import *` outside module
    // scope, which always gets `LazyImportNotAllowed` for the same statement. CPython reports
    // only the `lazy` error.
    let invalid_lazy_imports: SmallSet<TextRange> = collected
        .iter()
        .filter(|error| {
            matches!(
                error.kind,
                SemanticSyntaxErrorKind::LazyImportNotAllowed { .. }
            )
        })
        .map(|error| error.range)
        .collect();
    for error in collected {
        let duplicate = matches!(error.kind, SemanticSyntaxErrorKind::NonModuleImportStar(_))
            && invalid_lazy_imports.contains(&error.range);
        if !duplicate && should_emit_semantic_syntax_error(&error) {
            errors
                .error_builder(error.range, ErrorKind::InvalidSyntax, error.to_string())
                .emit();
        }
    }
}

fn should_emit_semantic_syntax_error(error: &SemanticSyntaxError) -> bool {
    match error.kind {
        SemanticSyntaxErrorKind::BreakOutsideLoop
        | SemanticSyntaxErrorKind::ContinueOutsideLoop
        | SemanticSyntaxErrorKind::SingleStarredAssignment
        | SemanticSyntaxErrorKind::DifferentMatchPatternBindings
        | SemanticSyntaxErrorKind::IrrefutableCasePattern(_)
        | SemanticSyntaxErrorKind::LateFutureImport
        | SemanticSyntaxErrorKind::ReboundComprehensionVariable
        | SemanticSyntaxErrorKind::DuplicateParameter(_)
        | SemanticSyntaxErrorKind::DuplicateKeywordArgument(_)
        | SemanticSyntaxErrorKind::NonlocalDeclarationAtModuleLevel
        | SemanticSyntaxErrorKind::MultipleCaseAssignment(_)
        | SemanticSyntaxErrorKind::DuplicateMatchKey(_)
        | SemanticSyntaxErrorKind::DuplicateMatchClassAttribute(_)
        | SemanticSyntaxErrorKind::DuplicateTypeParameter
        | SemanticSyntaxErrorKind::NonModuleImportStar(_) => true,
        // Before Python 3.15, the parser already reports every `lazy` import as unsupported
        // syntax.
        SemanticSyntaxErrorKind::LazyImportNotAllowed { .. }
        | SemanticSyntaxErrorKind::LazyImportStar
        | SemanticSyntaxErrorKind::LazyFutureImport => error.python_version >= PythonVersion::PY315,
        // TODO: the following errors aren't being emitted even when enabled
        // we should investigate that
        SemanticSyntaxErrorKind::WriteToDebug(_)
        | SemanticSyntaxErrorKind::MultipleStarredExpressions
        // pyrefly already handles these errors - we should weigh the pros and cons of enabling them
        | SemanticSyntaxErrorKind::InvalidExpression(_, _)
        | SemanticSyntaxErrorKind::FutureFeatureNotDefined(_)
        | SemanticSyntaxErrorKind::AsyncComprehensionInSyncComprehension(_)
        | SemanticSyntaxErrorKind::InvalidStarExpression
        | SemanticSyntaxErrorKind::AwaitOutsideAsyncFunction(_)
        | SemanticSyntaxErrorKind::ReturnOutsideFunction
        | SemanticSyntaxErrorKind::YieldFromInAsyncFunction
        | SemanticSyntaxErrorKind::YieldOutsideFunction(_)
        // The following errors involve modifying our scope implementation
        | SemanticSyntaxErrorKind::LoadBeforeGlobalDeclaration { .. }
        | SemanticSyntaxErrorKind::GlobalParameter(_)
        | SemanticSyntaxErrorKind::LoadBeforeNonlocalDeclaration { .. }
        | SemanticSyntaxErrorKind::NonlocalAndGlobal(_)
        | SemanticSyntaxErrorKind::AnnotatedGlobal(_)
        | SemanticSyntaxErrorKind::AnnotatedNonlocal(_)
        | SemanticSyntaxErrorKind::NonlocalWithoutBinding(_)
        // Newly added by the ruff upgrade; left disabled to preserve existing behavior.
        // These need triage before enabling.
        | SemanticSyntaxErrorKind::NamedExpressionInComprehensionIterable
        | SemanticSyntaxErrorKind::NamedExpressionInClassBodyComprehension
        | SemanticSyntaxErrorKind::TypeParameterDefaultOrder(_)
        | SemanticSyntaxErrorKind::MultipleStarredNamesInSequencePattern
        | SemanticSyntaxErrorKind::ReturnInGenerator
        | SemanticSyntaxErrorKind::NonlocalParameter(_) => false,
    }
}
