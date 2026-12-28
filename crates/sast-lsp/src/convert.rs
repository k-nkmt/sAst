use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use lsp_types::{DiagnosticRelatedInformation, Location, NumberOrString, Position, Range, Uri};
use sast_source::{Diagnostic, LabelStyle, Severity, SourceFile, TextRange, Utf16Pos};

pub fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
    let text = uri.as_str();
    let rest = text.strip_prefix("file://")?;
    let raw_path = format!("/{}", rest.strip_prefix('/')?);
    if raw_path.contains(['?', '#']) {
        return None;
    }
    let decoded = percent_decode(&raw_path)?;
    #[cfg(windows)]
    {
        let stripped = decoded.strip_prefix('/').unwrap_or(&decoded);
        return Some(PathBuf::from(stripped.replace('/', "\\")));
    }
    #[cfg(not(windows))]
    Some(PathBuf::from(decoded))
}

pub fn path_to_uri(path: &Path) -> Option<Uri> {
    let absolute = if path.is_absolute() {
        normalize_absolute(path)
    } else {
        path.canonicalize().unwrap_or_else(|_| {
            let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
            normalize_absolute(&base.join(path))
        })
    };
    let mut text = absolute.to_string_lossy().replace('\\', "/");
    if !text.starts_with('/') {
        text = format!("/{text}");
    }
    Uri::from_str(&format!("file://{}", percent_encode_path(&text))).ok()
}

fn normalize_absolute(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_value(bytes[index + 1])?;
            let lo = hex_value(bytes[index + 2])?;
            out.push((hi << 4) | lo);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_path(input: &str) -> String {
    let mut out = String::new();
    for byte in input.as_bytes() {
        let unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~' | b':');
        if unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn position_to_lsp(file: &SourceFile, offset: u32) -> Position {
    let pos = file.utf16_position(offset);
    Position::new(pos.line, pos.col_utf16)
}

pub fn text_range_to_lsp(file: &SourceFile, range: TextRange) -> Range {
    Range::new(
        position_to_lsp(file, range.start),
        position_to_lsp(file, range.end),
    )
}

pub fn lsp_range_to_text(file: &SourceFile, range: Range) -> TextRange {
    let start = file.offset_from_utf16(Utf16Pos {
        line: range.start.line,
        col_utf16: range.start.character,
    });
    let end = file.offset_from_utf16(Utf16Pos {
        line: range.end.line,
        col_utf16: range.end.character,
    });
    TextRange::new(start.min(end), start.max(end))
}

pub fn severity_to_lsp(severity: Severity) -> lsp_types::DiagnosticSeverity {
    match severity {
        Severity::Error => lsp_types::DiagnosticSeverity::ERROR,
        Severity::Warning => lsp_types::DiagnosticSeverity::WARNING,
        Severity::Note => lsp_types::DiagnosticSeverity::INFORMATION,
        Severity::Info => lsp_types::DiagnosticSeverity::HINT,
    }
}

pub fn diagnostic_to_lsp<F>(
    diagnostic: &Diagnostic,
    primary_file: &SourceFile,
    mut file_lookup: F,
) -> lsp_types::Diagnostic
where
    F: FnMut(sast_source::FileId) -> Option<(SourceFile, Uri)>,
{
    let primary = diagnostic
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Primary && label.span.file_id == primary_file.id())
        .or_else(|| {
            diagnostic
                .labels
                .iter()
                .find(|label| label.style == LabelStyle::Primary)
        })
        .or_else(|| diagnostic.labels.first());
    let range = primary.map_or_else(
        || Range::new(Position::new(0, 0), Position::new(0, 0)),
        |label| {
            if label.span.file_id == primary_file.id() {
                text_range_to_lsp(primary_file, label.span.range)
            } else if let Some((file, _)) = file_lookup(label.span.file_id) {
                text_range_to_lsp(&file, label.span.range)
            } else {
                Range::new(Position::new(0, 0), Position::new(0, 0))
            }
        },
    );

    let mut message = diagnostic.message.clone();
    if let Some(help) = &diagnostic.help {
        message.push_str("\nhelp: ");
        message.push_str(help);
    }
    for note in &diagnostic.notes {
        message.push_str("\nnote: ");
        message.push_str(note);
    }

    let mut related_information = Vec::new();
    for label in diagnostic
        .labels
        .iter()
        .filter(|label| label.style == LabelStyle::Secondary)
    {
        let (file, uri) = if label.span.file_id == primary_file.id() {
            match path_to_uri(Path::new(primary_file.name())) {
                Some(uri) => (primary_file.clone(), uri),
                None => continue,
            }
        } else {
            match file_lookup(label.span.file_id) {
                Some(pair) => pair,
                None => continue,
            }
        };
        related_information.push(DiagnosticRelatedInformation {
            location: Location {
                uri,
                range: text_range_to_lsp(&file, label.span.range),
            },
            message: label.message.clone(),
        });
    }

    lsp_types::Diagnostic {
        range,
        severity: Some(severity_to_lsp(diagnostic.severity)),
        code: Some(NumberOrString::String(diagnostic.code.to_string())),
        code_description: None,
        source: Some("sast".to_string()),
        message,
        related_information: (!related_information.is_empty()).then_some(related_information),
        tags: None,
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sast_source::FileId;

    #[test]
    fn uri_path_round_trip_unix_unicode_and_spaces() {
        let path = Path::new("/tmp/sas files/日本語/テスト.sas");
        let uri = path_to_uri(path).expect("uri");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(path));
        assert!(uri.as_str().contains("%E6%97%A5"));
        assert!(uri.as_str().contains("%20"));
    }

    #[test]
    fn uri_decodes_windows_drive_path() {
        let uri = Uri::from_str("file:///C:/Users/test%20user/a.sas").expect("uri");
        let path = uri_to_path(&uri).expect("path");
        #[cfg(windows)]
        assert_eq!(path, PathBuf::from("C:\\Users\\test user\\a.sas"));
        #[cfg(not(windows))]
        assert_eq!(path, PathBuf::from("/C:/Users/test user/a.sas"));
    }

    #[test]
    fn rejects_non_file_and_malformed_percent_encoding() {
        assert!(uri_to_path(&Uri::from_str("https://example.com/a").unwrap()).is_none());
        assert_eq!(percent_decode("%zz"), None);
    }

    #[test]
    fn utf16_range_round_trip() {
        let file = SourceFile::new(FileId(0), "x.sas", "a日本🙂\r\nb");
        let range = TextRange::new(1, 7);
        let lsp = text_range_to_lsp(&file, range);
        assert_eq!(lsp_range_to_text(&file, lsp), range);
    }
}
