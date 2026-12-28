use crate::{FileId, TextRange, TextSpan};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum DiagnosticCategory {
    Lex,
    Macro,
    Syntax,
    Semantic,
    Capability,
    Lint,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum Severity {
    Error,
    Warning,
    Info,
    Note,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum DiagnosticOrigin {
    Raw,
    Expanded,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum LabelStyle {
    Primary,
    Secondary,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Label {
    pub style: LabelStyle,
    pub span: TextSpan,
    pub message: String,
}

impl Label {
    pub fn primary(span: TextSpan, message: impl Into<String>) -> Self {
        Self {
            style: LabelStyle::Primary,
            span,
            message: message.into(),
        }
    }

    pub fn secondary(span: TextSpan, message: impl Into<String>) -> Self {
        Self {
            style: LabelStyle::Secondary,
            span,
            message: message.into(),
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum FixApplicability {
    Safe,
    Unsafe,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TextEdit {
    pub file_id: FileId,
    pub range: TextRange,
    pub replacement: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Fix {
    pub message: String,
    pub applicability: FixApplicability,
    pub edits: Vec<TextEdit>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Diagnostic {
    pub code: &'static str,
    pub category: DiagnosticCategory,
    pub severity: Severity,
    pub message: String,
    pub labels: Vec<Label>,
    pub notes: Vec<String>,
    pub help: Option<String>,
    pub origin: DiagnosticOrigin,
    pub fixes: Vec<Fix>,
}

impl Severity {
    pub const fn rank(self) -> u8 {
        match self {
            Self::Info => 1,
            Self::Note => 2,
            Self::Warning => 3,
            Self::Error => 4,
        }
    }

    pub const fn meets(self, min: Self) -> bool {
        self.rank() >= min.rank()
    }
}

impl Diagnostic {
    pub fn error(
        code: &'static str,
        category: DiagnosticCategory,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, category, Severity::Error, message)
    }

    pub fn warning(
        code: &'static str,
        category: DiagnosticCategory,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, category, Severity::Warning, message)
    }

    pub fn note(
        code: &'static str,
        category: DiagnosticCategory,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, category, Severity::Note, message)
    }

    pub fn info(
        code: &'static str,
        category: DiagnosticCategory,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, category, Severity::Info, message)
    }

    pub fn with_severity(
        code: &'static str,
        category: DiagnosticCategory,
        severity: Severity,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, category, severity, message)
    }

    fn new(
        code: &'static str,
        category: DiagnosticCategory,
        severity: Severity,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            category,
            severity,
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
            help: None,
            origin: DiagnosticOrigin::Raw,
            fixes: Vec::new(),
        }
    }

    pub fn with_primary_label(mut self, span: TextSpan, message: impl Into<String>) -> Self {
        self.labels.push(Label::primary(span, message));
        self
    }

    pub fn with_secondary_label(mut self, span: TextSpan, message: impl Into<String>) -> Self {
        self.labels.push(Label::secondary(span, message));
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn with_origin(mut self, origin: DiagnosticOrigin) -> Self {
        self.origin = origin;
        self
    }

    pub fn with_fix(mut self, fix: Fix) -> Self {
        self.fixes.push(fix);
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}
