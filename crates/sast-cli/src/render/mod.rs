use sast_source::{
    Diagnostic, DiagnosticReport, FileId, RenderOptions, ScopeIndex, SourceDb, SourceFile,
};

use crate::cli::OutputFormat;

pub(crate) mod github_render;
pub(crate) mod json_render;
pub(crate) mod plain_render;

pub(crate) struct FileReport {
    pub(crate) sources: SourceDb,
    pub(crate) root_file_id: FileId,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

impl FileReport {
    pub(crate) fn single_file(file: SourceFile, diagnostics: Vec<Diagnostic>) -> Self {
        let mut sources = SourceDb::new();
        let root_file_id = sources.add_file(file.name().to_string(), file.arc_text());
        Self {
            sources,
            root_file_id,
            diagnostics,
        }
    }

    pub(crate) fn file(&self, file_id: FileId) -> &SourceFile {
        self.sources
            .get(file_id)
            .or_else(|| self.sources.get(self.root_file_id))
            .expect("file report must contain its root file")
    }

    pub(crate) fn root_file(&self) -> &SourceFile {
        self.file(self.root_file_id)
    }
}

pub(crate) fn render_diagnostics(
    reports: &[FileReport],
    format: OutputFormat,
    use_color: bool,
    context_lines: usize,
) -> String {
    match format {
        OutputFormat::Full => {
            let scopes = reports.iter().map(build_scope_index).collect::<Vec<_>>();
            let full_reports = reports
                .iter()
                .zip(scopes.iter())
                .map(|(report, scopes)| DiagnosticReport {
                    sources: &report.sources,
                    root_file_id: report.root_file_id,
                    diagnostics: &report.diagnostics,
                    scopes: scopes.as_ref(),
                })
                .collect::<Vec<_>>();
            let options = RenderOptions {
                context_lines,
                use_color,
                base_dir: std::env::current_dir().ok(),
                show_summary: true,
                ..RenderOptions::default()
            };
            sast_source::render_full_reports(&full_reports, &options)
        }
        OutputFormat::Plain => plain_render::render(reports),
        OutputFormat::Json => json_render::render(reports),
        OutputFormat::Sarif => crate::sarif::render(reports),
        OutputFormat::Github => github_render::render(reports),
    }
}

fn build_scope_index(report: &FileReport) -> Option<ScopeIndex> {
    if report.diagnostics.is_empty() {
        return None;
    }
    let mut file_ids = Vec::new();
    for diagnostic in &report.diagnostics {
        for label in &diagnostic.labels {
            if !file_ids.contains(&label.span.file_id) {
                file_ids.push(label.span.file_id);
            }
        }
    }
    if file_ids.is_empty() {
        return None;
    }
    let mut index = ScopeIndex::new();
    for file_id in file_ids {
        let Some(file) = report.sources.get(file_id) else {
            continue;
        };
        let parsed = sast_syntax::parse_program(file_id, file.arc_text());
        let ast = sast_syntax::lower_program(&parsed.cst);
        index.insert(file_id, sast_syntax::collect_scope_spans(&ast));
    }
    Some(index)
}
