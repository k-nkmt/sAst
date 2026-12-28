use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::{
    Diagnostic, DiagnosticOrigin, FileId, FixApplicability, Label, LabelStyle, Severity, SourceDb,
    SourceFile, TextRange,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScopeSpan {
    pub range: TextRange,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct ScopeIndex {
    spans: BTreeMap<FileId, Vec<ScopeSpan>>,
}

impl ScopeIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, file_id: FileId, spans: Vec<ScopeSpan>) {
        self.spans.insert(file_id, spans);
    }

    pub fn breadcrumb(&self, file_id: FileId, offset: u32) -> Option<String> {
        let spans = self.spans.get(&file_id)?;
        let mut matched = spans
            .iter()
            .filter(|span| span.range.start <= offset && offset < span.range.end)
            .collect::<Vec<_>>();
        if matched.is_empty() {
            matched = spans
                .iter()
                .filter(|span| {
                    span.range.start <= offset && offset <= span.range.end && !span.range.is_empty()
                })
                .collect();
        }
        matched.sort_by_key(|span| (span.range.start, Reverse(span.range.end)));
        let mut labels: Vec<&str> = Vec::new();
        for span in matched {
            if labels.last().copied() != Some(span.label.as_str()) {
                labels.push(span.label.as_str());
            }
        }
        if labels.is_empty() {
            None
        } else {
            Some(labels.join(" > "))
        }
    }
}

#[derive(Clone, Debug)]
pub struct RenderOptions {
    pub context_lines: usize,
    pub use_color: bool,
    pub base_dir: Option<PathBuf>,
    pub show_summary: bool,
    pub max_line_width: usize,
    pub max_multiline_span: usize,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            context_lines: 1,
            use_color: false,
            base_dir: None,
            show_summary: true,
            max_line_width: 160,
            max_multiline_span: 5,
        }
    }
}

pub struct DiagnosticReport<'a> {
    pub sources: &'a SourceDb,
    pub root_file_id: FileId,
    pub diagnostics: &'a [Diagnostic],
    pub scopes: Option<&'a ScopeIndex>,
}

pub fn render_full(
    sources: &SourceDb,
    root_file_id: FileId,
    diagnostics: &[Diagnostic],
    scopes: Option<&ScopeIndex>,
    options: &RenderOptions,
) -> String {
    render_full_reports(
        &[DiagnosticReport {
            sources,
            root_file_id,
            diagnostics,
            scopes,
        }],
        options,
    )
}

pub fn render_full_reports(reports: &[DiagnosticReport<'_>], options: &RenderOptions) -> String {
    let total = reports
        .iter()
        .map(|report| report.diagnostics.len())
        .sum::<usize>();
    if total == 0 {
        return String::new();
    }

    let mut out = String::new();
    let mut rendered = 0usize;
    let mut counts = SeverityCounts::default();
    let mut safe_fixable = 0usize;
    let mut unsafe_only_fixable = 0usize;
    for report in reports {
        for diagnostic in report.diagnostics {
            counts.add(diagnostic.severity);
            if diagnostic.origin == DiagnosticOrigin::Raw && !diagnostic.fixes.is_empty() {
                if diagnostic
                    .fixes
                    .iter()
                    .any(|fix| fix.applicability == FixApplicability::Safe)
                {
                    safe_fixable += 1;
                } else if diagnostic
                    .fixes
                    .iter()
                    .all(|fix| fix.applicability == FixApplicability::Unsafe)
                {
                    unsafe_only_fixable += 1;
                }
            }
            if rendered > 0 {
                out.push('\n');
            }
            render_diagnostic(report, diagnostic, options, &mut out);
            rendered += 1;
        }
    }

    if options.show_summary {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
        out.push_str(&summary_line(
            total,
            counts,
            safe_fixable,
            unsafe_only_fixable,
        ));
    }
    out
}

#[derive(Copy, Clone, Default)]
struct SeverityCounts {
    error: usize,
    warning: usize,
    note: usize,
    info: usize,
}

impl SeverityCounts {
    fn add(&mut self, severity: Severity) {
        match severity {
            Severity::Error => self.error += 1,
            Severity::Warning => self.warning += 1,
            Severity::Note => self.note += 1,
            Severity::Info => self.info += 1,
        }
    }
}

fn plural(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("{count} {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn summary_line(
    total: usize,
    counts: SeverityCounts,
    safe_fixable: usize,
    unsafe_only_fixable: usize,
) -> String {
    let mut parts = Vec::new();
    if counts.error > 0 {
        parts.push(plural(counts.error, "error", "errors"));
    }
    if counts.warning > 0 {
        parts.push(plural(counts.warning, "warning", "warnings"));
    }
    if counts.note > 0 {
        parts.push(plural(counts.note, "note", "notes"));
    }
    if counts.info > 0 {
        parts.push(plural(counts.info, "info", "info"));
    }
    let mut out = format!(
        "Found {} ({}).",
        plural(total, "diagnostic", "diagnostics"),
        parts.join(", ")
    );
    if safe_fixable > 0 && unsafe_only_fixable == 0 {
        out.push_str(&format!(" {safe_fixable} fixable with `--fix`."));
    } else if safe_fixable > 0 && unsafe_only_fixable > 0 {
        out.push_str(&format!(
            " {safe_fixable} fixable with `--fix` (+{unsafe_only_fixable} with `--unsafe-fixes`)."
        ));
    } else if unsafe_only_fixable > 0 {
        out.push_str(&format!(
            " {unsafe_only_fixable} fixable with `--fix --unsafe-fixes`."
        ));
    }
    out.push('\n');
    out
}

fn render_diagnostic(
    report: &DiagnosticReport<'_>,
    diagnostic: &Diagnostic,
    options: &RenderOptions,
    out: &mut String,
) {
    out.push_str(&header_line(diagnostic, options.use_color));

    let primary = diagnostic
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Primary)
        .or(diagnostic.labels.first());
    let Some(primary) = primary else {
        render_help_notes(diagnostic, 1, options.use_color, out);
        return;
    };

    let mut file_order = Vec::new();
    file_order.push(primary.span.file_id);
    for label in &diagnostic.labels {
        if !file_order.contains(&label.span.file_id) {
            file_order.push(label.span.file_id);
        }
    }

    let mut blocks = Vec::new();
    for file_id in file_order {
        let Some(file) = report
            .sources
            .get(file_id)
            .or_else(|| report.sources.get(report.root_file_id))
        else {
            continue;
        };
        let labels = diagnostic
            .labels
            .iter()
            .filter(|label| label.span.file_id == file_id)
            .collect::<Vec<_>>();
        if labels.is_empty() {
            continue;
        }
        blocks.push(analyze_file_block(file, file_id, &labels, options));
    }
    if blocks.is_empty() {
        render_help_notes(diagnostic, 1, options.use_color, out);
        return;
    }
    let gutter = blocks
        .iter()
        .map(|block| block.max_visible_line.to_string().len())
        .max()
        .unwrap_or(1)
        .max(1);

    for (index, block) in blocks.iter().enumerate() {
        let first_label = if index == 0 {
            block
                .labels
                .iter()
                .copied()
                .find(|label| label.style == LabelStyle::Primary)
                .unwrap_or(block.labels[0])
        } else {
            block.labels[0]
        };
        let position = block.file.line_col(first_label.span.range.start);
        let marker = if index == 0 { "-->" } else { ":::" };
        let path = display_path(block.file.name(), options.base_dir.as_deref());
        out.push_str(&format!(
            "  {marker} {path}:{}:{}",
            position.line, position.col_chars
        ));
        if let Some(breadcrumb) = report
            .scopes
            .and_then(|scopes| scopes.breadcrumb(block.file_id, first_label.span.range.start))
        {
            out.push_str(&format!("  (in {breadcrumb})"));
        }
        out.push('\n');
        out.push_str(&format!("{} |\n", " ".repeat(gutter)));
        render_file_block(block, diagnostic, gutter, options, out);
        out.push_str(&format!("{} |\n", " ".repeat(gutter)));
    }
    render_help_notes(diagnostic, gutter, options.use_color, out);
}

fn header_line(diagnostic: &Diagnostic, use_color: bool) -> String {
    let severity = severity_name(diagnostic.severity);
    if use_color {
        format!(
            "{}[{}]: {}\n",
            paint(severity_color(diagnostic.severity), severity, true),
            diagnostic.code,
            paint("\x1b[1;37m", &diagnostic.message, true)
        )
    } else {
        format!(
            "{}[{}]: {}\n",
            severity, diagnostic.code, diagnostic.message
        )
    }
}

fn render_help_notes(diagnostic: &Diagnostic, gutter: usize, use_color: bool, out: &mut String) {
    if let Some(help) = &diagnostic.help {
        let label = if use_color {
            paint("\x1b[1;32m", "help:", true)
        } else {
            "help:".to_string()
        };
        out.push_str(&format!("{} = {label} {help}\n", " ".repeat(gutter)));
    }
    for note in &diagnostic.notes {
        let label = if use_color {
            paint("\x1b[1;36m", "note:", true)
        } else {
            "note:".to_string()
        };
        out.push_str(&format!("{} = {label} {note}\n", " ".repeat(gutter)));
    }
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note => "note",
        Severity::Info => "info",
    }
}

fn severity_color(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "\x1b[1;31m",
        Severity::Warning => "\x1b[1;33m",
        Severity::Note => "\x1b[1;36m",
        Severity::Info => "\x1b[1;34m",
    }
}

fn paint(color: &str, text: &str, enabled: bool) -> String {
    if enabled {
        format!("{color}{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn display_path(name: &str, base_dir: Option<&Path>) -> String {
    if let Some(base) = base_dir
        && let Ok(relative) = Path::new(name).strip_prefix(base)
        && !relative.as_os_str().is_empty()
    {
        return relative.display().to_string();
    }
    name.to_string()
}

struct FileBlock<'a> {
    file: &'a SourceFile,
    file_id: FileId,
    labels: Vec<&'a Label>,
    visible_lines: BTreeSet<usize>,
    max_visible_line: usize,
}

fn analyze_file_block<'a>(
    file: &'a SourceFile,
    file_id: FileId,
    labels: &[&'a Label],
    options: &RenderOptions,
) -> FileBlock<'a> {
    let line_count = file.line_index().line_count().max(1);
    let context_max_line =
        if line_count > 1 && (file.text().ends_with('\n') || file.text().ends_with('\r')) {
            line_count - 1
        } else {
            line_count
        };
    let mut visible_lines = BTreeSet::new();
    for label in labels {
        let (start_line, end_line) = label_lines(file, label.span.range);
        let span_lines = end_line.saturating_sub(start_line) + 1;
        if span_lines > options.max_multiline_span {
            let first_end = (start_line + 1).min(end_line);
            mark_lines(
                &mut visible_lines,
                start_line.saturating_sub(options.context_lines).max(1),
                first_end.min(line_count),
            );
            mark_lines(
                &mut visible_lines,
                end_line,
                end_line
                    .saturating_add(options.context_lines)
                    .min(context_max_line.max(end_line)),
            );
        } else {
            mark_lines(
                &mut visible_lines,
                start_line.saturating_sub(options.context_lines).max(1),
                end_line
                    .saturating_add(options.context_lines)
                    .min(context_max_line.max(end_line)),
            );
        }
    }
    let marked = visible_lines.iter().copied().collect::<Vec<_>>();
    for pair in marked.windows(2) {
        if pair[1] <= pair[0] + 2 {
            for line in pair[0]..=pair[1] {
                visible_lines.insert(line);
            }
        }
    }
    let max_visible_line = visible_lines.iter().copied().max().unwrap_or(1);
    FileBlock {
        file,
        file_id,
        labels: labels.to_vec(),
        visible_lines,
        max_visible_line,
    }
}

fn mark_lines(lines: &mut BTreeSet<usize>, start: usize, end: usize) {
    if start > end {
        return;
    }
    for line in start..=end {
        lines.insert(line);
    }
}

fn clamped_offset(text: &str, offset: u32) -> usize {
    let mut offset = (offset as usize).min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn label_lines(file: &SourceFile, range: TextRange) -> (usize, usize) {
    let text = file.text();
    let start = clamped_offset(text, range.start);
    let mut end = clamped_offset(text, range.end);
    if end > start {
        end = end.saturating_sub(1);
    } else {
        end = start;
    }
    (
        file.line_col(start as u32).line as usize,
        file.line_col(end as u32).line as usize,
    )
}

fn line_bounds(file: &SourceFile, line: usize) -> (usize, usize) {
    let Some(range) = file.line_index().line_range(file.text(), line - 1) else {
        return (file.text().len(), file.text().len());
    };
    let start = (range.start as usize).min(file.text().len());
    let mut end = (range.end as usize).min(file.text().len());
    if end > start && file.text().as_bytes()[end - 1] == b'\n' {
        end -= 1;
        if end > start && file.text().as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
    } else if end > start && file.text().as_bytes()[end - 1] == b'\r' {
        end -= 1;
    }
    (start, end)
}

fn render_file_block(
    block: &FileBlock<'_>,
    diagnostic: &Diagnostic,
    gutter: usize,
    options: &RenderOptions,
    out: &mut String,
) {
    let annotations = collect_annotations(block);
    let mut previous_line = None;
    for line in block.visible_lines.iter().copied() {
        if let Some(previous) = previous_line
            && line > previous + 1
        {
            out.push_str(&format!("{} ...\n", " ".repeat(gutter)));
        }
        previous_line = Some(line);
        let (line_start, line_end) = line_bounds(block.file, line);
        let text = &block.file.text()[line_start..line_end];
        let info = LineInfo::new(text);
        let line_annotations = annotations.get(&line).cloned().unwrap_or_default();
        let window = choose_window(&info, &line_annotations, options.max_line_width);
        let rendered = render_line_text(&info, window);
        out.push_str(&format!("{line:>gutter$} | {rendered}\n", gutter = gutter));
        for row in annotation_rows(&line_annotations) {
            out.push_str(&format!(
                "{} | {}\n",
                " ".repeat(gutter),
                render_annotation_row(&row, window, diagnostic, options.use_color)
            ));
        }
    }
}

#[derive(Clone)]
struct Annotation<'a> {
    label: &'a Label,
    start_col: usize,
    end_col: usize,
    end_line: usize,
    line: usize,
}

impl Annotation<'_> {
    fn message_width(&self, line: usize) -> usize {
        if line == self.end_line && !self.label.message.is_empty() {
            display_width_str(&self.label.message) + 1
        } else {
            0
        }
    }

    fn occupied_end(&self) -> usize {
        self.end_col + self.message_width(self.line) + 1
    }
}

fn collect_annotations<'a>(block: &FileBlock<'a>) -> BTreeMap<usize, Vec<Annotation<'a>>> {
    let mut by_line: BTreeMap<usize, Vec<Annotation<'a>>> = BTreeMap::new();
    for label in &block.labels {
        let (start_line, end_line) = label_lines(block.file, label.span.range);
        for line in start_line..=end_line {
            if !block.visible_lines.contains(&line) {
                continue;
            }
            let (line_start, line_end) = line_bounds(block.file, line);
            let text = &block.file.text()[line_start..line_end];
            let info = LineInfo::new(text);
            let range_start = clamped_offset(block.file.text(), label.span.range.start);
            let range_end = clamped_offset(block.file.text(), label.span.range.end);
            let start_byte = if line == start_line {
                range_start.clamp(line_start, line_end) - line_start
            } else {
                0
            };
            let mut end_byte = if line == end_line {
                range_end.clamp(line_start, line_end) - line_start
            } else {
                text.len()
            };
            if end_byte < start_byte {
                end_byte = start_byte;
            }
            let mut start_col = info.byte_to_col(start_byte);
            let mut end_col = info.byte_to_col(end_byte);
            if end_col <= start_col {
                end_col = start_col + 1;
            }
            if info.width == 0 {
                start_col = 0;
                end_col = 1;
            }
            by_line.entry(line).or_default().push(Annotation {
                label,
                start_col,
                end_col,
                end_line,
                line,
            });
        }
    }
    for annotations in by_line.values_mut() {
        annotations.sort_by_key(|annotation| {
            (
                annotation.start_col,
                annotation.label.style != LabelStyle::Primary,
                annotation.end_col,
            )
        });
    }
    by_line
}

fn annotation_rows<'a>(annotations: &[Annotation<'a>]) -> Vec<Vec<Annotation<'a>>> {
    let mut rows: Vec<Vec<Annotation<'a>>> = Vec::new();
    for annotation in annotations.iter().cloned() {
        let mut placed = false;
        for row in &mut rows {
            let fits = row.iter().all(|existing| {
                annotation.start_col >= existing.occupied_end()
                    || existing.start_col >= annotation.occupied_end()
            });
            if fits {
                row.push(annotation.clone());
                placed = true;
                break;
            }
        }
        if !placed {
            rows.push(vec![annotation]);
        }
    }
    rows
}

#[derive(Copy, Clone)]
struct LineWindow {
    start_col: usize,
    end_col: usize,
    prefix_width: usize,
    suffix: bool,
}

impl LineWindow {
    fn map(&self, column: usize) -> usize {
        self.prefix_width + column.saturating_sub(self.start_col)
    }
}

fn choose_window(
    info: &LineInfo<'_>,
    annotations: &[Annotation<'_>],
    max_line_width: usize,
) -> LineWindow {
    if info.width <= max_line_width {
        return LineWindow {
            start_col: 0,
            end_col: info.width,
            prefix_width: 0,
            suffix: false,
        };
    }
    let budget = max_line_width.saturating_sub(6).max(1);
    let min_highlight = annotations
        .iter()
        .map(|annotation| annotation.start_col)
        .min()
        .unwrap_or(0);
    let max_highlight = annotations
        .iter()
        .map(|annotation| annotation.end_col)
        .max()
        .unwrap_or(budget);
    let mut start = min_highlight.saturating_sub(20);
    if max_highlight > start + budget {
        start = annotations
            .iter()
            .filter(|annotation| annotation.label.style == LabelStyle::Primary)
            .map(|annotation| annotation.start_col)
            .min()
            .unwrap_or(min_highlight);
    }
    if start + budget > info.width {
        start = info.width.saturating_sub(budget);
    }
    let end = (start + budget).min(info.width);
    let start = info.snap_col_to_cell_start(start);
    LineWindow {
        start_col: start,
        end_col: end,
        prefix_width: usize::from(start > 0) * 3,
        suffix: end < info.width,
    }
}

fn render_line_text(info: &LineInfo<'_>, window: LineWindow) -> String {
    let mut out = String::new();
    if window.start_col > 0 {
        out.push_str("...");
    }
    for cell in &info.cells {
        if cell.ch == '\t' {
            let overlap_start = cell.col.max(window.start_col);
            let overlap_end = (cell.col + cell.width).min(window.end_col);
            if overlap_end > overlap_start {
                out.push_str(&" ".repeat(overlap_end - overlap_start));
            }
        } else if cell.width == 0 {
            if cell.col >= window.start_col && cell.col < window.end_col {
                out.push(cell.ch);
            }
        } else if cell.col >= window.start_col && cell.col + cell.width <= window.end_col {
            out.push(cell.ch);
        }
    }
    if window.suffix {
        out.push_str("...");
    }
    out
}

fn render_annotation_row(
    row: &[Annotation<'_>],
    window: LineWindow,
    diagnostic: &Diagnostic,
    use_color: bool,
) -> String {
    let mut out = String::new();
    let mut cursor = 0usize;
    for annotation in row {
        let (vis_start, vis_end) = if window.start_col > 0 || window.suffix {
            let vis_start = annotation.start_col.max(window.start_col);
            let vis_end = annotation.end_col.min(window.end_col).max(vis_start + 1);
            (vis_start, vis_end)
        } else {
            (annotation.start_col, annotation.end_col)
        };
        let target = window.map(vis_start);
        if target > cursor {
            out.push_str(&" ".repeat(target - cursor));
        }
        let width = (vis_end - vis_start).max(1);
        let marker = match annotation.label.style {
            LabelStyle::Primary => "^".repeat(width),
            LabelStyle::Secondary => "-".repeat(width),
        };
        let color = match annotation.label.style {
            LabelStyle::Primary => severity_color(diagnostic.severity),
            LabelStyle::Secondary => "\x1b[1;36m",
        };
        out.push_str(&paint(color, &marker, use_color));
        cursor = target + width;
        if annotation.line == annotation.end_line && !annotation.label.message.is_empty() {
            out.push(' ');
            out.push_str(&annotation.label.message);
            cursor += 1 + display_width_str(&annotation.label.message);
        }
    }
    out
}

struct CharCell {
    byte_end: usize,
    col: usize,
    width: usize,
    ch: char,
}

struct LineInfo<'a> {
    text: &'a str,
    cells: Vec<CharCell>,
    width: usize,
}

impl<'a> LineInfo<'a> {
    fn new(text: &'a str) -> Self {
        let mut cells = Vec::new();
        let mut col = 0usize;
        for (byte_start, ch) in text.char_indices() {
            let width = if ch == '\t' {
                4
            } else {
                char_display_width(ch)
            };
            cells.push(CharCell {
                byte_end: byte_start + ch.len_utf8(),
                col,
                width,
                ch,
            });
            col += width;
        }
        Self {
            text,
            cells,
            width: col,
        }
    }

    fn byte_to_col(&self, byte: usize) -> usize {
        let byte = byte.min(self.text.len());
        let mut col = 0usize;
        for cell in &self.cells {
            if cell.byte_end <= byte {
                col = cell.col + cell.width;
            } else {
                break;
            }
        }
        col
    }

    fn snap_col_to_cell_start(&self, column: usize) -> usize {
        let mut snapped = column.min(self.width);
        for cell in &self.cells {
            if cell.width > 1 && cell.col < column && column < cell.col + cell.width {
                snapped = cell.col;
                break;
            }
        }
        snapped
    }
}

fn display_width_str(text: &str) -> usize {
    text.chars().map(char_display_width).sum()
}

fn char_display_width(ch: char) -> usize {
    let code = ch as u32;
    if matches!(
        code,
        0x0300..=0x036f
            | 0x0483..=0x0489
            | 0x0591..=0x05bd
            | 0x0610..=0x061a
            | 0x064b..=0x065f
            | 0x0670
            | 0x06d6..=0x06dc
            | 0x20d0..=0x20ff
            | 0xfe00..=0xfe0f
            | 0xfe20..=0xfe2f
            | 0x200b..=0x200f
            | 0xe0100..=0xe01ef
    ) {
        return 0;
    }
    if matches!(
        code,
        0x1100..=0x115f
            | 0x231a..=0x231b
            | 0x2329..=0x232a
            | 0x23e9..=0x23ec
            | 0x23f0
            | 0x23f3
            | 0x25fd..=0x25fe
            | 0x2614..=0x2615
            | 0x2648..=0x2653
            | 0x267f
            | 0x2693
            | 0x26a1
            | 0x26aa..=0x26ab
            | 0x26bd..=0x26be
            | 0x26c4..=0x26c5
            | 0x26ce
            | 0x26d4
            | 0x26ea
            | 0x26f2..=0x26f3
            | 0x26f5
            | 0x26fa
            | 0x26fd
            | 0x2705
            | 0x270a..=0x270b
            | 0x2728
            | 0x274c
            | 0x274e
            | 0x2753..=0x2755
            | 0x2757
            | 0x2795..=0x2797
            | 0x27b0
            | 0x27bf
            | 0x2b1b..=0x2b1c
            | 0x2b50
            | 0x2b55
            | 0x2e80..=0xa4cf
            | 0xa960..=0xa97f
            | 0xac00..=0xd7af
            | 0xf900..=0xfaff
            | 0xfe30..=0xfe6f
            | 0xff00..=0xff60
            | 0xffe0..=0xffe6
            | 0x1f300..=0x1faff
            | 0x20000..=0x3fffd
    ) {
        2
    } else {
        1
    }
}
