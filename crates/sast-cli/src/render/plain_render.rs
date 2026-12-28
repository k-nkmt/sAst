use sast_source::{LabelStyle, Severity};

use crate::render::FileReport;

pub(crate) fn render(reports: &[FileReport]) -> String {
    let mut out = String::new();
    for report in reports {
        for diagnostic in &report.diagnostics {
            let primary = diagnostic
                .labels
                .iter()
                .find(|label| label.style == LabelStyle::Primary)
                .or(diagnostic.labels.first());
            let primary_file = primary.map_or_else(
                || report.root_file(),
                |label| report.file(label.span.file_id),
            );
            let (line, col) = primary
                .map(|label| {
                    let position = primary_file.line_col(label.span.range.start);
                    (position.line, position.col_bytes)
                })
                .unwrap_or((1, 1));
            out.push_str(&format!(
                "{}:{}:{}: {}[{}]: {}\n",
                primary_file.name(),
                line,
                col,
                severity_name(diagnostic.severity),
                diagnostic.code,
                diagnostic.message
            ));
            for label in &diagnostic.labels {
                if label.style == LabelStyle::Primary && label.message.is_empty() {
                    continue;
                }
                let label_file = report.file(label.span.file_id);
                let position = label_file.line_col(label.span.range.start);
                let style = match label.style {
                    LabelStyle::Primary => "primary",
                    LabelStyle::Secondary => "secondary",
                };
                if label_file.id() == primary_file.id() {
                    out.push_str(&format!(
                        "  = {style} label at {}:{}: {}\n",
                        position.line, position.col_bytes, label.message
                    ));
                } else {
                    out.push_str(&format!(
                        "  = {style} label at {}:{}:{}: {}\n",
                        label_file.name(),
                        position.line,
                        position.col_bytes,
                        label.message
                    ));
                }
            }
            if let Some(help) = &diagnostic.help {
                out.push_str(&format!("  = help: {help}\n"));
            }
            for note in &diagnostic.notes {
                out.push_str(&format!("  = note: {note}\n"));
            }
        }
    }
    out
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Note => "note",
    }
}
