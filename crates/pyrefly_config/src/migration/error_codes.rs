/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use configparser::ini::Ini;

use crate::base::Preset;
use crate::config::ConfigFile;
use crate::error_kind::ErrorKind;
use crate::error_kind::Severity;
use crate::migration::config_option_migrater::ConfigOptionMigrater;
use crate::migration::mypy::util;
use crate::migration::mypy::util::MypyErrorConfigFlags;
use crate::migration::pyright::PyrightConfig;
use crate::migration::pyright::TypeCheckingMode;

/// Configuration option for error codes
pub struct ErrorCodes;

impl ConfigOptionMigrater for ErrorCodes {
    fn migrate_from_mypy(
        &self,
        mypy_cfg: &Ini,
        pyrefly_cfg: &mut ConfigFile,
    ) -> anyhow::Result<()> {
        let warn_return_any = util::get_bool_or_default(mypy_cfg, "mypy", "warn_return_any");
        let warn_redundant_casts =
            util::get_bool_or_default(mypy_cfg, "mypy", "warn_redundant_casts");
        let disallow_untyped_defs =
            util::get_bool_or_default(mypy_cfg, "mypy", "disallow_untyped_defs");
        let disallow_incomplete_defs =
            util::get_bool_or_default(mypy_cfg, "mypy", "disallow_incomplete_defs");
        let disallow_any_generics =
            util::get_bool_or_default(mypy_cfg, "mypy", "disallow_any_generics");
        let disallow_any_explicit =
            util::get_bool_or_default(mypy_cfg, "mypy", "disallow_any_explicit");
        let report_deprecated_as_note =
            util::get_bool_or_default(mypy_cfg, "mypy", "report_deprecated_as_note");
        let allow_redefinition = util::get_bool_or_default(mypy_cfg, "mypy", "allow_redefinition");
        let strict = util::get_bool_or_default(mypy_cfg, "mypy", "strict");
        let mypy_flags = MypyErrorConfigFlags {
            warn_return_any,
            warn_redundant_casts,
            disallow_untyped_defs,
            disallow_incomplete_defs,
            disallow_any_generics,
            disallow_any_explicit,
            report_deprecated_as_note,
            allow_redefinition,
            strict,
        };
        let disable_error_code = util::string_to_array(&mypy_cfg.get("mypy", "disable_error_code"));
        let enable_error_code = util::string_to_array(&mypy_cfg.get("mypy", "enable_error_code"));
        let mut error_config =
            util::make_error_config(Some(mypy_flags), disable_error_code, enable_error_code)
                .unwrap_or_default();
        error_config.set_default_severity(ErrorKind::VarianceMismatch, Severity::Error);
        // Use the `legacy` preset as the base. The preset handles defaults
        // like disabling mutable-override and param-name-override. Any explicit
        // error code overrides from the mypy config are added on top.
        pyrefly_cfg.root.preset = Some(Preset::Legacy);
        pyrefly_cfg.root.errors = Some(error_config);
        Ok(())
    }

    fn migrate_from_pyright(
        &self,
        pyright_cfg: &PyrightConfig,
        pyrefly_cfg: &mut ConfigFile,
    ) -> anyhow::Result<()> {
        // In pyright, error settings are specified in various "report*" fields
        // The PyrightConfig struct already has a method to convert these to an ErrorDisplayConfig
        let mut error_config = pyright_cfg.errors.to_config().unwrap_or_default();
        let advice_default = match pyright_cfg.type_checking_mode {
            Some(TypeCheckingMode::Off) => Severity::Ignore,
            Some(TypeCheckingMode::Strict | TypeCheckingMode::All) => Severity::Error,
            None
            | Some(
                TypeCheckingMode::Basic
                | TypeCheckingMode::Standard
                | TypeCheckingMode::Recommended,
            ) => Severity::Warn,
        };
        error_config.set_default_severity(ErrorKind::VarianceMismatch, advice_default);

        pyrefly_cfg.root.errors = Some(error_config);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use configparser::ini::IniDefault;
    use pyrefly_python::module_path::ModulePath;
    use pyrefly_util::fs_anyhow;

    use super::*;
    use crate::error_kind::ErrorKind;
    use crate::error_kind::Severity;
    use crate::migration::mypy::ini::parse_mypy_config;
    use crate::migration::mypy::parse_pyproject_config;
    use crate::migration::pyright::parse_pyproject_toml;
    use crate::migration::test_util::default_pyright_config;

    #[test]
    fn test_pyright_variance_advice_source_modes() -> anyhow::Result<()> {
        let cases = [
            (false, None, Severity::Warn),
            (false, Some("basic"), Severity::Warn),
            (false, Some("standard"), Severity::Warn),
            (false, Some("strict"), Severity::Error),
            (false, Some("all"), Severity::Error),
            (false, Some("off"), Severity::Ignore),
            (true, None, Severity::Warn),
            (true, Some("basic"), Severity::Warn),
            (true, Some("standard"), Severity::Warn),
            (true, Some("recommended"), Severity::Warn),
            (true, Some("all"), Severity::Error),
            (true, Some("strict"), Severity::Error),
            (true, Some("off"), Severity::Ignore),
        ];
        for (basedpyright, mode, expected) in cases {
            let mode_json = mode
                .map(|mode| format!(r#""typeCheckingMode": "{mode}""#))
                .unwrap_or_default();
            let mode_toml = mode
                .map(|mode| format!("typeCheckingMode = \"{mode}\"\n"))
                .unwrap_or_default();
            let mut json: PyrightConfig = serde_json::from_str(&format!("{{{mode_json}}}"))?;
            json.is_basedpyright = basedpyright;
            let section = if basedpyright {
                "basedpyright"
            } else {
                "pyright"
            };
            let source = format!("[tool.{section}]\n{mode_toml}");
            for source in [json, parse_pyproject_toml(&source)?] {
                let written = toml::to_string(&source.convert())?;
                let mut config: ConfigFile = toml::from_str(&written)?;
                config.configure();
                let errors = config.errors(&ModulePath::filesystem(PathBuf::from("outside.py")));
                assert_eq!(errors.severity(ErrorKind::VarianceMismatch), expected);
            }
        }
        Ok(())
    }

    #[test]
    fn test_pyright_variance_advice_explicit_overrides() -> anyhow::Result<()> {
        for (level, severity) in [
            ("false", Severity::Ignore),
            (r#""none""#, Severity::Ignore),
            (r#""information""#, Severity::Info),
            (r#""hint""#, Severity::Info),
            (r#""warning""#, Severity::Warn),
            ("true", Severity::Error),
            (r#""error""#, Severity::Error),
        ] {
            for (basedpyright, mode) in [
                (false, None),
                (false, Some("strict")),
                (false, Some("off")),
                (true, None),
                (true, Some("strict")),
                (true, Some("off")),
            ] {
                let mode_json = mode
                    .map(|mode| format!(r#", "typeCheckingMode": "{mode}""#))
                    .unwrap_or_default();
                let mode_toml = mode
                    .map(|mode| format!("typeCheckingMode = \"{mode}\"\n"))
                    .unwrap_or_default();
                let mut json: PyrightConfig = serde_json::from_str(&format!(
                    r#"{{"reportInvalidTypeVarUse": {level}{mode_json}}}"#
                ))?;
                json.is_basedpyright = basedpyright;
                let section = if basedpyright {
                    "basedpyright"
                } else {
                    "pyright"
                };
                let source =
                    format!("[tool.{section}]\n{mode_toml}reportInvalidTypeVarUse = {level}\n");
                for source in [json, parse_pyproject_toml(&source)?] {
                    let mut config = source.convert();
                    let overrides = config
                        .root
                        .errors
                        .as_mut()
                        .expect("explicit source override");
                    overrides.set_error_severity(ErrorKind::UnnecessaryTypeVar, Severity::Info);
                    overrides
                        .set_error_severity(ErrorKind::PossiblyUnsolvedTypeVar, Severity::Ignore);
                    overrides.set_error_severity(ErrorKind::InvalidVariance, Severity::Ignore);
                    overrides
                        .set_error_severity(ErrorKind::InvalidVarianceDataField, Severity::Warn);
                    let written = toml::to_string(&config)?;
                    let mut config: ConfigFile = toml::from_str(&written)?;
                    config.configure();
                    let errors =
                        config.errors(&ModulePath::filesystem(PathBuf::from("outside.py")));
                    assert_eq!(errors.severity(ErrorKind::VarianceMismatch), severity);
                    assert_eq!(errors.severity(ErrorKind::InvalidTypeVar), severity);
                    assert_eq!(
                        errors.severity(ErrorKind::UnnecessaryTypeVar),
                        Severity::Info
                    );
                    assert_eq!(
                        errors.severity(ErrorKind::PossiblyUnsolvedTypeVar),
                        Severity::Ignore
                    );
                    assert_eq!(
                        errors.severity(ErrorKind::InvalidVariance),
                        Severity::Ignore
                    );
                    assert_eq!(
                        errors.severity(ErrorKind::InvalidVarianceDataField),
                        Severity::Warn
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn test_pyright_variance_advice_execution_environments() -> anyhow::Result<()> {
        for (root_level, root_severity, env_level, env_severity) in [
            (r#""none""#, Severity::Ignore, r#""error""#, Severity::Error),
            (r#""error""#, Severity::Error, r#""none""#, Severity::Ignore),
        ] {
            for mode in ["standard", "strict", "off"] {
                let json = format!(
                    r#"{{
                        "typeCheckingMode": "{mode}",
                        "reportInvalidTypeVarUse": {root_level},
                        "executionEnvironments": [
                            {{"root": "inherit"}},
                            {{"root": "unrelated", "reportMissingImports": false}},
                            {{"root": "override", "reportInvalidTypeVarUse": {env_level}}}
                        ]
                    }}"#
                );
                let source = format!(
                    r#"[tool.pyright]
                        typeCheckingMode = "{mode}"
                        reportInvalidTypeVarUse = {root_level}
                        executionEnvironments = [
                            {{ root = "inherit" }},
                            {{ root = "unrelated", reportMissingImports = false }},
                            {{ root = "override", reportInvalidTypeVarUse = {env_level} }}
                        ]
                    "#
                );
                for source in [
                    serde_json::from_str::<PyrightConfig>(&json)?,
                    parse_pyproject_toml(&source)?,
                ] {
                    let config = source.convert();
                    assert_eq!(config.sub_configs.len(), 3);
                    assert!(config.sub_configs[0].settings.errors.is_none());
                    assert!(
                        config.sub_configs[1]
                            .settings
                            .errors
                            .as_ref()
                            .expect("unrelated override")
                            .iter()
                            .all(|(kind, _)| kind != ErrorKind::VarianceMismatch)
                    );
                    let written = toml::to_string(&config)?;
                    let mut config: ConfigFile = toml::from_str(&written)?;
                    config.configure();
                    for (path, expected_typevar) in [
                        ("outside.py", root_severity),
                        ("inherit/module.py", root_severity),
                        ("unrelated/module.py", root_severity),
                        ("override/module.py", env_severity),
                    ] {
                        let errors = config.errors(&ModulePath::filesystem(PathBuf::from(path)));
                        let expected_advice = if path == "override/module.py" {
                            env_severity
                        } else {
                            root_severity
                        };
                        assert_eq!(
                            errors.severity(ErrorKind::VarianceMismatch),
                            expected_advice
                        );
                        assert_eq!(errors.severity(ErrorKind::InvalidTypeVar), expected_typevar);
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn test_mypy_variance_advice_formats_and_modules() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("mypy.ini");
        for (disabled, enabled, expected_root) in [
            ("", "", Severity::Error),
            ("misc", "", Severity::Ignore),
            ("", "misc", Severity::Error),
            ("misc", "misc", Severity::Error),
            ("misc", "type-var", Severity::Ignore),
            ("type-var", "misc", Severity::Error),
        ] {
            for strict in [false, true] {
                let ini = format!(
                    r#"[mypy]
strict = {strict}
disable_error_code = {disabled}
enable_error_code = {enabled}
[mypy-inherit.*]
disable_error_code = union-attr
[mypy-disabled.*]
disable_error_code = misc
[mypy-enabled.*]
enable_error_code = misc
[mypy-both.*]
disable_error_code = misc
enable_error_code = misc
"#
                );
                let source = format!(
                    r#"[tool.mypy]
strict = {strict}
disable_error_code = "{disabled}"
enable_error_code = "{enabled}"
[[tool.mypy.overrides]]
module = "inherit.*"
disable_error_code = "union-attr"
[[tool.mypy.overrides]]
module = "disabled.*"
disable_error_code = "misc"
[[tool.mypy.overrides]]
module = "enabled.*"
enable_error_code = "misc"
[[tool.mypy.overrides]]
module = "both.*"
disable_error_code = "misc"
enable_error_code = "misc"
"#
                );
                fs_anyhow::write(&path, ini)?;
                for config in [parse_mypy_config(&path)?, parse_pyproject_config(&source)?] {
                    assert_eq!(config.sub_configs.len(), 4);
                    let inherited = config
                        .sub_configs
                        .iter()
                        .filter_map(|sub| sub.settings.errors.as_ref())
                        .find(|errors| {
                            errors
                                .iter()
                                .any(|(kind, _)| kind == ErrorKind::MissingAttribute)
                        })
                        .expect("unrelated union-attr override");
                    assert!(
                        inherited
                            .iter()
                            .all(|(kind, _)| kind != ErrorKind::VarianceMismatch)
                    );
                    assert!(config.root.errors.as_ref().is_none_or(|errors| {
                        errors.iter().all(|(kind, _)| {
                            !matches!(
                                kind,
                                ErrorKind::InvalidVariance | ErrorKind::InvalidVarianceDataField
                            )
                        })
                    }));
                    let written = toml::to_string(&config)?;
                    let mut config: ConfigFile = toml::from_str(&written)?;
                    config.configure();
                    for (path, expected) in [
                        ("outside.py", expected_root),
                        ("inherit/module.py", expected_root),
                        ("disabled/module.py", Severity::Ignore),
                        ("enabled/module.py", Severity::Error),
                        ("both/module.py", Severity::Error),
                    ] {
                        let errors = config.errors(&ModulePath::filesystem(PathBuf::from(path)));
                        assert_eq!(errors.severity(ErrorKind::VarianceMismatch), expected);
                        assert_eq!(errors.severity(ErrorKind::InvalidVariance), Severity::Error);
                        assert_eq!(
                            errors.severity(ErrorKind::InvalidVarianceDataField),
                            Severity::Warn
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn test_migrate_from_mypy_with_both_error_codes() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "disable_error_code", Some("union-attr".to_owned()));
        mypy_cfg.set("mypy", "enable_error_code", Some("attr-defined".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::MissingAttribute),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_mypy_with_only_disable_codes() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "disable_error_code", Some("union-attr".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::MissingAttribute),
            Severity::Ignore
        );
    }

    #[test]
    fn test_migrate_from_mypy_with_only_enable_codes() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "enable_error_code", Some("attr-defined".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::MissingAttribute),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_mypy_with_disable_codes() {
        let mut default = IniDefault::default();
        default.multiline = true;
        let mut mypy_cfg = Ini::new_from_defaults(default);

        mypy_cfg.set(
            "mypy",
            "disable_error_code",
            Some("arg-type, call-overload".to_owned()),
        );

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::BadArgumentType),
            Severity::Ignore
        );
        assert_eq!(
            errors.severity(ErrorKind::NoMatchingOverload),
            Severity::Ignore
        );
    }

    #[test]
    fn test_migrate_from_mypy_with_empty_config() {
        let mypy_cfg = Ini::new();

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        error_codes
            .migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg)
            .expect("migration should succeed");

        // Migration adds protocol advice beneath explicit source overrides.
        assert_eq!(pyrefly_cfg.root.preset, Some(Preset::Legacy));
        let errors = pyrefly_cfg
            .root
            .errors
            .as_ref()
            .expect("root migration defaults");
        assert_eq!(errors.iter().count(), 1);
        assert_eq!(
            errors.severity(ErrorKind::VarianceMismatch),
            Severity::Error
        );

        // After configure(), the preset disables mutable-override and unbound-name
        pyrefly_cfg.configure();
        let errors = pyrefly_cfg.errors(&ModulePath::filesystem(PathBuf::from("foo.py")));
        assert_eq!(
            errors.severity(ErrorKind::BadOverrideMutableAttribute),
            Severity::Ignore
        );
        assert_eq!(errors.severity(ErrorKind::UnboundName), Severity::Ignore);
    }

    #[test]
    fn test_migrate_from_mypy_mutable_override_enabled() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set(
            "mypy",
            "enable_error_code",
            Some("mutable-override".to_owned()),
        );

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        error_codes
            .migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg)
            .expect("migration should succeed");

        // Explicit enable overrides the preset's default after configure()
        pyrefly_cfg.configure();
        let errors = pyrefly_cfg.errors(&ModulePath::filesystem(PathBuf::from("foo.py")));
        assert_eq!(
            errors.severity(ErrorKind::BadOverrideMutableAttribute),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_mypy_possibly_undefined_enabled() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set(
            "mypy",
            "enable_error_code",
            Some("possibly-undefined".to_owned()),
        );

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        error_codes
            .migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg)
            .expect("migration should succeed");

        // Explicit enable overrides the legacy preset's Ignore after configure()
        pyrefly_cfg.configure();
        let errors = pyrefly_cfg.errors(&ModulePath::filesystem(PathBuf::from("foo.py")));
        assert_eq!(errors.severity(ErrorKind::UnboundName), Severity::Error);
    }

    #[test]
    fn test_migrate_from_pyright_simple() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_missing_module_source = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();

        assert_eq!(errors.severity(ErrorKind::MissingImport), Severity::Error);
    }

    #[test]
    fn test_migrate_from_pyright_unknown_lambda_type() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_unknown_lambda_type = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::ImplicitAnyLambda),
            Severity::Error
        );
        // `reportUnknownLambdaType` covers lambda parameters and lambda return values.
        assert_eq!(
            errors.severity(ErrorKind::UnknownReturnType),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::UnknownFromError),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_unknown_variable_type() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_unknown_variable_type = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::UnknownVariableType),
            Severity::Error
        );
        // pyright reports returned values of unknown type under `reportUnknownVariableType`.
        assert_eq!(
            errors.severity(ErrorKind::UnknownReturnType),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::UnknownFromError),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_unknown_member_type() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_unknown_member_type = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        // `reportUnknownMemberType` covers both declaring and accessing a member of unknown type.
        assert_eq!(
            errors.severity(ErrorKind::UnknownAttributeType),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::UnknownAttributeAccess),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::UnknownFromError),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_untyped_class_decorator() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_untyped_class_decorator = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::UntypedClassDecorator),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_untyped_function_decorator() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_untyped_function_decorator = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::UntypedFunctionDecorator),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_untyped_named_tuple() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_untyped_named_tuple = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::UntypedNamedtuple),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_report_any() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_any = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::ExplicitAnyUse), Severity::Error);
        assert_eq!(
            errors.severity(ErrorKind::AnyFunctionDecorator),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_unknown_argument_type() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_unknown_argument_type = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(
            errors.severity(ErrorKind::UnknownArgumentType),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::UnknownFromError),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_pyright_use_max_severity() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_unknown_parameter_type = Some(Severity::Error);
        pyright_cfg.errors.report_unknown_argument_type = Some(Severity::Warn);

        pyright_cfg.errors.report_possibly_unbound_variable = Some(Severity::Warn);
        pyright_cfg.errors.report_unbound_variable = Some(Severity::Error);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();

        assert_eq!(
            errors.severity(ErrorKind::ImplicitAnyParameter),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::UnknownArgumentType),
            Severity::Warn
        );
        assert_eq!(errors.severity(ErrorKind::UnboundName), Severity::Error);
    }

    #[test]
    fn test_migrate_from_pyright_empty() {
        let pyright_cfg = default_pyright_config();

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        result.expect("migration defaults should be available");
        let errors = pyrefly_cfg.root.errors.expect("root migration defaults");
        assert_eq!(errors.iter().count(), 1);
        assert_eq!(errors.severity(ErrorKind::VarianceMismatch), Severity::Warn);
    }

    #[test]
    fn test_migrate_from_mypy_with_bad_return_disabled_error_code() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "disable_error_code", Some("return".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::BadReturn), Severity::Ignore);
    }

    #[test]
    fn test_migrate_from_mypy_with_type_arg_enabled_error_code() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "enable_error_code", Some("type-arg".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        // mypy's `type-arg` is the missing-type-argument case specifically,
        // so it maps to the more precise `implicit-any-type-argument` sub-kind.
        assert_eq!(
            errors.severity(ErrorKind::ImplicitAnyTypeArgument),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_mypy_disallow_any_explicit() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg
            .read("[mypy]\ndisallow_any_explicit = True".to_owned())
            .unwrap();

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::ExplicitAny), Severity::Error);
    }

    #[test]
    fn test_migrate_from_mypy_warn_return_any() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg
            .read("[mypy]\nwarn_return_any = True".to_owned())
            .unwrap();

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::NoAnyReturn), Severity::Error);
        assert_eq!(
            errors.severity(ErrorKind::NoAnyReturnImplicit),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::NoAnyReturnExplicit),
            Severity::Error
        );
    }

    #[test]
    fn test_migrate_from_mypy_strict_does_not_enable_explicit_any() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "strict", Some("True".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::RedundantCast), Severity::Warn);
        assert_eq!(errors.severity(ErrorKind::NoAnyReturn), Severity::Error);
        assert_eq!(
            errors.severity(ErrorKind::ImplicitAnyParameter),
            Severity::Error
        );
        assert_eq!(
            errors.severity(ErrorKind::UnannotatedReturn),
            Severity::Error
        );
        assert_eq!(errors.severity(ErrorKind::ImplicitAny), Severity::Error);
        assert_eq!(errors.severity(ErrorKind::ExplicitAny), Severity::Ignore);
    }

    #[test]
    fn test_migrate_from_mypy_allow_redefinition() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "allow_redefinition", Some("True".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();
        ErrorCodes
            .migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg)
            .expect("allow_redefinition should migrate");

        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::Redefinition), Severity::Ignore);
    }

    #[test]
    fn test_migrate_from_mypy_enable_error_code_explicit_any() {
        let mut mypy_cfg = Ini::new();
        mypy_cfg.set("mypy", "enable_error_code", Some("explicit-any".to_owned()));

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let _ = error_codes.migrate_from_mypy(&mypy_cfg, &mut pyrefly_cfg);

        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::ExplicitAny), Severity::Error);
    }

    #[test]
    fn test_migrate_from_pyright_report_explicit_any() {
        let mut pyright_cfg = default_pyright_config();
        pyright_cfg.errors.report_explicit_any = Some(Severity::Warn);

        let mut pyrefly_cfg = ConfigFile::default();

        let error_codes = ErrorCodes;
        let result = error_codes.migrate_from_pyright(&pyright_cfg, &mut pyrefly_cfg);

        assert!(result.is_ok());
        assert!(pyrefly_cfg.root.errors.is_some());
        let errors = pyrefly_cfg.root.errors.as_ref().unwrap();
        assert_eq!(errors.severity(ErrorKind::ExplicitAny), Severity::Warn);
    }
}
