/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! A structural inventory of explicit client expressions, without compatibility policy.

use std::collections::BTreeMap;
use std::iter;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::ensure;
use pyrefly_build::handle::Handle;
use pyrefly_config::error_kind::ErrorKind;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePathDetails;
use pyrefly_types::callable::Param;
use pyrefly_types::callable::Params;
use pyrefly_types::callable::Required;
use pyrefly_types::env::TypeEnv;
use pyrefly_types::known_class::KnownClass;
use pyrefly_types::types::Type;
use pyrefly_util::absolutize::Absolutize as _;
use pyrefly_util::display::DisplayWithCtx;
use ruff_python_ast::Expr;
use ruff_python_ast::Stmt;
use ruff_text_size::Ranged;
use serde::Serialize;

use crate::export::exports::ExportLocation;
use crate::state::state::Transaction;

#[derive(Serialize)]
pub(super) struct ApiResult {
    schema_version: u32,
    imports: BTreeMap<String, Option<PathBuf>>,
    symbols: BTreeMap<String, Symbol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exports: Option<BTreeMap<String, Option<ModuleExports>>>,
}

#[derive(Serialize)]
struct ModuleExports {
    direct: BTreeMap<String, DirectExport>,
    wildcard: Vec<String>,
    wildcard_complete: bool,
}

#[derive(Serialize)]
struct DirectExport {
    public: bool,
    from_module: Option<String>,
    from_name: Option<String>,
}

fn module_exports(transaction: &Transaction, handle: &Handle) -> Option<ModuleExports> {
    let load = transaction.get_load(handle)?;
    if !load.load_errors.is_empty() {
        return None;
    }
    let exports = transaction.get_exports_data(handle);
    let wildcard = transaction.get_wildcard_exports(handle);
    let direct = transaction
        .get_exports(handle)
        .iter()
        .map(|(name, export)| {
            let (from_module, from_name) = match export {
                ExportLocation::ThisModule(_) => (None, None),
                ExportLocation::OtherModule(module, name) => (
                    Some(module.to_string()),
                    name.as_ref().map(ToString::to_string),
                ),
            };
            let public = (!name.as_str().starts_with('_') || wildcard.contains(name))
                && !exports.is_implicit_reexport(name);
            (
                name.to_string(),
                DirectExport {
                    public,
                    from_module,
                    from_name,
                },
            )
        })
        .collect();
    let mut names: Vec<_> = wildcard.iter().map(ToString::to_string).collect();
    names.sort_unstable();
    Some(ModuleExports {
        direct,
        wildcard: names,
        wildcard_complete: exports.unresolvable_dunder_all_range().is_none(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SymbolKind {
    Callable,
    Other,
    Unresolved,
}

#[derive(Serialize)]
struct Symbol {
    kind: SymbolKind,
    signatures: Vec<Signature>,
    #[serde(skip_serializing_if = "Option::is_none")]
    members: Option<BTreeMap<String, Member>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ordinary_value: Option<String>,
    #[serde(rename = "type")]
    ty: String,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ParameterListKind {
    List,
    Partial,
    Ellipsis,
    Materialization,
    ParamSpec,
}

#[derive(Serialize)]
struct Signature {
    parameters: Vec<Parameter>,
    return_type: String,
    parameter_list_kind: ParameterListKind,
    /// A tiny resolved-type fragment; display strings outside it are only evidence.
    ordinary: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ParameterKind {
    PositionalOnly,
    PositionalOrKeyword,
    KeywordOnly,
    Varargs,
    Kwargs,
}

#[derive(Serialize)]
struct Parameter {
    kind: ParameterKind,
    /// Empty for an anonymous parameter. No keyword name is invented.
    name: String,
    required: bool,
    #[serde(rename = "type")]
    ty: String,
    unpacked: bool,
}

fn parameter(param: &Param, env: &dyn TypeEnv) -> Parameter {
    let (kind, required) = match param {
        Param::PosOnly(_, _, required) => (
            ParameterKind::PositionalOnly,
            required == &Required::Required,
        ),
        Param::Pos(_, _, required) => (
            ParameterKind::PositionalOrKeyword,
            required == &Required::Required,
        ),
        Param::KwOnly(_, _, required) => {
            (ParameterKind::KeywordOnly, required == &Required::Required)
        }
        Param::Varargs(..) => (ParameterKind::Varargs, false),
        Param::Kwargs(..) => (ParameterKind::Kwargs, false),
    };
    Parameter {
        kind,
        name: param
            .name()
            .map_or_else(String::new, |name| name.to_string()),
        required,
        ty: param.as_type().display_with(env).to_string(),
        unpacked: param.as_type().any(|ty| matches!(ty, Type::Unpack(..))),
    }
}

/// Only resolved builtin scalar instances and None belong to this fragment.
/// Wrappers are not unfolded here; transparent aliases may already have been normalized.
fn ordinary_type(ty: &Type) -> bool {
    match ty {
        Type::None => true,
        Type::ClassType(class) if class.targs().is_empty() => matches!(
            class.class_object().known(),
            Some(
                KnownClass::Bool
                    | KnownClass::Bytes
                    | KnownClass::Complex
                    | KnownClass::Float
                    | KnownClass::Int
                    | KnownClass::Object
                    | KnownClass::Str
            )
        ),
        _ => false,
    }
}

#[derive(Serialize)]
struct Member {
    class_var: bool,
}

fn symbol(transaction: &Transaction, handle: &Handle, ty: Option<Type>) -> Symbol {
    let Some(ty) = ty else {
        return Symbol {
            kind: SymbolKind::Unresolved,
            signatures: Vec::new(),
            members: None,
            ordinary_value: None,
            ty: String::new(),
        };
    };
    let env = transaction.type_env(handle);
    let display = ty.display_with(&env).to_string();
    if ty.is_any() || ty.contains_missing_import() {
        return Symbol {
            kind: SymbolKind::Unresolved,
            signatures: Vec::new(),
            members: None,
            ordinary_value: None,
            ty: display,
        };
    }
    let members = if let Type::ClassDef(class) = &ty {
        transaction.ad_hoc_solve(handle, "api_class_members", |solver| {
            let mut members = BTreeMap::new();
            for base in iter::once(class).chain(
                solver
                    .get_mro_for_class(class)
                    .ancestors_no_object()
                    .iter()
                    .map(|base| base.class_object()),
            ) {
                for (name, field) in solver.get_class_field_map(base) {
                    members.entry(name.to_string()).or_insert_with(|| Member {
                        class_var: field.is_class_var(),
                    });
                }
            }
            members
        })
    } else {
        None
    };
    let ordinary_value = ordinary_type(&ty).then(|| display.clone());
    let callable = transaction.coerce_type_to_callable(handle, ty);
    // Binding may specialize away a method's type parameters. Do not certify that as a
    // monomorphic declaration, even if the resulting types happen to be ordinary.
    let generic = callable
        .toplevel_callable_signatures()
        .any(|(_, tparams)| tparams.is_some_and(|tparams| !tparams.is_empty()));
    let callable = match callable {
        Type::BoundMethod(method) => transaction
            .ad_hoc_solve(handle, "api_bind_method", |solver| {
                solver.bind_boundmethod(&method, &mut |a, b| solver.is_subset_eq(a, b))
            })
            .flatten(),
        ty => Some(ty),
    };
    let Some(callable) = callable else {
        return Symbol {
            kind: SymbolKind::Unresolved,
            signatures: Vec::new(),
            members: None,
            ordinary_value: None,
            ty: display,
        };
    };
    let signatures = callable
        .toplevel_callable_signatures()
        .map(|(callable, tparams)| {
            let (parameter_list_kind, parameters) = match &callable.params {
                Params::List(list) | Params::Partial(list) => {
                    let kind = if matches!(callable.params, Params::List(_)) {
                        ParameterListKind::List
                    } else {
                        ParameterListKind::Partial
                    };
                    (kind, list.items().iter().map(|p| parameter(p, &env)).collect())
                }
                Params::Ellipsis => (ParameterListKind::Ellipsis, Vec::new()),
                Params::Materialization => (ParameterListKind::Materialization, Vec::new()),
                Params::ParamSpec(prefix, _) => (
                    ParameterListKind::ParamSpec,
                    prefix.iter().map(|p| parameter(&p.to_param_preserve_name(), &env)).collect(),
                ),
            };
            let ordinary = !generic
                && tparams.is_none_or(|tparams| tparams.is_empty())
                && ordinary_type(&callable.ret)
                && matches!(&callable.params, Params::List(list) if list.items().iter().all(|p| ordinary_type(p.as_type())));
            Signature {
                parameters,
                parameter_list_kind,
                ordinary,
                return_type: callable.ret.display_with(&env).to_string(),
            }
        })
        .collect::<Vec<_>>();
    let kind = if !signatures.is_empty() {
        SymbolKind::Callable
    } else if matches!(
        callable,
        Type::ClassType(_) | Type::None | Type::Literal(_) | Type::Module(_)
    ) {
        SymbolKind::Other
    } else {
        // A composite or constructor type can be callable without a top-level signature.
        SymbolKind::Unresolved
    };
    Symbol {
        kind,
        signatures,
        members,
        ordinary_value,
        ty: display,
    }
}

/// Read regular imports and single-name top-level assignments from the checker's AST.
/// Expressions are solved by the normal checker; no source is executed or reparsed.
pub(super) fn collect(
    transaction: &Transaction,
    handle: &Handle,
    include_exports: bool,
) -> anyhow::Result<ApiResult> {
    let ast = transaction
        .get_ast(handle)
        .context("API probe AST is unavailable")?;
    let errors = transaction.get_errors([handle]).collect_errors();
    ensure!(
        !errors
            .ordinary
            .iter()
            .chain(&errors.suppressed)
            .chain(&errors.disabled)
            .any(|error| error.error_kind() == ErrorKind::ParseError),
        "cannot inventory a probe with parse errors"
    );
    let mut result = ApiResult {
        schema_version: 1,
        imports: BTreeMap::new(),
        symbols: BTreeMap::new(),
        exports: include_exports.then(BTreeMap::new),
    };
    for stmt in &ast.body {
        match stmt {
            Stmt::Import(import) => {
                for alias in &import.names {
                    let module = if alias.asname.is_some() {
                        alias.name.as_str()
                    } else {
                        alias
                            .name
                            .as_str()
                            .split('.')
                            .next()
                            .expect("an import has a module name")
                    };
                    let name = alias.asname.as_ref().map_or(module, |name| name.as_str());
                    let imported = transaction
                        .import_handle(handle, ModuleName::from_str(module), None)
                        .finding();
                    if let Some(exports) = &mut result.exports {
                        exports.insert(
                            name.to_owned(),
                            imported
                                .as_ref()
                                .and_then(|handle| module_exports(transaction, handle)),
                        );
                    }
                    let path = imported.and_then(|handle| match handle.path().details() {
                        ModulePathDetails::FileSystem(path)
                        | ModulePathDetails::Namespace(path) => Some(path.as_path().absolutize()),
                        _ => None,
                    });
                    ensure!(
                        result.imports.insert(name.to_owned(), path).is_none(),
                        "duplicate import alias `{name}`"
                    );
                }
            }
            Stmt::Assign(assign) => {
                let [Expr::Name(name)] = assign.targets.as_slice() else {
                    continue;
                };
                let ty =
                    transaction.get_type_at_preserving_declaration(handle, name.range().start());
                let inventory = symbol(transaction, handle, ty);
                ensure!(
                    result
                        .symbols
                        .insert(name.id.to_string(), inventory)
                        .is_none(),
                    "duplicate probe variable `{}`",
                    name.id
                );
            }
            _ => {}
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use clap::Parser;
    use pyrefly_util::thread_pool::TEST_THREAD_COUNT;
    use serde_json::Value;
    use serde_json::json;
    use tempfile::TempDir;

    use crate::commands::query::QueryArgs;
    use crate::test::util::init_test;

    fn query(library: &str, probe: &str, overrides: &[&str]) -> anyhow::Result<(Value, TempDir)> {
        init_test();
        let dir = TempDir::new()?;
        fs::write(dir.path().join("library.pyi"), library)?;
        fs::write(dir.path().join("probe.py"), probe)?;
        fs::write(
            dir.path().join("pyrefly.toml"),
            "project-includes = []\nskip-interpreter-query = true\n",
        )?;
        let file = dir.path().join("probe.py");
        let args = QueryArgs::try_parse_from(
            ["query", "api", file.to_str().unwrap()]
                .into_iter()
                .chain(overrides.iter().copied()),
        )?;
        Ok((args.query(None, TEST_THREAD_COUNT)?, dir))
    }

    #[test]
    fn api_functions_preserve_overload_and_parameter_order() {
        let (result, dir) = query(
            r#"
from typing import overload
@overload
def orders(first: int, /, second: str = ..., *args: bytes, flag: bool, optional: float = ..., **kwargs: complex) -> str: ...
@overload
def orders(first: str, /) -> int: ...
value: int
"#,
            "import library as _api\napi_0 = _api.orders\napi_1 = _api.value\napi_2 = _api.missing\n",
            &[],
        ).unwrap();
        assert_eq!(result["schema_version"], 1);
        assert_eq!(
            result["imports"]["_api"],
            json!(dir.path().join("library.pyi"))
        );
        let function = &result["symbols"]["api_0"];
        assert_eq!(function["kind"], "callable");
        assert_eq!(function["signatures"].as_array().unwrap().len(), 2);
        assert_eq!(function["signatures"][0]["return_type"], "str");
        assert_eq!(function["signatures"][1]["return_type"], "int");
        assert_eq!(function["signatures"][0]["parameter_list_kind"], "list");
        assert_eq!(function["signatures"][0]["ordinary"], true);
        let parameters = &function["signatures"][0]["parameters"];
        let facts = parameters
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                json!([
                    p["kind"],
                    p["name"],
                    p["required"],
                    p["type"],
                    p["unpacked"]
                ])
            })
            .collect::<Vec<_>>();
        assert_eq!(
            facts,
            vec![
                json!(["positional_only", "first", true, "int", false]),
                json!(["positional_or_keyword", "second", false, "str", false]),
                json!(["varargs", "args", false, "bytes", false]),
                json!(["keyword_only", "flag", true, "bool", false]),
                json!(["keyword_only", "optional", false, "float", false]),
                json!(["kwargs", "kwargs", false, "complex", false]),
            ]
        );
        assert_eq!(result["symbols"]["api_1"]["kind"], "other");
        assert_eq!(result["symbols"]["api_2"]["kind"], "unresolved");
    }

    #[test]
    fn api_callable_instances_and_inherited_methods_bind_receivers() {
        let (result, _) = query(
            r#"
class Ufunc:
    def __call__(self, x: int, /, *, out: str = ...) -> bool: ...
ufunc: Ufunc
class Base[T]:
    def inherited(self, x: T, *, flag: bool = ...) -> T: ...
class Child(Base[int]): ...
"#,
            "import library as _api\n_receiver: _api.Child\n_callable: _api.Ufunc\napi_0 = _api.ufunc\napi_1 = _receiver.inherited\napi_2 = _callable\n",
            &[],
        ).unwrap();
        for name in ["api_0", "api_1", "api_2"] {
            assert_eq!(result["symbols"][name]["kind"], "callable", "{name}");
            assert_eq!(
                result["symbols"][name]["signatures"][0]["parameters"]
                    .as_array()
                    .unwrap()
                    .len(),
                2,
                "{name}"
            );
            assert_eq!(
                result["symbols"][name]["signatures"][0]["parameters"][0]["name"],
                "x"
            );
        }
        assert_eq!(
            result["symbols"]["api_1"]["signatures"][0]["parameters"][0]["type"],
            "int"
        );
        assert_eq!(
            result["symbols"]["api_1"]["signatures"][0]["return_type"],
            "int"
        );
        assert_eq!(
            result["symbols"]["api_0"]["signatures"][0]["ordinary"],
            true
        );
    }

    #[test]
    fn api_unsupported_signature_forms_are_explicit() {
        let (result, _) = query(
            r#"
from typing import Any, Callable, Literal, TypedDict, Unpack
ellipsis: Callable[..., int]
anonymous: Callable[[int, str], None]
def generic[T](x: T) -> T: ...
def paramspec[**P](*args: P.args, **kwargs: P.kwargs) -> int: ...
class Keywords(TypedDict):
    value: int
def unpacked(**kwargs: Unpack[Keywords]) -> None: ...
def gradual(x: Any) -> None: ...
def union(x: int | str) -> None: ...
def literal(x: Literal[1]) -> None: ...
type Alias = int
def alias(x: Alias) -> None: ...
"#,
            "import library as _api\napi_0 = _api.ellipsis\napi_1 = _api.anonymous\napi_2 = _api.generic\napi_3 = _api.paramspec\napi_4 = _api.unpacked\napi_5 = _api.gradual\napi_6 = _api.union\napi_7 = _api.literal\napi_8 = _api.alias\n",
            &[],
        ).unwrap();
        assert_eq!(
            result["symbols"]["api_0"]["signatures"][0]["parameter_list_kind"],
            "ellipsis"
        );
        assert_eq!(
            result["symbols"]["api_0"]["signatures"][0]["ordinary"],
            false
        );
        assert_eq!(
            result["symbols"]["api_1"]["signatures"][0]["parameters"][0]["name"],
            ""
        );
        assert_eq!(
            result["symbols"]["api_1"]["signatures"][0]["parameters"][0]["kind"],
            "positional_only"
        );
        assert_eq!(
            result["symbols"]["api_3"]["signatures"][0]["parameter_list_kind"],
            "param_spec"
        );
        for name in ["api_2", "api_3", "api_4", "api_5", "api_6", "api_7"] {
            assert_eq!(
                result["symbols"][name]["signatures"][0]["ordinary"], false,
                "{name}"
            );
        }
        assert_eq!(
            result["symbols"]["api_8"]["signatures"][0]["ordinary"],
            true
        );
        assert_eq!(
            result["symbols"]["api_8"]["signatures"][0]["parameters"][0]["type"],
            "int"
        );
        assert_eq!(
            result["symbols"]["api_4"]["signatures"][0]["parameters"][0]["unpacked"],
            true
        );
    }

    #[test]
    fn api_direct_and_wildcard_clients_observe_different_names() {
        let (result, _) = query(
            "from builtins import int as exposed\n\
             from builtins import str as str\n\
             direct_only: bytes\n\
             _explicit: float\n\
             __all__ = ['exposed', '_explicit']\n",
            "import library as _api\n\
             from library import *\n\
             api_direct = _api.direct_only\n\
             api_star = _explicit\n\
             api_hidden = direct_only\n",
            &["--exports"],
        )
        .unwrap();
        assert_eq!(result["symbols"]["api_direct"]["type"], "bytes");
        assert_ne!(result["symbols"]["api_star"]["kind"], "unresolved");
        assert_eq!(result["symbols"]["api_hidden"]["kind"], "unresolved");
        let exports = &result["exports"]["_api"];
        assert_eq!(exports["wildcard"], json!(["_explicit", "exposed"]));
        assert_eq!(exports["direct"]["direct_only"]["public"], true);
        assert_eq!(exports["direct"]["exposed"]["from_module"], "builtins");
    }

    #[test]
    fn api_resolves_inherited_method_and_property() {
        let (result, _) = query(
            "class _Base:\n    @property\n    def size(self) -> int: ...\n    def method(self, *, flag: bool = ...) -> str: ...\nclass Child(_Base): ...\n",
            "import library as _api\nreceiver: _api.Child\napi_class = _api.Child\napi_size = receiver.size\napi_method = receiver.method\n",
            &[],
        ).unwrap();
        let symbols = &result["symbols"];
        assert_eq!(symbols["api_size"]["type"], "int");
        assert_eq!(symbols["api_size"]["ordinary_value"], "int");
        assert_eq!(
            symbols["api_class"]["members"]["method"]["class_var"],
            false
        );
        assert_eq!(symbols["api_class"]["members"]["size"]["class_var"], false);
        assert_eq!(
            result["symbols"]["api_method"]["signatures"][0]["return_type"],
            "str"
        );
    }

    #[test]
    fn api_missing_and_replaced_imports_have_no_origin() {
        let (result, _) = query(
            "def orders(x: int) -> int: ...\n",
            "import library as _api\nimport no_such_api_module as _missing\napi_0 = _api.orders\napi_1 = _missing.orders\n",
            &["--replace-imports-with-any", "library"],
        ).unwrap();
        assert_eq!(result["imports"], json!({"_api": null, "_missing": null}));
        assert_eq!(result["symbols"]["api_0"]["kind"], "unresolved");
        assert_eq!(result["symbols"]["api_1"]["kind"], "unresolved");
    }

    #[test]
    fn api_rejects_duplicate_variables_and_parse_errors() {
        let error = query("", "api_0 = 1\napi_0 = 2\n", &[]).unwrap_err();
        assert!(error.to_string().contains("duplicate probe variable"));
        let error = query("", "api_0 = (\n", &[]).unwrap_err();
        assert!(error.to_string().contains("parse errors"));
    }
}
