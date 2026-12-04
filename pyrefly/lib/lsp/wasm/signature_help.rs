/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashMap;
use std::iter::once;
use std::sync::Arc;

use dupe::Dupe;
use itertools::Itertools;
use lsp_types::ActiveParameter;
use lsp_types::Documentation;
use lsp_types::MarkupContent;
use lsp_types::MarkupKind;
use lsp_types::ParameterInformation;
use lsp_types::ParameterInformationLabel;
use lsp_types::SignatureHelp;
use lsp_types::SignatureInformation;
use pyrefly_build::handle::Handle;
use pyrefly_python::ast::Ast;
use pyrefly_python::docstring::DocRanges;
use pyrefly_python::docstring::Docstring;
use pyrefly_python::docstring::parse_parameter_documentation;
use pyrefly_python::module::Module;
use pyrefly_types::display::LspDisplayMode;
use pyrefly_types::display::TypeDisplayContext;
use pyrefly_types::function::FuncDefId;
use pyrefly_util::prelude::VecExt;
use pyrefly_util::visit::Visit;
use ruff_python_ast::Expr;
use ruff_python_ast::ExprCall;
use ruff_python_ast::name::Name;
use ruff_python_ast::token::TokenKind;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;
use ruff_text_size::TextSize;
use vec1::Vec1;

use crate::alt::answers::TraceReceiver;
use crate::lsp::wasm::hover::func_def_doc_ranges;
use crate::state::lsp::FindPreference;
use crate::state::state::Transaction;
use crate::types::callable::Param;
use crate::types::callable::Params;
use crate::types::env::TypeEnv;
use crate::types::types::Type;

/// A call signature with receiver information that its type alone cannot express.
pub(crate) struct CallSignature {
    pub callable: Type,
    pub receiver: TraceReceiver,
    /// The definition of this overload, whose own docs take precedence over the callee docs.
    /// `None` if the call has a single signature.
    pub overload: Option<Arc<FuncDefId>>,
}

/// Information about a call site at the cursor position, returned by
/// [`Transaction::get_callables_from_call`].
pub(crate) struct CallInfo {
    /// All callable signatures at this call site (one per overload, or just one).
    pub callables: Vec<CallSignature>,
    /// Which overload the type-checker resolved, if any.
    /// `None` when overloads were expanded from a type without call-site analysis.
    pub chosen_overload_index: Option<usize>,
    /// Which argument position the cursor is in.
    pub active_argument: ActiveArgument,
    /// Source range of the callee expression (used to look up documentation).
    pub callee_range: TextRange,
    /// Ranges of positional arguments already fully provided before the cursor.
    /// Used to filter compatible overloads during completion.
    pub provided_arg_ranges: Vec<TextRange>,
}

pub(crate) fn is_constructor_call(callee_type: Type) -> bool {
    matches!(
        callee_type,
        Type::ClassDef(_) | Type::SpecializedClassDef(_) | Type::Type(_)
    )
}

// Normally the constructor for a class returns `None`, but for hover/signature we change it to show the class for clarity
// So the constructor for `C` would be `(self) -> C` instead of `(self) -> None`
pub(crate) fn override_constructor_return_type(constructor_type: Type) -> Option<Type> {
    let mut callable = constructor_type.clone().to_callable()?;
    if !callable.ret.is_none() {
        return None;
    }
    if let Params::List(ref params_list) = callable.params
        && let Some(Param::Pos(name, self_type, _) | Param::PosOnly(Some(name), self_type, _)) =
            params_list.items().first()
        && (name.as_str() == "self" || name.as_str() == "cls" || name.as_str() == "_cls")
    {
        callable.ret = self_type.clone();
        Some(Type::Callable(Box::new(callable)))
    } else {
        None
    }
}

/// The currently active argument in a function call for signature help.
#[derive(Debug)]
pub(crate) enum ActiveArgument {
    /// The cursor is within an existing positional argument at the given index.
    Positional(usize),
    /// The cursor is within a keyword argument whose name is provided.
    Keyword(Name),
    /// The cursor is in the argument list but not inside any argument expression yet.
    Next(usize),
}

impl Transaction<'_> {
    fn visit_finding_signature_range<'a>(
        x: &'a Expr,
        find: TextSize,
        res: &mut Option<(&'a ExprCall, ActiveArgument, Vec<TextRange>)>,
    ) {
        if let Expr::Call(call) = x
            && call.arguments.range.contains_inclusive(find)
        {
            if Self::visit_positional_signature_args(call, find, res) {
                return;
            }
            if Self::visit_keyword_signature_args(call, find, res) {
                return;
            }
            if res.is_none() {
                // Collect ranges of positional args already fully provided (before the cursor).
                let provided_arg_ranges: Vec<TextRange> = call
                    .arguments
                    .args
                    .iter()
                    .filter(|arg| arg.range().end() <= find)
                    .map(|arg| arg.range())
                    .collect();
                *res = Some((
                    call,
                    ActiveArgument::Next(call.arguments.len()),
                    provided_arg_ranges,
                ));
            }
        } else {
            x.recurse(&mut |x| Self::visit_finding_signature_range(x, find, res));
        }
    }

    fn visit_positional_signature_args<'a>(
        call: &'a ExprCall,
        find: TextSize,
        res: &mut Option<(&'a ExprCall, ActiveArgument, Vec<TextRange>)>,
    ) -> bool {
        for (i, arg) in call.arguments.args.as_ref().iter().enumerate() {
            if arg.range().contains_inclusive(find) {
                Self::visit_finding_signature_range(arg, find, res);
                if res.is_some() {
                    return true;
                }
                // Collect ranges of positional args already fully provided (before this one).
                // `.take(i)` is sufficient; all args before index `i` necessarily end
                // before the cursor since AST sibling ranges don't overlap.
                let provided_arg_ranges: Vec<TextRange> = call
                    .arguments
                    .args
                    .iter()
                    .take(i)
                    .map(|a| a.range())
                    .collect();
                *res = Some((call, ActiveArgument::Positional(i), provided_arg_ranges));
                return true;
            }
        }
        false
    }

    fn visit_keyword_signature_args<'a>(
        call: &'a ExprCall,
        find: TextSize,
        res: &mut Option<(&'a ExprCall, ActiveArgument, Vec<TextRange>)>,
    ) -> bool {
        let kwarg_start_idx = call.arguments.args.len();
        call.arguments.keywords.iter().enumerate().any(|(j, kw)| {
            if kw.range.contains_inclusive(find) {
                Self::visit_finding_signature_range(&kw.value, find, res);
                if res.is_some() {
                    return true;
                }
                let active_argument = match kw.arg.as_ref() {
                    Some(identifier) => ActiveArgument::Keyword(identifier.id.clone()),
                    None => ActiveArgument::Positional(kwarg_start_idx + j),
                };
                // Collect ranges of positional args already fully provided (before the cursor).
                let provided_arg_ranges: Vec<TextRange> = call
                    .arguments
                    .args
                    .iter()
                    .filter(|arg| arg.range().end() <= find)
                    .map(|arg| arg.range())
                    .collect();
                *res = Some((call, active_argument, provided_arg_ranges));
                true
            } else {
                false
            }
        })
    }

    /// Finds the callable(s) (multiple if overloads exist) at position in document.
    /// Returns `None` when the cursor is not inside a call expression.
    pub(crate) fn get_callables_from_call(
        &self,
        handle: &Handle,
        position: TextSize,
    ) -> Option<CallInfo> {
        let parsed_module = self.get_parsed_module(handle)?;
        let mod_module = parsed_module.module();
        let mut res = None;
        Ast::visit_covering_exprs(&mod_module, position, &mut |x| {
            Self::visit_finding_signature_range(x, position, &mut res)
        });
        let (call, mut active_argument, provided_arg_ranges) = res?;
        let callee_range = call.func.range();
        let call_args_range = call.arguments.range;
        if let ActiveArgument::Next(index) = &mut active_argument {
            let tokens = parsed_module.tokens()?;
            // Skip argument expressions so commas in lambda parameters are not separators.
            // The empty final range includes the gap after the last argument.
            let argument_ranges = call
                .arguments
                .iter_source_order()
                .map(|arg| arg.range())
                .chain(once(TextRange::empty(call_args_range.end())));
            let mut gap_start = call_args_range.start();
            *index = 0;
            for range in argument_ranges {
                if gap_start >= position {
                    break;
                }
                // Gap endpoints are AST boundaries, so they cannot split lexer tokens.
                // The cursor can be inside a token; use it only as an iterator cutoff.
                *index += tokens
                    .in_range(TextRange::new(gap_start, range.start()))
                    .iter()
                    .take_while(|token| token.start() < position)
                    .filter(|token| token.kind() == TokenKind::Comma)
                    .count();
                gap_start = range.end();
            }
        }
        let answers = self.get_answers(handle)?;
        if let Some((overloads, chosen_overload_index)) =
            answers.get_all_overload_trace(call_args_range)
        {
            let callables = overloads.into_map(|trace| CallSignature {
                callable: Type::Callable(Box::new(trace.callable)),
                receiver: trace.receiver,
                overload: trace.func_def_id,
            });
            Some(CallInfo {
                callables,
                chosen_overload_index,
                active_argument,
                callee_range,
                provided_arg_ranges,
            })
        } else {
            answers.get_type_trace(callee_range).map(|t| {
                let coerced = self.coerce_type_to_callable(handle, t);
                // If the coerced type is an Overload, expand it into multiple signatures
                // so signature help displays each overload separately.
                if let Type::Overload(overload) = coerced {
                    let callables: Vec<CallSignature> = overload
                        .signatures
                        .into_iter()
                        .map(|s| {
                            let callable = s.as_type();
                            CallSignature {
                                overload: callable
                                    .toplevel_func_metadata()
                                    .and_then(|metadata| metadata.kind.as_func_def_id())
                                    .map(|id| Arc::new(id.clone())),
                                callable,
                                receiver: TraceReceiver::Unknown,
                            }
                        })
                        .collect();
                    CallInfo {
                        callables,
                        chosen_overload_index: None,
                        active_argument,
                        callee_range,
                        provided_arg_ranges,
                    }
                } else {
                    CallInfo {
                        callables: vec![CallSignature {
                            callable: coerced,
                            receiver: TraceReceiver::Unknown,
                            overload: None,
                        }],
                        chosen_overload_index: Some(0),
                        active_argument,
                        callee_range,
                        provided_arg_ranges,
                    }
                }
            })
        }
    }

    /// Filters a list of overloaded callables to only those whose positional
    /// parameters are compatible with the types of already-provided arguments.
    /// Falls back to returning all callables if none are compatible or if
    /// no arguments have been provided yet.
    pub(crate) fn filter_compatible_overloads(
        &self,
        handle: &Handle,
        callables: Vec<Type>,
        provided_arg_ranges: &[TextRange],
    ) -> Vec<Type> {
        if provided_arg_ranges.is_empty() || callables.len() <= 1 {
            return callables;
        }
        let answers = match self.get_answers(handle) {
            Some(a) => a,
            None => return callables,
        };
        let arg_types: Vec<Option<Type>> = provided_arg_ranges
            .iter()
            .map(|range| answers.get_type_trace(*range))
            .collect();
        if arg_types.iter().all(|t| t.is_none()) {
            return callables;
        }

        let compatible: Vec<Type> = callables
            .iter()
            .filter(|callable| {
                let Some(params) =
                    Self::normalize_singleton_function_type_into_params((*callable).clone())
                else {
                    return true; // Can't analyze — keep it
                };
                arg_types.iter().enumerate().all(|(i, arg_type)| {
                    let Some(arg_type) = arg_type else {
                        return true;
                    };
                    let Some(param) = params.get(i) else {
                        return false; // More args than params
                    };
                    self.ad_hoc_solve(handle, "filter_compatible_overloads", |solver| {
                        solver.is_subset_eq(arg_type, param.as_type())
                    })
                    .unwrap_or(true)
                })
            })
            .cloned()
            .collect();

        if compatible.is_empty() {
            callables
        } else {
            compatible
        }
    }

    fn find_range_and_module(
        &self,
        handle: &Handle,
        pos: TextSize,
        preference: FindPreference,
    ) -> Option<(TextRange, Module)> {
        self.find_definition(handle, pos, preference)
            .map(Vec1::into_vec)
            .unwrap_or_default()
            .into_iter()
            .find_map(|item| {
                item.doc_ranges
                    .docstring()
                    .map(|range| (range, item.module.clone()))
            })
    }

    /// Parameter documentation for the callee at `callee_range`, read from its docstring and
    /// from `Doc` metadata in its parameter annotations. `Doc` text takes precedence.
    pub(crate) fn parameter_documentation_for_callee(
        &self,
        handle: &Handle,
        callee_range: TextRange,
    ) -> Option<HashMap<String, String>> {
        let position = callee_range.end();
        let source_preference = FindPreference {
            prefer_pyi: false,
            include_interpreter_stdlib: true,
            ..Default::default()
        };

        let mut docs = self
            .find_range_and_module(handle, position, source_preference)
            .or_else(|| self.find_range_and_module(handle, position, FindPreference::default()))
            .map(|(range, module)| parse_parameter_documentation(module.code_at(range)))
            .unwrap_or_default();

        if let Some(item) = [source_preference, FindPreference::default()]
            .into_iter()
            .find_map(|preference| {
                let items = self.find_definition(handle, position, preference).ok()?;
                items.into_vec().into_iter().next()
            })
        {
            docs.extend(item.doc_ranges.parameter_docs(&item.module));
        }

        if let Some((doc_ranges, module)) = self.callee_type_doc_ranges(handle, callee_range) {
            for (name, doc) in Self::parameter_docs_of(&doc_ranges, &module) {
                docs.entry(name).or_insert(doc);
            }
        }

        if docs.is_empty() { None } else { Some(docs) }
    }

    /// Parameter docs of one function, read from its docstring and from `Doc` metadata in its
    /// parameter annotations. `Doc` text takes precedence.
    fn parameter_docs_of(doc_ranges: &DocRanges, module: &Module) -> HashMap<String, String> {
        let mut docs = doc_ranges
            .docstring()
            .map(|range| parse_parameter_documentation(module.code_at(range)))
            .unwrap_or_default();
        docs.extend(doc_ranges.parameter_docs(module));
        docs
    }

    /// Doc ranges of the function that the callee at `callee_range` evaluates to, and its module.
    /// Unlike definition lookup, this sees through a function alias (`alias = greet`) and finds
    /// the implementation of an imported overloaded function.
    fn callee_type_doc_ranges(
        &self,
        handle: &Handle,
        callee_range: TextRange,
    ) -> Option<(DocRanges, Module)> {
        let callee_type = self.get_answers(handle)?.get_type_trace(callee_range)?;
        let func_id = callee_type
            .toplevel_func_metadata()?
            .kind
            .as_func_def_id()?;
        func_def_doc_ranges(self, handle, func_id)
    }

    /// Extract the full docstring for a callee to display in signature help.
    fn function_docstring_for_callee(
        &self,
        handle: &Handle,
        callee_range: TextRange,
    ) -> Option<Docstring> {
        let position = callee_range.end();
        let (docstring_range, module) = self
            .find_range_and_module(
                handle,
                position,
                FindPreference {
                    prefer_pyi: false,
                    include_interpreter_stdlib: true,
                    ..Default::default()
                },
            )
            .or_else(|| self.find_range_and_module(handle, position, FindPreference::default()))
            .or_else(|| {
                let (doc_ranges, module) = self.callee_type_doc_ranges(handle, callee_range)?;
                Some((doc_ranges.docstring()?, module))
            })?;

        Some(Docstring(docstring_range, module))
    }

    pub(crate) fn normalize_singleton_function_type_into_params(type_: Type) -> Option<Vec<Param>> {
        let callable = type_.to_callable()?;
        if let Params::List(params_list) = callable.params {
            if let Some(Param::PosOnly(Some(name), _, _) | Param::Pos(name, _, _)) =
                params_list.items().first()
                && (name.as_str() == "self"
                    || name.as_str() == "__self"
                    || name.as_str() == "cls"
                    || name.as_str() == "_cls")
            {
                let mut params = params_list.into_items();
                params.remove(0);
                return Some(params);
            }
            return Some(params_list.into_items());
        }
        None
    }

    pub(crate) fn active_parameter_index(
        params: &[Param],
        active_argument: &ActiveArgument,
    ) -> Option<usize> {
        match active_argument {
            ActiveArgument::Positional(index) | ActiveArgument::Next(index) => {
                (*index < params.len()).then_some(*index)
            }
            ActiveArgument::Keyword(name) => params
                .iter()
                .position(|param| param.name().is_some_and(|param_name| param_name == name)),
        }
    }

    fn create_signature_information(
        env: &dyn TypeEnv,
        type_: Type,
        active_argument: &ActiveArgument,
        parameter_docs: Option<&HashMap<String, String>>,
        function_docstring: Option<&Docstring>,
        consumes_receiver: bool,
    ) -> SignatureInformation {
        let mut display_type = type_.deterministic_printing();

        // Binding consumes the receiver regardless of its parameter name.
        if consumes_receiver {
            display_type.transform_toplevel_callable_signatures(|callable, _| {
                if let Some(stripped) = callable.strip_first_param() {
                    *callable = stripped;
                }
            });
        }

        let label = display_type.as_lsp_string(env, LspDisplayMode::SignatureHelp);
        let (parameters, active_parameter) = if let Some(Params::List(params)) =
            display_type.to_callable().map(|callable| callable.params)
        {
            let params = params.items();
            // Create a type display context for consistent parameter formatting
            let param_types: Vec<&Type> = params.iter().map(|p| p.as_type()).collect();
            let mut type_ctx = TypeDisplayContext::new(env, &param_types);
            type_ctx.set_lsp_display_mode(LspDisplayMode::SignatureHelp);

            let active_parameter =
                Self::active_parameter_index(params, active_argument).map(|idx| idx as u32);

            let parameter_info: Vec<ParameterInformation> = params
                .iter()
                .map(|param| ParameterInformation {
                    label: ParameterInformationLabel::String(param.format_for_signature(&type_ctx)),
                    documentation: param
                        .name()
                        .and_then(|name| parameter_docs.and_then(|docs| docs.get(name.as_str())))
                        .map(|text| {
                            lsp_types::Documentation::MarkupContent(lsp_types::MarkupContent {
                                kind: lsp_types::MarkupKind::Markdown,
                                value: text.clone(),
                            })
                        }),
                })
                .collect();
            (Some(parameter_info), active_parameter)
        } else {
            (None, None)
        };
        SignatureInformation {
            label,
            documentation: function_docstring.map(|docstring| {
                Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: docstring.resolve(),
                })
            }),
            parameters,
            active_parameter: active_parameter.map(ActiveParameter::Int),
        }
    }

    pub(crate) fn get_signature_help_at(
        &self,
        handle: &Handle,
        position: TextSize,
    ) -> Option<SignatureHelp> {
        self.get_callables_from_call(handle, position).map(
            |CallInfo {
                 callables,
                 chosen_overload_index,
                 active_argument,
                 callee_range,
                 ..
             }| {
                let parameter_docs = self.parameter_documentation_for_callee(handle, callee_range);
                let function_docstring = self.function_docstring_for_callee(handle, callee_range);
                let type_env = self.type_env(handle);

                // Traces without receiver information fall back to the callee type.
                let callee_type = self
                    .get_answers(handle)
                    .and_then(|ans| ans.get_type_trace(callee_range));
                let is_constructor_call = callee_type.clone().is_some_and(is_constructor_call);
                let consumes_receiver = is_constructor_call
                    || callee_type
                        .map(|ty| self.coerce_type_to_callable(handle, ty))
                        .is_some_and(|ty| matches!(ty, Type::BoundMethod(_)));

                let signatures = callables
                    .into_iter()
                    .map(
                        |CallSignature {
                             callable: t,
                             receiver,
                             overload,
                         }| {
                            let overload_docs =
                                overload.and_then(|id| func_def_doc_ranges(self, handle, &id));
                            let overload_docstring =
                                overload_docs.as_ref().and_then(|(doc_ranges, module)| {
                                    Some(Docstring(doc_ranges.docstring()?, module.dupe()))
                                });
                            let overload_parameter_docs =
                                overload_docs.map(|(doc_ranges, module)| {
                                    let mut docs = parameter_docs.clone().unwrap_or_default();
                                    docs.extend(Self::parameter_docs_of(&doc_ranges, &module));
                                    docs
                                });
                            let consumes_receiver = match receiver {
                                TraceReceiver::Unknown => consumes_receiver,
                                TraceReceiver::Present => true,
                                TraceReceiver::Stripped => false,
                            };
                            let t = if is_constructor_call {
                                override_constructor_return_type(t.clone()).unwrap_or(t)
                            } else {
                                t
                            };
                            Self::create_signature_information(
                                &type_env,
                                t,
                                &active_argument,
                                overload_parameter_docs.as_ref().or(parameter_docs.as_ref()),
                                overload_docstring.as_ref().or(function_docstring.as_ref()),
                                consumes_receiver,
                            )
                        },
                    )
                    .collect_vec();
                let chosen = chosen_overload_index.unwrap_or_default();
                let active_parameter = signatures
                    .get(chosen)
                    .and_then(|info| info.active_parameter);
                SignatureHelp {
                    signatures,
                    active_signature: Some(chosen as u32),
                    active_parameter,
                }
            },
        )
    }
}
