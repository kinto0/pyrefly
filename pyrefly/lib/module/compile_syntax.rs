/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::mem;

use pyrefly_python::ast::Ast;
use pyrefly_python::sys_info::PythonVersion;
use ruff_python_ast::Comprehension;
use ruff_python_ast::Expr;
use ruff_python_ast::ModModule;
use ruff_python_ast::PySourceType;
use ruff_python_ast::Stmt;
use ruff_python_ast::visitor::Visitor;
use ruff_python_ast::visitor::walk_expr;
use ruff_python_ast::visitor::walk_stmt;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;

use crate::config::error_kind::ErrorKind;
use crate::error::collector::ErrorCollector;

/// These compile-time checks must see the AST before binding prunes inactive code.
pub(super) fn check(
    module: &ModModule,
    version: PythonVersion,
    source_type: PySourceType,
    errors: &ErrorCollector,
) {
    let future_annotations = module
        .body
        .iter()
        .skip(usize::from(Ast::has_docstring(module)))
        .map_while(|stmt| match stmt {
            Stmt::ImportFrom(import)
                if !import.is_lazy
                    && import.level == 0
                    && import
                        .module
                        .as_ref()
                        .is_some_and(|name| name.as_str() == "__future__") =>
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
    CompileTimeChecks {
        errors,
        eager_annotations: !version.at_least(3, 14)
            && source_type != PySourceType::Stub
            && !future_annotations,
        local_annotation: false,
        async_function: None,
    }
    .visit_body(&module.body);
}

#[derive(Default)]
struct AsyncFunction {
    has_yield: bool,
    value_returns: Vec<TextRange>,
}

struct CompileTimeChecks<'a> {
    errors: &'a ErrorCollector,
    eager_annotations: bool,
    local_annotation: bool,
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
                for parameter in def.parameters.iter() {
                    if let Some(default) = parameter.default() {
                        self.visit_expr(default);
                    }
                    if def.type_params.is_none()
                        && let Some(annotation) = parameter.annotation()
                    {
                        self.visit_annotation(annotation);
                    }
                }
                if def.type_params.is_none()
                    && let Some(returns) = &def.returns
                {
                    self.visit_annotation(returns);
                }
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
            Stmt::AnnAssign(stmt) => {
                if let Some(value) = &stmt.value {
                    self.visit_expr(value);
                }
                if self.eager_annotations && self.async_function.is_some() {
                    // The annotation is not evaluated, but its yields still
                    // contribute to the enclosing function's generator status.
                    self.local_annotation = true;
                    self.visit_expr(&stmt.annotation);
                    self.local_annotation = false;
                }
                self.visit_expr(&stmt.target);
            }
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

    fn visit_annotation(&mut self, expr: &'ast Expr) {
        if self.eager_annotations {
            self.visit_expr(expr);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let Some(function) = &mut self.async_function else {
            return;
        };
        match expr {
            Expr::Yield(_) | Expr::YieldFrom(_) => {
                function.has_yield = true;
                if !self.local_annotation && matches!(expr, Expr::YieldFrom(_)) {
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
