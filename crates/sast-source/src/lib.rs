mod diagnostic;
mod render;
mod source;
mod source_map;
mod span;

pub use diagnostic::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, Fix, FixApplicability, Label, LabelStyle,
    Severity, TextEdit,
};
pub use render::{
    DiagnosticReport, RenderOptions, ScopeIndex, ScopeSpan, render_full, render_full_reports,
};
pub use source::{LineCol, LineIndex, SourceDb, SourceFile, Utf16Pos};
pub use source_map::{
    ExpandedSegment, ExpansionKind, ExpansionRecord, MappedSpan, SourceMap, SpanOrigin,
};
pub use span::{ExpansionId, FileId, TextRange, TextSpan};
