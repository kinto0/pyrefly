/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fs;
use std::ops::Range;
use std::sync::Arc;

use dupe::Dupe;
use itertools::Itertools;
use pretty_assertions::assert_eq;
use pyrefly_build::handle::Handle;
use pyrefly_python::module::TextRangeWithModule;
use pyrefly_python::module_path::ModulePath;
use ruff_text_size::TextRange;
use ruff_text_size::TextSize;
use tempfile::TempDir;

use crate::state::load::FileContents;
use crate::state::lsp::FindPreference;
use crate::state::lsp::ImportBehavior;
use crate::state::lsp::ReferenceOptions;
use crate::state::require::Require;
use crate::state::state::State;
use crate::test::pydantic::util::pydantic_env;
use crate::test::util::TestEnv;
use crate::test::util::code_frame_of_source_at_range;
use crate::test::util::get_batched_lsp_operations_report;

/// Cached reference searches must honor cancellation without another validation run.
#[test]
fn canceled_reference_search_stops_scanning_candidates() {
    for cancel_before_search in [true, false] {
        let mut env = TestEnv::new().with_default_require_level(Require::Everything);
        env.add("main", "def target(): pass\ntarget()\n");
        env.add("usage", "from main import target\ntarget()\n");
        let (state, handle) = env.to_state();
        let handle = handle("main");
        let mut transaction = state.cancellable_transaction();
        let definition = transaction
            .as_ref()
            .find_definition(&handle, TextSize::new(4), FindPreference::default())
            .unwrap()
            .first()
            .clone();
        let cancellation = transaction.get_cancellation_handle();
        if cancel_before_search {
            cancellation.cancel();
        }
        let mut visited = 0;
        assert!(
            transaction
                .process_rdeps_with_definition(
                    *handle.sys_info(),
                    &TextRangeWithModule::new(definition.module, definition.definition_range),
                    |_, _, _| {
                        visited += 1;
                        cancellation.cancel();
                        Some(())
                    },
                )
                .is_err()
        );
        assert_eq!(visited, usize::from(!cancel_before_search));
    }
}

/// Reference searches and rename must not use disk contents after an editor removes an import.
#[test]
fn references_ignore_removed_imports_in_unsaved_files() {
    for options in [
        ReferenceOptions::all(false),
        ReferenceOptions::textual_only(true),
    ] {
        let root = TempDir::new().unwrap();
        let definition_path = root.path().join("definitions.py");
        let usage_path = root.path().join("usage.py");
        fs::write(&definition_path, "def target() -> None:\n    pass\n").unwrap();
        fs::write(&usage_path, "from definitions import target\ntarget()\n").unwrap();
        let mut env = TestEnv::new().with_default_require_level(Require::Everything);
        env.add_real_path("definitions", definition_path.clone());
        env.add_real_path("usage", usage_path.clone());
        let (state, handle) = env.to_state();
        let definition_handle = handle("definitions");
        let usage_handle = handle("usage").for_module(
            handle("usage").module(),
            ModulePath::memory(usage_path.clone()),
        );
        let mut transaction = state.transaction();
        transaction.set_memory(vec![(
            usage_path,
            Some(Arc::new(FileContents::from_source(
                "# No imports remain.\n".to_owned(),
            ))),
        )]);
        transaction.run(&[usage_handle], Require::Everything, None);
        let definition = transaction
            .find_definition(
                &definition_handle,
                TextSize::new(4),
                FindPreference::default(),
            )
            .unwrap()
            .first()
            .clone();
        let references = transaction
            .find_global_references_from_definition(
                *definition_handle.sys_info(),
                definition.metadata,
                TextRangeWithModule::new(definition.module, definition.definition_range),
                options,
            )
            .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|(_, ranges)| ranges.len())
                .sum::<usize>(),
            usize::from(options.include_declaration),
        );
        assert!(references.iter().all(|(module, _)| {
            module.path() == &ModulePath::filesystem(definition_path.clone())
        }));
    }
}

/// Buffered definitions in import cycles must not restore references from their disk copies.
#[test]
fn references_ignore_deleted_calls_in_buffered_import_cycles() {
    for options in [
        ReferenceOptions::all(false),
        ReferenceOptions::textual_only(true),
    ] {
        let root = TempDir::new().unwrap();
        let definition_path = root.path().join("definitions.py");
        let usage_path = root.path().join("usage.py");
        let buffered_source = "from usage import marker\ndef target() -> None:\n    pass\n";
        fs::write(&definition_path, format!("{buffered_source}target()\n")).unwrap();
        fs::write(
            &usage_path,
            "from definitions import target\nmarker = 1\ntarget()\n",
        )
        .unwrap();
        let mut env = TestEnv::new().with_default_require_level(Require::Everything);
        env.add_real_path("definitions", definition_path.clone());
        env.add_real_path("usage", usage_path);
        let (state, handle) = env.to_state();
        let usage_handle = handle("usage");
        let memory_path = ModulePath::memory(definition_path.clone());
        let memory_handle =
            handle("definitions").for_module(handle("definitions").module(), memory_path.dupe());
        let mut transaction = state.transaction();
        transaction.set_memory(vec![(
            definition_path.clone(),
            Some(Arc::new(FileContents::from_source(
                buffered_source.to_owned(),
            ))),
        )]);
        transaction.run(&[memory_handle], Require::Everything, None);
        let definition = transaction
            .find_definition(&usage_handle, TextSize::new(24), FindPreference::default())
            .unwrap()
            .first()
            .clone();
        assert_eq!(
            definition.module.path(),
            &ModulePath::filesystem(definition_path.clone()),
        );
        let references = transaction
            .find_global_references_from_definition(
                *usage_handle.sys_info(),
                definition.metadata,
                TextRangeWithModule::new(definition.module, definition.definition_range),
                options,
            )
            .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|(_, ranges)| ranges.len())
                .sum::<usize>(),
            2,
        );
        assert!(references.iter().all(|(module, _)| {
            module.path() != &ModulePath::filesystem(definition_path.clone())
        }));
        assert!(
            references
                .iter()
                .any(|(module, _)| module.path() == usage_handle.path())
        );
    }
}

/// Applies the reference edits used by rename to a source file, its stub, and a consumer.
///
/// The rename starts in `lib.py` unless `shadowing_source` is given. In that case, the rename
/// starts in `shadow/lib.py`, a module that is also named `lib` but that imports never resolve to.
fn rename_paired_symbol(
    source: &str,
    stub: &str,
    consumer: &str,
    shadowing_source: Option<&str>,
    position: usize,
) -> Vec<(String, String)> {
    replace_paired_references(
        source,
        stub,
        consumer,
        shadowing_source,
        position,
        ReferenceOptions::textual_only(true),
    )
}

/// Replaces every reference that `options` finds with `renamed`, in the same files as
/// `rename_paired_symbol`. Rename and find references share this lookup and differ in `options`.
fn replace_paired_references(
    source: &str,
    stub: &str,
    consumer: &str,
    shadowing_source: Option<&str>,
    position: usize,
    options: ReferenceOptions,
) -> Vec<(String, String)> {
    let root = TempDir::new().unwrap();
    let mut env = TestEnv::new().enable_infer_param_types_from_docstring();
    for (name, file, code) in [
        ("lib", "lib.py", source),
        ("lib", "lib.pyi", stub),
        ("consumer", "consumer.py", consumer),
    ] {
        let path = root.path().join(file);
        fs::write(&path, code).unwrap();
        env.add_real_path(name, path);
    }
    let renamed_path = match shadowing_source {
        Some(code) => {
            let path = root.path().join("shadow").join("lib.py");
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, code).unwrap();
            path
        }
        None => root.path().join("lib.py"),
    };
    let (state, handle) = env.to_state();
    let stub_handle = handle("lib");
    let source_handle = Handle::new(
        stub_handle.module(),
        ModulePath::filesystem(renamed_path),
        *stub_handle.sys_info(),
    );
    let mut transaction = state.transaction();
    transaction.run(&[source_handle.dupe()], Require::Everything, None);
    let definitions = transaction
        .find_definition(
            &source_handle,
            TextSize::try_from(position).unwrap(),
            FindPreference {
                import_behavior: ImportBehavior::StopAtRenamedImports,
                resolve_call_dunders: false,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(definitions.len(), 1);
    let definition = definitions.first();
    let references = transaction
        .find_global_references_from_definition(
            *source_handle.sys_info(),
            definition.metadata.clone(),
            TextRangeWithModule::new(definition.module.clone(), definition.definition_range),
            options,
        )
        .unwrap();
    let mut result = Vec::new();
    for (module, ranges) in references {
        let mut code = module.contents().as_str().to_owned();
        for range in ranges.into_iter().rev() {
            code.replace_range(Range::<usize>::from(range), "renamed");
        }
        let relative_path = module
            .path()
            .as_path()
            .strip_prefix(root.path())
            .unwrap()
            .components()
            .map(|component| component.as_os_str().to_str().unwrap())
            .join("/");
        result.push((relative_path, code));
    }
    result.sort();
    result
}

#[test]
fn test_rename_source_updates_stub_and_consumers() {
    for (source, stub, consumer, name) in [
        (
            "def item() -> int:\n    return 1\n",
            "def item() -> int: ...\n",
            "from lib import item\nitem()\n",
            "item",
        ),
        (
            "class Item:\n    pass\n",
            "class Item: ...\n",
            "from lib import Item\nx: Item = Item()\n",
            "Item",
        ),
        (
            "item = 1\n",
            "item: int\n",
            "from lib import item\nx = item\n",
            "item",
        ),
        (
            "item: int = 1\n",
            "item: int\n",
            "from lib import item\nx = item\n",
            "item",
        ),
        (
            "class Item:\n    def item(self) -> int:\n        return 1\n",
            "class Item:\n    def item(self) -> int: ...\n",
            "from lib import Item\nItem().item()\n",
            "item",
        ),
        (
            "class Item:\n    item: int = 1\n",
            "class Item:\n    item: int\n",
            "from lib import Item\nx = Item.item\n",
            "item",
        ),
        (
            "class Outer:\n    class Item:\n        pass\n",
            "class Outer:\n    class Item: ...\n",
            "from lib import Outer\nx: Outer.Item = Outer.Item()\n",
            "Item",
        ),
    ] {
        assert_eq!(
            rename_paired_symbol(source, stub, consumer, None, source.find(name).unwrap()),
            vec![
                ("consumer.py".to_owned(), consumer.replace(name, "renamed")),
                ("lib.py".to_owned(), source.replace(name, "renamed")),
                ("lib.pyi".to_owned(), stub.replace(name, "renamed")),
            ],
        );
    }
}

#[test]
fn test_references_repeated_live_conditional_stub() {
    let source = "class C:\n    def f(self) -> int:\n        return 1\n";
    let stub = "import sys\nclass C:\n    if sys.version_info >= (3, 8):\n        def f(self) -> int: ...\n    if sys.version_info >= (3, 10):\n        def f(self) -> int: ...\n";
    let consumer = "from lib import C\nC().f()\n";
    for options in [
        ReferenceOptions::textual_only(true),
        ReferenceOptions::all(true),
    ] {
        let references = replace_paired_references(
            source,
            stub,
            consumer,
            None,
            source.find("f(").unwrap(),
            options,
        );
        assert_eq!(
            references.iter().find(|(path, _)| path == "consumer.py"),
            Some(&(
                "consumer.py".to_owned(),
                consumer.replace(".f()", ".renamed()"),
            )),
        );
        assert_eq!(
            references.iter().find(|(path, _)| path == "lib.py"),
            Some(&(
                "lib.py".to_owned(),
                source.replace("def f(", "def renamed("),
            )),
        );
    }
}

#[test]
fn test_references_ignore_docstring_types_in_other_modules() {
    let source = "class Item:\n    pass\n";
    let stub = "class Item: ...\n";
    for (consumer, expected) in [
        (
            "from lib import Item\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n",
            "from lib import renamed\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n",
        ),
        (
            "import lib\n\ny: lib.Item\n\n\ndef f(x):\n    \"\"\"\n    :type x: lib.Item\n    \"\"\"\n",
            "import lib\n\ny: lib.renamed\n\n\ndef f(x):\n    \"\"\"\n    :type x: lib.Item\n    \"\"\"\n",
        ),
    ] {
        for options in [
            ReferenceOptions::textual_only(true),
            ReferenceOptions::all(true),
        ] {
            let references = replace_paired_references(
                source,
                stub,
                consumer,
                None,
                source.find("Item").unwrap(),
                options,
            );
            assert_eq!(
                references.iter().find(|(path, _)| path == "consumer.py"),
                Some(&("consumer.py".to_owned(), expected.to_owned())),
            );
        }
    }
}

/// A docstring type in the defining module is left alone, like one in any other module.
#[test]
fn test_references_ignore_docstring_types_in_the_same_module() {
    let source = "class Item:\n    pass\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n\n\ny: Item\n";
    let expected = "class renamed:\n    pass\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n\n\ny: renamed\n";
    for options in [
        ReferenceOptions::textual_only(true),
        ReferenceOptions::all(true),
    ] {
        let references = replace_paired_references(
            source,
            "class Item: ...\n",
            "x = 1\n",
            None,
            source.find("Item").unwrap(),
            options,
        );
        assert_eq!(
            references.iter().find(|(path, _)| path == "lib.py"),
            Some(&("lib.py".to_owned(), expected.to_owned())),
        );
    }
}

#[test]
fn test_rename_local_symbols_does_not_change_stub_or_consumers() {
    for (body, position) in [
        (
            "def wrapper(item: int) -> int:\n    return item\n",
            "item: int",
        ),
        (
            "def wrapper() -> int:\n    item = 1\n    return item\n",
            "item =",
        ),
        (
            "def wrapper() -> int:\n    def item() -> int:\n        return 1\n    return item()\n",
            "item()",
        ),
    ] {
        for class_scope in [false, true] {
            let (source, stub, consumer) = if class_scope {
                (
                    format!(
                        "class Item:\n    def item(self) -> int:\n        return 1\n{}",
                        body.replacen("wrapper(", "wrapper(self, ", 1)
                            .lines()
                            .map(|line| format!("    {line}\n"))
                            .collect::<String>()
                    ),
                    "class Item:\n    def item(self) -> int: ...\n",
                    "from lib import Item\nItem().item()\n",
                )
            } else {
                (
                    format!("def item() -> int:\n    return 1\n{body}"),
                    "def item() -> int: ...\n",
                    "from lib import item\nitem()\n",
                )
            };
            let wrapper_start = source.find("def wrapper").unwrap();
            let start = wrapper_start + source[wrapper_start..].find(position).unwrap();
            let mut expected = source[..start].to_owned();
            expected.push_str(&source[start..].replace("item", "renamed"));
            assert_eq!(
                rename_paired_symbol(&source, stub, consumer, None, start),
                vec![("lib.py".to_owned(), expected)],
            );
        }
    }
}

#[test]
fn test_rename_shadowed_source_does_not_change_stub_or_consumers() {
    let source = "def item() -> int:\n    return 1\n";
    let stub = "def item() -> int: ...\n";
    let consumer = "from lib import item\nitem()\n";
    // Imports of `lib` resolve to `lib.pyi`, which describes `lib.py` rather than
    // `shadow/lib.py`, so the stub and its consumers are not renamed.
    assert_eq!(
        rename_paired_symbol(
            source,
            stub,
            consumer,
            Some(source),
            source.find("item").unwrap()
        ),
        vec![(
            "shadow/lib.py".to_owned(),
            source.replace("item", "renamed")
        )],
    );
}

fn get_test_report(state: &State, handle: &Handle, position: TextSize) -> String {
    let transaction = state.transaction();
    // Mirror the reference-collection half of `textDocument/rename`: only ranges whose text
    // is the symbol being renamed, since every returned range is rewritten in place.
    let ranges =
        transaction.find_local_references(handle, position, ReferenceOptions::textual_only(true));
    let module_info = transaction.get_module_info(handle).unwrap();
    format!(
        "Rename locations:\n{}",
        ranges
            .into_iter()
            .map(|range| code_frame_of_source_at_range(module_info.contents(), range))
            .join("\n")
    )
}

#[test]
fn test_prepare_rename_identifier_without_answers() {
    let source = "value = 1\nvalue\n";
    let (state, handle) = TestEnv::one("main", source)
        .with_run_require(Require::Exports)
        .to_state();
    let handle = handle("main");
    let mut transaction = state.transaction();
    transaction.set_evict_answers_after_scip_hook(true);
    transaction.run(&[handle.dupe()], Require::Everything, None);
    assert!(transaction.get_ast(&handle).is_some());
    assert!(transaction.get_answers(&handle).is_none());
    for start in [
        source.find("value").unwrap(),
        source.rfind("value").unwrap(),
    ] {
        let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of("value"));
        assert_eq!(
            transaction.prepare_rename(&handle, range.start()),
            Some(range),
        );
    }
}

#[test]
fn test_prepare_rename_ordinary_alias_of_bundled_symbol() {
    let source = "from math import sin as alias\nalias(0)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    for start in [
        source.find("alias").unwrap(),
        source.rfind("alias").unwrap(),
    ] {
        let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of("alias"));
        assert_eq!(
            state.transaction().prepare_rename(&handle, range.start()),
            Some(range),
        );
        assert_eq!(
            rename_local_symbol(source, start),
            source.replace("alias", "renamed"),
        );
    }
}

#[test]
fn prepare_rename_symbol_literals() {
    let code = r#"
foo = 1
__all__ = ["foo"]
#            ^

class C:
    __slots__ = ("bar",)
#                  ^

    def __init__(self) -> None:
        self.bar = 1
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        let transaction = state.transaction();
        match transaction.prepare_rename(handle, position) {
            Some(range) => {
                let module = transaction.get_module_info(handle).unwrap();
                format!(
                    "Rename range:\n{}",
                    code_frame_of_source_at_range(module.contents(), range)
                )
            }
            None => "Rename range: None".to_owned(),
        }
    });
    assert_eq!(
        r#"
# main.py
3 | __all__ = ["foo"]
                 ^
Rename range:
3 | __all__ = ["foo"]
                ^^^

7 |     __slots__ = ("bar",)
                       ^
Rename range:
7 |     __slots__ = ("bar",)
                      ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_prepare_rename_dunder_all_entries() {
    for name in ["foo", "café", "变量"] {
        let source = format!(
            "{name} = 1\n__all__ = [\"{name}\", r'{name}', \"\"\"{name}\"\"\"]\n__all__.append(\"{name}\")\n__all__.extend([\"{name}\"])\n__all__.remove(\"{name}\")\n"
        );
        let (state, handle) = TestEnv::one("main", &source).to_state();
        let handle = handle("main");
        let transaction = state.transaction();
        for (start, text) in source.match_indices(name).skip(1) {
            let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of(text));
            for position in [range.start(), range.end()] {
                assert_eq!(transaction.prepare_rename(&handle, position), Some(range));
            }
            assert_eq!(
                rename_local_symbol(&source, start),
                source.replace(name, "renamed"),
            );
        }
    }
}

#[test]
fn test_prepare_rename_dunder_all_rejects_invalid_targets() {
    for (source, literal) in [
        ("foo = 1\n__all__ = [\"foo\"]\ntext = \"foo\"\n", "\"foo\""),
        ("__all__ = [\"missing\"]\n", "\"missing\""),
        ("foo = 1\n__all__ = [\"f\" \"oo\"]\n", "\"f\""),
        ("from math import sin\n__all__ = [\"sin\"]\n", "\"sin\""),
    ] {
        let (state, handle) = TestEnv::one("main", source).to_state();
        let handle = handle("main");
        let position = TextSize::try_from(source.rfind(literal).unwrap() + 1).unwrap();
        assert_eq!(state.transaction().prepare_rename(&handle, position), None);
    }
}

#[test]
fn test_prepare_rename_dunder_all_import_alias() {
    let source = "from math import sin as alias\n__all__ = [\"alias\"]\nalias(0.0)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let position = source.find("\"alias\"").unwrap() + 1;
    let range = TextRange::at(TextSize::try_from(position).unwrap(), TextSize::of("alias"));
    assert_eq!(
        state.transaction().prepare_rename(&handle, range.start()),
        Some(range),
    );
    assert_eq!(
        rename_local_symbol(source, position),
        source.replace("alias", "renamed"),
    );
}

#[test]
fn test_rename_dunder_all_updates_source_stub_and_consumers() {
    let source = "foo = 1\n__all__ = ['foo']\n";
    let stub = "foo: int\n__all__ = ['foo']\n";
    let consumer = "from lib import foo\n__all__ = ['foo']\nfoo\n";
    let position = source.find("'foo'").unwrap() + 1;
    assert_eq!(
        rename_paired_symbol(source, stub, consumer, None, position),
        vec![
            ("consumer.py".to_owned(), consumer.replace("foo", "renamed")),
            ("lib.py".to_owned(), source.replace("foo", "renamed")),
            ("lib.pyi".to_owned(), stub.replace("foo", "renamed")),
        ],
    );
}

#[test]
fn test_prepare_rename_dunder_slots_entries() {
    for name in ["foo", "café", "变量"] {
        for assignment in [
            format!("__slots__ = \"{name}\""),
            format!("__slots__ = ('{name}',)"),
            format!("__slots__ = [r'{name}']"),
            format!("__slots__ = {{'{name}': 'Documentation.'}}"),
            format!("__slots__: tuple[str, ...] = (\"\"\"{name}\"\"\",)"),
        ] {
            let source = format!(
                "class C:\n    {assignment}\n    {name}: int\n    def __init__(self) -> None:\n        self.{name} = 1\n\nC().{name}\n"
            );
            let (state, handle) = TestEnv::one("main", &source).to_state();
            let handle = handle("main");
            let start = source.find(name).unwrap();
            let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of(name));
            for position in [range.start(), range.end()] {
                assert_eq!(
                    state.transaction().prepare_rename(&handle, position),
                    Some(range)
                );
            }
            assert_eq!(
                rename_local_symbol(&source, start),
                source.replace(name, "renamed"),
            );
        }
    }
}

#[test]
fn test_prepare_rename_dunder_slots_rejects_invalid_targets() {
    for (source, literal) in [
        ("class C:\n    __slots__ = ('missing',)\n", "'missing'"),
        (
            "class C:\n    foo: int\n    names = __slots__ = ('foo',)\n",
            "'foo'",
        ),
        ("class C:\n    foo: int\n    text = 'foo'\n", "'foo'"),
        (
            "class C:\n    foo: int\n    __slots__ = {'foo': 'foo'}\n",
            "'foo'",
        ),
        (
            "class C:\n    foo: int\n    def method(self):\n        __slots__ = ('foo',)\n",
            "'foo'",
        ),
        (
            "class C:\n    foo: int\n    __slots__ = ('f' 'oo',)\n",
            "'f'",
        ),
        ("class C:\n    __slots__ = ('__str__',)\n", "'__str__'"),
    ] {
        let (state, handle) = TestEnv::one("main", source).to_state();
        let handle = handle("main");
        let position = TextSize::try_from(source.rfind(literal).unwrap() + 1).unwrap();
        assert_eq!(state.transaction().prepare_rename(&handle, position), None);
    }
}

#[test]
fn test_rename_dunder_slots_respects_class_identity() {
    let source = "class C:\n    __slots__ = {'foo': 'foo'}\n    foo: int\n    class Nested:\n        __slots__ = ('foo',)\n        foo: str\n\nclass Other:\n    __slots__ = ('foo',)\n    foo: str\n\nC().foo\nC.Nested().foo\nOther().foo\n";
    let position = source.find("'foo'").unwrap() + 1;
    let expected = source
        .replacen("'foo'", "'renamed'", 1)
        .replace("foo: int", "renamed: int")
        .replace("C().foo", "C().renamed");
    assert_eq!(rename_local_symbol(source, position), expected);
}

#[test]
fn test_rename_dunder_slots_updates_source_stub_and_consumers() {
    let source = "class C:\n    __slots__ = ('foo',)\n    foo: int\n    def __init__(self) -> None:\n        self.foo = 1\n";
    let stub = "class C:\n    __slots__ = ('foo',)\n    foo: int\n";
    let consumer = "from lib import C\nC().foo\n";
    let position = source.find("'foo'").unwrap() + 1;
    assert_eq!(
        rename_paired_symbol(source, stub, consumer, None, position),
        vec![
            ("consumer.py".to_owned(), consumer.replace("foo", "renamed")),
            ("lib.py".to_owned(), source.replace("foo", "renamed")),
            ("lib.pyi".to_owned(), stub.replace("foo", "renamed")),
        ],
    );
}

#[test]
fn test_rename_parameter_updates_keyword_arguments() {
    let code = r#"
def greet(name, message):
    """Greet someone with a message."""
    print(f"{message}, {name}!")
    return name

def another_func():
    result = greet(name="Alice", message="Hello")
#                  ^
    return result
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
8 |     result = greet(name="Alice", message="Hello")
                       ^
Rename locations:
2 | def greet(name, message):
              ^^^^
4 |     print(f"{message}, {name}!")
                            ^^^^
5 |     return name
               ^^^^
8 |     result = greet(name="Alice", message="Hello")
                       ^^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_rename_dataclass_field_updates_keyword_arguments() {
    let model = r#"
from dataclasses import dataclass
@dataclass
class Region:
    trigger: str

region = Region(trigger='Hlt1')
print(region.trigger)
region.trigger = 'Hlt2'
"#;
    let unrelated = r#"
@dataclass
class Other:
    trigger: str
other = Other(trigger='other')
print(other.trigger)

class Explicit:
    trigger: str
    def __init__(self, trigger: str):
        self.trigger = trigger
Explicit(trigger='explicit')

def function(trigger: str):
    return trigger
function(trigger='function')
"#;
    let source = format!("{model}{unrelated}");
    for (position, _) in model.match_indices("trigger") {
        assert_eq!(
            rename_local_symbol(&source, position),
            format!("{}{unrelated}", model.replace("trigger", "renamed")),
        );
    }
}

#[test]
fn test_rename_member_does_not_change_aliased_constructor_keyword() {
    for (member, call, target) in [
        (
            "    @property\n    def x(self) -> int: return self._x",
            "C(x=1)",
            "def x",
        ),
        (
            "    x: int = model_field(alias=\"y\")",
            "C(x=1, y=2)",
            "    x: int",
        ),
    ] {
        let source = format!(
            r#"
from typing import Any, dataclass_transform
def model_field(*, alias: str | None = None) -> Any: ...
@dataclass_transform(field_specifiers=(model_field,))
def model(cls): return cls
@model
class C:
    _x: int = model_field(alias="x")
{member}
{call}
print({call}.x)
"#
        );
        let expected = source
            .replace("def x(", "def renamed(")
            .replace("    x: int", "    renamed: int")
            .replace(".x)", ".renamed)");
        for position in [
            source.find(target).unwrap() + 4,
            source.rfind(".x").unwrap() + 1,
        ] {
            assert_eq!(rename_local_symbol(&source, position), expected);
        }
    }
}

#[test]
fn test_rename_property_does_not_change_attrs_constructor_keyword() {
    let source = r#"
import attrs
@attrs.define
class C:
    _x: int
    @property
    def x(self) -> int: return self._x
C(x=1)
print(C(x=1).x)
"#;
    let path = std::env::var("ATTRS_TEST_PATH").unwrap();
    let mut env = TestEnv::new_with_site_package_paths(&[&path]);
    env.add("main", source);
    let (state, handle) = env.to_state();
    let handle = handle("main");
    let expected = source
        .replace("def x(", "def renamed(")
        .replace(".x)", ".renamed)");
    for position in [
        source.find("x(self)").unwrap(),
        source.rfind(".x").unwrap() + 1,
    ] {
        let ranges = state.transaction().find_local_references(
            &handle,
            TextSize::try_from(position).unwrap(),
            ReferenceOptions::textual_only(true),
        );
        let mut renamed = source.to_owned();
        for range in ranges.into_iter().rev() {
            renamed.replace_range(Range::<usize>::from(range), "renamed");
        }
        assert_eq!(renamed, expected);
    }
}

#[test]
fn test_rename_model_field_updates_other_files() {
    for (env, declaration) in [
        (
            TestEnv::new(),
            "from dataclasses import dataclass\n@dataclass\nclass Region:\n    trigger: str\n",
        ),
        (
            pydantic_env(),
            "from pydantic import BaseModel\nclass Region(BaseModel):\n    trigger: str\n",
        ),
    ] {
        let source = format!(
            "{declaration}\nregion = Region(trigger='Hlt1')\nprint(region.trigger)\nregion.trigger = 'Hlt2'\n"
        );
        let consumer = "from model import Region\n\nregion = Region(trigger='Hlt1')\nprint(region.trigger)\nregion.trigger = 'Hlt2'\n";
        let root = TempDir::new().unwrap();
        let mut env = env
            .with_default_require_level(Require::Indexing)
            .with_run_require(Require::Indexing);
        for (name, code) in [("model", source.as_str()), ("consumer", consumer)] {
            let path = root.path().join(format!("{name}.py"));
            fs::write(&path, code).unwrap();
            env.add_real_path(name, path);
        }
        let (state, handle) = env.to_state();
        let consumer_handle = handle("consumer");
        for (name, code) in [("model", source.as_str()), ("consumer", consumer)] {
            let handle = handle(name);
            let mut transaction = state.transaction();
            transaction.run(&[handle.dupe()], Require::Everything, None);
            for (position, _) in code.match_indices("trigger") {
                let definition = transaction
                    .find_definition(
                        &handle,
                        TextSize::try_from(position).unwrap(),
                        FindPreference::default(),
                    )
                    .unwrap()
                    .first()
                    .clone();
                let references = transaction
                    .find_global_references_from_definition(
                        *handle.sys_info(),
                        definition.metadata,
                        TextRangeWithModule::new(definition.module, definition.definition_range),
                        ReferenceOptions::textual_only(true),
                    )
                    .unwrap();
                let mut renamed = Vec::new();
                for (module, ranges) in references {
                    let mut code = module.contents().as_str().to_owned();
                    for range in ranges.into_iter().rev() {
                        code.replace_range(Range::<usize>::from(range), "renamed");
                    }
                    renamed.push((module.name().to_string(), code));
                }
                renamed.sort();
                assert_eq!(
                    renamed,
                    vec![
                        (
                            "consumer".to_owned(),
                            consumer.replace("trigger", "renamed")
                        ),
                        ("model".to_owned(), source.replace("trigger", "renamed")),
                    ],
                );
                if name == "model" {
                    assert!(transaction.get_ast(&consumer_handle).is_none());
                    assert!(transaction.get_answers(&consumer_handle).is_none());
                }
            }
        }
    }
}

#[test]
fn test_rename_parameter_only_updates_correct_function() {
    let code = r#"
def func1(name, message):
    """First function with name parameter."""
    print(f"{message}, {name}!")
    return name

def func2(name, value):
    """Second function with same name parameter."""
    print(f"Value: {value}, Name: {name}")
    return name

def caller():
    result1 = func1(name="Alice", message="Hello")
#                   ^
    result2 = func2(name="Bob", value=42)
    return result1, result2
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
13 |     result1 = func1(name="Alice", message="Hello")
                         ^
Rename locations:
2 | def func1(name, message):
              ^^^^
4 |     print(f"{message}, {name}!")
                            ^^^^
5 |     return name
               ^^^^
13 |     result1 = func1(name="Alice", message="Hello")
                         ^^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_rename_function_parameter_updates_call_sites() {
    let code = r#"
def greet(name, message):
#         ^
    """Greet someone with a message."""
    print(f"{message}, {name}!")
    return name

def caller():
    result1 = greet(name="Alice", message="Hello")
    result2 = greet(message="Hi", name="Bob")
    result3 = greet(name="Charlie", message="Hey")
    return result1, result2, result3
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
2 | def greet(name, message):
              ^
Rename locations:
2 | def greet(name, message):
              ^^^^
5 |     print(f"{message}, {name}!")
                            ^^^^
6 |     return name
               ^^^^
9 |     result1 = greet(name="Alice", message="Hello")
                        ^^^^
10 |     result2 = greet(message="Hi", name="Bob")
                                       ^^^^
11 |     result3 = greet(name="Charlie", message="Hey")
                         ^^^^
"#
        .trim(),
        report.trim(),
    );
}

/// Find-references reports `Foo()` as a reference to `Foo.__init__`, but that range spells the
/// class name. Rename must skip it, or renaming `__init__` would rewrite the constructor call.
#[test]
fn test_rename_dunder_init_skips_constructor_call_sites() {
    let code = r#"
class Foo:
    def __init__(self): ...
    #   ^

Foo()
Foo().__init__()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
3 |     def __init__(self): ...
            ^
Rename locations:
3 |     def __init__(self): ...
            ^^^^^^^^
7 | Foo().__init__()
          ^^^^^^^^
"#
        .trim(),
        report.trim(),
    );
}

fn rename_local_symbol(source: &str, position: usize) -> String {
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let mut transaction = state.transaction();
    transaction.run(&[handle.dupe()], Require::Everything, None);
    let ranges = transaction.find_local_references(
        &handle,
        TextSize::try_from(position).unwrap(),
        ReferenceOptions::textual_only(true),
    );
    let mut renamed = source.to_owned();
    for range in ranges.into_iter().rev() {
        renamed.replace_range(Range::<usize>::from(range), "renamed");
    }
    renamed
}

// Known bug: assignment and attribute cursors produce different, incomplete edits.
#[test]
fn test_rename_reassigned_class_field() {
    let source = "class C:\n    value = 1\n    value = 2\n\nprint(C.value)\n";
    for (ordinal, (position, _)) in source.match_indices("value").enumerate() {
        let expected = match ordinal {
            1 => source.replacen("value", "renamed", 2),
            2 => source
                .replacen("value", "renamed", 1)
                .replace("C.value", "C.renamed"),
            _ => source.replace("value", "renamed"),
        };
        assert_eq!(expected, rename_local_symbol(source, position));
    }
}

// Known bug: importers are omitted when starting at the later assignment.
#[test]
fn test_rename_reassigned_export() {
    for source in [
        "value = 1\nvalue = 2\n",
        "flag = True\nif flag:\n    value = 1\nelse:\n    value = 2\n",
    ] {
        for consumer in [
            "from lib import value\nprint(value)\n",
            "from lib import value as alias\nprint(alias)\n",
            "import lib\nprint(lib.value)\n",
        ] {
            let mut env = TestEnv::new().with_default_require_level(Require::Everything);
            env.add("lib", source);
            env.add("consumer", consumer);
            let (state, handle) = env.to_state();
            let lib_handle = handle("lib");
            let consumer_handle = handle("consumer");
            let mut transaction = state.transaction();
            transaction.run(
                &[lib_handle.dupe(), consumer_handle.dupe()],
                Require::Everything,
                None,
            );
            for (ordinal, (position, _)) in source.match_indices("value").enumerate() {
                let definition = transaction
                    .find_definition(
                        &lib_handle,
                        TextSize::try_from(position).unwrap(),
                        FindPreference::default(),
                    )
                    .unwrap()
                    .first()
                    .clone();
                let references = transaction
                    .find_global_references_from_definition(
                        *lib_handle.sys_info(),
                        definition.metadata,
                        TextRangeWithModule::new(definition.module, definition.definition_range),
                        ReferenceOptions::textual_only(true),
                    )
                    .unwrap();
                let mut renamed_lib = source.to_owned();
                let mut renamed_consumer = consumer.to_owned();
                for (module, ranges) in references {
                    let text = if module.path() == lib_handle.path() {
                        &mut renamed_lib
                    } else {
                        assert_eq!(module.path(), consumer_handle.path());
                        &mut renamed_consumer
                    };
                    for range in ranges.into_iter().rev() {
                        text.replace_range(Range::<usize>::from(range), "renamed");
                    }
                }
                let expected_consumer = if ordinal == 1 {
                    consumer.to_owned()
                } else {
                    consumer.replace("value", "renamed")
                };
                assert_eq!(
                    (source.replace("value", "renamed"), expected_consumer),
                    (renamed_lib, renamed_consumer)
                );
            }
        }
    }
}

#[test]
fn test_rename_reassigned_later_annotation() {
    let source = "value = 1\nvalue: int = 2\nprint(value)\n";
    for (position, _) in source.match_indices("value") {
        assert_eq!(
            source.replace("value", "renamed"),
            rename_local_symbol(source, position)
        );
    }
}

// Known bug: excluding the requested declaration still misses the attribute use.
#[test]
fn test_rename_reassigned_class_field_without_declaration() {
    let source = "class C:\n    value = 1\n    value = 2\n\nprint(C.value)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let position = TextSize::try_from(source.match_indices("value").nth(1).unwrap().0).unwrap();
    let mut transaction = state.transaction();
    transaction.run(&[handle.dupe()], Require::Everything, None);
    let references =
        transaction.find_local_references(&handle, position, ReferenceOptions::textual_only(false));
    let mut renamed = source.to_owned();
    for range in references.into_iter().rev() {
        renamed.replace_range(Range::<usize>::from(range), "renamed");
    }
    assert_eq!(source.replacen("value", "renamed", 1), renamed);
}

#[test]
fn test_rename_variable_across_branches() {
    let source = r#"
def consume(val: object, wgt: object) -> None: ...

def f(has_weights: bool, arr_out: list[list[float]]) -> None:
    if has_weights:
        arr_val = arr_out[0]
        arr_wgt = arr_out[1]
    else:
        arr_val = arr_out
        arr_wgt = None

    consume(arr_val, arr_wgt)
"#;
    for name in ["arr_val", "arr_wgt"] {
        for (position, _) in source.match_indices(name) {
            assert_eq!(
                rename_local_symbol(source, position),
                source.replace(name, "renamed"),
            );
        }
    }
}

#[test]
fn test_rename_reassigned_import_respects_definition() {
    for (import, renamed_import, name) in [
        ("from dep import value", "from dep import value", "value"),
        (
            "from dep import value as alias",
            "from dep import value as renamed",
            "alias",
        ),
    ] {
        let prefix = format!("{import}\nprint({name})\n");
        let local = format!("{name} = 1\n__all__ = ['{name}']\nprint({name})\n");
        let source = format!("{prefix}{local}");
        let expected_prefix = if name == "alias" {
            format!("{renamed_import}\nprint(renamed)\n")
        } else {
            prefix.clone()
        };
        let mut env = TestEnv::new();
        env.add("dep", "value = 42\n");
        env.add("main", &source);
        let (state, handle) = env.to_state();
        let handle = handle("main");
        let mut transaction = state.transaction();
        transaction.run(&[handle.dupe()], Require::Everything, None);
        for (position, _) in local.match_indices(name) {
            let ranges = transaction.find_local_references(
                &handle,
                TextSize::try_from(prefix.len() + position).unwrap(),
                ReferenceOptions::textual_only(true),
            );
            let mut renamed = source.clone();
            for range in ranges.into_iter().rev() {
                renamed.replace_range(Range::<usize>::from(range), "renamed");
            }
            assert_eq!(
                renamed,
                format!("{expected_prefix}{}", local.replace(name, "renamed")),
            );
        }
    }
}

#[test]
fn test_rename_reassigned_variable_respects_scope() {
    let unrelated = "value = 0\ndef other(value: int) -> int:\n    return value\n";
    let shadow = "    def shadow(value: int) -> int:\n        return value\n    [value for value in range(3)]\n";
    for body in [
        "    if flag:\n        value = 1\n    else:\n        value = 2\n",
        "    if flag:\n        if flag:\n            value = 1\n        else:\n            value = 2\n    else:\n        value = 3\n",
        "    value = 0\n    while flag:\n        value = value + 1\n",
        "    value = 0\n    for value in range(3):\n        print(value)\n",
        "    value: int = 0\n    if flag:\n        value = 1\n",
        "    value = 0\n    print(value)\n    value = 1\n",
    ] {
        let header = format!("{unrelated}def f(flag: bool) -> None:\n");
        let target = format!("{body}    print(value)\n    def capture():\n        return value\n");
        let source = format!("{header}{target}{shadow}");
        let expected = format!("{header}{}{shadow}", target.replace("value", "renamed"));
        for (position, _) in target.match_indices("value") {
            assert_eq!(
                rename_local_symbol(&source, header.len() + position),
                expected,
            );
        }
    }
}

#[test]
fn test_rename_setattr_inferred_field() {
    for setter in [
        "setattr",
        "object.__setattr__",
        "builtins.setattr",
        "builtins.object.__setattr__",
    ] {
        for name in ["x", "café", "变量"] {
            let source = format!(
                "import builtins\nclass A:\n    def __init__(self) -> None:\n        {setter}(self, \"{name}\", 1)\n\nA().{name}\n"
            );
            assert_eq!(
                rename_local_symbol(&source, source.rfind(name).unwrap()),
                source.replace(name, "renamed"),
            );
        }
    }
}

#[test]
fn test_rename_setattr_literal_references() {
    for declared in [false, true] {
        let declaration = if declared { "    x: int = 0\n" } else { "" };
        let source = format!(
            "class A:\n{declaration}    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n        object.__setattr__(self, \"x\", 2)\n        self.x\n        unrelated = \"x\"\n\nclass Other:\n    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n\nA().x\n"
        );
        let first_literal = source.find("\"x\"").unwrap() + 1;
        let second_literal = source.find("\"x\", 2)").unwrap() + 1;
        let use_position = source.rfind("A().x").unwrap() + 4;
        let expected = source
            .replacen("x: int", "renamed: int", 1)
            .replacen("\"x\"", "\"renamed\"", 2)
            .replace("self.x", "self.renamed")
            .replace("A().x", "A().renamed");
        for position in [use_position, first_literal, second_literal] {
            assert_eq!(rename_local_symbol(&source, position), expected);
        }
    }
}

#[test]
fn test_prepare_rename_setattr_literal() {
    let source = "class A:\n    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let mut transaction = state.transaction();
    transaction.run(&[handle.dupe()], Require::Everything, None);
    let position = TextSize::try_from(source.find("\"x\"").unwrap() + 1).unwrap();
    let range = TextRange::at(position, TextSize::new(1));
    for position in [range.start(), range.end()] {
        assert_eq!(transaction.prepare_rename(&handle, position), Some(range));
    }
}

#[test]
fn test_rename_setattr_paired_field() {
    let source = "class A:\n    x: int = 0\n    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n";
    let stub = "class A:\n    x: int\n";
    let consumer = "from lib import A\nA().x\n";
    assert_eq!(
        rename_paired_symbol(source, stub, consumer, None, source.find("x:").unwrap()),
        vec![
            ("consumer.py".to_owned(), consumer.replace(".x", ".renamed")),
            ("lib.py".to_owned(), source.replace("x", "renamed")),
            ("lib.pyi".to_owned(), stub.replace("x: int", "renamed: int")),
        ],
    );
}

#[test]
fn test_rename_legacy_type_parameters_updates_constructor_names() {
    let code = r#"
from typing import Callable, ParamSpec, TypeVar, TypeVarTuple

T = TypeVar("T")
P = ParamSpec(name="P")
Ts = TypeVarTuple("Ts")
unrelated = "T"

def f(value: T) -> T:
#            ^
    return value

def g(func: Callable[P, None]) -> None:
#                    ^
    pass

def h(value: tuple[*Ts]) -> None:
#                   ^
    pass
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
9 | def f(value: T) -> T:
                 ^
Rename locations:
4 | T = TypeVar("T")
    ^
4 | T = TypeVar("T")
                 ^
9 | def f(value: T) -> T:
                 ^
9 | def f(value: T) -> T:
                       ^

13 | def g(func: Callable[P, None]) -> None:
                          ^
Rename locations:
5 | P = ParamSpec(name="P")
    ^
5 | P = ParamSpec(name="P")
                        ^
13 | def g(func: Callable[P, None]) -> None:
                          ^

17 | def h(value: tuple[*Ts]) -> None:
                         ^
Rename locations:
6 | Ts = TypeVarTuple("Ts")
    ^^
6 | Ts = TypeVarTuple("Ts")
                       ^^
17 | def h(value: tuple[*Ts]) -> None:
                         ^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_rename_from_inside_quoted_annotation() {
    let code = r#"
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from lib import Helper

class Model: ...

def make(helper: "Helper") -> "list[Model]":
#                                   ^
    return [Model()]
x: "Helper | None" = None
#   ^
"#;
    let report = get_batched_lsp_operations_report(
        &[("main", code), ("lib", "class Helper: ...\n")],
        get_test_report,
    );
    assert_eq!(
        r#"
# main.py
9 | def make(helper: "Helper") -> "list[Model]":
                                        ^
Rename locations:
7 | class Model: ...
          ^^^^^
9 | def make(helper: "Helper") -> "list[Model]":
                                        ^^^^^
11 |     return [Model()]
                 ^^^^^

12 | x: "Helper | None" = None
         ^
Rename locations:
5 |     from lib import Helper
                        ^^^^^^
9 | def make(helper: "Helper") -> "list[Model]":
                      ^^^^^^
12 | x: "Helper | None" = None
         ^^^^^^


# lib.py
"#
        .trim(),
        report.trim(),
    );
}
