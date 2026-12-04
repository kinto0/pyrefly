/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use itertools::Itertools;
use lsp_types::SemanticToken;
use lsp_types::SemanticTokenModifiers;
use pyrefly_build::handle::Handle;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::short_identifier::ShortIdentifier;
use pyrefly_python::symbol_kind::SymbolKind;
use pyrefly_types::types::Type;
use ruff_python_ast::ExprContext;
use ruff_python_ast::ExprName;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;
use starlark_map::Hashed;

use crate::binding::binding::Key;
use crate::binding::binding::KeyClass;
use crate::state::ide::find_definition_key_from;
use crate::state::lsp::FindPreference;
use crate::state::lsp::ImportBehavior;
use crate::state::lsp::is_readonly_property;
use crate::state::semantic_tokens::SemanticTokenBuilder;
use crate::state::semantic_tokens::SemanticTokensLegends;
use crate::state::semantic_tokens::disabled_ranges_for_module;
use crate::state::semantic_tokens::maybe_add_default_library_modifier;
use crate::state::state::Transaction;

/// Add the `async`, `static`, and `abstract` modifiers of a function or method type.
fn add_function_modifiers(ty: &Type, modifiers: &mut Vec<SemanticTokenModifiers>) {
    let Some(metadata) = ty.toplevel_func_metadata() else {
        return;
    };
    let flags = &metadata.flags;
    modifiers.extend(
        [
            (flags.is_async, SemanticTokenModifiers::Async),
            (flags.is_staticmethod, SemanticTokenModifiers::Static),
            (flags.is_abstract_method, SemanticTokenModifiers::Abstract),
        ]
        .into_iter()
        .filter_map(|(is_set, modifier)| is_set.then_some(modifier)),
    );
}

impl Transaction<'_> {
    pub fn semantic_tokens(
        &self,
        handle: &Handle,
        limit_range: Option<TextRange>,
        limit_cell_idx: Option<usize>,
        include_syntax_tokens: bool,
    ) -> Option<Vec<SemanticToken>> {
        let module_info = self.get_module_info(handle)?;
        let parsed = self.get_parsed_module(handle)?;
        let ast = parsed.module();
        let legends = SemanticTokensLegends::new();
        let disabled_ranges = disabled_ranges_for_module(ast.as_ref(), *handle.sys_info());
        // All queries share one solver, because creating a solver costs more than most queries.
        // A module without answers has no solver, so it gets no tokens.
        self.ad_hoc_solve(handle, "semantic_tokens", |solver| {
            let is_forward_ref = |range| solver.bindings().is_forward_ref(range);
            let is_redefinition = |name: &ExprName| solver.bindings().is_redefinition(name);
            let mut builder = SemanticTokenBuilder::new(
                module_info.contents().as_str(),
                &is_forward_ref,
                &is_redefinition,
                limit_range,
                disabled_ranges,
            );
            if let Some(tokens) = parsed.tokens() {
                if include_syntax_tokens {
                    builder.process_syntax_tokens(&tokens, &ast);
                } else {
                    builder.process_escape_sequences(&tokens, module_info.contents().as_str());
                }
            }
            builder.process_ast(
                &ast,
                &|attr| {
                    let symbol = self.attribute_symbol(
                        &solver,
                        handle,
                        attr.range(),
                        attr.value.range(),
                        &attr.attr.id,
                    )?;
                    let kind = if symbol.is_property {
                        SymbolKind::Attribute
                    } else {
                        symbol.kind
                    };
                    let (token_type, mut modifiers) =
                        kind.to_lsp_semantic_token_type_with_modifiers();
                    let ty = solver.current().get_type_trace(attr.range());
                    // A method is defined where the class that declares it is, like `str.join` in
                    // `builtins`. A field that holds a function, like `self.handler = print`, is
                    // defined where its class is, not where the function is.
                    let defining_module = symbol.defining_module.or_else(|| {
                        ty.as_ref()?.toplevel_func_metadata()?;
                        let base = solver.current().get_type_trace(attr.value.range())?;
                        solver
                            .lookup_attribute_members(&base, &attr.attr.id)?
                            .iter()
                            .map(|member| member.defining_class.module_name())
                            .all_equal_value()
                            .ok()
                    });
                    if let Some(module) = defining_module {
                        maybe_add_default_library_modifier(module, &mut modifiers);
                    }
                    if symbol.is_readonly {
                        modifiers.push(SemanticTokenModifiers::Readonly);
                    }
                    if let Some(ty) = &ty {
                        add_function_modifiers(ty, &mut modifiers);
                    }
                    if attr.ctx == ExprContext::Store
                        && solver.bindings().is_attribute_declaration(attr.attr.range)
                    {
                        modifiers.push(SemanticTokenModifiers::Declaration);
                    }
                    Some((token_type, modifiers))
                },
                &|key: &Key| {
                    let find_preference = FindPreference {
                        import_behavior: ImportBehavior::StopAtRenamedImports,
                        fall_back_to_unresolved_import: false,
                        ..Default::default()
                    };
                    let (def_module, symbol_kind) = if let Some((def_handle, export)) =
                        self.key_to_export_with_solver(&solver, handle, key, find_preference)
                    {
                        (def_handle.module(), export.symbol_kind?)
                    } else if matches!(
                        find_definition_key_from(solver.bindings(), key),
                        Some(Key::ImplicitGlobal(_))
                    ) {
                        // An implicit module global, such as `__name__`, has no definition. It is
                        // a constant, like the export of an implicit global, and the runtime
                        // provides it, like a name from `builtins`.
                        (ModuleName::builtins(), SymbolKind::Constant)
                    } else {
                        return None;
                    };
                    let (token_type, mut modifiers) =
                        symbol_kind.to_lsp_semantic_token_type_with_modifiers();
                    maybe_add_default_library_modifier(def_module, &mut modifiers);
                    if let Some(idx) = solver.bindings().key_to_idx_hashed_opt(Hashed::new(key))
                        && let Some(info) = solver.current().get_idx(idx)
                    {
                        add_function_modifiers(info.ty(), &mut modifiers);
                    }
                    Some((token_type, modifiers))
                },
                &|level, name| {
                    module_info
                        .name()
                        .new_maybe_relative(module_info.path().is_init(), level, Some(name))
                        .is_some_and(|module| {
                            self.import_handle(handle, module, None).finding().is_some()
                        })
                },
                &|class_def, name| {
                    let key = KeyClass(ShortIdentifier::new(&class_def.name));
                    solver
                        .bindings()
                        .key_to_idx_hashed_opt(Hashed::new(&key))
                        .and_then(|idx| solver.get_idx(idx).0)
                        .and_then(|cls| solver.get_class_member(&cls, name))
                        .is_some_and(|member| is_readonly_property(&member))
                },
            );
            // A string in `__all__` names a module-level name, so it gets that name's token.
            for (_, name, content_range) in self.get_exports_data(handle).dunder_all_names() {
                if let Some(content_range) = content_range
                    && let Some((def_handle, _, export)) = self.resolve_named_import(
                        handle,
                        handle.module(),
                        name.clone(),
                        FindPreference::default(),
                    )
                    && let Some(symbol_kind) = export.symbol_kind
                {
                    let (token_type, mut modifiers) =
                        symbol_kind.to_lsp_semantic_token_type_with_modifiers();
                    maybe_add_default_library_modifier(def_handle.module(), &mut modifiers);
                    builder.push_if_in_range(content_range, token_type, modifiers);
                }
            }
            legends.convert_tokens_into_lsp_semantic_tokens(
                &builder.all_tokens_sorted(),
                module_info,
                limit_range,
                limit_cell_idx,
            )
        })
    }
}
