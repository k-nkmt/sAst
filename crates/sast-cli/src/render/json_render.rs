use sast_source::{Diagnostic, DiagnosticCategory, DiagnosticOrigin, Label, LabelStyle, Severity};
use serde::Serialize;

use crate::render::FileReport;

pub(crate) fn render(reports: &[FileReport]) -> String {
    let diagnostics = reports
        .iter()
        .flat_map(|report| {
            report
                .diagnostics
                .iter()
                .map(|diagnostic| JsonDiagnostic::new(report, diagnostic))
        })
        .collect::<Vec<_>>();
    let root = JsonRoot {
        schema_version: 1,
        diagnostics,
    };
    let mut out = serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".to_string());
    out.push('\n');
    out
}

#[derive(Serialize)]
struct JsonRoot {
    schema_version: u32,
    diagnostics: Vec<JsonDiagnostic>,
}

#[derive(Serialize)]
struct JsonDiagnostic {
    file: String,
    code: String,
    category: String,
    severity: String,
    origin: String,
    message: String,
    labels: Vec<JsonLabel>,
    notes: Vec<String>,
    help: Option<String>,
}

impl JsonDiagnostic {
    fn new(report: &FileReport, diagnostic: &Diagnostic) -> Self {
        let primary_file = diagnostic
            .labels
            .iter()
            .find(|label| label.style == LabelStyle::Primary)
            .or(diagnostic.labels.first())
            .map_or_else(
                || report.root_file(),
                |label| report.file(label.span.file_id),
            );
        Self {
            file: primary_file.name().to_string(),
            code: diagnostic.code.to_string(),
            category: category_name(diagnostic.category).to_string(),
            severity: severity_name(diagnostic.severity).to_string(),
            origin: origin_name(diagnostic.origin).to_string(),
            message: diagnostic.message.clone(),
            labels: diagnostic
                .labels
                .iter()
                .map(|label| JsonLabel::new(report, label))
                .collect(),
            notes: diagnostic.notes.clone(),
            help: diagnostic.help.clone(),
        }
    }
}

#[derive(Serialize)]
struct JsonLabel {
    style: String,
    file: String,
    range: JsonRange,
    line: u32,
    col_bytes: u32,
    col_chars: u32,
    utf16_line: u32,
    col_utf16: u32,
    message: String,
}

impl JsonLabel {
    fn new(report: &FileReport, label: &Label) -> Self {
        let start = label.span.range.start;
        let label_file = report.file(label.span.file_id);
        let line_col = label_file.line_col(start);
        let utf16 = label_file.utf16_position(start);
        Self {
            style: match label.style {
                LabelStyle::Primary => "primary",
                LabelStyle::Secondary => "secondary",
            }
            .to_string(),
            file: label_file.name().to_string(),
            range: JsonRange {
                start: label.span.range.start,
                end: label.span.range.end,
            },
            line: line_col.line,
            col_bytes: line_col.col_bytes,
            col_chars: line_col.col_chars,
            utf16_line: utf16.line,
            col_utf16: utf16.col_utf16,
            message: label.message.clone(),
        }
    }
}

#[derive(Serialize)]
struct JsonRange {
    start: u32,
    end: u32,
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Note => "note",
    }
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

fn origin_name(origin: DiagnosticOrigin) -> &'static str {
    match origin {
        DiagnosticOrigin::Raw => "raw",
        DiagnosticOrigin::Expanded => "expanded",
    }
}
