use sast_source::{Diagnostic, LabelStyle, Severity};

use crate::render::FileReport;

pub(crate) fn render(reports: &[FileReport]) -> String {
    let mut out = String::new();
    for report in reports {
        for diagnostic in &report.diagnostics {
            render_diagnostic(report, diagnostic, &mut out);
        }
    }
    out
}

fn render_diagnostic(report: &FileReport, diagnostic: &Diagnostic, out: &mut String) {
    let level = match diagnostic.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info | Severity::Note => "notice",
    };
    let primary = diagnostic
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Primary)
        .or(diagnostic.labels.first());
    let primary_file = primary.map_or_else(
        || report.root_file(),
        |label| report.file(label.span.file_id),
    );
    let file = escape_property(&primary_file.name().replace('\\', "/"));
    let title = escape_property(&format!("sast [{}]", diagnostic.code));

    let mut properties = format!("file={file}");
    if let Some(label) = primary {
        let start = primary_file.line_col(label.span.range.start);
        let end = primary_file.line_col(label.span.range.end.max(label.span.range.start));
        properties.push_str(&format!(
            ",line={},endLine={},col={}",
            start.line, end.line, start.col_chars
        ));
        if start.line == end.line {
            properties.push_str(&format!(",endColumn={}", end.col_chars));
        }
    }
    properties.push_str(&format!(",title={title}"));

    let mut message = diagnostic.message.clone();
    if let Some(help) = diagnostic.help.as_deref().filter(|help| !help.is_empty()) {
        message.push_str(&format!("\nhelp: {help}"));
    }
    out.push_str(&format!(
        "::{level} {properties}::{}\n",
        escape_data(&message)
    ));
}

fn escape_data(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn escape_property(value: &str) -> String {
    escape_data(value).replace(':', "%3A").replace(',', "%2C")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sast_source::{DiagnosticCategory, FileId, Label, SourceFile, TextRange, TextSpan};

    fn report(text: &str) -> FileReport {
        FileReport::single_file(
            SourceFile::new(FileId(0), "C:/work/a,b%:x.sas", text),
            Vec::new(),
        )
    }

    fn diagnostic(severity: Severity, start: u32, end: u32) -> Diagnostic {
        let mut diagnostic = Diagnostic::with_severity(
            "TST001",
            DiagnosticCategory::Lint,
            severity,
            "bad, value: 100%\nnext\rline",
        );
        diagnostic.labels.push(Label::primary(
            TextSpan::raw(FileId(0), TextRange::new(start, end)),
            "",
        ));
        diagnostic
    }

    #[test]
    fn severity_mapping_and_single_line_end_column() {
        let mut report = report("abcdef\n");
        report.diagnostics = vec![
            diagnostic(Severity::Error, 0, 3),
            diagnostic(Severity::Warning, 0, 3),
            diagnostic(Severity::Info, 0, 3),
            diagnostic(Severity::Note, 0, 3),
        ];
        let output = render(&[report]);
        assert!(output.contains("::error "));
        assert!(output.contains("::warning "));
        assert_eq!(output.matches("::notice ").count(), 2);
        assert!(output.contains("line=1,endLine=1,col=1,endColumn=4"));
    }

    #[test]
    fn multi_line_omits_end_column() {
        let mut report = report("abc\ndef\n");
        report.diagnostics = vec![diagnostic(Severity::Error, 0, 6)];
        let output = render(&[report]);
        assert!(output.contains("line=1,endLine=2,col=1"));
        assert!(!output.contains("endColumn="));
    }

    #[test]
    fn escapes_properties_data_and_help() {
        let mut report = report("abc\n");
        let mut diagnostic = diagnostic(Severity::Error, 0, 1);
        diagnostic.help = Some("try,\n100%\r".to_string());
        report.diagnostics = vec![diagnostic];
        let output = render(&[report]);
        assert!(output.contains("file=C%3A/work/a%2Cb%25%3Ax.sas"));
        assert!(output.contains("title=sast [TST001]"));
        assert!(output.contains("bad, value: 100%25%0Anext%0Dline"));
        assert!(output.contains("%0Ahelp: try,%0A100%25%0D"));
        assert!(output.ends_with('\n'));
    }

    #[test]
    fn no_label_falls_back_to_root_file_without_location() {
        let mut report = report("abc\n");
        report.diagnostics = vec![Diagnostic::error(
            "TST002",
            DiagnosticCategory::Syntax,
            "message",
        )];
        let output = render(&[report]);
        assert!(output.contains("file=C%3A/work/a%2Cb%25%3Ax.sas"));
        assert!(!output.contains("line="));
        assert!(output.contains("::error "));
    }
}
