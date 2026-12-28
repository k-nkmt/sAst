use std::collections::BTreeMap;

mod compact_json;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use wasm_bindgen::prelude::wasm_bindgen;

pub use compact_json::{run_parse_compact, run_parse_standard};
use sast_analysis::{AnalysisOptions, ProgramAnalysis, StepKind, analyze_program};
use sast_lint::{
    FixKind, FixMode, LintConfig, LintInput, Preset, RuleOptionValue, RuleRegistry, RuleSeverity,
    WorkspaceMacroIndex, apply_fixes, lint as lint_program,
};
use sast_macro::{ExpandOptions, MacroTable};
use sast_source::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, DiagnosticReport, FileId, Fix,
    FixApplicability, LabelStyle, RenderOptions, ScopeIndex, Severity, SourceDb, SourceFile,
    TextSpan,
};
use sast_syntax::ast::{
    AssignTarget, DatasetListItem, ProcBody, ProgramItem, SqlCreateKind, SqlInsertSource, SqlStmt,
    SqlTableRef, Stmt, VarListItem,
};

use sast_syntax::{
    LexerMode, ParseOptions, ParseResult, ProgramCst, collect_scope_spans, lex, lower_program,
    parse_program_with_lexed,
};

#[derive(Clone, Debug, Serialize)]
pub struct WasmLabel {
    pub style: String,
    pub file: String,
    pub message: String,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub utf16_line: u32,
    pub utf16_col: u32,
    pub utf16_end_line: u32,
    pub utf16_end_col: u32,
    pub start_offset: u32,
    pub end_offset: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmDiagnostic {
    pub code: String,
    pub category: String,
    pub severity: String,
    pub origin: String,
    pub message: String,
    pub help: Option<String>,
    pub notes: Vec<String>,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub utf16_line: u32,
    pub utf16_col: u32,
    pub utf16_end_line: u32,
    pub utf16_end_col: u32,
    pub start_offset: u32,
    pub end_offset: u32,
    pub has_safe_fix: bool,
    pub fix_description: Option<String>,
    pub labels: Vec<WasmLabel>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmRuleMeta {
    pub id: String,
    pub prefix: String,
    pub default_severity: String,
    pub summary: String,
    pub explanation: String,
    pub fix_kind: String,
    pub opt_in: bool,
    pub presets: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmLintResponse {
    pub diagnostics: Vec<WasmDiagnostic>,
    pub rendered_text: String,
    pub fixed_source: Option<String>,
    pub applied_fixes: usize,
    pub error: Option<String>,
}

impl WasmLintResponse {
    fn error(message: String) -> Self {
        Self {
            diagnostics: Vec::new(),
            rendered_text: String::new(),
            fixed_source: None,
            applied_fixes: 0,
            error: Some(message),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmFormatResponse {
    pub formatted: String,
    pub changed: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmExpandResponse {
    pub expanded_text: String,
    pub put_outputs: Vec<String>,
    pub diagnostics: Vec<WasmDiagnostic>,
    pub rendered_text: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmSymbolSummary {
    pub name: String,
    pub origin: String,
    pub read_count: usize,
    pub write_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmDataStepSummary {
    pub step_index: usize,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub symbols: Vec<WasmSymbolSummary>,
    pub has_row_dependence: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmDatasetEdge {
    pub from: usize,
    pub to: usize,
    pub step_kind: String,
    pub dataset: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmAstItemSummary {
    pub kind: String,
    pub title: String,
    pub start_line: u32,
    pub end_line: u32,
    pub details: Vec<String>,
    pub children: Vec<WasmAstItemSummary>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmLineageSummary {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub edges: Vec<WasmDatasetEdge>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmAnalyzeResponse {
    pub steps: Vec<WasmDataStepSummary>,
    pub lineage: WasmLineageSummary,
    pub ast_items: Vec<WasmAstItemSummary>,
    pub diagnostics: Vec<WasmDiagnostic>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmParseResponse {
    pub ast: Option<sast_syntax::ast::Program>,
    pub diagnostics: Vec<WasmDiagnostic>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct WasmMacroVar {
    #[serde(default = "default_macro_scope")]
    pub scope: String,
    pub key: String,
    pub value: String,
}

fn default_macro_scope() -> String {
    "global".to_string()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct WasmMacroTable {
    /// CLI-compatible variable entries: [{ "scope": "global", "key": "env", "value": "prod" }]
    pub variables: Vec<WasmMacroVar>,
    /// Convenient shorthand map for global macro variables: { "env": "prod" }
    pub globals: BTreeMap<String, String>,
    /// Optional SAS snippets whose `%macro` definitions are preloaded into the macro table
    pub macro_sources: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct WasmLintOptions {
    pub filename: Option<String>,
    pub preset: Option<String>,
    pub select: Vec<String>,
    pub ignore: Vec<String>,
    pub strict_macro_syntax: bool,
    pub expand: bool,
    pub apply_safe_fixes: bool,
    pub include_info: bool,
    pub severity: BTreeMap<String, String>,
    pub line_length: Option<usize>,
    pub style: WasmStyleOptions,
    pub rule_options: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    pub macro_table: Option<WasmMacroTable>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WasmStyleOptions {
    pub indent_width: Option<usize>,
    pub keyword_case: Option<String>,
    pub binary_op_spaces: Option<u8>,
    pub option_eq_spaces: Option<u8>,
    pub comma_after_spaces: Option<u8>,
    pub paren_inner_spaces: Option<u8>,
    pub comparison_style: Option<String>,
    pub data_step_ne: Option<String>,
    pub sql_ne: Option<String>,
    pub macro_comparison_style: Option<String>,
    pub logical_style: Option<String>,
    pub if_then_newline: Option<String>,
    pub sql_clause_layout: Option<String>,
    pub preserve_aligned_blocks: Option<bool>,
    pub macro_var_trailing_dot: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct WasmFormatOptions {
    pub preset: Option<String>,
    pub indent_width: Option<usize>,
    pub line_length: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct WasmExpandOptions {
    pub filename: Option<String>,
    pub macro_table: Option<WasmMacroTable>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct WasmAnalyzeOptions {
    pub filename: Option<String>,
    pub strict_macro_syntax: bool,
    pub expand: bool,
    pub macro_table: Option<WasmMacroTable>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct WasmParseOptions {
    pub filename: Option<String>,
    pub strict_macro_syntax: bool,
    pub expand: bool,
    pub macro_table: Option<WasmMacroTable>,
}

type MacroPreloadSources = Vec<(FileId, String, String)>;

struct ParsedProgram {
    lexed: sast_syntax::LexResult,
    parsed: ParseResult<ProgramCst>,
    ast: sast_syntax::ast::Program,
    analysis: ProgramAnalysis,
}

struct WasmFiles {
    root: SourceFile,
    preloads: Vec<SourceFile>,
}

impl WasmFiles {
    fn new(filename: &str, source: &str, preloads: &[(FileId, String, String)]) -> Self {
        Self {
            root: SourceFile::new(FileId(0), filename, source),
            preloads: preloads
                .iter()
                .map(|(file_id, name, text)| {
                    SourceFile::new(*file_id, name.as_str(), text.as_str())
                })
                .collect(),
        }
    }

    fn get(&self, file_id: FileId) -> &SourceFile {
        self.preloads
            .iter()
            .find(|file| file.id() == file_id)
            .unwrap_or(&self.root)
    }
}

pub fn run_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

pub fn run_list_rules() -> Vec<WasmRuleMeta> {
    RuleRegistry::with_builtin()
        .all_metas()
        .into_iter()
        .map(|meta| WasmRuleMeta {
            id: meta.id.to_string(),
            prefix: meta.prefix.to_string(),
            default_severity: severity_name(meta.default_severity).to_string(),
            summary: meta.summary.to_string(),
            explanation: meta.explanation.to_string(),
            fix_kind: fix_kind_name(meta.fix_kind).to_string(),
            opt_in: meta.opt_in,
            presets: [
                ("default", Preset::Default),
                ("clarity", Preset::Clarity),
                ("efficiency", Preset::Efficiency),
                ("none", Preset::None),
            ]
            .into_iter()
            .map(|(name, preset)| {
                let config = LintConfig {
                    preset,
                    ..LintConfig::default()
                };
                let severity = match config.resolve_rule_severity(meta) {
                    RuleSeverity::Off => "off",
                    RuleSeverity::Level(level) => severity_name(level),
                };
                (name.to_string(), severity.to_string())
            })
            .collect(),
        })
        .collect()
}

fn apply_lint_style(
    style: &mut sast_lint::formatter::StyleConfig,
    options: &WasmStyleOptions,
) -> Result<(), String> {
    if let Some(value) = options.indent_width {
        if value > 4 {
            return Err("indent_width must be between 0 and 4".into());
        }
        style.indent_width = value;
    }
    if let Some(value) = options.binary_op_spaces {
        if value > 1 {
            return Err("binary_op_spaces must be 0 or 1".into());
        }
        style.binary_op_spaces = value;
    }
    if let Some(value) = options.option_eq_spaces {
        if value > 1 {
            return Err("option_eq_spaces must be 0 or 1".into());
        }
        style.option_eq_spaces = value;
        style.format_option_eq_spaces = true;
    }
    if let Some(value) = options.comma_after_spaces {
        if value > 1 {
            return Err("comma_after_spaces must be 0 or 1".into());
        }
        style.comma_after_spaces = value;
    }
    if let Some(value) = options.paren_inner_spaces {
        if value > 1 {
            return Err("paren_inner_spaces must be 0 or 1".into());
        }
        style.paren_inner_spaces = value;
    }
    if let Some(value) = &options.keyword_case {
        style.keyword_case = match value.as_str() {
            "lower" => sast_lint::formatter::CaseStyle::Lower,
            "upper" => sast_lint::formatter::CaseStyle::Upper,
            "preserve" => sast_lint::formatter::CaseStyle::Preserve,
            _ => return Err(format!("invalid keyword_case: {value}")),
        };
    }
    if let Some(value) = &options.comparison_style {
        style.comparison_style = match value.as_str() {
            "symbol" => sast_lint::formatter::OperatorStyle::Symbol,
            "mnemonic" => sast_lint::formatter::OperatorStyle::Mnemonic,
            "preserve" => sast_lint::formatter::OperatorStyle::Preserve,
            _ => return Err(format!("invalid comparison_style: {value}")),
        };
    }
    if let Some(value) = &options.data_step_ne {
        style.data_step_ne = match value.as_str() {
            "^=" => sast_lint::formatter::NeStyle::CaretEq,
            "~=" => sast_lint::formatter::NeStyle::TildeEq,
            "¬=" => sast_lint::formatter::NeStyle::NotEq,
            "ne" => sast_lint::formatter::NeStyle::Ne,
            "preserve" => sast_lint::formatter::NeStyle::Preserve,
            _ => return Err(format!("invalid data_step_ne: {value}")),
        };
    }
    if let Some(value) = &options.sql_ne {
        style.sql_ne = match value.as_str() {
            "<>" => sast_lint::formatter::SqlNeStyle::AngleNe,
            "ne" => sast_lint::formatter::SqlNeStyle::Ne,
            "preserve" => sast_lint::formatter::SqlNeStyle::Preserve,
            _ => return Err(format!("invalid sql_ne: {value}")),
        };
    }
    if let Some(value) = &options.macro_comparison_style {
        style.macro_comparison_style = match value.as_str() {
            "symbol" => sast_lint::formatter::OperatorStyle::Symbol,
            "mnemonic" => sast_lint::formatter::OperatorStyle::Mnemonic,
            "preserve" => sast_lint::formatter::OperatorStyle::Preserve,
            _ => return Err(format!("invalid macro_comparison_style: {value}")),
        };
    }
    if let Some(value) = &options.logical_style {
        style.logical_style = match value.as_str() {
            "symbol" => sast_lint::formatter::OperatorStyle::Symbol,
            "mnemonic" => sast_lint::formatter::OperatorStyle::Mnemonic,
            "preserve" => sast_lint::formatter::OperatorStyle::Preserve,
            _ => return Err(format!("invalid logical_style: {value}")),
        };
    }
    if let Some(value) = &options.if_then_newline {
        style.if_then_newline = match value.as_str() {
            "always" => sast_lint::formatter::IfThenNewline::Always,
            "auto" => sast_lint::formatter::IfThenNewline::Auto,
            "preserve" => sast_lint::formatter::IfThenNewline::Preserve,
            _ => return Err(format!("invalid if_then_newline: {value}")),
        };
    }
    if let Some(value) = &options.sql_clause_layout {
        style.sql_clause_layout = match value.as_str() {
            "one_col_per_line" => sast_lint::formatter::SqlClauseLayout::OneColPerLine,
            "compact" => sast_lint::formatter::SqlClauseLayout::Compact,
            "preserve" => sast_lint::formatter::SqlClauseLayout::Preserve,
            _ => return Err(format!("invalid sql_clause_layout: {value}")),
        };
    }
    if let Some(value) = options.preserve_aligned_blocks {
        style.preserve_aligned_blocks = value;
    }
    if let Some(value) = options.macro_var_trailing_dot {
        style.macro_var_trailing_dot = value;
    }
    Ok(())
}

pub fn run_lint(source: &str, options_json: Option<String>) -> WasmLintResponse {
    let options = match parse_options::<WasmLintOptions>(options_json) {
        Ok(options) => options,
        Err(error) => return WasmLintResponse::error(error),
    };
    let filename = options
        .filename
        .clone()
        .unwrap_or_else(|| "playground.sas".to_string());
    let preset = match parse_preset(options.preset.as_deref()) {
        Ok(preset) => preset,
        Err(error) => return WasmLintResponse::error(error),
    };
    let registry = RuleRegistry::with_builtin();
    let mut overrides = BTreeMap::new();
    for (id, level) in &options.severity {
        if registry.get(id).is_none() {
            return WasmLintResponse::error(format!("invalid rule: {id}"));
        }
        let severity = match level.as_str() {
            "off" => RuleSeverity::Off,
            "error" => RuleSeverity::Level(Severity::Error),
            "warning" => RuleSeverity::Level(Severity::Warning),
            "note" => RuleSeverity::Level(Severity::Note),
            "info" => RuleSeverity::Level(Severity::Info),
            _ => return WasmLintResponse::error(format!("invalid severity: {level}")),
        };
        overrides.insert(id.clone(), severity);
    }
    let mut rule_options = BTreeMap::new();
    for (id, values) in &options.rule_options {
        let mut converted = BTreeMap::new();
        for (key, value) in values {
            let option = match (id.as_str(), key.as_str()) {
                ("CMP301" | "CMP302" | "CMP303" | "CMP304", "max_depth") => value
                    .as_i64()
                    .filter(|v| (1..=10).contains(v))
                    .map(RuleOptionValue::Int),
                ("HYG101", "ignore_strings_and_comments")
                | ("MCR304", "skip_on_macro_calls")
                | ("POL102", "allow_localhost") => value.as_bool().map(RuleOptionValue::Bool),
                ("NAM301" | "NAM302" | "NAM303", "prefix" | "suffix") => value
                    .as_str()
                    .map(|v| RuleOptionValue::String(v.to_string())),
                ("DAT306", "ignore") => value
                    .as_array()
                    .and_then(|values| {
                        values
                            .iter()
                            .map(|v| v.as_str().map(str::to_string))
                            .collect::<Option<Vec<_>>>()
                    })
                    .map(RuleOptionValue::StringList),
                _ => None,
            };
            let Some(option) = option else {
                return WasmLintResponse::error(format!("invalid rule option {id}.{key}"));
            };
            converted.insert(key.clone(), option);
        }
        rule_options.insert(id.clone(), converted);
    }
    let mut style = sast_lint::presets::profile(preset).style;
    if let Some(length) = options.line_length {
        if length == 0 {
            return WasmLintResponse::error("line_length must be positive".to_string());
        }
        style.line_length = length;
    }
    if let Err(error) = apply_lint_style(&mut style, &options.style) {
        return WasmLintResponse::error(error);
    }
    let config = LintConfig {
        preset,
        select: options.select.clone(),
        ignore: options.ignore.clone(),
        strict_macro_syntax: options.strict_macro_syntax,
        min_severity: if options.include_info {
            Severity::Info
        } else {
            Severity::Note
        },
        style,
        severity_overrides: overrides,
        rule_options,
        ..LintConfig::default()
    };

    let (macro_table, preload_sources) = match build_macro_table(options.macro_table.as_ref()) {
        Ok(result) => result,
        Err(error) => return WasmLintResponse::error(error),
    };
    let file_id = FileId(0);
    let mut diagnostics = if options.expand {
        lint_expanded_diagnostics(file_id, source, &config, &registry, &macro_table)
    } else {
        lint_source(file_id, source, &config, &registry)
    };
    dedup_diagnostics(&mut diagnostics);

    let mut fixed_source = None;
    let mut applied_fixes = 0;
    if options.apply_safe_fixes {
        let mut fix_config = config.clone();
        // Match the CLI fixer: consider every enabled rule, including info-level
        // rules hidden by the display severity.
        fix_config.min_severity = Severity::Info;
        let fix_registry = RuleRegistry::with_builtin();
        let outcome = apply_fixes(source, file_id, FixMode::SafeOnly, 10, |current| {
            lint_source(file_id, current, &fix_config, &fix_registry)
        });
        if outcome.output != source {
            fixed_source = Some(outcome.output);
        }
        applied_fixes = outcome.applied_fixes;
    }
    let rendered_text = render_diagnostics(&filename, source, &diagnostics, &preload_sources);
    let files = WasmFiles::new(filename.as_str(), source, &preload_sources);
    let diagnostics = diagnostics
        .iter()
        .map(|diagnostic| wasm_diagnostic(&files, diagnostic))
        .collect();
    WasmLintResponse {
        diagnostics,
        rendered_text,
        fixed_source,
        applied_fixes,
        error: None,
    }
}

pub fn run_format(source: &str, options_json: Option<String>) -> WasmFormatResponse {
    let options = match parse_options::<WasmFormatOptions>(options_json) {
        Ok(options) => options,
        Err(error) => {
            return WasmFormatResponse {
                formatted: String::new(),
                changed: false,
                error: Some(error),
            };
        }
    };
    let preset = match parse_preset(options.preset.as_deref()) {
        Ok(preset) => preset,
        Err(error) => {
            return WasmFormatResponse {
                formatted: String::new(),
                changed: false,
                error: Some(error),
            };
        }
    };
    let mut style = sast_lint::presets::profile(preset).style;
    if let Some(indent_width) = options.indent_width {
        style.indent_width = indent_width;
    }
    if let Some(line_length) = options.line_length {
        style.line_length = line_length;
    }
    let file_id = FileId(0);
    let lexed = lex(file_id, source, LexerMode::Program);
    let parsed = parse_program_with_lexed(file_id, source, &lexed, ParseOptions::default());
    let result =
        sast_lint::formatter::format_program(source, &parsed.cst, &parsed.diagnostics, &style);
    WasmFormatResponse {
        formatted: result.output,
        changed: result.changed,
        error: None,
    }
}

pub fn run_expand(source: &str, options_json: Option<String>) -> WasmExpandResponse {
    let options = match parse_options::<WasmExpandOptions>(options_json) {
        Ok(options) => options,
        Err(error) => {
            return WasmExpandResponse {
                expanded_text: String::new(),
                put_outputs: Vec::new(),
                diagnostics: Vec::new(),
                rendered_text: String::new(),
                error: Some(error),
            };
        }
    };
    let (macro_table, preload_sources) = match build_macro_table(options.macro_table.as_ref()) {
        Ok(result) => result,
        Err(error) => {
            return WasmExpandResponse {
                expanded_text: String::new(),
                put_outputs: Vec::new(),
                diagnostics: Vec::new(),
                rendered_text: String::new(),
                error: Some(error),
            };
        }
    };
    let filename = options
        .filename
        .unwrap_or_else(|| "playground.sas".to_string());
    let result = sast_macro::expand(FileId(0), source, &macro_table, &ExpandOptions::default());
    let files = WasmFiles::new(filename.as_str(), source, &preload_sources);
    let diagnostics = result
        .diagnostics
        .iter()
        .map(|diagnostic| wasm_diagnostic(&files, diagnostic))
        .collect();
    WasmExpandResponse {
        expanded_text: result.expanded_text,
        put_outputs: result
            .put_outputs
            .iter()
            .map(|output| output.text.clone())
            .collect(),
        diagnostics,
        rendered_text: render_diagnostics(&filename, source, &result.diagnostics, &preload_sources),
        error: None,
    }
}

pub fn run_analyze(source: &str, options_json: Option<String>) -> WasmAnalyzeResponse {
    let options = match parse_options::<WasmAnalyzeOptions>(options_json) {
        Ok(options) => options,
        Err(error) => return wasm_analyze_error(error),
    };
    let (macro_table, preload_sources) = match build_macro_table(options.macro_table.as_ref()) {
        Ok(result) => result,
        Err(error) => return wasm_analyze_error(error),
    };
    let filename = options
        .filename
        .unwrap_or_else(|| "playground.sas".to_string());
    let file_id = FileId(0);
    let ast_text;
    let (parsed, mut diagnostics) = if options.expand {
        let expansion =
            sast_macro::expand(file_id, source, &macro_table, &ExpandOptions::default());
        ast_text = expansion.expanded_text.clone();
        let mut diagnostics = expansion.diagnostics.clone();
        let parsed = parse_analyze(
            file_id,
            &expansion.expanded_text,
            options.strict_macro_syntax,
        );
        diagnostics.extend(
            parsed
                .parsed
                .diagnostics
                .iter()
                .map(|diagnostic| expansion.source_map.remap_diagnostic(diagnostic)),
        );
        diagnostics.extend(
            parsed
                .analysis
                .diagnostics
                .iter()
                .map(|diagnostic| expansion.source_map.remap_diagnostic(diagnostic)),
        );
        (parsed, diagnostics)
    } else {
        ast_text = source.to_string();
        let parsed = parse_analyze(file_id, source, options.strict_macro_syntax);
        let mut diagnostics = parsed.parsed.diagnostics.clone();
        diagnostics.extend(parsed.analysis.diagnostics.clone());
        (parsed, diagnostics)
    };
    dedup_diagnostics(&mut diagnostics);

    let ast_file = SourceFile::new(file_id, filename.as_str(), ast_text.as_str());
    let ast_items = summarize_program_ast(&parsed.ast, &ast_file);
    let analysis = parsed.analysis;
    let steps = analysis
        .steps
        .iter()
        .map(|step| WasmDataStepSummary {
            step_index: step.step_index,
            inputs: step
                .lineage
                .inputs
                .iter()
                .map(|input| input.normalized.clone())
                .collect(),
            outputs: step
                .lineage
                .outputs
                .iter()
                .map(|output| output.normalized.clone())
                .collect(),
            symbols: step
                .symbols
                .iter()
                .map(|symbol| WasmSymbolSummary {
                    name: symbol.name.clone(),
                    origin: origin_name_for_symbol(symbol.origin).to_string(),
                    read_count: symbol.reads.len(),
                    write_count: symbol.defs.len(),
                })
                .collect(),
            has_row_dependence: !step.row_dependence.items.is_empty(),
        })
        .collect();
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for step in &analysis.lineage.steps {
        for input in &step.inputs {
            push_unique(&mut inputs, input.normalized.clone());
        }
        for output in &step.outputs {
            push_unique(&mut outputs, output.normalized.clone());
        }
    }
    let edges = analysis
        .lineage
        .edges
        .iter()
        .map(|edge| {
            let step_kind = analysis
                .lineage
                .steps
                .iter()
                .find(|step| step.step_index == edge.to_step)
                .map_or("unknown", |step| match step.kind {
                    StepKind::DataStep => "data",
                    StepKind::ProcStep => "proc",
                });
            WasmDatasetEdge {
                from: edge.from_step,
                to: edge.to_step,
                step_kind: step_kind.to_string(),
                dataset: edge.dataset.clone(),
            }
        })
        .collect();
    WasmAnalyzeResponse {
        steps,
        lineage: WasmLineageSummary {
            inputs,
            outputs,
            edges,
        },
        ast_items,
        diagnostics: {
            let files = WasmFiles::new(filename.as_str(), source, &preload_sources);
            diagnostics
                .iter()
                .map(|diagnostic| wasm_diagnostic(&files, diagnostic))
                .collect()
        },
        error: None,
    }
}

pub fn run_parse_ast(source: &str, options_json: Option<String>) -> WasmParseResponse {
    let options = match parse_options::<WasmParseOptions>(options_json) {
        Ok(options) => options,
        Err(error) => {
            return WasmParseResponse {
                ast: None,
                diagnostics: Vec::new(),
                error: Some(error),
            };
        }
    };
    let (macro_table, preload_sources) = match build_macro_table(options.macro_table.as_ref()) {
        Ok(result) => result,
        Err(error) => {
            return WasmParseResponse {
                ast: None,
                diagnostics: Vec::new(),
                error: Some(error),
            };
        }
    };
    let filename = options
        .filename
        .unwrap_or_else(|| "playground.sas".to_string());
    let file_id = FileId(0);
    let (ast, mut diagnostics) = if options.expand {
        let expansion =
            sast_macro::expand(file_id, source, &macro_table, &ExpandOptions::default());
        let parsed = parse_only(
            file_id,
            &expansion.expanded_text,
            options.strict_macro_syntax,
        );
        let ast = lower_program(&parsed.cst);
        let mut diagnostics = expansion.diagnostics.clone();
        diagnostics.extend(
            parsed
                .diagnostics
                .iter()
                .map(|diagnostic| expansion.source_map.remap_diagnostic(diagnostic)),
        );
        (ast, diagnostics)
    } else {
        let parsed = parse_only(file_id, source, options.strict_macro_syntax);
        (lower_program(&parsed.cst), parsed.diagnostics.clone())
    };
    dedup_diagnostics(&mut diagnostics);
    WasmParseResponse {
        ast: Some(ast),
        diagnostics: {
            let files = WasmFiles::new(filename.as_str(), source, &preload_sources);
            diagnostics
                .iter()
                .map(|diagnostic| wasm_diagnostic(&files, diagnostic))
                .collect()
        },
        error: None,
    }
}

fn summarize_program_ast(
    ast: &sast_syntax::ast::Program,
    file: &SourceFile,
) -> Vec<WasmAstItemSummary> {
    ast.items
        .iter()
        .filter_map(|item| summarize_program_item(item, file))
        .collect()
}

fn summarize_program_item(item: &ProgramItem, file: &SourceFile) -> Option<WasmAstItemSummary> {
    let (kind, title, details, children, span) = match item {
        ProgramItem::DataStep(step) => {
            let outputs = step
                .outputs
                .iter()
                .map(|dataset| dataset.name.raw.as_str())
                .collect::<Vec<_>>();
            let title = if outputs.is_empty() {
                "DATA".to_string()
            } else {
                format!("DATA {}", outputs.join(", "))
            };
            (
                "data_step",
                title,
                step.body.iter().filter_map(summarize_data_stmt).collect(),
                Vec::new(),
                step.span,
            )
        }
        ProgramItem::ProcStep(step) => {
            let name = step.name.as_ref().map_or("PROC", |name| name.raw.as_str());
            let is_sql = matches!(step.body, ProcBody::Sql(_));
            let details = match &step.body {
                ProcBody::Sql(statements) => {
                    statements.iter().filter_map(summarize_sql_stmt).collect()
                }
                ProcBody::Generic(statements) => summarize_generic_proc_statements(statements),
            };
            (
                if is_sql { "proc_sql" } else { "proc_step" },
                format!("PROC {}", name.to_ascii_uppercase()),
                details,
                Vec::new(),
                step.span,
            )
        }
        ProgramItem::MacroDef(def) => {
            let header = macro_def_header(def, file);
            let params = macro_def_params(&header);
            let details =
                params.map_or_else(Vec::new, |params| vec![format!("parameters: {params}")]);
            (
                "macro_def",
                header,
                details,
                def.body
                    .iter()
                    .filter_map(|child| summarize_program_item(child, file))
                    .collect(),
                def.span,
            )
        }
        ProgramItem::MacroStmt(stmt) => (
            "macro_stmt",
            truncate_line(&stmt.raw_text, 80),
            Vec::new(),
            Vec::new(),
            stmt.span,
        ),
        ProgramItem::GlobalStmt { raw_text, span, .. } => (
            "global_stmt",
            truncate_line(raw_text, 80),
            Vec::new(),
            Vec::new(),
            *span,
        ),
        ProgramItem::Error { span } => (
            "error",
            "Syntax error recovery node".to_string(),
            Vec::new(),
            Vec::new(),
            *span,
        ),
        ProgramItem::Empty { .. } => return None,
    };
    Some(WasmAstItemSummary {
        kind: kind.to_string(),
        title,
        start_line: file.line_col(span.range.start).line,
        end_line: file.line_col(span.range.end.max(span.range.start)).line,
        details,
        children,
    })
}

fn summarize_data_stmt(stmt: &Stmt) -> Option<String> {
    match stmt {
        Stmt::Assign { target, .. } => Some(format!("ASSIGN {}", assign_target_name(target))),
        Stmt::Sum { target, .. } => Some(format!("SUM {}", target.raw)),
        Stmt::SubsettingIf { .. } => Some("IF ... (subsetting)".to_string()),
        Stmt::If { else_branch, .. } => Some(if else_branch.is_some() {
            "IF ... THEN ... ELSE ...".to_string()
        } else {
            "IF ... THEN ...".to_string()
        }),
        Stmt::DoBlock { body, .. } => Some(format!("DO ... END ({} statements)", body.len())),
        Stmt::DoIterative { var, .. } => Some(format!("DO {} = ... END", var.raw)),
        Stmt::DoValueList { var, .. } => Some(format!("DO {} = ... END", var.raw)),
        Stmt::DoOver { array, .. } => Some(format!("DO OVER {} END", array.raw)),
        Stmt::DoWhile { .. } => Some("DO WHILE ... END".to_string()),
        Stmt::DoUntil { .. } => Some("DO UNTIL ... END".to_string()),
        Stmt::Select { when_clauses, .. } => {
            Some(format!("SELECT ... END ({} WHEN)", when_clauses.len()))
        }
        Stmt::Set { datasets, .. } => Some(format!("SET {}", dataset_list_names(datasets))),
        Stmt::Merge { datasets, .. } => Some(format!("MERGE {}", dataset_list_names(datasets))),
        Stmt::Modify { datasets, .. } => Some(format!("MODIFY {}", dataset_list_names(datasets))),
        Stmt::Where { .. } => Some("WHERE ...".to_string()),
        Stmt::By { items, .. } => Some(format!(
            "BY {}",
            items
                .iter()
                .map(|item| item.var.raw.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Stmt::Output { targets, .. } if !targets.is_empty() => Some(format!(
            "OUTPUT {}",
            targets
                .iter()
                .map(|target| target.name.raw.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Stmt::Output { .. } => Some("OUTPUT".to_string()),
        Stmt::Delete { .. } => Some("DELETE".to_string()),
        Stmt::Stop { .. } => Some("STOP".to_string()),
        Stmt::Abort { raw_text, .. }
        | Stmt::Goto { raw_text, .. }
        | Stmt::Link { raw_text, .. }
        | Stmt::Replace { raw_text, .. }
        | Stmt::Remove { raw_text, .. }
        | Stmt::ErrorStmt { raw_text, .. }
        | Stmt::List { raw_text, .. }
        | Stmt::Format { raw_text, .. }
        | Stmt::Informat { raw_text, .. }
        | Stmt::Length { raw_text, .. }
        | Stmt::Attrib { raw_text, .. }
        | Stmt::Input { raw_text, .. }
        | Stmt::Put { raw_text, .. }
        | Stmt::File { raw_text, .. }
        | Stmt::Infile { raw_text, .. } => Some(truncate_line(raw_text, 80)),
        Stmt::Return { .. } => Some("RETURN".to_string()),
        Stmt::Lostcard { .. } => Some("LOSTCARD".to_string()),
        Stmt::Keep { items, .. } => Some(format!("KEEP {}", var_list_names(items))),
        Stmt::Drop { items, .. } => Some(format!("DROP {}", var_list_names(items))),
        Stmt::Rename { pairs, .. } => Some(format!(
            "RENAME {}",
            pairs
                .iter()
                .map(|pair| format!("{}={}", pair.old.raw, pair.new.raw))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Stmt::Retain { items, .. } => Some(format!(
            "RETAIN {}",
            items
                .iter()
                .map(|item| item.var.raw.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Stmt::Array { name, .. } => Some(format!(
            "ARRAY {}",
            name.as_ref().map_or("", |name| name.raw.as_str())
        )),
        Stmt::Label { pairs, .. } => Some(format!(
            "LABEL {}",
            pairs
                .iter()
                .map(|pair| pair.var.raw.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Stmt::Call { routine, .. } => Some(format!("CALL {}(...)", routine.raw)),
        Stmt::Datalines { .. } => Some("DATALINES".to_string()),
        Stmt::Macro(stmt) => Some(truncate_line(&stmt.raw_text, 80)),
        Stmt::MacroDef(def) => Some(format!(
            "%macro {}",
            def.name.as_ref().map_or("", |name| name.raw.as_str())
        )),
        Stmt::Error { .. } => Some("Syntax error recovery statement".to_string()),
        Stmt::Run { .. } | Stmt::Empty { .. } | Stmt::Leave { .. } | Stmt::Continue { .. } => None,
    }
}

fn assign_target_name(target: &AssignTarget) -> String {
    match target {
        AssignTarget::Var(name) => name.raw.clone(),
        AssignTarget::Call { target, .. } | AssignTarget::Subscript { target, .. } => {
            target.raw.clone()
        }
        AssignTarget::Error { .. } => "<error>".to_string(),
    }
}

fn dataset_list_names(items: &[DatasetListItem]) -> String {
    items
        .iter()
        .map(|item| match item {
            DatasetListItem::Ref(dataset) => dataset.name.raw.clone(),
            DatasetListItem::NumberedRange { start, end, .. } => {
                format!("{}-{}", start.raw, end.raw)
            }
            DatasetListItem::Prefix { prefix, .. } => format!("{}:", prefix.raw),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn var_list_names(items: &[VarListItem]) -> String {
    items
        .iter()
        .map(|item| match item {
            VarListItem::Single(name) => name.raw.clone(),
            VarListItem::NumberedRange { start, end, .. }
            | VarListItem::NameRange { start, end, .. } => {
                format!("{}-{}", start.raw, end.raw)
            }
            VarListItem::Prefix { prefix, .. } => format!("{}:", prefix.raw),
            VarListItem::Special { kind, .. } => format!("{kind:?}").to_ascii_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn summarize_sql_stmt(stmt: &SqlStmt) -> Option<String> {
    match stmt {
        SqlStmt::CreateTable { target, kind, .. } => Some(match kind {
            SqlCreateKind::AsQuery(_) => {
                format!("CREATE TABLE {} AS SELECT ...", target.name.raw)
            }
            SqlCreateKind::Columns(columns) => format!(
                "CREATE TABLE {} ({} columns)",
                target.name.raw,
                columns.len()
            ),
            SqlCreateKind::Like(source) => {
                format!("CREATE TABLE {} LIKE {}", target.name.raw, source.name.raw)
            }
        }),
        SqlStmt::CreateView { target, .. } => Some(format!("CREATE VIEW {}", target.name.raw)),
        SqlStmt::CreateIndex { name, table, .. } => {
            Some(format!("CREATE INDEX {} ON {}", name.raw, table.name.raw))
        }
        SqlStmt::Select { query, .. } => {
            let from = sql_query_table_names(query);
            Some(if from.is_empty() {
                "SELECT ...".to_string()
            } else {
                format!("SELECT ... FROM {}", from.join(", "))
            })
        }
        SqlStmt::Insert {
            target,
            columns,
            source,
            ..
        } => {
            let source = match source {
                SqlInsertSource::Query(_) => "SELECT ...",
                SqlInsertSource::Values(_) => "VALUES ...",
                SqlInsertSource::SetClauses(_) => "SET ...",
            };
            Some(if columns.is_empty() {
                format!("INSERT INTO {} {source}", target.name.raw)
            } else {
                format!(
                    "INSERT INTO {} ({} columns) {source}",
                    target.name.raw,
                    columns.len()
                )
            })
        }
        SqlStmt::Update { target, .. } => Some(format!("UPDATE {}", target.name.raw)),
        SqlStmt::Delete { target, .. } => Some(format!("DELETE FROM {}", target.name.raw)),
        SqlStmt::Drop {
            object_kind,
            targets,
            ..
        } => {
            let object = match object_kind {
                sast_syntax::ast::SqlObjectKind::Table => "TABLE",
                sast_syntax::ast::SqlObjectKind::View => "VIEW",
                sast_syntax::ast::SqlObjectKind::Index => "INDEX",
            };
            Some(format!(
                "DROP {object} {}",
                targets
                    .iter()
                    .map(|target| target.raw.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }
        SqlStmt::AlterTable { target, .. } => Some(format!("ALTER TABLE {}", target.name.raw)),
        SqlStmt::Reset { raw_text, .. }
        | SqlStmt::Describe { raw_text, .. }
        | SqlStmt::Validate { raw_text, .. }
        | SqlStmt::Connect { raw_text, .. }
        | SqlStmt::Execute { raw_text, .. }
        | SqlStmt::Disconnect { raw_text, .. }
        | SqlStmt::Generic { raw_text, .. } => Some(truncate_line(raw_text, 80)),
        SqlStmt::Macro(stmt) => Some(truncate_line(&stmt.raw_text, 80)),
        SqlStmt::Error { .. } => Some("SQL syntax error recovery node".to_string()),
        SqlStmt::Empty { .. } => None,
    }
}

fn sql_query_table_names(query: &sast_syntax::ast::SqlQuery) -> Vec<String> {
    match &query.body {
        sast_syntax::ast::SqlQueryBody::Select(select) => {
            select.from.iter().flat_map(sql_table_ref_names).collect()
        }
        sast_syntax::ast::SqlQueryBody::SetOp { left, right, .. } => {
            let mut names = Vec::new();
            collect_sql_query_body_table_names(left, &mut names);
            collect_sql_query_body_table_names(right, &mut names);
            names
        }
    }
}

fn collect_sql_query_body_table_names(
    body: &sast_syntax::ast::SqlQueryBody,
    names: &mut Vec<String>,
) {
    match body {
        sast_syntax::ast::SqlQueryBody::Select(select) => {
            for table in &select.from {
                names.extend(sql_table_ref_names(table));
            }
        }
        sast_syntax::ast::SqlQueryBody::SetOp { left, right, .. } => {
            collect_sql_query_body_table_names(left, names);
            collect_sql_query_body_table_names(right, names);
        }
    }
}

fn sql_table_ref_names(table: &SqlTableRef) -> Vec<String> {
    match table {
        SqlTableRef::Table { dataset, .. } => vec![dataset.name.raw.clone()],
        SqlTableRef::Subquery { .. } => vec!["(subquery)".to_string()],
        SqlTableRef::Connection { raw_text, .. } => vec![truncate_line(raw_text, 40)],
        SqlTableRef::Join { left, right, .. } => {
            let mut names = sql_table_ref_names(left);
            names.extend(sql_table_ref_names(right));
            names
        }
    }
}

fn summarize_generic_proc_statements(statements: &[sast_syntax::ast::GenericStmt]) -> Vec<String> {
    let mut details = statements
        .iter()
        .take(3)
        .map(|statement| truncate_line(&statement.raw_text, 80))
        .collect::<Vec<_>>();
    if statements.len() > 3 {
        details.push(format!("... {} statements total", statements.len()));
    }
    details
}

fn macro_def_header(def: &sast_syntax::ast::MacroDef, file: &SourceFile) -> String {
    let raw = file.slice(def.span.range);
    let header = raw
        .split(';')
        .next()
        .unwrap_or(raw)
        .lines()
        .next()
        .unwrap_or_default()
        .trim();
    if header.is_empty() {
        format!(
            "%macro {}",
            def.name.as_ref().map_or("", |name| name.raw.as_str())
        )
    } else {
        truncate_line(header, 80)
    }
}

fn macro_def_params(header: &str) -> Option<String> {
    let start = header.find('(')?;
    let end = header[start + 1..]
        .find(')')
        .map(|offset| start + 1 + offset)?;
    let params = header[start + 1..end].trim();
    (!params.is_empty()).then(|| params.to_string())
}

fn truncate_line(text: &str, max_chars: usize) -> String {
    let first = text.lines().next().unwrap_or_default().trim();
    let mut chars = first.chars();
    let truncated = chars.by_ref().take(max_chars).collect::<String>();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

fn wasm_analyze_error(error: String) -> WasmAnalyzeResponse {
    WasmAnalyzeResponse {
        steps: Vec::new(),
        lineage: WasmLineageSummary {
            inputs: Vec::new(),
            outputs: Vec::new(),
            edges: Vec::new(),
        },
        ast_items: Vec::new(),
        diagnostics: Vec::new(),
        error: Some(error),
    }
}

fn parse_options<T>(options_json: Option<String>) -> Result<T, String>
where
    T: DeserializeOwned + Default,
{
    match options_json {
        None => Ok(T::default()),
        Some(text) if text.trim().is_empty() => Ok(T::default()),
        Some(text) => {
            serde_json::from_str(&text).map_err(|error| format!("invalid options JSON: {error}"))
        }
    }
}

fn build_macro_table(
    macro_table: Option<&WasmMacroTable>,
) -> Result<(MacroTable, MacroPreloadSources), String> {
    let mut table = MacroTable::new();
    let mut preload_sources = Vec::new();
    let Some(input) = macro_table else {
        return Ok((table, preload_sources));
    };

    for (key, value) in &input.globals {
        if key.is_empty() {
            return Err("macro_table.globals contains an empty key".to_string());
        }
        table.set_global(key, value, None);
    }
    for (index, variable) in input.variables.iter().enumerate() {
        if variable.key.is_empty() {
            return Err(format!("macro_table.variables[{index}] has an empty key"));
        }
        if variable.scope.is_empty() || variable.scope.eq_ignore_ascii_case("global") {
            table.set_global(&variable.key, &variable.value, None);
        } else {
            table.set_scoped_var(&variable.scope, &variable.key, &variable.value, None);
        }
    }
    for (index, snippet) in input.macro_sources.iter().enumerate() {
        let file_id = FileId((index + 1) as u32);
        let name = format!("macro_table[{index}].sas");
        for definition in sast_macro::collect_macro_definitions(file_id, snippet) {
            table.define_macro(definition);
        }
        preload_sources.push((file_id, name, snippet.clone()));
    }
    Ok((table, preload_sources))
}

fn parse_preset(value: Option<&str>) -> Result<Preset, String> {
    match value.unwrap_or("default").to_ascii_lowercase().as_str() {
        "default" => Ok(Preset::Default),
        "clarity" => Ok(Preset::Clarity),
        "efficiency" => Ok(Preset::Efficiency),
        "none" => Ok(Preset::None),
        other => Err(format!(
            "invalid preset `{other}`; expected default, clarity, efficiency, or none"
        )),
    }
}

fn parse_only(file_id: FileId, source: &str, strict_macro_syntax: bool) -> ParseResult<ProgramCst> {
    let lexed = lex(file_id, source, LexerMode::Program);
    parse_program_with_lexed(
        file_id,
        source,
        &lexed,
        ParseOptions {
            strict_macro_syntax,
        },
    )
}

fn parse_analyze(file_id: FileId, source: &str, strict_macro_syntax: bool) -> ParsedProgram {
    let lexed = lex(file_id, source, LexerMode::Program);
    let parsed = parse_program_with_lexed(
        file_id,
        source,
        &lexed,
        ParseOptions {
            strict_macro_syntax,
        },
    );
    let ast = lower_program(&parsed.cst);
    let analysis = analyze_program(&ast, &AnalysisOptions::default());
    ParsedProgram {
        lexed,
        parsed,
        ast,
        analysis,
    }
}

fn lint_source(
    file_id: FileId,
    source: &str,
    config: &LintConfig,
    registry: &RuleRegistry,
) -> Vec<Diagnostic> {
    lint_source_with_strict(
        file_id,
        source,
        config,
        registry,
        config.strict_macro_syntax,
    )
}

fn lint_source_with_strict(
    file_id: FileId,
    source: &str,
    config: &LintConfig,
    registry: &RuleRegistry,
    strict_macro_syntax: bool,
) -> Vec<Diagnostic> {
    let parsed = parse_analyze(file_id, source, strict_macro_syntax);
    let workspace = WorkspaceMacroIndex::from_single_file_with_tokens(
        file_id,
        source,
        &parsed.parsed.cst,
        &parsed.lexed,
    );
    lint_program(
        LintInput {
            file_id,
            source,
            cst: &parsed.parsed.cst,
            ast: &parsed.ast,
            parse_diagnostics: &parsed.parsed.diagnostics,
            analysis: &parsed.analysis.diagnostics,
            workspace: Some(&workspace),
            lexed: Some(&parsed.lexed),
        },
        config,
        registry,
    )
    .diagnostics
}

fn lint_expanded_diagnostics(
    file_id: FileId,
    source: &str,
    config: &LintConfig,
    registry: &RuleRegistry,
    macro_table: &MacroTable,
) -> Vec<Diagnostic> {
    let raw_diagnostics = lint_source_with_strict(
        file_id,
        source,
        config,
        registry,
        config.strict_macro_syntax,
    );
    let expansion = sast_macro::expand(file_id, source, macro_table, &ExpandOptions::default());
    let expanded_diagnostics = lint_source_with_strict(
        file_id,
        &expansion.expanded_text,
        config,
        registry,
        config.strict_macro_syntax,
    );
    let mut diagnostics = expanded_diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code != "FMT507")
        .map(|diagnostic| expansion.source_map.remap_diagnostic(diagnostic))
        .collect::<Vec<_>>();
    diagnostics.extend(
        expansion
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity.meets(config.min_severity))
            .cloned(),
    );
    diagnostics.extend(
        raw_diagnostics
            .into_iter()
            .filter(|diagnostic| sast_lint::RAW_SOURCE_RULES.contains(&diagnostic.code)),
    );
    diagnostics
}

fn dedup_diagnostics(diagnostics: &mut Vec<Diagnostic>) {
    let mut seen = std::collections::HashSet::new();
    diagnostics.retain(|diagnostic| {
        let key = diagnostic.labels.first().map_or_else(
            || {
                (
                    diagnostic.code,
                    None,
                    None,
                    None,
                    Some(diagnostic.message.clone()),
                )
            },
            |label| {
                (
                    diagnostic.code,
                    Some(label.span.file_id.0),
                    Some(label.span.range.start),
                    Some(label.span.range.end),
                    None,
                )
            },
        );
        seen.insert(key)
    });
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&value))
    {
        values.push(value);
    }
}

fn wasm_diagnostic(files: &WasmFiles, diagnostic: &Diagnostic) -> WasmDiagnostic {
    let primary = diagnostic
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Primary)
        .or(diagnostic.labels.first());
    let primary_position = primary.map(|label| {
        let file = files.get(label.span.file_id);
        label_position(file, label.span)
    });
    let (line, col, end_line, end_col) = primary_position
        .map(|position| (position.0, position.1, position.2, position.3))
        .unwrap_or((1, 1, 1, 1));
    let (utf16_line, utf16_col, utf16_end_line, utf16_end_col) = primary_position
        .map(|position| (position.4, position.5, position.6, position.7))
        .unwrap_or((0, 0, 0, 0));
    let (start_offset, end_offset) = primary
        .map(|label| (label.span.range.start, label.span.range.end))
        .unwrap_or((0, 0));
    let safe_fix = diagnostic
        .fixes
        .iter()
        .find(|fix| fix.applicability == FixApplicability::Safe && !fix.edits.is_empty());
    WasmDiagnostic {
        code: diagnostic.code.to_string(),
        category: category_name(diagnostic.category).to_string(),
        severity: severity_name(diagnostic.severity).to_string(),
        origin: diagnostic_origin_name(diagnostic.origin).to_string(),
        message: diagnostic.message.clone(),
        help: diagnostic.help.clone(),
        notes: diagnostic.notes.clone(),
        line,
        col,
        end_line,
        end_col,
        utf16_line,
        utf16_col,
        utf16_end_line,
        utf16_end_col,
        start_offset,
        end_offset,
        has_safe_fix: safe_fix.is_some(),
        fix_description: safe_fix
            .or(diagnostic.fixes.first())
            .map(|fix: &Fix| fix.message.clone()),
        labels: diagnostic
            .labels
            .iter()
            .map(|label| {
                let file = files.get(label.span.file_id);
                let position = label_position(file, label.span);
                WasmLabel {
                    style: match label.style {
                        LabelStyle::Primary => "primary",
                        LabelStyle::Secondary => "secondary",
                    }
                    .to_string(),
                    file: file.name().to_string(),
                    message: label.message.clone(),
                    line: position.0,
                    col: position.1,
                    end_line: position.2,
                    end_col: position.3,
                    utf16_line: position.4,
                    utf16_col: position.5,
                    utf16_end_line: position.6,
                    utf16_end_col: position.7,
                    start_offset: label.span.range.start,
                    end_offset: label.span.range.end,
                }
            })
            .collect(),
    }
}

fn label_position(file: &SourceFile, span: TextSpan) -> (u32, u32, u32, u32, u32, u32, u32, u32) {
    let start = file.line_col(span.range.start);
    let end = file.line_col(span.range.end.max(span.range.start));
    let utf16_start = file.utf16_position(span.range.start);
    let utf16_end = file.utf16_position(span.range.end.max(span.range.start));
    (
        start.line,
        start.col_chars,
        end.line,
        end.col_chars,
        utf16_start.line,
        utf16_start.col_utf16,
        utf16_end.line,
        utf16_end.col_utf16,
    )
}

fn render_diagnostics(
    filename: &str,
    source: &str,
    diagnostics: &[Diagnostic],
    preload_sources: &[(FileId, String, String)],
) -> String {
    if diagnostics.is_empty() {
        return String::new();
    }
    let mut sources = SourceDb::new();
    let root_file_id = sources.add_file(filename, source);
    for (_, name, text) in preload_sources {
        sources.add_file(name.as_str(), text.as_str());
    }
    let parsed = sast_syntax::parse_program(root_file_id, source);
    let ast = lower_program(&parsed.cst);
    let mut scopes = ScopeIndex::new();
    scopes.insert(root_file_id, collect_scope_spans(&ast));
    sast_source::render_full_reports(
        &[DiagnosticReport {
            sources: &sources,
            root_file_id,
            diagnostics,
            scopes: Some(&scopes),
        }],
        &RenderOptions {
            use_color: false,
            show_summary: true,
            base_dir: None,
            ..RenderOptions::default()
        },
    )
}

fn category_name(category: DiagnosticCategory) -> &'static str {
    match category {
        DiagnosticCategory::Lex => "lex",
        DiagnosticCategory::Macro => "macro",
        DiagnosticCategory::Syntax => "syntax",
        DiagnosticCategory::Semantic => "semantic",
        DiagnosticCategory::Capability => "capability",
        DiagnosticCategory::Lint => "lint",
    }
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Note => "note",
    }
}

fn diagnostic_origin_name(origin: DiagnosticOrigin) -> &'static str {
    match origin {
        DiagnosticOrigin::Raw => "raw",
        DiagnosticOrigin::Expanded => "expanded",
    }
}

fn fix_kind_name(fix_kind: FixKind) -> &'static str {
    match fix_kind {
        FixKind::None => "none",
        FixKind::Safe => "safe",
        FixKind::SafeConditional => "safe-conditional",
        FixKind::FormatterShared => "formatter-shared",
    }
}

fn origin_name_for_symbol(origin: sast_analysis::SymbolOrigin) -> &'static str {
    match origin {
        sast_analysis::SymbolOrigin::InputDataset => "input_dataset",
        sast_analysis::SymbolOrigin::Automatic => "automatic",
        sast_analysis::SymbolOrigin::InOption => "in_option",
        sast_analysis::SymbolOrigin::EndOption => "end_option",
        sast_analysis::SymbolOrigin::IndsnameOption => "indsname_option",
        sast_analysis::SymbolOrigin::Array => "array",
        sast_analysis::SymbolOrigin::FirstLast => "first_last",
        sast_analysis::SymbolOrigin::Assigned => "assigned",
        sast_analysis::SymbolOrigin::Retained => "retained",
        sast_analysis::SymbolOrigin::LoopVar => "loop_var",
        sast_analysis::SymbolOrigin::Renamed => "renamed",
        sast_analysis::SymbolOrigin::ReferencedOnly => "referenced_only",
    }
}

fn json_string<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|error| {
        serde_json::to_string(&serde_json::json!({
            "error": format!("failed to serialize response: {error}")
        }))
        .unwrap_or_else(|_| "{\"error\":\"failed to serialize response\"}".to_string())
    })
}

#[wasm_bindgen]
pub fn version() -> String {
    run_version()
}

#[wasm_bindgen]
pub fn list_rules() -> String {
    json_string(&run_list_rules())
}

#[wasm_bindgen]
pub fn lint(source: &str, options_json: Option<String>) -> String {
    json_string(&run_lint(source, options_json))
}

#[wasm_bindgen]
pub fn format(source: &str, options_json: Option<String>) -> String {
    json_string(&run_format(source, options_json))
}

#[wasm_bindgen]
pub fn expand(source: &str, options_json: Option<String>) -> String {
    json_string(&run_expand(source, options_json))
}

#[wasm_bindgen]
pub fn analyze(source: &str, options_json: Option<String>) -> String {
    json_string(&run_analyze(source, options_json))
}

#[wasm_bindgen]
pub fn parse_ast(source: &str, options_json: Option<String>) -> String {
    json_string(&run_parse_ast(source, options_json))
}

#[wasm_bindgen]
pub fn parse_compact(source: &str, options_json: Option<String>) -> String {
    run_parse_compact(source, options_json)
}

#[wasm_bindgen]
pub fn parse_standard(source: &str, options_json: Option<String>) -> String {
    run_parse_standard(source, options_json)
}
