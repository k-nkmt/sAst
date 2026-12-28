use std::sync::Arc;

use crate::{FileId, TextRange};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct LineCol {
    pub line: u32,
    pub col_bytes: u32,
    pub col_chars: u32,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Utf16Pos {
    pub line: u32,
    pub col_utf16: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineIndex {
    line_starts: Vec<u32>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        let bytes = text.as_bytes();
        for (index, byte) in bytes.iter().copied().enumerate() {
            if byte == b'\n' || (byte == b'\r' && bytes.get(index + 1) != Some(&b'\n')) {
                line_starts.push((index + 1).min(u32::MAX as usize) as u32);
            }
        }
        Self { line_starts }
    }

    pub fn line_col(&self, text: &str, offset: u32) -> LineCol {
        let offset = clamp_to_char_boundary(text, offset);
        let line = self.line_zero_based(offset);
        let line_start = self.line_starts[line] as usize;
        let next_line_start = self.line_starts.get(line + 1).map(|start| *start as usize);
        let line_end = logical_line_end(text, line_start, next_line_start);
        let effective_offset = offset.min(line_end).max(line_start);
        let line_text = &text[line_start..effective_offset];

        LineCol {
            line: line as u32 + 1,
            col_bytes: line_text.len() as u32 + 1,
            col_chars: line_text.chars().count() as u32 + 1,
        }
    }

    pub fn utf16_position(&self, text: &str, offset: u32) -> Utf16Pos {
        let offset = clamp_to_char_boundary(text, offset);
        let line = self.line_zero_based(offset);
        let line_start = self.line_starts[line] as usize;
        let next_line_start = self.line_starts.get(line + 1).map(|start| *start as usize);
        let line_end = logical_line_end(text, line_start, next_line_start);
        let effective_offset = offset.min(line_end).max(line_start);
        let col_utf16 = text[line_start..effective_offset]
            .chars()
            .map(char::len_utf16)
            .sum::<usize>();

        Utf16Pos {
            line: line as u32,
            col_utf16: col_utf16 as u32,
        }
    }

    pub fn offset_from_utf16(&self, text: &str, pos: Utf16Pos) -> u32 {
        if pos.line as usize >= self.line_starts.len() {
            return text.len().min(u32::MAX as usize) as u32;
        }
        let line_start = self.line_starts[pos.line as usize] as usize;
        let next_line_start = self
            .line_starts
            .get(pos.line as usize + 1)
            .map(|start| *start as usize);
        let line_end = logical_line_end(text, line_start, next_line_start);
        let mut utf16_col = 0u32;
        for (rel, ch) in text[line_start..line_end].char_indices() {
            if utf16_col >= pos.col_utf16 {
                return (line_start + rel).min(u32::MAX as usize) as u32;
            }
            let width = ch.len_utf16() as u32;
            if utf16_col + width > pos.col_utf16 {
                return (line_start + rel).min(u32::MAX as usize) as u32;
            }
            utf16_col += width;
        }
        line_end.min(u32::MAX as usize) as u32
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    pub fn line_range(&self, text: &str, line_zero_based: usize) -> Option<TextRange> {
        let start = *self.line_starts.get(line_zero_based)? as usize;
        let next_start = self
            .line_starts
            .get(line_zero_based + 1)
            .map(|start| *start as usize);
        let end = next_start.unwrap_or(text.len()).min(text.len());
        Some(TextRange::new(start as u32, end as u32))
    }

    fn line_zero_based(&self, offset: usize) -> usize {
        self.line_starts
            .partition_point(|line_start| *line_start as usize <= offset)
            .saturating_sub(1)
    }
}

#[derive(Clone, Debug)]
pub struct SourceFile {
    id: FileId,
    name: String,
    text: Arc<str>,
    line_index: LineIndex,
}

impl SourceFile {
    pub fn new(id: FileId, name: impl Into<String>, text: impl Into<Arc<str>>) -> Self {
        let text = text.into();
        let line_index = LineIndex::new(&text);
        Self {
            id,
            name: name.into(),
            text,
            line_index,
        }
    }

    pub fn id(&self) -> FileId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn arc_text(&self) -> Arc<str> {
        Arc::clone(&self.text)
    }

    pub fn line_index(&self) -> &LineIndex {
        &self.line_index
    }

    pub fn line_col(&self, offset: u32) -> LineCol {
        self.line_index.line_col(&self.text, offset)
    }

    pub fn utf16_position(&self, offset: u32) -> Utf16Pos {
        self.line_index.utf16_position(&self.text, offset)
    }

    pub fn offset_from_utf16(&self, pos: Utf16Pos) -> u32 {
        self.line_index.offset_from_utf16(&self.text, pos)
    }

    pub fn slice(&self, range: TextRange) -> &str {
        range.slice(&self.text)
    }
}

#[derive(Clone, Debug, Default)]
pub struct SourceDb {
    files: Vec<SourceFile>,
}

impl SourceDb {
    pub fn new() -> Self {
        Self { files: Vec::new() }
    }

    pub fn add_file(&mut self, name: impl Into<String>, text: impl Into<Arc<str>>) -> FileId {
        let id = FileId(self.files.len() as u32);
        self.files.push(SourceFile::new(id, name, text));
        id
    }

    pub fn get(&self, file_id: FileId) -> Option<&SourceFile> {
        self.files.get(file_id.0 as usize)
    }

    pub fn iter(&self) -> impl Iterator<Item = &SourceFile> {
        self.files.iter()
    }
}

fn clamp_to_char_boundary(text: &str, offset: u32) -> usize {
    let mut offset = (offset as usize).min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn logical_line_end(text: &str, line_start: usize, next_line_start: Option<usize>) -> usize {
    let mut end = next_line_start.unwrap_or(text.len()).min(text.len());
    if end > line_start && text.as_bytes()[end - 1] == b'\n' {
        end -= 1;
        if end > line_start && text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
    } else if end > line_start && text.as_bytes()[end - 1] == b'\r' {
        end -= 1;
    }
    end
}
