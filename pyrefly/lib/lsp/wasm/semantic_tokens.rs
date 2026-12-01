/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use lsp_types::SemanticToken;
use lsp_types::SemanticTokenModifiers;
use lsp_types::SemanticTokenTypes;
use pyrefly_build::handle::Handle;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::symbol_kind::SymbolKind;
use pyrefly_types::literal::Lit;
use pyrefly_types::type_alias::TypeAliasData;
use pyrefly_types::types::AnyStyle;
use pyrefly_types::types::Type;
use ruff_python_ast::ExprAttribute;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;

use crate::alt::answers_solver::AnswersSolver;
use crate::binding::binding::Key;
use crate::binding::scope::is_constant_name;
use crate::state::ide::find_definition_key_from;
use crate::state::lsp::FindPreference;
use crate::state::lsp::ImportBehavior;
use crate::state::lsp::attribute_symbol_kind_from_type;
use crate::state::lsp::class_symbol_kind;
use crate::state::semantic_tokens::SemanticTokenBuilder;
use crate::state::semantic_tokens::SemanticTokensLegends;
use crate::state::semantic_tokens::disabled_ranges_for_module;
use crate::state::semantic_tokens::maybe_add_default_library_modifier;
use crate::state::state::Transaction;
use crate::state::state::TransactionHandle;

impl Transaction<'_> {
    /// Classify an attribute using its value type and effective definition. Return `None`
    /// for an attribute that does not resolve: one whose receiver is unknown, or whose lookup
    /// failed. An attribute with no type trace is not known to be unresolved, so it is a
    /// property.
    fn attribute_semantic_token(
        &self,
        solver: &AnswersSolver<TransactionHandle<'_>>,
        handle: &Handle,
        attr: &ExprAttribute,
    ) -> Option<(SemanticTokenTypes, Vec<SemanticTokenModifiers>)> {
        let answers = solver.current();
        let Some(ty) = answers.get_type_trace(attr.range()) else {
            return Some((SemanticTokenTypes::Property, Vec::new()));
        };
        let base = answers.get_type_trace(attr.value.range());
        if matches!(ty, Type::Any(AnyStyle::Error)) || matches!(base, Some(Type::Any(_))) {
            return None;
        }
        let kind = match &ty {
            Type::ClassDef(cls) => class_symbol_kind(solver, cls),
            _ => attribute_symbol_kind_from_type(&ty),
        };
        let name = &attr.attr.id;
        // A module attribute is a module-level name, so it is classified like that name. The
        // value type already tells functions, classes, and modules apart. The export tells
        // the other names apart, for example a constant from a variable.
        if let Some(Type::Module(module)) = &base
            && let Some((def_handle, _, export)) = self.resolve_named_import(
                handle,
                ModuleName::from_parts(module.parts()),
                name.clone(),
                FindPreference::default(),
            )
        {
            let symbol_kind = match export.symbol_kind {
                Some(symbol_kind) if kind == SymbolKind::Attribute => symbol_kind,
                _ => kind,
            };
            let (token_type, mut modifiers) =
                symbol_kind.to_lsp_semantic_token_type_with_modifiers();
            maybe_add_default_library_modifier(def_handle.module(), &mut modifiers);
            return Some((token_type, modifiers));
        }
        // Enum-valued fields can have the same type as enum members, a field is `Final` only
        // through its declaration, and a `def` declares a method even when a decorator turns it
        // into a callable object. Check the winning declaration on each receiver branch, not
        // shadowed bases.
        let is_enum_literal = ty
            .as_unions()
            .iter()
            .all(|ty| matches!(ty, Type::Literal(lit) if matches!(lit.value, Lit::Enum(_))));
        let (is_enum_member, is_final, is_method) = if (is_enum_literal
            || kind == SymbolKind::Attribute)
            && let Some(base) = base
            && let Some(classes) = solver.attribute_lookup_classes(&base)
            && !classes.is_empty()
            && let Some(members) = classes
                .iter()
                .map(|cls| solver.get_class_member_with_defining_class(cls, name))
                .collect::<Option<Vec<_>>>()
        {
            (
                is_enum_literal
                    && members.iter().all(|member| {
                        solver
                            .get_enum_member(&member.defining_class, name)
                            .is_some()
                    }),
                members
                    .iter()
                    .all(|member| member.value.has_final_qualifier()),
                members.iter().all(|member| {
                    solver
                        .get_class_fields(&member.defining_class)
                        .is_some_and(|fields| fields.is_field_def(name))
                        && member.value.ty().property_metadata().is_none()
                }),
            )
        } else {
            (false, false, false)
        };
        if is_enum_member {
            return Some((SemanticTokenTypes::EnumMember, Vec::new()));
        }
        let kind = if kind == SymbolKind::Attribute && is_method {
            SymbolKind::Method
        } else {
            kind
        };
        let (token_type, mut modifiers) = kind.to_lsp_semantic_token_type_with_modifiers();
        if kind == SymbolKind::Attribute && (is_final || is_constant_name(name)) {
            modifiers.push(SemanticTokenModifiers::Readonly);
        }
        Some((token_type, modifiers))
    }

    /// Whether `key` names a type alias of `Literal` values. Pylance colors such an alias as a
    /// variable, and other type aliases as classes.
    fn is_literal_type_alias(&self, handle: &Handle, key: &Key) -> bool {
        let Some(answers) = self.get_answers(handle) else {
            return false;
        };
        let Some(Type::TypeAlias(alias)) = answers.get_type_at(answers.bindings().key_to_idx(key))
        else {
            return false;
        };
        let TypeAliasData::Value(alias) = alias.as_ref() else {
            return false;
        };
        matches!(alias.as_type(), Type::Type(ty)
            if ty.as_unions().iter().all(|ty| matches!(ty, Type::Literal(_))))
    }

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
            let mut builder = SemanticTokenBuilder::new(
                module_info.contents().as_str(),
                &is_forward_ref,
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
                &|attr| self.attribute_semantic_token(&solver, handle, attr),
                &|key: &Key| {
                    let find_preference = FindPreference {
                        import_behavior: ImportBehavior::StopAtRenamedImports,
                        fall_back_to_unresolved_import: false,
                        ..Default::default()
                    };
                    if let Some((def_handle, export)) =
                        self.key_to_export_with_solver(&solver, handle, key, find_preference)
                    {
                        let symbol_kind = match export.symbol_kind? {
                            SymbolKind::TypeAlias if self.is_literal_type_alias(handle, key) => {
                                SymbolKind::Variable
                            }
                            symbol_kind => symbol_kind,
                        };
                        return Some((def_handle.module(), symbol_kind));
                    }
                    // An implicit module global, such as `__name__`, has no definition. It is a
                    // constant, like the export of an implicit global.
                    matches!(
                        find_definition_key_from(solver.bindings(), key),
                        Some(Key::ImplicitGlobal(_))
                    )
                    .then(|| (handle.module(), SymbolKind::Constant))
                },
                &|level, name| {
                    module_info
                        .name()
                        .new_maybe_relative(module_info.path().is_init(), level, Some(name))
                        .is_some_and(|module| {
                            self.import_handle(handle, module, None).finding().is_some()
                        })
                },
            );
            legends.convert_tokens_into_lsp_semantic_tokens(
                &builder.all_tokens_sorted(),
                module_info,
                limit_range,
                limit_cell_idx,
            )
        })
    }
}
