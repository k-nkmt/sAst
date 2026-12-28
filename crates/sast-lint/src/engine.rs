use std::cell::OnceCell;
use std::sync::Arc;

use crate::formatter::pass::Guards;
use crate::{LintConfig, RuleMeta, RuleRegistry, SuppressionMap, WorkspaceMacroIndex};
use sast_source::{
    Diagnostic, DiagnosticCategory, FileId, Fix, Label, LineIndex, TextRange, TextSpan,
};
use sast_syntax::ast::Program;
use sast_syntax::{LexResult, LexerMode, ProgramCst, Token, TokenKind, TriviaKind, lex};

pub struct LintInput<'a> {
    pub file_id: FileId,
    pub source: &'a str,
    pub cst: &'a ProgramCst,
    pub ast: &'a Program,
    pub parse_diagnostics: &'a [Diagnostic],
    pub analysis: &'a [Diagnostic],
    pub workspace: Option<&'a WorkspaceMacroIndex>,
    pub lexed: Option<&'a LexResult>,
}
pub struct LintResult {
    pub diagnostics: Vec<Diagnostic>,
    pub all_before_min_severity: usize,
    pub should_fail: bool,
}
#[derive(Clone, Debug, Default)]
pub struct ExcludedRanges {
    pub datalines: Vec<TextRange>,
    pub strings: Vec<TextRange>,
    pub comments: Vec<TextRange>,
}

impl ExcludedRanges {
    pub fn contains_offset(&self, offset: u32) -> bool {
        [&self.datalines, &self.strings, &self.comments]
            .into_iter()
            .flatten()
            .any(|range| range.start <= offset && offset < range.end)
    }
}

pub fn collect_excluded_ranges_with_tokens(tokens: &[Token]) -> ExcludedRanges {
    let mut out = ExcludedRanges::default();
    for token in tokens {
        if matches!(token.kind, TokenKind::String | TokenKind::UnclosedString) {
            out.strings.push(token.range);
        }
        if token.kind == TokenKind::DatalinesPayload {
            out.datalines.push(token.range);
        }
        for trivia in token.leading_trivia.iter().chain(&token.trailing_trivia) {
            if matches!(
                trivia.kind,
                TriviaKind::BlockComment | TriviaKind::LineStmtComment | TriviaKind::MacroComment
            ) {
                out.comments.push(trivia.range);
            }
        }
    }
    out
}

enum WorkspaceStore<'a> {
    Borrowed(&'a WorkspaceMacroIndex),
    Owned(Box<WorkspaceMacroIndex>),
}

enum LexStore<'a> {
    Borrowed(&'a LexResult),
    Owned(Arc<LexResult>),
}

impl LexStore<'_> {
    fn get(&self) -> &LexResult {
        match self {
            Self::Borrowed(lexed) => lexed,
            Self::Owned(lexed) => lexed,
        }
    }
}

pub(crate) enum LexedAccess<'a> {
    Borrowed(&'a LexResult),
    Owned(Arc<LexResult>),
}

impl std::ops::Deref for LexedAccess<'_> {
    type Target = LexResult;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Borrowed(lexed) => lexed,
            Self::Owned(lexed) => lexed,
        }
    }
}

pub struct LintContext<'a> {
    pub input: LintInput<'a>,
    pub config: &'a LintConfig,
    pub diagnostics: Vec<Diagnostic>,
    workspace: WorkspaceStore<'a>,
    lexed: LexStore<'a>,
    line_index: LineIndex,
    excluded_ranges: ExcludedRanges,
    format_scan_cache: OnceCell<Guards>,
}
impl<'a> LintContext<'a> {
    pub fn report(&mut self, meta: &RuleMeta, span: TextSpan, message: impl Into<String>) {
        let mut d = Diagnostic::with_severity(
            meta.id,
            DiagnosticCategory::Lint,
            meta.default_severity,
            message,
        );
        d.labels.push(sast_source::Label::primary(span, ""));
        if let Some(help) = crate::rules::default_help(meta.id) {
            d.help = Some(help.to_string());
        }
        self.diagnostics.push(d);
    }
    pub fn report_with_fix(
        &mut self,
        meta: &RuleMeta,
        span: TextSpan,
        message: impl Into<String>,
        fix: Fix,
    ) {
        let mut d = Diagnostic::with_severity(
            meta.id,
            DiagnosticCategory::Lint,
            meta.default_severity,
            message,
        );
        d.labels.push(sast_source::Label::primary(span, ""));
        if let Some(help) = crate::rules::default_help(meta.id) {
            d.help = Some(help.to_string());
        }
        d.fixes.push(fix);
        self.diagnostics.push(d);
    }

    pub fn report_with_secondary(
        &mut self,
        meta: &RuleMeta,
        primary_span: TextSpan,
        message: impl Into<String>,
        secondary_span: TextSpan,
        secondary_message: impl Into<String>,
    ) {
        let mut d = Diagnostic::with_severity(
            meta.id,
            DiagnosticCategory::Lint,
            meta.default_severity,
            message,
        );
        d.labels.push(Label::primary(primary_span, ""));
        d.labels
            .push(Label::secondary(secondary_span, secondary_message));
        if let Some(help) = crate::rules::default_help(meta.id) {
            d.help = Some(help.to_string());
        }
        self.diagnostics.push(d);
    }

    pub fn workspace(&self) -> &WorkspaceMacroIndex {
        match &self.workspace {
            WorkspaceStore::Borrowed(workspace) => workspace,
            WorkspaceStore::Owned(workspace) => workspace,
        }
    }

    pub fn lexed(&self) -> &LexResult {
        self.lexed.get()
    }

    pub(crate) fn shared_lexed(&self) -> LexedAccess<'a> {
        match &self.lexed {
            LexStore::Borrowed(lexed) => LexedAccess::Borrowed(lexed),
            LexStore::Owned(lexed) => LexedAccess::Owned(Arc::clone(lexed)),
        }
    }

    pub fn line_index(&self) -> &LineIndex {
        &self.line_index
    }

    pub(crate) fn excluded_ranges(&self) -> &ExcludedRanges {
        &self.excluded_ranges
    }

    pub(crate) fn format_guards(&self) -> &Guards {
        self.format_scan_cache.get_or_init(|| {
            Guards::new(
                self.input.source,
                self.input.cst,
                self.input.parse_diagnostics,
                &self.config.style,
                self.lexed(),
            )
        })
    }

    pub fn line_of(&self, offset: u32) -> usize {
        self.line_index.line_col(self.input.source, offset).line as usize
    }
}
pub fn lint(input: LintInput<'_>, config: &LintConfig, registry: &RuleRegistry) -> LintResult {
    let parse_diagnostics = input.parse_diagnostics;
    let analysis = input.analysis;
    let source = input.source;
    let lexed = match input.lexed {
        Some(lexed) => LexStore::Borrowed(lexed),
        None => LexStore::Owned(Arc::new(lex(
            input.file_id,
            input.source,
            LexerMode::Program,
        ))),
    };
    let line_index = LineIndex::new(input.source);
    let suppressions =
        SuppressionMap::collect_with_line_index(input.source, &lexed.get().tokens, &line_index);
    let excluded_ranges = collect_excluded_ranges_with_tokens(&lexed.get().tokens);
    let workspace = match input.workspace {
        Some(workspace) => WorkspaceStore::Borrowed(workspace),
        None => WorkspaceStore::Owned(Box::new(WorkspaceMacroIndex::from_single_file_with_tokens(
            input.file_id,
            input.source,
            input.cst,
            lexed.get(),
        ))),
    };
    let mut ctx = LintContext {
        input,
        config,
        diagnostics: Vec::new(),
        workspace,
        lexed,
        line_index,
        excluded_ranges,
        format_scan_cache: OnceCell::new(),
    };
    for rule in registry.rules() {
        let meta = rule.meta();
        let sev = config.resolve_rule_severity(meta);
        if sev == crate::RuleSeverity::Off {
            continue;
        }
        let before = ctx.diagnostics.len();
        rule.check(&mut ctx);
        for d in &mut ctx.diagnostics[before..] {
            if let crate::RuleSeverity::Level(s) = sev {
                d.severity = s;
            }
        }
    }
    let mut all = ctx.diagnostics;
    all.extend(parse_diagnostics.iter().cloned());
    for diagnostic in analysis.iter().cloned() {
        match config.resolve_external_code_severity(diagnostic.code, diagnostic.severity) {
            crate::RuleSeverity::Off => {}
            crate::RuleSeverity::Level(sev) => {
                let mut d = diagnostic;
                d.severity = sev;
                all.push(d)
            }
        }
    }
    all.retain(|d| {
        let prefix = if d.code.starts_with("SAS-") {
            d.code.split('-').nth(1).unwrap_or("")
        } else {
            &d.code[..3.min(d.code.len())]
        };
        let line = d.labels.first().map_or(1, |l| {
            ctx.line_index.line_col(source, l.span.range.start).line as usize
        });
        !suppressions.is_suppressed(line, d.code, prefix)
    });
    all.sort_by(|a, b| {
        (a.labels.first().map_or(0, |l| l.span.range.start), a.code)
            .cmp(&(b.labels.first().map_or(0, |l| l.span.range.start), b.code))
    });
    let unsuppressed = all.len();
    let visible: Vec<_> = all
        .into_iter()
        .filter(|d| d.severity.meets(config.min_severity))
        .collect();
    let should_fail = match config.fail_on {
        crate::FailOn::Never => false,
        crate::FailOn::Level(min) => visible.iter().any(|d| d.severity.meets(min)),
    };
    LintResult {
        diagnostics: visible,
        all_before_min_severity: unsuppressed,
        should_fail,
    }
}
