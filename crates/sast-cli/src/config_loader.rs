use sast_lint::formatter::{
    CaseStyle, IfThenNewline, NeStyle, OperatorStyle, SqlClauseLayout, SqlNeStyle, StyleConfig,
};
use sast_lint::{
    FailOn, LintConfig, Preset, RuleOptionValue, RuleOptions, RuleRegistry, RuleSeverity,
};
use sast_source::Severity;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
struct RawConfig {
    preset: Option<String>,
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
    lint: Option<RawLintSection>,
    style: Option<RawStyleSection>,
}

#[derive(Debug, Deserialize)]
struct RawLintSection {
    select: Option<Vec<String>>,
    ignore: Option<Vec<String>>,
    min_severity: Option<String>,
    fail_on: Option<String>,
    strict_macro_syntax: Option<bool>,
    severity: Option<BTreeMap<String, String>>,
    options: Option<BTreeMap<String, BTreeMap<String, toml::Value>>>,
}

#[derive(Debug, Deserialize)]
struct RawStyleSection {
    indent_width: Option<usize>,
    line_length: Option<usize>,
    keyword_case: Option<String>,
    binary_op_spaces: Option<i64>,
    option_eq_spaces: Option<i64>,
    comma_after_spaces: Option<i64>,
    paren_inner_spaces: Option<i64>,
    comparison_style: Option<String>,
    data_step_ne: Option<String>,
    sql_ne: Option<String>,
    macro_comparison_style: Option<String>,
    logical_style: Option<String>,
    if_then_newline: Option<String>,
    sql_clause_layout: Option<String>,
    preserve_aligned_blocks: Option<bool>,
    macro_var_trailing_dot: Option<bool>,
}

pub(crate) fn discover_config(
    explicit: Option<&Path>,
    paths: &[PathBuf],
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(Some(path.to_path_buf()));
        }
        return Err(format!("config file does not exist: {}", path.display()));
    }

    let mut current = match paths.first() {
        Some(path) if path.is_file() => path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
        Some(path) => path.clone(),
        None => std::env::current_dir()
            .map_err(|error| format!("failed to determine current directory: {error}"))?,
    };
    if current.as_os_str().is_empty() {
        current = PathBuf::from(".");
    }
    if let Ok(absolute) = current.canonicalize() {
        current = absolute;
    }

    loop {
        let candidate = current.join("sast.toml");
        if candidate.is_file() {
            return Ok(Some(candidate));
        }
        if !current.pop() {
            return Ok(None);
        }
    }
}

pub(crate) fn load_lint_config(path: &Path, registry: &RuleRegistry) -> Result<LintConfig, String> {
    load_lint_config_with_preset(path, registry, None)
}

pub(crate) fn load_lint_config_with_preset(
    path: &Path,
    registry: &RuleRegistry,
    preset_override: Option<Preset>,
) -> Result<LintConfig, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("failed to read config {}: {error}", path.display()))?;
    let raw: RawConfig = toml::from_str(&text)
        .map_err(|error| format!("invalid TOML in {}: {error}", path.display()))?;

    let preset = match preset_override {
        Some(preset) => preset,
        None => match raw.preset.as_deref() {
            None => Preset::Default,
            Some(value) => parse_preset(value)?,
        },
    };
    let mut config = LintConfig {
        preset,
        include: raw.include.unwrap_or_default(),
        exclude: raw.exclude.unwrap_or_default(),
        style: sast_lint::presets::profile(preset).style,
        ..LintConfig::default()
    };
    config.preset = preset;

    if let Some(lint) = raw.lint {
        if let Some(select) = lint.select {
            validate_selectors(&select, registry, "lint.select")?;
            config.select = select;
        }
        if let Some(ignore) = lint.ignore {
            validate_selectors(&ignore, registry, "lint.ignore")?;
            config.ignore = ignore;
        }
        if let Some(value) = lint.min_severity {
            config.min_severity = parse_severity(&value, "lint.min_severity")?;
        }
        if let Some(value) = lint.fail_on {
            config.fail_on = parse_fail_on(&value, "lint.fail_on")?;
        }
        if let Some(value) = lint.strict_macro_syntax {
            config.strict_macro_syntax = value;
        }
        if let Some(severity) = lint.severity {
            for (key, value) in severity {
                validate_selectors(std::slice::from_ref(&key), registry, "lint.severity")?;
                config
                    .severity_overrides
                    .insert(key.to_ascii_uppercase(), parse_rule_severity(&value, &key)?);
            }
        }
        if let Some(options) = lint.options {
            for (rule_id, values) in options {
                validate_rule_options_id(&rule_id, registry)?;
                let mut converted = RuleOptions::new();
                for (key, value) in values {
                    if matches!(
                        rule_id.to_ascii_uppercase().as_str(),
                        "NAM301" | "NAM302" | "NAM303"
                    ) && (!matches!(key.as_str(), "prefix" | "suffix") || !value.is_str())
                    {
                        return Err(format!(
                            "invalid lint.options.{rule_id}.{key}: expected prefix or suffix as a string"
                        ));
                    }
                    if rule_id.eq_ignore_ascii_case("POL307")
                        && key.eq_ignore_ascii_case("check_sql")
                    {
                        return Err("lint.options.POL307.check_sql is no longer supported; POL307 always checks SQL".to_string());
                    }
                    if rule_id.eq_ignore_ascii_case("POL302")
                        && key.eq_ignore_ascii_case("allow_yymmdd10")
                    {
                        return Err("lint.options.POL302.allow_yymmdd10 is no longer supported; POL302 requires ISO-specific formats".to_string());
                    }
                    let converted_value = convert_rule_option(&rule_id, &key, value)?;
                    converted.insert(key, converted_value);
                }
                config
                    .rule_options
                    .insert(rule_id.to_ascii_uppercase(), converted);
            }
        }
    }

    if let Some(style) = raw.style {
        apply_style_overrides(&mut config.style, style)?;
    }
    Ok(config)
}

pub(crate) fn validate_selectors(
    selectors: &[String],
    registry: &RuleRegistry,
    field: &str,
) -> Result<(), String> {
    for selector in selectors {
        if !is_valid_selector(selector, registry) {
            return Err(format!("unknown rule ID or prefix in {field}: {selector}"));
        }
    }
    Ok(())
}

fn validate_rule_options_id(id: &str, registry: &RuleRegistry) -> Result<(), String> {
    let upper = id.to_ascii_uppercase();
    if registry.get(&upper).is_some() || is_custom_rule_id(&upper) {
        Ok(())
    } else {
        Err(format!("unknown rule ID in lint.options: {id}"))
    }
}

fn is_valid_selector(selector: &str, registry: &RuleRegistry) -> bool {
    let upper = selector.to_ascii_uppercase();
    if upper == "ALL" || upper == "SEM" || upper.starts_with("SAS-") {
        return true;
    }
    if registry.get(&upper).is_some() || is_custom_rule_id(&upper) {
        return true;
    }
    registry.prefixes().iter().any(|prefix| *prefix == upper)
        // FMT is part of the public rule taxonomy but its rules are added in a later phase.
        || upper == "FMT"
}

fn is_custom_rule_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 6
        && bytes[..3].iter().all(|byte| byte.is_ascii_uppercase())
        && bytes[3] == b'9'
        && bytes[3..].iter().all(|byte| byte.is_ascii_digit())
}

fn parse_preset(value: &str) -> Result<Preset, String> {
    match value.to_ascii_lowercase().as_str() {
        "default" => Ok(Preset::Default),
        "clarity" => Ok(Preset::Clarity),
        "efficiency" => Ok(Preset::Efficiency),
        "none" => Ok(Preset::None),
        _ => Err(format!("unknown preset: {value}")),
    }
}

fn parse_severity(value: &str, field: &str) -> Result<Severity, String> {
    match value.to_ascii_lowercase().as_str() {
        "error" => Ok(Severity::Error),
        "warning" => Ok(Severity::Warning),
        "note" => Ok(Severity::Note),
        "info" => Ok(Severity::Info),
        _ => Err(format!("invalid severity for {field}: {value}")),
    }
}

fn parse_fail_on(value: &str, field: &str) -> Result<FailOn, String> {
    if value.eq_ignore_ascii_case("never") {
        return Ok(FailOn::Never);
    }
    parse_severity(value, field).map(FailOn::Level)
}

fn parse_rule_severity(value: &str, key: &str) -> Result<RuleSeverity, String> {
    if value.eq_ignore_ascii_case("off") {
        return Ok(RuleSeverity::Off);
    }
    parse_severity(value, "lint.severity")
        .map(RuleSeverity::Level)
        .map_err(|_| format!("invalid severity for rule {key}: {value}"))
}

fn convert_rule_option(
    rule_id: &str,
    key: &str,
    value: toml::Value,
) -> Result<RuleOptionValue, String> {
    match value {
        toml::Value::Boolean(value) => Ok(RuleOptionValue::Bool(value)),
        toml::Value::Integer(value) => Ok(RuleOptionValue::Int(value)),
        toml::Value::String(value) => Ok(RuleOptionValue::String(value)),
        toml::Value::Array(values) => {
            let mut strings = Vec::new();
            for value in values {
                match value {
                    toml::Value::String(value) => strings.push(value),
                    _ => {
                        return Err(format!(
                            "lint.options.{rule_id}.{key} arrays must contain only strings"
                        ));
                    }
                }
            }
            Ok(RuleOptionValue::StringList(strings))
        }
        _ => Err(format!(
            "unsupported value type for lint.options.{rule_id}.{key}; expected bool, integer, string, or array of strings"
        )),
    }
}

fn apply_style_overrides(style: &mut StyleConfig, raw: RawStyleSection) -> Result<(), String> {
    if let Some(value) = raw.indent_width {
        style.indent_width = value;
    }
    if let Some(value) = raw.line_length {
        style.line_length = value;
    }
    if let Some(value) = raw.keyword_case {
        style.keyword_case = match value.to_ascii_lowercase().as_str() {
            "lower" => CaseStyle::Lower,
            "upper" => CaseStyle::Upper,
            "preserve" => CaseStyle::Preserve,
            _ => return Err(format!("invalid style.keyword_case: {value}")),
        };
    }
    if let Some(value) = raw.binary_op_spaces {
        style.binary_op_spaces = parse_space_count(value, "binary_op_spaces")?;
    }
    if let Some(value) = raw.option_eq_spaces {
        style.option_eq_spaces = parse_space_count(value, "option_eq_spaces")?;
        style.format_option_eq_spaces = true;
    }
    if let Some(value) = raw.comma_after_spaces {
        style.comma_after_spaces = parse_space_count(value, "comma_after_spaces")?;
    }
    if let Some(value) = raw.paren_inner_spaces {
        style.paren_inner_spaces = parse_space_count(value, "paren_inner_spaces")?;
    }
    if let Some(value) = raw.comparison_style {
        style.comparison_style = parse_operator_style(&value, "comparison_style")?;
    }
    if let Some(value) = raw.data_step_ne {
        style.data_step_ne = match value.to_ascii_lowercase().as_str() {
            "^=" => NeStyle::CaretEq,
            "~=" => NeStyle::TildeEq,
            "¬=" => NeStyle::NotEq,
            "ne" => NeStyle::Ne,
            "preserve" => NeStyle::Preserve,
            _ => return Err(format!("invalid style.data_step_ne: {value}")),
        };
    }
    if let Some(value) = raw.sql_ne {
        style.sql_ne = match value.to_ascii_lowercase().as_str() {
            "<>" => SqlNeStyle::AngleNe,
            "ne" => SqlNeStyle::Ne,
            "preserve" => SqlNeStyle::Preserve,
            _ => return Err(format!("invalid style.sql_ne: {value}")),
        };
    }
    if let Some(value) = raw.macro_comparison_style {
        style.macro_comparison_style = parse_operator_style(&value, "macro_comparison_style")?;
    }
    if let Some(value) = raw.logical_style {
        style.logical_style = parse_operator_style(&value, "logical_style")?;
    }
    if let Some(value) = raw.if_then_newline {
        style.if_then_newline = match value.to_ascii_lowercase().as_str() {
            "always" => IfThenNewline::Always,
            "auto" => IfThenNewline::Auto,
            "preserve" => IfThenNewline::Preserve,
            _ => return Err(format!("invalid style.if_then_newline: {value}")),
        };
    }
    if let Some(value) = raw.sql_clause_layout {
        style.sql_clause_layout = match value.to_ascii_lowercase().as_str() {
            "one_col_per_line" | "one-col-per-line" | "onecolperline" => {
                SqlClauseLayout::OneColPerLine
            }
            "compact" => SqlClauseLayout::Compact,
            "preserve" => SqlClauseLayout::Preserve,
            _ => return Err(format!("invalid style.sql_clause_layout: {value}")),
        };
    }
    if let Some(value) = raw.preserve_aligned_blocks {
        style.preserve_aligned_blocks = value;
    }
    if let Some(value) = raw.macro_var_trailing_dot {
        style.macro_var_trailing_dot = value;
    }
    Ok(())
}

fn parse_space_count(value: i64, field: &str) -> Result<u8, String> {
    match value {
        0 | 1 => Ok(value as u8),
        _ => Err(format!("style.{field} must be 0 or 1, got {value}")),
    }
}

fn parse_operator_style(value: &str, field: &str) -> Result<OperatorStyle, String> {
    match value.to_ascii_lowercase().as_str() {
        "symbol" => Ok(OperatorStyle::Symbol),
        "mnemonic" => Ok(OperatorStyle::Mnemonic),
        "preserve" => Ok(OperatorStyle::Preserve),
        _ => Err(format!("invalid style.{field}: {value}")),
    }
}

pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern = normalize_glob_path(pattern);
    let text = normalize_glob_path(text);
    match_segments(
        &pattern.split('/').collect::<Vec<_>>(),
        &text.split('/').collect::<Vec<_>>(),
    )
}

fn normalize_glob_path(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches('/').to_string()
}

fn match_segments(pattern: &[&str], text: &[&str]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    if pattern[0] == "**" {
        for count in 0..=text.len() {
            if match_segments(&pattern[1..], &text[count..]) {
                return true;
            }
        }
        return false;
    }
    !text.is_empty()
        && match_component(pattern[0], text[0])
        && match_segments(&pattern[1..], &text[1..])
}

fn match_component(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    fn inner(pattern: &[u8], text: &[u8]) -> bool {
        if pattern.is_empty() {
            return text.is_empty();
        }
        match pattern[0] {
            b'*' => {
                for count in 0..=text.len() {
                    if inner(&pattern[1..], &text[count..]) {
                        return true;
                    }
                }
                false
            }
            b'?' => !text.is_empty() && inner(&pattern[1..], &text[1..]),
            byte => !text.is_empty() && byte == text[0] && inner(&pattern[1..], &text[1..]),
        }
    }
    inner(pattern, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_eq_spaces_opts_into_formatter_spacing() {
        let path = std::env::temp_dir().join(format!(
            "sast-config-test-{}-{}.toml",
            std::process::id(),
            "option-eq"
        ));
        fs::write(
            &path,
            "[style]\noption_eq_spaces = 1\nmacro_var_trailing_dot = false\n",
        )
        .unwrap();
        let config = load_lint_config(&path, &RuleRegistry::with_builtin()).unwrap();
        assert_eq!(config.style.option_eq_spaces, 1);
        assert!(config.style.format_option_eq_spaces);
        assert!(!config.style.macro_var_trailing_dot);
        let _ = fs::remove_file(path);
    }
}
