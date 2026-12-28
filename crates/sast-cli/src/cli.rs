use clap::{Parser, Subcommand, ValueEnum};
use sast_analysis::{AnalysisOptions, CapabilityPolicy, ProgramAnalysis, analyze_program};
use sast_lint::{
    FailOn, FileRole, FixMode, LintConfig, LintInput, Preset, RuleRegistry, WorkspaceMacroIndex,
};
use sast_macro::ExpandOptions;
use sast_source::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, ExpansionId, FileId, LabelStyle, Severity,
    SourceDb, SourceFile, TextSpan,
};
use sast_syntax::{
    LexResult, LexerMode, ParseOptions, ParseResult, ProgramCst, ProgramItemCst, Token, TokenKind,
    lex, lower_expression, lower_program, parse_expression, parse_program,
    parse_program_with_lexed, parse_program_with_options,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::ast_json::{
    AstDetail, ParseFormat, render_cst_json, render_expr_ast_json, render_program_ast_json,
};
use crate::dump::debug_dump;
use crate::macro_table_json::{
    build_workspace_expand_env, canonical_key, macro_table_include_paths,
    preload_macro_environment, write_macro_table_export,
};
use crate::render::{FileReport, render_diagnostics};
use serde::Serialize;

#[derive(Parser)]
#[command(name = "sast", version, about = "SAS syntax parser and checker")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Analyze SAS files semantically and report lineage/capability information
    Analyze(AnalyzeArgs),
    /// Parse SAS files and report diagnostics
    Check(CheckArgs),
    /// Lint SAS files using configurable semantic/style rules
    Lint(LintArgs),
    /// Run the SAS Language Server Protocol server
    Lsp(LspArgs),
    /// Expand SAS macro code in one file
    Expand(ExpandArgs),
    /// Parse one file and dump its CST or typed AST
    Parse(ParseArgs),
    /// Update sast from a GitHub release
    #[cfg(feature = "self-update")]
    SelfUpdate(SelfUpdateArgs),
}

#[cfg(feature = "self-update")]
#[derive(Parser)]
pub(crate) struct SelfUpdateArgs {
    /// Check whether a newer release is available without installing
    #[arg(long)]
    pub(crate) check: bool,
    /// Install a specific release tag (for example v0.2.0) instead of latest
    #[arg(long, value_name = "TAG")]
    pub(crate) version: Option<String>,
    /// Override the GitHub repository (also configurable via SAST_UPDATE_REPO)
    #[arg(long, value_name = "OWNER/REPO")]
    pub(crate) repo: Option<String>,
    /// Reinstall even if the current version is already equal or newer
    #[arg(long)]
    pub(crate) force: bool,
}

#[derive(Parser)]
struct AnalyzeArgs {
    /// Files or directories; directories are searched recursively for .sas files
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// Expand macro code before parsing and analyzing
    #[arg(long)]
    expand: bool,
    #[command(flatten)]
    macro_args: MacroExpandArgs,
    /// Report SAS syntax errors inside %macro bodies instead of tolerating macro fragments
    #[arg(long)]
    strict_macro_syntax: bool,
    /// Capability validation profile
    #[arg(long, value_enum, default_value_t = AnalysisProfile::Standard)]
    profile: AnalysisProfile,
    /// Output mode: diagnostics only, human summary, or structured JSON report
    #[arg(long, value_enum, default_value_t = AnalyzeEmit::Diagnostics)]
    emit: AnalyzeEmit,
    /// Diagnostic output format when --emit diagnostics
    #[arg(long, value_enum, default_value_t = OutputFormat::Full)]
    format: OutputFormat,
    /// Number of context lines shown around diagnostics in full output
    #[arg(long, default_value_t = 1)]
    context: usize,
    #[arg(long, value_enum, default_value_t = ColorMode::Auto)]
    color: ColorMode,
}

#[derive(Parser)]
struct LspArgs {
    /// Use stdio transport (the default; accepted for editor client compatibility)
    #[arg(long)]
    stdio: bool,
    /// Explicit sast.toml path
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

#[derive(Parser)]
struct CheckArgs {
    /// Files or directories; directories are searched recursively for .sas files
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    #[arg(long, value_enum, default_value_t = OutputFormat::Full)]
    format: OutputFormat,
    /// Number of context lines shown around diagnostics in full output
    #[arg(long, default_value_t = 1)]
    context: usize,
    #[arg(long, value_enum, default_value_t = ColorMode::Auto)]
    color: ColorMode,
    /// Minimum diagnostic severity to display
    #[arg(long, value_enum, default_value_t = SeverityArg::Info)]
    min_severity: SeverityArg,
    /// Minimum diagnostic severity that causes exit code 1
    #[arg(long, value_enum, default_value_t = FailOnArg::Error)]
    fail_on: FailOnArg,
    /// Apply available automatic fixes
    #[arg(long)]
    fix: bool,
    /// Allow unsafe automatic fixes (requires --fix)
    #[arg(long)]
    unsafe_fixes: bool,
    /// Preview automatic fixes as a unified diff without writing files (requires --fix)
    #[arg(long)]
    diff: bool,
    /// Expand macro code before parsing
    #[arg(long)]
    expand: bool,
    #[command(flatten)]
    macro_args: MacroExpandArgs,
    /// Report SAS syntax errors inside %macro bodies instead of tolerating macro fragments
    #[arg(long)]
    strict_macro_syntax: bool,
}

#[derive(Parser)]
struct LintArgs {
    /// Files or directories; directories are searched recursively for .sas files
    paths: Vec<PathBuf>,
    /// Explicit sast.toml path
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
    /// Rule preset
    #[arg(long, value_enum)]
    preset: Option<PresetArg>,
    /// Enable rules by ID or prefix; repeatable or comma-delimited
    #[arg(long, value_delimiter = ',')]
    select: Vec<String>,
    /// Disable rules by ID or prefix; repeatable or comma-delimited
    #[arg(long, value_delimiter = ',')]
    ignore: Vec<String>,
    /// Minimum diagnostic severity to display
    #[arg(long, value_enum)]
    min_severity: Option<SeverityArg>,
    /// Minimum diagnostic severity that causes exit code 1
    #[arg(long, value_enum)]
    fail_on: Option<FailOnArg>,
    /// Diagnostic output format
    #[arg(long, value_enum, default_value_t = OutputFormat::Full)]
    format: OutputFormat,
    /// Number of context lines shown around diagnostics in full output
    #[arg(long, default_value_t = 1)]
    context: usize,
    #[arg(long, value_enum, default_value_t = ColorMode::Auto)]
    color: ColorMode,
    /// List registered rules, optionally restricted to a prefix
    #[arg(long, num_args = 0..=1, value_name = "PREFIX")]
    list_rules: Option<Option<String>>,
    /// Explain one rule ID
    #[arg(long, value_name = "ID")]
    explain: Option<String>,
    /// Apply available automatic fixes
    #[arg(long)]
    fix: bool,
    /// Allow unsafe automatic fixes (requires --fix)
    #[arg(long)]
    unsafe_fixes: bool,
    /// Preview automatic fixes as a unified diff without writing files (requires --fix)
    #[arg(long)]
    diff: bool,
    /// Expand macro code before parsing and linting
    #[arg(long)]
    expand: bool,
    #[command(flatten)]
    macro_args: MacroExpandArgs,
    /// Report SAS syntax errors inside %macro bodies instead of tolerating macro fragments
    #[arg(long)]
    strict_macro_syntax: bool,
}

#[derive(Parser)]
struct ExpandArgs {
    /// SAS file to expand
    file: PathBuf,
    #[command(flatten)]
    macro_args: MacroExpandArgs,
    /// Write the post-expansion macro table as JSON
    #[arg(long = "emit-macro-table", value_name = "PATH")]
    emit_macro_table: Option<PathBuf>,
    /// Print SourceMap expansion records and segments to stderr
    #[arg(long)]
    show_source_map: bool,
}

#[derive(Parser)]
struct ParseArgs {
    file: PathBuf,
    #[arg(long, value_enum)]
    emit: EmitKind,
    #[arg(long)]
    expr: bool,
    /// Expand macro code before parsing
    #[arg(long)]
    expand: bool,
    #[command(flatten)]
    macro_args: MacroExpandArgs,
    /// Report SAS syntax errors inside %macro bodies instead of tolerating macro fragments
    #[arg(long)]
    strict_macro_syntax: bool,
    /// Parse tree output format
    #[arg(long, value_enum, default_value_t = ParseFormat::Debug)]
    format: ParseFormat,
    /// AST JSON detail level
    #[arg(long, value_enum, default_value_t = AstDetail::Standard)]
    detail: AstDetail,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct MacroExpandArgs {
    /// Define an initial global macro variable (KEY=VALUE); repeatable
    #[arg(short = 'D', long = "define", value_name = "KEY=VALUE")]
    pub defines: Vec<String>,
    /// Treat undefined macro variables/calls and unsupported directives as errors
    #[arg(long)]
    pub strict_macros: bool,
    /// Load initial macro variables and definitions from JSON
    #[arg(long = "macro-table", value_name = "PATH")]
    pub macro_table: Option<PathBuf>,
    /// Preload a SAS macro/include file; repeatable
    #[arg(long = "include", value_name = "PATH")]
    pub includes: Vec<PathBuf>,
    /// Maximum macro-call expansion depth
    #[arg(long = "expand-depth", value_name = "N")]
    pub expand_depth: Option<usize>,
}

impl MacroExpandArgs {
    pub fn implies_expand(&self) -> bool {
        self.macro_table.is_some() || !self.includes.is_empty() || self.expand_depth.is_some()
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum SeverityArg {
    Error,
    Warning,
    Note,
    Info,
}

impl SeverityArg {
    fn severity(self) -> Severity {
        match self {
            Self::Error => Severity::Error,
            Self::Warning => Severity::Warning,
            Self::Note => Severity::Note,
            Self::Info => Severity::Info,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum FailOnArg {
    Error,
    Warning,
    Note,
    Info,
    Never,
}

impl FailOnArg {
    fn fail_on(self) -> FailOn {
        match self {
            Self::Error => FailOn::Level(Severity::Error),
            Self::Warning => FailOn::Level(Severity::Warning),
            Self::Note => FailOn::Level(Severity::Note),
            Self::Info => FailOn::Level(Severity::Info),
            Self::Never => FailOn::Never,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum PresetArg {
    Default,
    Clarity,
    Efficiency,
    None,
}

impl PresetArg {
    fn preset(self) -> Preset {
        match self {
            Self::Default => Preset::Default,
            Self::Clarity => Preset::Clarity,
            Self::Efficiency => Preset::Efficiency,
            Self::None => Preset::None,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum AnalysisProfile {
    Standard,
    StrictSubset,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum AnalyzeEmit {
    Diagnostics,
    Summary,
    Json,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum OutputFormat {
    Full,
    Plain,
    Json,
    Sarif,
    Github,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum ColorMode {
    Auto,
    Always,
    Never,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum EmitKind {
    Cst,
    Ast,
}

pub(crate) fn run() -> i32 {
    let cli = Cli::parse();
    match cli.command {
        Command::Analyze(args) => run_analyze(&args),
        Command::Check(args) => run_check(&args),
        Command::Lint(args) => run_lint(&args),
        Command::Lsp(args) => run_lsp(&args),
        Command::Expand(args) => run_expand(&args),
        Command::Parse(args) => run_parse(&args),
        #[cfg(feature = "self-update")]
        Command::SelfUpdate(args) => crate::self_update::run_self_update(&args),
    }
}

struct AnalyzeFileResult {
    path: PathBuf,
    report: FileReport,
    analysis: ProgramAnalysis,
}

fn run_analyze(args: &AnalyzeArgs) -> i32 {
    let paths = match collect_input_files(&args.paths) {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let expand_options =
        expand_options(args.macro_args.strict_macros, args.macro_args.expand_depth);
    let capability = match args.profile {
        AnalysisProfile::Standard => CapabilityPolicy::permissive(),
        AnalysisProfile::StrictSubset => CapabilityPolicy::strict_subset(),
    };
    let analysis_options = AnalysisOptions {
        schemas: None,
        capability: Some(capability),
    };

    let mut results = Vec::new();
    let mut has_errors = false;
    for path in paths {
        let result = match analyze_one_file(&path, args, &analysis_options, &expand_options) {
            Ok(result) => result,
            Err(error) => {
                eprintln!("error: {error}");
                return 2;
            }
        };
        has_errors |= result.report.diagnostics.iter().any(Diagnostic::is_error);
        results.push(result);
    }

    let output = match args.emit {
        AnalyzeEmit::Diagnostics => {
            let reports = results
                .iter()
                .map(|result| FileReport {
                    sources: result.report.sources.clone(),
                    root_file_id: result.report.root_file_id,
                    diagnostics: result.report.diagnostics.clone(),
                })
                .collect::<Vec<_>>();
            render_diagnostics(
                &reports,
                args.format,
                color_enabled(args.color),
                args.context,
            )
        }
        AnalyzeEmit::Summary => render_analyze_summary(&results),
        AnalyzeEmit::Json => render_analyze_json(&results),
    };
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(output.as_bytes());
    if has_errors { 1 } else { 0 }
}

fn analyze_one_file(
    path: &Path,
    args: &AnalyzeArgs,
    analysis_options: &AnalysisOptions,
    expand_options: &ExpandOptions,
) -> Result<AnalyzeFileResult, String> {
    let file = read_source_file(path)?;
    if args.expand || args.macro_args.implies_expand() {
        let preloaded = preload_macro_environment(path, file.arc_text(), &args.macro_args)?;
        let expanded = sast_macro::expand_with_resolver(
            FileId(0),
            file.text(),
            &preloaded.table,
            expand_options,
            Some(&preloaded.resolver),
        );
        let parsed = parse_program(FileId(0), expanded.expanded_text.clone());
        let ast = lower_program(&parsed.cst);
        let analysis = analyze_program(&ast, analysis_options);
        let mut diagnostics = preloaded.diagnostics;
        diagnostics.extend(expanded.diagnostics.clone());
        diagnostics.extend(
            parsed
                .diagnostics
                .iter()
                .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic)),
        );
        diagnostics.extend(
            analysis
                .diagnostics
                .iter()
                .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic)),
        );
        Ok(AnalyzeFileResult {
            path: path.to_path_buf(),
            report: FileReport {
                sources: preloaded.resolver.into_sources(),
                root_file_id: FileId(0),
                diagnostics,
            },
            analysis,
        })
    } else {
        let parsed = parse_raw_program(FileId(0), file.arc_text(), args.strict_macro_syntax);
        let ast = lower_program(&parsed.cst);
        let analysis = analyze_program(&ast, analysis_options);
        let mut diagnostics = parsed.diagnostics.clone();
        diagnostics.extend(analysis.diagnostics.iter().cloned());
        Ok(AnalyzeFileResult {
            path: path.to_path_buf(),
            report: FileReport::single_file(file, diagnostics),
            analysis,
        })
    }
}

fn render_analyze_summary(results: &[AnalyzeFileResult]) -> String {
    let mut out = String::new();
    for result in results {
        out.push_str(&format!("file: {}\n", result.path.display()));
        out.push_str(&format!("steps: {}\n", result.analysis.lineage.steps.len()));
        out.push_str(&format!(
            "proc_dynamic_macro_writes: {}\n",
            join_names(
                result
                    .analysis
                    .proc_dynamic_macro_writes
                    .iter()
                    .map(|write| {
                        match &write.target {
                            sast_analysis::DynamicMacroTarget::Static(name) => name.as_str(),
                            sast_analysis::DynamicMacroTarget::Dynamic => "<dynamic>",
                        }
                    })
            )
        ));
        out.push_str("edges:\n");
        if result.analysis.lineage.edges.is_empty() {
            out.push_str("  <none>\n");
        } else {
            for edge in &result.analysis.lineage.edges {
                out.push_str(&format!(
                    "  step {} -> step {} ({})\n",
                    edge.from_step, edge.to_step, edge.dataset
                ));
            }
        }
        for step in &result.analysis.steps {
            out.push_str(&format!("step {}:\n", step.step_index));
            out.push_str(&format!(
                "  outputs: {}\n",
                join_names(
                    step.lineage
                        .outputs
                        .iter()
                        .map(|output| output.normalized.as_str())
                )
            ));
            out.push_str(&format!(
                "  inputs: {}\n",
                join_names(
                    step.lineage
                        .inputs
                        .iter()
                        .map(|input| input.normalized.as_str())
                )
            ));
            out.push_str(&format!(
                "  row_independent: {}\n",
                step.row_dependence.is_row_independent()
            ));
            out.push_str(&format!(
                "  row_dependence_count: {}\n",
                step.row_dependence.items.len()
            ));
            out.push_str(&format!(
                "  condition_mutations: {}\n",
                step.condition_mutations.len()
            ));
            out.push_str(&format!(
                "  dynamic_macro_writes: {}\n",
                step.dynamic_macro_writes.len()
            ));
            out.push_str(&format!("  symbols: {}\n", step.symbols.len()));
        }
        if !result.report.diagnostics.is_empty() {
            out.push_str("diagnostics:\n");
            out.push_str(&crate::render::plain_render::render(std::slice::from_ref(
                &result.report,
            )));
        }
        out.push('\n');
    }
    out
}

fn join_names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names = names.collect::<Vec<_>>();
    if names.is_empty() {
        "<none>".to_string()
    } else {
        names.join(", ")
    }
}

#[derive(Serialize)]
struct AnalyzeJsonRoot {
    schema_version: u32,
    files: Vec<AnalyzeJsonFile>,
}

#[derive(Serialize)]
struct AnalyzeJsonFile {
    file: String,
    steps: Vec<AnalyzeJsonStep>,
    edges: Vec<AnalyzeJsonEdge>,
    proc_dynamic_macro_writes: Vec<AnalyzeJsonDynamicMacroWrite>,
    diagnostics: Vec<AnalyzeJsonDiagnostic>,
}

#[derive(Serialize)]
struct AnalyzeJsonStep {
    step_index: usize,
    inputs: Vec<String>,
    outputs: Vec<String>,
    is_row_independent: bool,
    row_dependence_count: usize,
    condition_mutations: Vec<AnalyzeJsonConditionMutation>,
    dynamic_macro_writes: Vec<AnalyzeJsonDynamicMacroWrite>,
    symbol_count: usize,
}

#[derive(Serialize)]
struct AnalyzeJsonEdge {
    from_step: usize,
    to_step: usize,
    dataset: String,
}

#[derive(Serialize)]
struct AnalyzeJsonConditionMutation {
    var: String,
    raw_var: String,
    condition_span: AnalyzeJsonSpan,
    write_span: AnalyzeJsonSpan,
}

#[derive(Serialize)]
struct AnalyzeJsonDynamicMacroWrite {
    routine: String,
    target: String,
    span: AnalyzeJsonSpan,
}

#[derive(Serialize)]
struct AnalyzeJsonSpan {
    file_id: u32,
    start: u32,
    end: u32,
    expansion: Option<u32>,
}

#[derive(Serialize)]
struct AnalyzeJsonDiagnostic {
    file: String,
    code: String,
    category: String,
    severity: String,
    origin: String,
    message: String,
    labels: Vec<AnalyzeJsonLabel>,
    notes: Vec<String>,
    help: Option<String>,
}

#[derive(Serialize)]
struct AnalyzeJsonLabel {
    style: String,
    file: String,
    range: AnalyzeJsonRange,
    line: u32,
    col_bytes: u32,
    message: String,
}

#[derive(Serialize)]
struct AnalyzeJsonRange {
    start: u32,
    end: u32,
}

fn render_analyze_json(results: &[AnalyzeFileResult]) -> String {
    let root = AnalyzeJsonRoot {
        schema_version: 1,
        files: results.iter().map(analyze_json_file).collect(),
    };
    let mut out = serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".to_string());
    out.push('\n');
    out
}

fn analyze_json_file(result: &AnalyzeFileResult) -> AnalyzeJsonFile {
    AnalyzeJsonFile {
        file: result.path.display().to_string(),
        steps: result
            .analysis
            .steps
            .iter()
            .map(|step| AnalyzeJsonStep {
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
                is_row_independent: step.row_dependence.is_row_independent(),
                row_dependence_count: step.row_dependence.items.len(),
                condition_mutations: step
                    .condition_mutations
                    .iter()
                    .map(|mutation| AnalyzeJsonConditionMutation {
                        var: mutation.var.clone(),
                        raw_var: mutation.raw_var.clone(),
                        condition_span: json_span(mutation.condition_span),
                        write_span: json_span(mutation.write_span),
                    })
                    .collect(),
                dynamic_macro_writes: step
                    .dynamic_macro_writes
                    .iter()
                    .map(analyze_json_dynamic_macro_write)
                    .collect(),
                symbol_count: step.symbols.len(),
            })
            .collect(),
        edges: result
            .analysis
            .lineage
            .edges
            .iter()
            .map(|edge| AnalyzeJsonEdge {
                from_step: edge.from_step,
                to_step: edge.to_step,
                dataset: edge.dataset.clone(),
            })
            .collect(),
        proc_dynamic_macro_writes: result
            .analysis
            .proc_dynamic_macro_writes
            .iter()
            .map(analyze_json_dynamic_macro_write)
            .collect(),
        diagnostics: result
            .report
            .diagnostics
            .iter()
            .map(|diagnostic| analyze_json_diagnostic(&result.report, diagnostic))
            .collect(),
    }
}

fn analyze_json_dynamic_macro_write(
    write: &sast_analysis::DynamicMacroWrite,
) -> AnalyzeJsonDynamicMacroWrite {
    AnalyzeJsonDynamicMacroWrite {
        routine: write.routine.clone(),
        target: match &write.target {
            sast_analysis::DynamicMacroTarget::Static(name) => name.clone(),
            sast_analysis::DynamicMacroTarget::Dynamic => "<dynamic>".to_string(),
        },
        span: json_span(write.span),
    }
}

fn json_span(span: TextSpan) -> AnalyzeJsonSpan {
    AnalyzeJsonSpan {
        file_id: span.file_id.0,
        start: span.range.start,
        end: span.range.end,
        expansion: span.expansion.map(|expansion| expansion.0),
    }
}

fn analyze_json_diagnostic(report: &FileReport, diagnostic: &Diagnostic) -> AnalyzeJsonDiagnostic {
    let primary_file = diagnostic
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Primary)
        .or(diagnostic.labels.first())
        .map_or_else(
            || report.root_file(),
            |label| report.file(label.span.file_id),
        );
    AnalyzeJsonDiagnostic {
        file: primary_file.name().to_string(),
        code: diagnostic.code.to_string(),
        category: analyze_category_name(diagnostic.category).to_string(),
        severity: analyze_severity_name(diagnostic.severity).to_string(),
        origin: analyze_origin_name(diagnostic.origin).to_string(),
        message: diagnostic.message.clone(),
        labels: diagnostic
            .labels
            .iter()
            .map(|label| {
                let label_file = report.file(label.span.file_id);
                let line_col = label_file.line_col(label.span.range.start);
                AnalyzeJsonLabel {
                    style: match label.style {
                        LabelStyle::Primary => "primary",
                        LabelStyle::Secondary => "secondary",
                    }
                    .to_string(),
                    file: label_file.name().to_string(),
                    range: AnalyzeJsonRange {
                        start: label.span.range.start,
                        end: label.span.range.end,
                    },
                    line: line_col.line,
                    col_bytes: line_col.col_bytes,
                    message: label.message.clone(),
                }
            })
            .collect(),
        notes: diagnostic.notes.clone(),
        help: diagnostic.help.clone(),
    }
}

fn analyze_severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Note => "note",
    }
}

fn analyze_category_name(category: DiagnosticCategory) -> &'static str {
    match category {
        DiagnosticCategory::Lex => "lex",
        DiagnosticCategory::Macro => "macro",
        DiagnosticCategory::Syntax => "syntax",
        DiagnosticCategory::Semantic => "semantic",
        DiagnosticCategory::Capability => "capability",
        DiagnosticCategory::Lint => "lint",
    }
}

fn analyze_origin_name(origin: DiagnosticOrigin) -> &'static str {
    match origin {
        DiagnosticOrigin::Raw => "raw",
        DiagnosticOrigin::Expanded => "expanded",
    }
}

fn parallel_map<T, R, F>(items: &[T], f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    if items.len() < 4 || std::thread::available_parallelism().map_or(1, usize::from) <= 1 {
        return items.iter().map(f).collect();
    }

    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(items.len());
    let chunk_size = items.len().div_ceil(workers);
    let mut results = Vec::with_capacity(items.len());
    results.resize_with(items.len(), || None);
    std::thread::scope(|scope| {
        let result_chunks = results.chunks_mut(chunk_size).collect::<Vec<_>>();
        for (input_chunk, output_chunk) in items.chunks(chunk_size).zip(result_chunks) {
            scope.spawn(|| {
                for (input, output) in input_chunk.iter().zip(output_chunk.iter_mut()) {
                    *output = Some(f(input));
                }
            });
        }
    });
    results
        .into_iter()
        .map(|result| result.expect("parallel_map fills every result slot"))
        .collect()
}

type ProcessedCheckFile = Result<(FileReport, String, Option<(PathBuf, String)>), String>;

fn run_check(args: &CheckArgs) -> i32 {
    if let Err(error) = validate_fix_flags(args.fix, args.unsafe_fixes, args.diff) {
        eprintln!("error: {error}");
        return 2;
    }
    let paths = match collect_input_files(&args.paths) {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let expand_options =
        expand_options(args.macro_args.strict_macros, args.macro_args.expand_depth);

    let process_check_file = |path: &PathBuf| -> ProcessedCheckFile {
        let original_file = read_source_file(path)?;
        let mut diff_output = String::new();
        let mut write_output = None;
        let file = if args.fix {
            let mode = if args.unsafe_fixes {
                FixMode::SafeAndUnsafe
            } else {
                FixMode::SafeOnly
            };
            let outcome =
                sast_lint::apply_fixes(original_file.text(), FileId(0), mode, 10, |source| {
                    let lexed = lex(FileId(0), source, LexerMode::Program);
                    parse_raw_program_with_lexed(
                        FileId(0),
                        source,
                        &lexed,
                        args.strict_macro_syntax,
                    )
                    .diagnostics
                });
            if outcome.output != original_file.text() {
                if args.diff {
                    diff_output.push_str(&crate::diff::unified_diff(
                        path,
                        original_file.text(),
                        &outcome.output,
                    ));
                } else {
                    write_output = Some((path.clone(), outcome.output.clone()));
                }
            }
            SourceFile::new(FileId(0), path.display().to_string(), outcome.output)
        } else {
            original_file
        };
        let report = if args.expand || args.macro_args.implies_expand() {
            let preloaded = preload_macro_environment(path, file.arc_text(), &args.macro_args)?;
            let expanded = sast_macro::expand_with_resolver(
                FileId(0),
                file.text(),
                &preloaded.table,
                &expand_options,
                Some(&preloaded.resolver),
            );
            let parsed = parse_program(FileId(0), expanded.expanded_text.clone());
            let mut diagnostics = preloaded.diagnostics;
            diagnostics.extend(expanded.diagnostics.clone());
            diagnostics.extend(
                parsed
                    .diagnostics
                    .iter()
                    .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic)),
            );
            FileReport {
                sources: preloaded.resolver.into_sources(),
                root_file_id: FileId(0),
                diagnostics,
            }
        } else {
            let lexed = lex(FileId(0), file.text(), LexerMode::Program);
            let parsed = parse_raw_program_with_lexed(
                FileId(0),
                file.text(),
                &lexed,
                args.strict_macro_syntax,
            );
            FileReport::single_file(file, parsed.diagnostics)
        };
        Ok((report, diff_output, write_output))
    };
    let processed = if args.expand || args.macro_args.implies_expand() {
        paths.iter().map(&process_check_file).collect()
    } else {
        parallel_map(&paths, process_check_file)
    };

    let mut reports = Vec::new();
    let mut fix_diff_output = String::new();
    for result in processed {
        match result {
            Ok((report, diff_output, write_output)) => {
                if let Some((path, output)) = write_output
                    && let Err(error) = fs::write(&path, output)
                {
                    eprintln!("error: failed to write {}: {error}", path.display());
                    return 2;
                }
                fix_diff_output.push_str(&diff_output);
                reports.push(report);
            }
            Err(error) => {
                eprintln!("error: {error}");
                return 2;
            }
        }
    }
    print!("{fix_diff_output}");

    let min_severity = args.min_severity.severity();
    for report in &mut reports {
        report
            .diagnostics
            .retain(|diagnostic| diagnostic.severity.meets(min_severity));
    }
    let should_fail = match args.fail_on.fail_on() {
        FailOn::Never => false,
        FailOn::Level(minimum) => reports.iter().any(|report| {
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity.meets(minimum))
        }),
    };

    let use_color = color_enabled(args.color);
    let output = render_diagnostics(&reports, args.format, use_color, args.context);
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(output.as_bytes());
    if should_fail { 1 } else { 0 }
}

fn load_config_for_paths(
    explicit: Option<&Path>,
    input_paths: &[PathBuf],
    preset_override: Option<PresetArg>,
    registry: &RuleRegistry,
) -> Result<(LintConfig, Option<PathBuf>), String> {
    let config_path = crate::config_loader::discover_config(explicit, input_paths)?;
    let config = match &config_path {
        Some(path) => match preset_override {
            Some(preset) => crate::config_loader::load_lint_config_with_preset(
                path,
                registry,
                Some(preset.preset()),
            )?,
            None => crate::config_loader::load_lint_config(path, registry)?,
        },
        None => {
            let preset = preset_override.map_or(Preset::Default, PresetArg::preset);
            LintConfig {
                preset,
                style: sast_lint::presets::profile(preset).style,
                ..LintConfig::default()
            }
        }
    };
    Ok((config, config_path))
}

fn filtered_input_files(
    input_paths: &[PathBuf],
    config_path: Option<&Path>,
    config: &LintConfig,
) -> Result<Vec<PathBuf>, String> {
    let paths = collect_input_files(input_paths)?;
    let filter_base = config_path
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(paths
        .into_iter()
        .filter(|path| path_is_included(path, &filter_base, config))
        .collect())
}

fn validate_fix_flags(fix: bool, unsafe_fixes: bool, diff: bool) -> Result<(), String> {
    if unsafe_fixes && !fix {
        return Err("--unsafe-fixes requires --fix".to_string());
    }
    if diff && !fix {
        return Err("--diff requires --fix".to_string());
    }
    Ok(())
}

fn run_lsp(args: &LspArgs) -> i32 {
    let _stdio = args.stdio;
    let config_loader: sast_lsp::ConfigLoader = std::sync::Arc::new(|explicit, path| {
        let registry = RuleRegistry::with_builtin();
        let discovered = crate::config_loader::discover_config(explicit, &[path.to_path_buf()])?;
        match discovered {
            Some(config_path) => crate::config_loader::load_lint_config(&config_path, &registry),
            None => Ok(sast_lint::LintConfig::default()),
        }
    });
    let options = sast_lsp::LspOptions {
        explicit_config: args.config.clone(),
        config_loader: Some(config_loader),
    };
    match sast_lsp::run_stdio_server(options) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: {error}");
            2
        }
    }
}

fn run_lint(args: &LintArgs) -> i32 {
    if let Err(error) = validate_fix_flags(args.fix, args.unsafe_fixes, args.diff) {
        eprintln!("error: {error}");
        return 2;
    }
    let registry = RuleRegistry::with_builtin();
    if let Some(prefix) = &args.list_rules {
        print_rule_list(&registry, prefix.as_deref());
        return 0;
    }
    if let Some(id) = &args.explain {
        return print_rule_explanation(&registry, id);
    }
    if args.paths.is_empty() {
        eprintln!(
            "error: lint requires at least one path unless --list-rules or --explain is used"
        );
        return 2;
    }
    if let Err(error) =
        crate::config_loader::validate_selectors(&args.select, &registry, "--select").and_then(
            |_| crate::config_loader::validate_selectors(&args.ignore, &registry, "--ignore"),
        )
    {
        eprintln!("error: {error}");
        return 2;
    }

    let (mut config, config_path) =
        match load_config_for_paths(args.config.as_deref(), &args.paths, args.preset, &registry) {
            Ok(config) => config,
            Err(error) => {
                eprintln!("error: {error}");
                return 2;
            }
        };
    config.select.extend(args.select.iter().cloned());
    config.ignore.extend(args.ignore.iter().cloned());
    if let Some(min_severity) = args.min_severity {
        config.min_severity = min_severity.severity();
    }
    if let Some(fail_on) = args.fail_on {
        config.fail_on = fail_on.fail_on();
    }
    if args.strict_macro_syntax {
        config.strict_macro_syntax = true;
    }

    let paths = match filtered_input_files(&args.paths, config_path.as_deref(), &config) {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };

    let expand_options =
        expand_options(args.macro_args.strict_macros, args.macro_args.expand_depth);
    let target_files = match prepare_lint_target_sources(&paths, args, &config, &registry) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let target_keys = target_files
        .iter()
        .map(|(path, _)| canonical_key(path))
        .collect::<HashSet<_>>();
    let context_paths = match collect_lint_context_paths(&args.macro_args, &target_keys) {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let (shared_sources, file_paths, workspace_index, targets) =
        match prepare_lint_workspace(target_files, context_paths, config.strict_macro_syntax) {
            Ok(workspace) => workspace,
            Err(error) => {
                eprintln!("error: {error}");
                return 2;
            }
        };

    let expand = args.expand || args.macro_args.implies_expand();
    let mut reports = Vec::new();
    let mut should_fail = false;
    if !expand {
        let phase1_results = parallel_map(&targets, |target| {
            lint_prepared_target(target, &workspace_index, &config, &registry)
        });
        for (target, phase1) in targets.iter().zip(phase1_results) {
            should_fail |= phase1.should_fail;
            reports.push(FileReport {
                sources: shared_sources.clone(),
                root_file_id: target.file_id,
                diagnostics: phase1.diagnostics,
            });
        }
    } else {
        let target_refs = targets
            .iter()
            .map(|target| (target.file_id, target.source.as_str()))
            .collect::<Vec<_>>();
        let workspace_expand = match build_workspace_expand_env(
            shared_sources,
            file_paths,
            &target_refs,
            &workspace_index,
            &args.macro_args,
        ) {
            Ok(env) => env,
            Err(error) => {
                eprintln!("error: {error}");
                return 2;
            }
        };

        let phase1_results = parallel_map(&targets, |target| {
            let phase1 = lint_prepared_target(target, &workspace_index, &config, &registry);
            let needs_expansion =
                target_needs_expansion(&target.source, &target.parsed.cst, &target.lexed.tokens);
            (phase1, needs_expansion)
        });
        let mut phase1_seen = HashSet::new();
        for (phase1, needs_expansion) in &phase1_results {
            for diagnostic in &phase1.diagnostics {
                if (!*needs_expansion || sast_lint::RAW_SOURCE_RULES.contains(&diagnostic.code))
                    && let Some(key) = diagnostic_key(diagnostic)
                {
                    phase1_seen.insert(key);
                }
            }
        }

        let mut emitted_preload_diagnostics = false;
        for (target, (phase1, needs_expansion)) in targets.iter().zip(phase1_results) {
            if !needs_expansion {
                should_fail |= phase1.should_fail;
                reports.push(FileReport {
                    sources: workspace_expand.resolver.snapshot_sources(),
                    root_file_id: target.file_id,
                    diagnostics: phase1.diagnostics,
                });
                continue;
            }

            let expanded = sast_macro::expand_with_resolver(
                target.file_id,
                &target.source,
                &workspace_expand.table,
                &expand_options,
                Some(&workspace_expand.resolver),
            );
            let expanded_lexed = lex(target.file_id, &expanded.expanded_text, LexerMode::Program);
            let parsed = parse_program_with_lexed(
                target.file_id,
                &expanded.expanded_text,
                &expanded_lexed,
                ParseOptions::default(),
            );
            let ast = lower_program(&parsed.cst);
            let analysis = analyze_program(&ast, &AnalysisOptions::default());
            let result = sast_lint::lint(
                LintInput {
                    file_id: target.file_id,
                    source: &expanded.expanded_text,
                    cst: &parsed.cst,
                    ast: &ast,
                    parse_diagnostics: &parsed.diagnostics,
                    analysis: &analysis.diagnostics,
                    workspace: None,
                    lexed: Some(&expanded_lexed),
                },
                &config,
                &registry,
            );

            let mut diagnostics = Vec::new();
            let mut report_keys = HashSet::new();
            for diagnostic in &result.diagnostics {
                if diagnostic.code == "FMT507" {
                    continue;
                }
                let remapped = expanded.source_map.remap_diagnostic(diagnostic);
                if let Some(key) = diagnostic_key(&remapped) {
                    if phase1_seen.contains(&key) || report_keys.contains(&key) {
                        continue;
                    }
                    report_keys.insert(key);
                }
                diagnostics.push(remapped);
            }
            for diagnostic in expanded
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity.meets(config.min_severity))
            {
                if let Some(key) = diagnostic_key(diagnostic) {
                    if report_keys.contains(&key) {
                        continue;
                    }
                    report_keys.insert(key);
                }
                diagnostics.push(diagnostic.clone());
            }
            if !emitted_preload_diagnostics && !workspace_expand.preload_diagnostics.is_empty() {
                for diagnostic in workspace_expand
                    .preload_diagnostics
                    .iter()
                    .filter(|diagnostic| diagnostic.severity.meets(config.min_severity))
                {
                    if let Some(key) = diagnostic_key(diagnostic) {
                        if report_keys.contains(&key) {
                            continue;
                        }
                        report_keys.insert(key);
                    }
                    diagnostics.push(diagnostic.clone());
                }
                emitted_preload_diagnostics = true;
            }
            for diagnostic in phase1
                .diagnostics
                .iter()
                .filter(|diagnostic| sast_lint::RAW_SOURCE_RULES.contains(&diagnostic.code))
            {
                if let Some(key) = diagnostic_key(diagnostic) {
                    if report_keys.contains(&key) {
                        continue;
                    }
                    report_keys.insert(key);
                }
                diagnostics.push(diagnostic.clone());
            }

            should_fail |= diagnostics_meet_fail_on(&diagnostics, &config);
            reports.push(FileReport {
                sources: workspace_expand.resolver.snapshot_sources(),
                root_file_id: target.file_id,
                diagnostics,
            });
        }

        if !emitted_preload_diagnostics && !workspace_expand.preload_diagnostics.is_empty() {
            let preload_diagnostics = workspace_expand
                .preload_diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity.meets(config.min_severity))
                .cloned()
                .collect::<Vec<_>>();
            if !preload_diagnostics.is_empty() {
                should_fail |= diagnostics_meet_fail_on(&preload_diagnostics, &config);
                if let Some(report) = reports.first_mut() {
                    report.diagnostics.extend(preload_diagnostics);
                }
            }
        }
    }

    let output = render_diagnostics(
        &reports,
        args.format,
        color_enabled(args.color),
        args.context,
    );
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(output.as_bytes());
    if should_fail { 1 } else { 0 }
}

struct PreparedLintTarget {
    source: String,
    file_id: FileId,
    lexed: LexResult,
    parsed: ParseResult<ProgramCst>,
    ast: sast_syntax::ast::Program,
    analysis: ProgramAnalysis,
}

fn prepare_lint_target_sources(
    paths: &[PathBuf],
    args: &LintArgs,
    config: &LintConfig,
    registry: &RuleRegistry,
) -> Result<Vec<(PathBuf, String)>, String> {
    let mut files = Vec::new();
    for path in paths {
        let original_file = read_source_file(path)?;
        let mut working_source = original_file.text().to_string();
        if args.fix {
            let mode = if args.unsafe_fixes {
                FixMode::SafeAndUnsafe
            } else {
                FixMode::SafeOnly
            };
            let mut fix_config = config.clone();
            // Fixing should consider every enabled rule, including info-level FMT rules
            // that may be hidden by the user's display severity.
            fix_config.min_severity = Severity::Info;
            let lint_for_fixes = |source: &str| {
                let lexed = lex(FileId(0), source, LexerMode::Program);
                let parsed = parse_raw_program_with_lexed(
                    FileId(0),
                    source,
                    &lexed,
                    fix_config.strict_macro_syntax,
                );
                let ast = lower_program(&parsed.cst);
                let analysis = analyze_program(&ast, &AnalysisOptions::default());
                sast_lint::lint(
                    LintInput {
                        file_id: FileId(0),
                        source,
                        cst: &parsed.cst,
                        ast: &ast,
                        parse_diagnostics: &parsed.diagnostics,
                        analysis: &analysis.diagnostics,
                        workspace: None,
                        lexed: Some(&lexed),
                    },
                    &fix_config,
                    registry,
                )
                .diagnostics
            };
            // Even in --expand mode the fixer starts from the raw file text. Raw-origin
            // fixes are therefore the only ones that can be written back, and expanded
            // macro text is never persisted to the source file.
            let outcome =
                sast_lint::apply_fixes(original_file.text(), FileId(0), mode, 10, lint_for_fixes);
            if outcome.output != original_file.text() {
                if args.diff {
                    print!(
                        "{}",
                        crate::diff::unified_diff(path, original_file.text(), &outcome.output)
                    );
                } else {
                    fs::write(path, &outcome.output)
                        .map_err(|error| format!("failed to write {}: {error}", path.display()))?;
                }
            }
            working_source = outcome.output;
        }
        files.push((path.clone(), working_source));
    }
    Ok(files)
}

fn collect_lint_context_paths(
    macro_args: &MacroExpandArgs,
    target_keys: &HashSet<String>,
) -> Result<Vec<PathBuf>, String> {
    let mut seen = target_keys.clone();
    let mut paths = Vec::new();
    let mut push_path = |path: PathBuf| {
        if seen.insert(canonical_key(&path)) {
            paths.push(path);
        }
    };
    if let Some(table_path) = &macro_args.macro_table {
        for path in macro_table_include_paths(table_path)? {
            push_path(path);
        }
    }
    for path in &macro_args.includes {
        push_path(path.clone());
    }
    Ok(paths)
}

type PreparedLintWorkspace = (
    SourceDb,
    HashMap<FileId, PathBuf>,
    WorkspaceMacroIndex,
    Vec<PreparedLintTarget>,
);

fn prepare_lint_workspace(
    target_files: Vec<(PathBuf, String)>,
    context_paths: Vec<PathBuf>,
    strict_macro_syntax: bool,
) -> Result<PreparedLintWorkspace, String> {
    struct WorkspaceJob {
        role: FileRole,
        file_id: FileId,
        source: String,
    }

    struct WorkspaceParsedJob {
        role: FileRole,
        file_id: FileId,
        lexed: LexResult,
        parsed: ParseResult<ProgramCst>,
        ast: Option<sast_syntax::ast::Program>,
        analysis: Option<ProgramAnalysis>,
    }

    let context_results = parallel_map(&context_paths, |path| {
        read_sas_file(path).map(|source| (path.clone(), source))
    });

    let mut shared_sources = SourceDb::new();
    let mut file_paths = HashMap::new();
    let mut jobs = Vec::new();
    for result in context_results {
        let (path, source) = result?;
        let file_id = shared_sources.add_file(path.display().to_string(), source.clone());
        file_paths.insert(file_id, path);
        jobs.push(WorkspaceJob {
            role: FileRole::Context,
            file_id,
            source,
        });
    }
    for (path, source) in target_files {
        let file_id = shared_sources.add_file(path.display().to_string(), source.clone());
        file_paths.insert(file_id, path);
        jobs.push(WorkspaceJob {
            role: FileRole::Target,
            file_id,
            source,
        });
    }

    let analysis_options = AnalysisOptions::default();
    let parsed_jobs = parallel_map(&jobs, |job| {
        let lexed = lex(job.file_id, &job.source, LexerMode::Program);
        let parsed =
            parse_raw_program_with_lexed(job.file_id, &job.source, &lexed, strict_macro_syntax);
        let (ast, analysis) = if job.role == FileRole::Target {
            let ast = lower_program(&parsed.cst);
            let analysis = analyze_program(&ast, &analysis_options);
            (Some(ast), Some(analysis))
        } else {
            (None, None)
        };
        WorkspaceParsedJob {
            role: job.role,
            file_id: job.file_id,
            lexed,
            parsed,
            ast,
            analysis,
        }
    });

    let mut workspace_index = WorkspaceMacroIndex::new();
    for (job, parsed_job) in jobs.iter().zip(&parsed_jobs) {
        workspace_index.index_file_with_tokens(
            parsed_job.file_id,
            parsed_job.role,
            &job.source,
            &parsed_job.parsed.cst,
            &parsed_job.lexed,
        );
    }
    let targets = jobs
        .into_iter()
        .zip(parsed_jobs)
        .filter(|(_, parsed_job)| parsed_job.role == FileRole::Target)
        .map(|(job, parsed_job)| PreparedLintTarget {
            source: job.source,
            file_id: parsed_job.file_id,
            lexed: parsed_job.lexed,
            parsed: parsed_job.parsed,
            ast: parsed_job.ast.expect("target jobs are lowered"),
            analysis: parsed_job.analysis.expect("target jobs are analyzed"),
        })
        .collect();
    Ok((shared_sources, file_paths, workspace_index, targets))
}

type DiagnosticKey = (&'static str, FileId, u32, u32);

fn diagnostic_key(diagnostic: &Diagnostic) -> Option<DiagnosticKey> {
    diagnostic.labels.first().map(|label| {
        (
            diagnostic.code,
            label.span.file_id,
            label.span.range.start,
            label.span.range.end,
        )
    })
}

fn lint_prepared_target(
    target: &PreparedLintTarget,
    workspace_index: &WorkspaceMacroIndex,
    config: &LintConfig,
    registry: &RuleRegistry,
) -> sast_lint::LintResult {
    sast_lint::lint(
        LintInput {
            file_id: target.file_id,
            source: &target.source,
            cst: &target.parsed.cst,
            ast: &target.ast,
            parse_diagnostics: &target.parsed.diagnostics,
            analysis: &target.analysis.diagnostics,
            workspace: Some(workspace_index),
            lexed: Some(&target.lexed),
        },
        config,
        registry,
    )
}

fn target_needs_expansion(source: &str, cst: &ProgramCst, tokens: &[Token]) -> bool {
    let macro_def_ranges = cst
        .items
        .iter()
        .filter_map(|item| {
            let ProgramItemCst::MacroDef(def) = item else {
                return None;
            };
            let end = def
                .tokens
                .last()
                .map_or(def.macro_kw.range.end, |token| token.range.end);
            Some((def.macro_kw.range.start, end))
        })
        .collect::<Vec<_>>();
    tokens.iter().any(|token| {
        if matches!(token.kind, TokenKind::Eof | TokenKind::DatalinesPayload)
            || macro_def_ranges
                .iter()
                .any(|(start, end)| token.range.start >= *start && token.range.start < *end)
        {
            return false;
        }
        match token.kind {
            TokenKind::MacroAmp | TokenKind::MacroIdent => true,
            TokenKind::String | TokenKind::UnclosedString => {
                let text = token.text(source);
                text.starts_with('"') && text.contains('&')
            }
            _ => false,
        }
    })
}

fn print_rule_list(registry: &RuleRegistry, prefix: Option<&str>) {
    let metas = registry.all_metas();
    println!(
        "{:<6} {:<8} {:<15} {:<6} SUMMARY",
        "ID", "SEVERITY", "FIX", "OPT_IN"
    );
    for meta in metas {
        if prefix.is_some_and(|prefix| !meta.prefix.eq_ignore_ascii_case(prefix)) {
            continue;
        }
        println!(
            "{:<6} {:<16} {:<18} {:<6} {}",
            meta.id,
            severity_name(meta.default_severity),
            fix_kind_name(meta.fix_kind),
            meta.opt_in,
            meta.summary
        );
    }
}

fn print_rule_explanation(registry: &RuleRegistry, id: &str) -> i32 {
    let upper = id.to_ascii_uppercase();
    let Some(rule) = registry.get(&upper) else {
        eprintln!("error: unknown rule ID: {id}");
        return 2;
    };
    let meta = rule.meta();
    println!("id: {}", meta.id);
    println!("prefix: {}", meta.prefix);
    println!("default_severity: {}", severity_name(meta.default_severity));
    println!("opt_in: {}", meta.opt_in);
    println!("fix_kind: {}", fix_kind_name(meta.fix_kind));
    println!("summary: {}", meta.summary);
    println!("explanation: {}", meta.explanation);
    0
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note => "note",
        Severity::Info => "info",
    }
}

fn fix_kind_name(fix_kind: sast_lint::FixKind) -> &'static str {
    match fix_kind {
        sast_lint::FixKind::None => "none",
        sast_lint::FixKind::Safe => "safe",
        sast_lint::FixKind::SafeConditional => "safe-conditional",
        sast_lint::FixKind::FormatterShared => "formatter-shared",
    }
}

fn path_is_included(path: &Path, base: &Path, config: &LintConfig) -> bool {
    let candidates = path_glob_candidates(path, base);
    let included = config.include.is_empty()
        || config.include.iter().any(|pattern| {
            candidates
                .iter()
                .any(|candidate| crate::config_loader::glob_match(pattern, candidate))
        });
    if !included {
        return false;
    }
    !config.exclude.iter().any(|pattern| {
        candidates
            .iter()
            .any(|candidate| crate::config_loader::glob_match(pattern, candidate))
    })
}

fn path_glob_candidates(path: &Path, base: &Path) -> Vec<String> {
    let mut candidates = vec![path.to_string_lossy().replace('\\', "/")];
    let absolute = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let base = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    candidates.push(absolute.to_string_lossy().replace('\\', "/"));
    if let Ok(relative) = absolute.strip_prefix(&base) {
        candidates.push(relative.to_string_lossy().replace('\\', "/"));
    }
    candidates.sort();
    candidates.dedup();
    candidates
}

fn diagnostics_meet_fail_on(diagnostics: &[Diagnostic], config: &LintConfig) -> bool {
    match config.fail_on {
        FailOn::Never => false,
        FailOn::Level(minimum) => diagnostics.iter().any(|diagnostic| {
            diagnostic.severity.meets(config.min_severity) && diagnostic.severity.meets(minimum)
        }),
    }
}

fn run_expand(args: &ExpandArgs) -> i32 {
    let file = match read_source_file(&args.file) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let preloaded = match preload_macro_environment(&args.file, file.arc_text(), &args.macro_args) {
        Ok(preloaded) => preloaded,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let result = sast_macro::expand_with_resolver(
        FileId(0),
        file.text(),
        &preloaded.table,
        &expand_options(args.macro_args.strict_macros, args.macro_args.expand_depth),
        Some(&preloaded.resolver),
    );

    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(result.expanded_text.as_bytes());
    drop(stdout);

    let mut diagnostics = preloaded.diagnostics;
    diagnostics.extend(result.diagnostics.clone());
    let has_errors = diagnostics.iter().any(Diagnostic::is_error);
    if !diagnostics.is_empty() {
        let report = FileReport {
            sources: preloaded.resolver.into_sources(),
            root_file_id: FileId(0),
            diagnostics,
        };
        eprint!(
            "{}",
            crate::render::plain_render::render(std::slice::from_ref(&report))
        );
    }
    if args.show_source_map {
        eprint_source_map(&result.source_map);
    }
    if let Some(path) = &args.emit_macro_table
        && let Err(error) = write_macro_table_export(path, &result.macro_table)
    {
        eprintln!("error: {error}");
        return 2;
    }
    if has_errors { 1 } else { 0 }
}

fn parse_raw_program(
    file_id: FileId,
    source: impl Into<std::sync::Arc<str>>,
    strict_macro_syntax: bool,
) -> ParseResult<ProgramCst> {
    parse_program_with_options(
        file_id,
        source,
        ParseOptions {
            strict_macro_syntax,
        },
    )
}

fn parse_raw_program_with_lexed(
    file_id: FileId,
    source: &str,
    lexed: &LexResult,
    strict_macro_syntax: bool,
) -> ParseResult<ProgramCst> {
    parse_program_with_lexed(
        file_id,
        source,
        lexed,
        ParseOptions {
            strict_macro_syntax,
        },
    )
}

pub(crate) fn expand_options(strict_macros: bool, expand_depth: Option<usize>) -> ExpandOptions {
    let mut options = if strict_macros {
        ExpandOptions::strict()
    } else {
        ExpandOptions::default()
    };
    options.max_expand_depth = expand_depth;
    options
}

fn eprint_source_map(source_map: &sast_source::SourceMap) {
    eprintln!("SourceMap expansion records:");
    for record in source_map.records() {
        eprintln!(
            "  ExpansionId({}): kind={:?} macro_name={} call_site={} def_site={} parent={}",
            record.id.0,
            record.kind,
            record.macro_name.as_deref().unwrap_or("<none>"),
            format_span(record.call_site),
            record
                .def_site
                .map_or_else(|| "<none>".to_string(), format_span),
            record
                .parent
                .map_or_else(|| "<none>".to_string(), format_expansion_id),
        );
    }
    eprintln!("SourceMap segments:");
    for segment in source_map.segments() {
        eprintln!(
            "  expanded {}..{} -> origin {} linear={}",
            segment.expanded_range.start,
            segment.expanded_range.end,
            format_span(segment.origin_span),
            segment.linear,
        );
    }
}

fn format_expansion_id(id: ExpansionId) -> String {
    format!("ExpansionId({})", id.0)
}

fn format_span(span: TextSpan) -> String {
    let expansion = span
        .expansion
        .map_or_else(|| "none".to_string(), |id| id.0.to_string());
    format!(
        "{}..{} (expansion={expansion})",
        span.range.start, span.range.end
    )
}

fn run_parse(args: &ParseArgs) -> i32 {
    let file = match read_source_file(&args.file) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let should_expand = args.expand || args.macro_args.implies_expand();

    if !should_expand {
        if args.format == ParseFormat::Debug {
            let (tree, diagnostics, has_errors) = if args.expr {
                let parsed = parse_expression(FileId(0), file.arc_text());
                let has_errors = parsed.has_errors();
                match args.emit {
                    EmitKind::Cst => (debug_dump(&parsed.cst), parsed.diagnostics, has_errors),
                    EmitKind::Ast => {
                        let diagnostics = parsed.diagnostics.clone();
                        let ast = lower_expression(&parsed.cst);
                        (debug_dump(&ast), diagnostics, has_errors)
                    }
                }
            } else {
                let parsed =
                    parse_raw_program(FileId(0), file.arc_text(), args.strict_macro_syntax);
                let has_errors = parsed.has_errors();
                match args.emit {
                    EmitKind::Cst => (debug_dump(&parsed.cst), parsed.diagnostics, has_errors),
                    EmitKind::Ast => {
                        let diagnostics = parsed.diagnostics.clone();
                        let ast = lower_program(&parsed.cst);
                        (debug_dump(&ast), diagnostics, has_errors)
                    }
                }
            };
            print!("{tree}");
            if !diagnostics.is_empty() {
                let report = FileReport::single_file(file, diagnostics);
                eprint!(
                    "{}",
                    crate::render::plain_render::render(std::slice::from_ref(&report))
                );
            }
            return if has_errors { 1 } else { 0 };
        }

        let mut sources = SourceDb::new();
        sources.add_file(args.file.display().to_string(), file.arc_text());
        let (output, has_errors) = if args.expr {
            let parsed = parse_expression(FileId(0), file.arc_text());
            let diagnostics = parsed.diagnostics.clone();
            let has_errors = parsed.has_errors();
            match args.emit {
                EmitKind::Cst => (
                    render_cst_json(&args.file, &sources, &parsed.cst, None, None, &diagnostics),
                    has_errors,
                ),
                EmitKind::Ast => {
                    let ast = lower_expression(&parsed.cst);
                    (
                        render_expr_ast_json(
                            &args.file,
                            &sources,
                            file.text(),
                            &ast,
                            None,
                            None,
                            &diagnostics,
                            args.detail,
                        ),
                        has_errors,
                    )
                }
            }
        } else {
            let parsed = parse_raw_program(FileId(0), file.arc_text(), args.strict_macro_syntax);
            let diagnostics = parsed.diagnostics.clone();
            let has_errors = parsed.has_errors();
            match args.emit {
                EmitKind::Cst => (
                    render_cst_json(&args.file, &sources, &parsed.cst, None, None, &diagnostics),
                    has_errors,
                ),
                EmitKind::Ast => {
                    let ast = lower_program(&parsed.cst);
                    (
                        render_program_ast_json(
                            &args.file,
                            &sources,
                            &parsed.cst,
                            &ast,
                            None,
                            None,
                            &diagnostics,
                            args.detail,
                        ),
                        has_errors,
                    )
                }
            }
        };
        print!("{output}");
        return if has_errors { 1 } else { 0 };
    }

    let preloaded = match preload_macro_environment(&args.file, file.arc_text(), &args.macro_args) {
        Ok(preloaded) => preloaded,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let expanded = sast_macro::expand_with_resolver(
        FileId(0),
        file.text(),
        &preloaded.table,
        &expand_options(args.macro_args.strict_macros, args.macro_args.expand_depth),
        Some(&preloaded.resolver),
    );
    let sources = preloaded.resolver.into_sources();
    let expanded_text = expanded.expanded_text.clone();

    if args.expr {
        let parsed = parse_expression(FileId(0), expanded.expanded_text.clone());
        let mut diagnostics = preloaded.diagnostics;
        diagnostics.extend(expanded.diagnostics.clone());
        diagnostics.extend(
            parsed
                .diagnostics
                .iter()
                .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic)),
        );
        let has_errors = diagnostics.iter().any(Diagnostic::is_error);
        if args.format == ParseFormat::Debug {
            match args.emit {
                EmitKind::Cst => print!("{}", debug_dump(&parsed.cst)),
                EmitKind::Ast => print!("{}", debug_dump(&lower_expression(&parsed.cst))),
            }
            if !diagnostics.is_empty() {
                let report = FileReport {
                    sources,
                    root_file_id: FileId(0),
                    diagnostics,
                };
                eprint!(
                    "{}",
                    crate::render::plain_render::render(std::slice::from_ref(&report))
                );
            }
        } else {
            let output = match args.emit {
                EmitKind::Cst => render_cst_json(
                    &args.file,
                    &sources,
                    &parsed.cst,
                    Some(&expanded_text),
                    Some(&expanded.source_map),
                    &diagnostics,
                ),
                EmitKind::Ast => {
                    let ast = lower_expression(&parsed.cst);
                    render_expr_ast_json(
                        &args.file,
                        &sources,
                        &expanded_text,
                        &ast,
                        Some(&expanded_text),
                        Some(&expanded.source_map),
                        &diagnostics,
                        args.detail,
                    )
                }
            };
            print!("{output}");
        }
        return if has_errors { 1 } else { 0 };
    }

    let parsed = parse_program(FileId(0), expanded.expanded_text.clone());
    let mut diagnostics = preloaded.diagnostics;
    diagnostics.extend(expanded.diagnostics.clone());
    diagnostics.extend(
        parsed
            .diagnostics
            .iter()
            .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic)),
    );
    let has_errors = diagnostics.iter().any(Diagnostic::is_error);
    if args.format == ParseFormat::Debug {
        match args.emit {
            EmitKind::Cst => print!("{}", debug_dump(&parsed.cst)),
            EmitKind::Ast => print!("{}", debug_dump(&lower_program(&parsed.cst))),
        }
        if !diagnostics.is_empty() {
            let report = FileReport {
                sources,
                root_file_id: FileId(0),
                diagnostics,
            };
            eprint!(
                "{}",
                crate::render::plain_render::render(std::slice::from_ref(&report))
            );
        }
    } else {
        let output = match args.emit {
            EmitKind::Cst => render_cst_json(
                &args.file,
                &sources,
                &parsed.cst,
                Some(&expanded_text),
                Some(&expanded.source_map),
                &diagnostics,
            ),
            EmitKind::Ast => {
                let ast = lower_program(&parsed.cst);
                render_program_ast_json(
                    &args.file,
                    &sources,
                    &parsed.cst,
                    &ast,
                    Some(&expanded_text),
                    Some(&expanded.source_map),
                    &diagnostics,
                    args.detail,
                )
            }
        };
        print!("{output}");
    }
    if has_errors { 1 } else { 0 }
}

fn color_enabled(mode: ColorMode) -> bool {
    match mode {
        ColorMode::Always => true,
        ColorMode::Never => false,
        ColorMode::Auto => std::io::IsTerminal::is_terminal(&io::stdout()),
    }
}

pub(crate) fn read_sas_file(path: &Path) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
}

fn read_source_file(path: &Path) -> Result<SourceFile, String> {
    let text = read_sas_file(path)?;
    Ok(SourceFile::new(FileId(0), path.display().to_string(), text))
}

fn collect_input_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for path in paths {
        let metadata = fs::metadata(path)
            .map_err(|error| format!("failed to access {}: {error}", path.display()))?;
        if metadata.is_file() {
            files.push(path.clone());
        } else if metadata.is_dir() {
            collect_directory(path, &mut files)?;
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn collect_directory(path: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(path)
        .map_err(|error| format!("failed to read directory {}: {error}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "failed to read directory entry in {}: {error}",
                path.display()
            )
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_directory(&path, files)?;
        } else if path.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("sas"))
        {
            files.push(path);
        }
    }
    Ok(())
}
