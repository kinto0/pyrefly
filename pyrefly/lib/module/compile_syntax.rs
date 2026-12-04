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
        scope: Scope::OutsideFunction,
    }
    .visit_body(&module.body);
}

#[derive(Default)]
struct AsyncFunction {
    has_yield: bool,
    value_returns: Vec<TextRange>,
}

enum Scope {
    OutsideFunction,
    SyncFunction,
    AsyncFunction(AsyncFunction),
    Comprehension,
}

struct CompileTimeChecks<'a> {
    errors: &'a ErrorCollector,
    eager_annotations: bool,
    local_annotation: bool,
    scope: Scope,
}

impl<'ast> CompileTimeChecks<'_> {
    fn error(&self, range: TextRange, kind: ErrorKind, message: &str) {
        self.errors
            .error_builder(range, kind, message.to_owned())
            .emit();
    }

    fn with_scope(&mut self, scope: Scope, f: impl FnOnce(&mut Self)) -> Scope {
        let enclosing = mem::replace(&mut self.scope, scope);
        f(self);
        mem::replace(&mut self.scope, enclosing)
    }

    fn visit_comprehension_scope(
        &mut self,
        generators: &'ast [Comprehension],
        visit_element: impl FnOnce(&mut Self),
    ) {
        let Some((first, rest)) = generators.split_first() else {
            return;
        };
        // Only the first iterable is evaluated in the enclosing scope.
        self.visit_expr(&first.iter);
        self.with_scope(Scope::Comprehension, |this| {
            this.visit_expr(&first.target);
            for condition in &first.ifs {
                this.visit_expr(condition);
            }
            for generator in rest {
                this.visit_comprehension(generator);
            }
            visit_element(this);
        });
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
                let scope = if def.is_async {
                    Scope::AsyncFunction(AsyncFunction::default())
                } else {
                    Scope::SyncFunction
                };
                if let Scope::AsyncFunction(function) =
                    self.with_scope(scope, |this| this.visit_body(&def.body))
                    && function.has_yield
                {
                    for range in function.value_returns {
                        self.error(
                            range,
                            ErrorKind::BadReturn,
                            "Return statement with value is not allowed in async generator",
                        );
                    }
                }
            }
            Stmt::ClassDef(def) => {
                for decorator in &def.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(arguments) = &def.arguments {
                    self.visit_arguments(arguments);
                }
                self.with_scope(Scope::OutsideFunction, |this| this.visit_body(&def.body));
            }
            Stmt::TypeAlias(_) => {}
            Stmt::AnnAssign(stmt) => {
                if let Some(value) = &stmt.value {
                    self.visit_expr(value);
                }
                // In legacy Python, a function-local annotation is not
                // evaluated, but its yields still determine generator status.
                if self.eager_annotations && matches!(self.scope, Scope::AsyncFunction(_)) {
                    self.local_annotation = true;
                    self.visit_expr(&stmt.annotation);
                    self.local_annotation = false;
                } else if matches!(self.scope, Scope::OutsideFunction) {
                    self.visit_annotation(&stmt.annotation);
                }
                self.visit_expr(&stmt.target);
            }
            Stmt::Return(ret) => {
                if matches!(self.scope, Scope::OutsideFunction) {
                    self.error(
                        ret.range(),
                        ErrorKind::InvalidSyntax,
                        "Invalid `return` outside of a function",
                    );
                } else if let Scope::AsyncFunction(function) = &mut self.scope
                    && let Some(value) = &ret.value
                {
                    function.value_returns.push(value.range());
                }
                walk_stmt(self, stmt);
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
        match expr {
            Expr::Yield(_) | Expr::YieldFrom(_) => {
                let is_from = matches!(expr, Expr::YieldFrom(_));
                let message = match &mut self.scope {
                    Scope::AsyncFunction(function) => {
                        function.has_yield = true;
                        is_from.then_some("Invalid `yield from` in async function")
                    }
                    Scope::SyncFunction => None,
                    Scope::OutsideFunction | Scope::Comprehension => Some(if is_from {
                        "Invalid `yield from` outside of a function"
                    } else {
                        "Invalid `yield` outside of a function"
                    }),
                };
                if !self.local_annotation
                    && let Some(message) = message
                {
                    self.error(expr.range(), ErrorKind::InvalidYield, message);
                }
                walk_expr(self, expr);
            }
            Expr::Lambda(lambda) => {
                if let Some(parameters) = &lambda.parameters {
                    self.visit_parameters(parameters);
                }
                self.with_scope(Scope::SyncFunction, |this| this.visit_expr(&lambda.body));
            }
            Expr::ListComp(comp) => {
                self.visit_comprehension_scope(&comp.generators, |this| this.visit_expr(&comp.elt))
            }
            Expr::SetComp(comp) => {
                self.visit_comprehension_scope(&comp.generators, |this| this.visit_expr(&comp.elt))
            }
            Expr::DictComp(comp) => self.visit_comprehension_scope(&comp.generators, |this| {
                if let Some(key) = &comp.key {
                    this.visit_expr(key);
                }
                this.visit_expr(&comp.value);
            }),
            Expr::Generator(comp) => {
                self.visit_comprehension_scope(&comp.generators, |this| this.visit_expr(&comp.elt))
            }
            _ => walk_expr(self, expr),
        }
    }
}
