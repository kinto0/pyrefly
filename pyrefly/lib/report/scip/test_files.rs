/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! The files that pytest treats as test code, following its `python_files` setting.

use std::path::Path;

use anyhow::Context as _;
use anyhow::anyhow;
use configparser::ini::Ini;
use glob::MatchOptions;
use glob::Pattern;
use pyrefly_util::fs_anyhow;
use pyrefly_util::unix_path::path_to_unix_string;

use crate::config::config::ConfigFile;

/// How a file that pytest reads its configuration from stores its settings.
#[derive(Clone, Copy)]
enum ConfigFormat {
    /// `pytest.toml` or `.pytest.toml`, with settings in the `[pytest]` table.
    PytestToml,
    /// `pytest.ini` or `.pytest.ini`, with settings in the `[pytest]` section.
    PytestIni,
    /// `pyproject.toml`, with settings in `[tool.pytest]`, or in `[tool.pytest.ini_options]`
    /// with INI-style values.
    Pyproject,
    /// An INI file shared with other tools, with settings in the named section.
    SharedIni(&'static str),
}

/// The files pytest looks for its configuration in, in the order it looks for them in a
/// directory. It uses the first that holds its configuration: a file dedicated to pytest always
/// does, even when it is empty, and a shared file does when it has pytest's table or section.
const CONFIG_FILES: [(&str, ConfigFormat); 7] = [
    ("pytest.toml", ConfigFormat::PytestToml),
    (".pytest.toml", ConfigFormat::PytestToml),
    ("pytest.ini", ConfigFormat::PytestIni),
    (".pytest.ini", ConfigFormat::PytestIni),
    (ConfigFile::PYPROJECT_FILE_NAME, ConfigFormat::Pyproject),
    ("tox.ini", ConfigFormat::SharedIni("pytest")),
    ("setup.cfg", ConfigFormat::SharedIni("tool:pytest")),
];

/// Matches like Python's `fnmatch`, which pytest uses: `*` also matches path separators, and
/// case is ignored only on Windows.
const MATCH_OPTIONS: MatchOptions = MatchOptions {
    case_sensitive: !cfg!(windows),
    require_literal_separator: false,
    require_literal_leading_dot: false,
};

/// A `python_files` pattern, matched as pytest matches it.
enum FilePattern {
    /// A pattern without a `/`, matched against the file name.
    Name(Pattern),
    /// A pattern with a `/`, matched against the whole path. A relative pattern matches at any
    /// depth.
    Path(Pattern),
}

/// The `.py` files that pytest collects tests from, as its `python_files` setting names them,
/// and the `conftest.py` files it loads fixtures and hooks from.
pub struct TestFiles {
    /// The `python_files` patterns, and `conftest.py`.
    patterns: Vec<FilePattern>,
}

impl TestFiles {
    /// Reads `python_files` from the file in `root` that pytest takes its configuration from
    /// when it runs in `root`. A configuration in a parent directory is not read.
    pub fn project(root: &Path) -> anyhow::Result<Self> {
        for (name, format) in CONFIG_FILES {
            let path = root.join(name);
            if !path.is_file() {
                continue;
            }
            let python_files = python_files(&fs_anyhow::read_to_string(&path)?, format)
                .with_context(|| {
                    format!(
                        "while reading pytest's configuration in `{}`",
                        path.display()
                    )
                })?;
            if let Some(python_files) = python_files {
                return Self::new(&python_files);
            }
        }
        Self::new(&default_python_files())
    }

    /// Adds `conftest.py` to the `python_files` patterns, because pytest loads fixtures and hooks
    /// from it whatever `python_files` says.
    fn new(python_files: &[String]) -> anyhow::Result<Self> {
        let patterns = python_files
            .iter()
            .map(String::as_str)
            .chain(["conftest.py"])
            .map(|pattern| {
                let file_pattern = if !pattern.contains('/') {
                    Pattern::new(pattern).map(FilePattern::Name)
                } else if Path::new(pattern).is_absolute() {
                    Pattern::new(pattern).map(FilePattern::Path)
                } else {
                    Pattern::new(&format!("*/{pattern}")).map(FilePattern::Path)
                };
                file_pattern
                    .with_context(|| format!("unsupported `python_files` pattern `{pattern}`"))
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { patterns })
    }

    /// Whether `path` is a `.py` file that pytest collects tests from, or a `conftest.py`.
    pub fn contains(&self, path: &Path) -> bool {
        // pytest collects only `.py` files, even for a pattern such as `check_*`.
        if path.extension().is_none_or(|extension| extension != "py") {
            return false;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        self.patterns.iter().any(|pattern| match pattern {
            FilePattern::Name(pattern) => pattern.matches_with(name, MATCH_OPTIONS),
            FilePattern::Path(pattern) => {
                pattern.matches_with(&path_to_unix_string(path), MATCH_OPTIONS)
            }
        })
    }
}

/// The patterns pytest collects test modules from when its configuration sets none.
fn default_python_files() -> Vec<String> {
    vec!["test_*.py".to_owned(), "*_test.py".to_owned()]
}

/// The `python_files` patterns in a file that pytest looks for its configuration in: `None` if
/// the file doesn't hold pytest's configuration, and pytest's defaults if it does but sets no
/// patterns.
fn python_files(contents: &str, format: ConfigFormat) -> anyhow::Result<Option<Vec<String>>> {
    match format {
        ConfigFormat::PytestToml => {
            let document: toml::Table = contents.parse()?;
            match document.get("pytest").and_then(toml::Value::as_table) {
                Some(settings) => toml_python_files(settings).map(Some),
                None => Ok(Some(default_python_files())),
            }
        }
        ConfigFormat::Pyproject => {
            let document: toml::Table = contents.parse()?;
            let Some(pytest) = document
                .get("tool")
                .and_then(|tool| tool.get("pytest"))
                .and_then(toml::Value::as_table)
                .filter(|pytest| !pytest.is_empty())
            else {
                return Ok(None);
            };
            let settings = pytest
                .get("ini_options")
                .and_then(toml::Value::as_table)
                .unwrap_or(pytest);
            toml_python_files(settings).map(Some)
        }
        ConfigFormat::PytestIni => Ok(Some(
            ini_python_files(contents, "pytest")?.unwrap_or_else(default_python_files),
        )),
        ConfigFormat::SharedIni(section) => ini_python_files(contents, section),
    }
}

/// The `python_files` patterns in a table of pytest settings: a list of patterns or, in
/// INI-style settings, a string of them.
fn toml_python_files(settings: &toml::Table) -> anyhow::Result<Vec<String>> {
    match settings.get("python_files") {
        None => Ok(default_python_files()),
        Some(toml::Value::String(patterns)) => Ok(split_patterns(patterns)),
        Some(toml::Value::Array(patterns)) => patterns
            .iter()
            .map(|pattern| {
                pattern
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| anyhow!("`python_files` pattern `{pattern}` is not a string"))
            })
            .collect(),
        Some(value) => Err(anyhow!(
            "`python_files` must be a list of patterns, not `{value}`"
        )),
    }
}

/// The `python_files` patterns in the `section` of an INI file, or `None` if it has no such
/// section. A value can continue on indented lines.
fn ini_python_files(contents: &str, section: &str) -> anyhow::Result<Option<Vec<String>>> {
    let mut ini = Ini::new_cs();
    ini.set_multiline(true);
    ini.read(contents.to_owned()).map_err(|e| anyhow!(e))?;
    if !ini.sections().iter().any(|name| name == section) {
        return Ok(None);
    }
    Ok(Some(
        ini.get(section, "python_files")
            .map_or_else(default_python_files, |patterns| split_patterns(&patterns)),
    ))
}

/// pytest splits a string of patterns like a shell command line. Patterns don't contain
/// whitespace or quotes in practice, so splitting on whitespace gives the same patterns.
fn split_patterns(patterns: &str) -> Vec<String> {
    patterns.split_whitespace().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files of a project, some of which are test files.
    const CANDIDATES: [&str; 9] = [
        "test_app.py",
        "app_test.py",
        "check_app.py",
        "check_app.pyi",
        "tests.py",
        "conftest.py",
        "app.py",
        "test_suite/app.py",
        "suite/check_app.py",
    ];

    /// The test files with pytest's default patterns.
    const DEFAULTS: [&str; 3] = ["test_app.py", "app_test.py", "conftest.py"];

    /// The test files when `python_files` is `tests.py`.
    const TESTS_PY: [&str; 2] = ["tests.py", "conftest.py"];

    /// The candidates that are test files in `root`.
    fn matching(root: &Path) -> Vec<&'static str> {
        let test_files = TestFiles::project(root).unwrap();
        CANDIDATES
            .into_iter()
            .filter(|path| test_files.contains(&root.join(path)))
            .collect()
    }

    /// The candidates that are test files in a project with these configuration files.
    fn test_files(config: &[(&str, &str)]) -> Vec<&'static str> {
        let root = tempfile::tempdir().unwrap();
        for (name, contents) in config {
            fs_anyhow::write(&root.path().join(name), contents).unwrap();
        }
        matching(root.path())
    }

    #[test]
    fn test_default_patterns() {
        // A pattern without a `/` matches the file name, so `test_suite/app.py` is not a test
        // file.
        assert_eq!(test_files(&[]), DEFAULTS);
    }

    #[test]
    fn test_each_configuration_file() {
        // Each file pytest reads its configuration from sets `python_files`, and `conftest.py`
        // is a test file whatever `python_files` says.
        for (name, contents) in [
            ("pytest.toml", "[pytest]\npython_files = [\"tests.py\"]\n"),
            (".pytest.toml", "[pytest]\npython_files = [\"tests.py\"]\n"),
            ("pytest.ini", "[pytest]\npython_files = tests.py\n"),
            (".pytest.ini", "[pytest]\npython_files = tests.py\n"),
            (
                "pyproject.toml",
                "[tool.pytest]\npython_files = [\"tests.py\"]\n",
            ),
            (
                "pyproject.toml",
                "[tool.pytest.ini_options]\npython_files = \"tests.py\"\n",
            ),
            ("tox.ini", "[pytest]\npython_files = tests.py\n"),
            ("setup.cfg", "[tool:pytest]\npython_files = tests.py\n"),
        ] {
            assert_eq!(
                test_files(&[(name, contents)]),
                TESTS_PY,
                "{name}: {contents}"
            );
        }
    }

    #[test]
    fn test_which_configuration_file_is_used() {
        let tox_ini = ("tox.ini", "[pytest]\npython_files = tests.py\n");
        // A file dedicated to pytest is its configuration even without pytest's table or
        // section, so the defaults apply rather than `tox.ini`.
        for dedicated in [("pytest.toml", ""), ("pytest.ini", "")] {
            assert_eq!(test_files(&[dedicated, tox_ini]), DEFAULTS, "{dedicated:?}");
        }
        // A shared file is pytest's configuration only with pytest's table or section, which an
        // empty `[tool.pytest]` is not, so pytest reads the next file.
        for pyproject in ["[project]\nname = \"app\"\n", "[tool.pytest]\n"] {
            assert_eq!(
                test_files(&[("pyproject.toml", pyproject), tox_ini]),
                TESTS_PY,
                "{pyproject}"
            );
        }
        let setup_cfg = ("setup.cfg", "[tool:pytest]\npython_files = tests.py\n");
        assert_eq!(
            test_files(&[("tox.ini", "[tox]\nenvlist = py313\n"), setup_cfg]),
            TESTS_PY
        );
    }

    #[test]
    fn test_pattern_strings() {
        // A string of patterns is split on whitespace, including line breaks in an INI value.
        let expected = [
            "check_app.py",
            "tests.py",
            "conftest.py",
            "suite/check_app.py",
        ];
        let pytest_ini = "[pytest]\npython_files =\n    check_*.py\n    tests.py\n";
        assert_eq!(test_files(&[("pytest.ini", pytest_ini)]), expected);
        let pyproject = "[tool.pytest.ini_options]\npython_files = \"tests.py check_*.py\"\n";
        assert_eq!(test_files(&[("pyproject.toml", pyproject)]), expected);
    }

    #[test]
    fn test_only_python_files() {
        // pytest collects `check_app.py` but not `check_app.pyi`, although both match.
        assert_eq!(
            test_files(&[("pytest.ini", "[pytest]\npython_files = check_*\n")]),
            ["check_app.py", "conftest.py", "suite/check_app.py"]
        );
    }

    #[test]
    fn test_patterns_with_directories() {
        let expected = ["conftest.py", "suite/check_app.py"];
        // A relative pattern with a `/` matches the end of the path, at any depth.
        let relative = "[pytest]\npython_files = suite/check_*.py\n";
        assert_eq!(test_files(&[("pytest.ini", relative)]), expected);
        // An absolute pattern matches the whole path.
        let root = tempfile::tempdir().unwrap();
        let pattern = format!("{}/suite/check_*.py", path_to_unix_string(root.path()));
        let absolute = format!(
            "[pytest]\npython_files = [{}]\n",
            toml::Value::from(pattern)
        );
        fs_anyhow::write(&root.path().join("pytest.toml"), &absolute).unwrap();
        assert_eq!(matching(root.path()), expected);
    }

    #[test]
    fn test_invalid_configuration() {
        let root = tempfile::tempdir().unwrap();
        let pyproject = "[tool.pytest]\npython_files = 1\n";
        fs_anyhow::write(&root.path().join("pyproject.toml"), pyproject).unwrap();
        let error = TestFiles::project(root.path()).err().unwrap();
        assert!(format!("{error:#}").contains("must be a list of patterns"));
    }
}
