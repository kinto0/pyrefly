/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::mem;

use ruff_python_ast::Comprehension;
use ruff_python_ast::Expr;
use ruff_python_ast::Stmt;
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::visitor::walk_expr;
use ruff_python_ast::visitor::walk_stmt;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;

use crate::config::error_kind::ErrorKind;
use crate::error::collector::ErrorCollector;

/// These compile-time checks must see the AST before binding prunes inactive code.
pub(super) fn check(body: &[Stmt], errors: &ErrorCollector) {
    CompileTimeChecks {
        errors,
        async_function: None,
    }
    .visit_body(body);
}

#[derive(Default)]
struct AsyncFunction {
    has_yield: bool,
    value_returns: Vec<TextRange>,
}

struct CompileTimeChecks<'a> {
    errors: &'a ErrorCollector,
    async_function: Option<AsyncFunction>,
}

impl<'ast> CompileTimeChecks<'_> {
    fn visit_scoped_body(&mut self, body: &'ast [Stmt], is_async: bool) {
        let enclosing = mem::replace(
            &mut self.async_function,
            is_async.then(AsyncFunction::default),
        );
        self.visit_body(body);
        if let Some(function) = mem::replace(&mut self.async_function, enclosing)
            && function.has_yield
        {
            for range in function.value_returns {
                self.errors
                    .error_builder(
                        range,
                        ErrorKind::BadReturn,
                        "Return statement with value is not allowed in async generator".to_owned(),
                    )
                    .emit();
            }
        }
    }

    fn visit_outer_iterable(&mut self, generators: &'ast [Comprehension]) {
        // Only the first iterable is evaluated in the enclosing scope.
        if let Some(first) = generators.first() {
            self.visit_expr(&first.iter);
        }
    }
}

impl<'ast> Visitor<'ast> for CompileTimeChecks<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::FunctionDef(def) => {
                // Decorators and default values are evaluated in the enclosing scope.
                for decorator in &def.decorator_list {
                    self.visit_decorator(decorator);
                }
                self.visit_parameters(&def.parameters);
                self.visit_scoped_body(&def.body, def.is_async);
            }
            Stmt::ClassDef(def) => {
                for decorator in &def.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(arguments) = &def.arguments {
                    self.visit_arguments(arguments);
                }
                self.visit_scoped_body(&def.body, false);
            }
            Stmt::TypeAlias(_) => {}
            Stmt::Return(ret) => {
                if let Some(function) = &mut self.async_function
                    && let Some(value) = &ret.value
                {
                    function.value_returns.push(value.range());
                    self.visit_expr(value);
                }
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_annotation(&mut self, _expr: &'ast Expr) {}

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let Some(function) = &mut self.async_function else {
            return;
        };
        match expr {
            Expr::Yield(_) | Expr::YieldFrom(_) => {
                function.has_yield = true;
                if matches!(expr, Expr::YieldFrom(_)) {
                    self.errors
                        .error_builder(
                            expr.range(),
                            ErrorKind::InvalidYield,
                            "Invalid `yield from` in async function".to_owned(),
                        )
                        .emit();
                }
                walk_expr(self, expr);
            }
            Expr::Lambda(lambda) => {
                if let Some(parameters) = &lambda.parameters {
                    self.visit_parameters(parameters);
                }
            }
            Expr::ListComp(comp) => self.visit_outer_iterable(&comp.generators),
            Expr::SetComp(comp) => self.visit_outer_iterable(&comp.generators),
            Expr::DictComp(comp) => self.visit_outer_iterable(&comp.generators),
            Expr::Generator(comp) => self.visit_outer_iterable(&comp.generators),
            _ => walk_expr(self, expr),
        }
    }
}
