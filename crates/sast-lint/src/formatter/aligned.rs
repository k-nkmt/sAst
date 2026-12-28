use sast_syntax::ProgramCst;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct AlignedBlock {
    pub start_line: usize,
    pub end_line: usize,
}

fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset.min(source.len())];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, str::len);
    (line, col)
}

pub fn detect_aligned_blocks(source: &str, _cst: &ProgramCst) -> Vec<AlignedBlock> {
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        let kind = line_kind(lines[start]);
        if kind == Kind::Other {
            start += 1;
            continue;
        }
        let mut end = start;
        let mut padded = has_alignment_padding(lines[start], kind);
        while end + 1 < lines.len()
            && line_kind(lines[end + 1]) == kind
            && marker_column(lines[end + 1], kind) == marker_column(lines[start], kind)
        {
            end += 1;
            padded |= has_alignment_padding(lines[end], kind);
        }
        if end > start && padded {
            blocks.push(AlignedBlock {
                start_line: start + 1,
                end_line: end + 1,
            });
        }
        start = end.max(start + 1);
    }
    blocks
}

#[derive(Copy, Clone, Eq, PartialEq)]
enum Kind {
    Assign,
    Branch,
    Other,
}
fn line_kind(line: &str) -> Kind {
    let t = line.trim_start().to_ascii_lowercase();
    if t.starts_with("if ") || t.starts_with("else") {
        Kind::Branch
    } else if t.contains('=') && !t.starts_with('*') {
        Kind::Assign
    } else {
        Kind::Other
    }
}
fn marker_column(line: &str, kind: Kind) -> Option<usize> {
    let lower = line.to_ascii_lowercase();
    if kind == Kind::Assign {
        line.find('=')
    } else {
        lower
            .find("then")
            .or_else(|| line.find('='))
            .or_else(|| line.find(';'))
    }
}
fn has_alignment_padding(line: &str, kind: Kind) -> bool {
    if let Some(col) = marker_column(line, kind)
        && col >= 2
        && line.as_bytes().get(col.saturating_sub(1)) == Some(&b' ')
        && line.as_bytes().get(col.saturating_sub(2)) == Some(&b' ')
    {
        return true;
    }
    kind == Kind::Branch && line.starts_with("     ")
}

pub fn line_in_blocks(blocks: &[AlignedBlock], line: usize) -> bool {
    blocks
        .iter()
        .any(|block| block.start_line <= line && line <= block.end_line)
}

pub fn offset_line(source: &str, offset: usize) -> usize {
    line_col(source, offset).0
}
