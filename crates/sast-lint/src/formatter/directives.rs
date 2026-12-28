use sast_source::TextRange;
use sast_syntax::{LexResult, LexerMode, ProgramCst, Token, TriviaKind, lex};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct FmtOffRange {
    pub start: u32,
    pub end: u32,
}

pub fn collect_fmt_off_ranges(source: &str, cst: &ProgramCst) -> Vec<FmtOffRange> {
    let lexed = lex(cst.file_id, source, LexerMode::Program);
    collect_fmt_off_ranges_lexed(source, &lexed)
}

pub(crate) fn collect_fmt_off_ranges_lexed(source: &str, lexed: &LexResult) -> Vec<FmtOffRange> {
    collect_fmt_off_ranges_with_tokens(source, &lexed.tokens)
}

pub fn collect_fmt_off_ranges_with_tokens(source: &str, tokens: &[Token]) -> Vec<FmtOffRange> {
    let mut ranges = Vec::new();
    let mut open = None;
    for token in tokens {
        for trivia in token.leading_trivia.iter().chain(&token.trailing_trivia) {
            if trivia.kind != TriviaKind::BlockComment {
                continue;
            }
            let text = trivia.range.slice(source).to_ascii_lowercase();
            let body = text.trim_start_matches("/*").trim_start();
            if body.starts_with("sast-fmt-off") {
                open = Some(trivia.range.start);
            }
            if body.starts_with("sast-fmt-on")
                && let Some(start) = open.take()
            {
                ranges.push(FmtOffRange {
                    start,
                    end: trivia.range.end,
                });
            }
        }
    }
    if let Some(start) = open {
        ranges.push(FmtOffRange {
            start,
            end: source.len() as u32,
        });
    }
    ranges.sort_by_key(|range| range.start);
    ranges
}

pub fn range_contains(ranges: &[FmtOffRange], range: TextRange) -> bool {
    ranges
        .iter()
        .any(|off| range.start >= off.start && range.end <= off.end)
}
