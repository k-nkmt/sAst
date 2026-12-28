use sast_source::{Fix, FixApplicability, TextEdit, TextRange, TextSpan};
use sast_syntax::{TokenKind, TriviaKind};

use crate::RuleMeta;
use crate::engine::LintContext;

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    match meta.id {
        "HYG101" => hyg101(meta, ctx),
        "HYG501" => hyg501(meta, ctx),
        "HYG502" => hyg502(meta, ctx),
        "HYG503" => hyg503(meta, ctx),
        "HYG504" => hyg504(meta, ctx),
        _ => {}
    }
}
fn span(ctx: &LintContext<'_>, start: usize, end: usize) -> TextSpan {
    TextSpan::raw(ctx.input.file_id, TextRange::new(start as u32, end as u32))
}
fn report(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, sp: TextSpan) {
    ctx.report(meta, sp, meta.summary)
}
fn fix(
    ctx: &mut LintContext<'_>,
    meta: &'static RuleMeta,
    sp: TextSpan,
    range: TextRange,
    replacement: String,
    message: &str,
) {
    ctx.report_with_fix(
        meta,
        sp,
        meta.summary,
        Fix {
            message: message.into(),
            applicability: FixApplicability::Safe,
            edits: vec![TextEdit {
                file_id: ctx.input.file_id,
                range,
                replacement,
            }],
        },
    )
}

fn hyg101(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let excluded = ctx.excluded_ranges().clone();
    let ignore = ctx
        .config
        .option_bool(meta.id, "ignore_strings_and_comments", true);
    for (offset, ch) in ctx.input.source.char_indices() {
        if offset == 0 && ch == '\u{feff}' {
            continue;
        }
        if !matches!(
            ch,
            '\u{3000}' | '\u{200b}'..='\u{200d}' | '\u{a0}' | '\u{feff}'
        ) {
            continue;
        }
        let off = offset as u32;
        if excluded
            .datalines
            .iter()
            .any(|r| r.start <= off && off < r.end)
        {
            continue;
        }
        if ignore
            && (excluded
                .strings
                .iter()
                .any(|r| r.start <= off && off < r.end)
                || excluded
                    .comments
                    .iter()
                    .any(|r| r.start <= off && off < r.end))
        {
            continue;
        }
        report(ctx, meta, span(ctx, offset, offset + ch.len_utf8()))
    }
}

fn line_segments(source: &str) -> Vec<(usize, &str, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            out.push((start, &source[start..i], i + 1));
            start = i + 1
        }
    }
    if start < source.len() {
        out.push((start, &source[start..], source.len()))
    }
    out
}
fn excluded_at(excluded: &super::helpers::ExcludedRanges, offset: u32) -> bool {
    excluded
        .datalines
        .iter()
        .chain(&excluded.strings)
        .any(|r| r.start <= offset && offset < r.end)
}
fn hyg501(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let excluded = ctx.excluded_ranges().clone();
    let mut hits = Vec::new();
    for (start, line, _) in line_segments(ctx.input.source) {
        let content_end = line.len().saturating_sub(usize::from(line.ends_with('\r')));
        let mut trim = content_end;
        while trim > 0 && matches!(line.as_bytes()[trim - 1], b' ' | b'\t') {
            trim -= 1
        }
        if trim < content_end {
            let ws_start = start + trim;
            if !excluded_at(&excluded, ws_start as u32) {
                hits.push((start + trim, start + content_end))
            }
        }
    }
    for (a, b) in hits {
        let sp = span(ctx, a, b);
        fix(
            ctx,
            meta,
            sp,
            TextRange::new(a as u32, b as u32),
            String::new(),
            "delete trailing whitespace",
        )
    }
}
fn hyg502(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let excluded = ctx.excluded_ranges().clone();
    let width = ctx.config.style.indent_width;
    let mut hits = Vec::new();
    for (start, line, _) in line_segments(ctx.input.source) {
        for (i, b) in line.bytes().enumerate() {
            if b == b'\t' {
                let off = start + i;
                if !excluded_at(&excluded, off as u32) {
                    hits.push((off, off + 1))
                }
                continue;
            }
            if b != b' ' {
                break;
            }
        }
    }
    for (a, b) in hits {
        let sp = span(ctx, a, b);
        fix(
            ctx,
            meta,
            sp,
            TextRange::new(a as u32, b as u32),
            " ".repeat(width),
            "replace leading tab with spaces",
        )
    }
}
fn hyg503(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let excluded = ctx.excluded_ranges().clone();
    let bytes = ctx.input.source.as_bytes();
    let mut crlf = Vec::new();
    let mut lf = Vec::new();
    for i in 0..bytes.len() {
        if bytes[i] != b'\n' || ctx.format_guards().off_at(i as u32) {
            continue;
        }
        if i > 0 && bytes[i - 1] == b'\r' {
            if !excluded
                .datalines
                .iter()
                .any(|r| r.start <= i as u32 && (i as u32) < r.end)
            {
                crlf.push(i)
            }
        } else if !excluded
            .datalines
            .iter()
            .any(|r| r.start <= i as u32 && (i as u32) < r.end)
        {
            lf.push(i)
        }
    }
    if crlf.is_empty() || lf.is_empty() {
        return;
    }
    let normalize_to_lf = lf.len() >= crlf.len();
    let minority = if normalize_to_lf { &crlf } else { &lf };
    let first = minority[0];
    let sp = span(ctx, first.saturating_sub(1), first + 1);
    let edits = if normalize_to_lf {
        crlf.iter()
            .map(|i| TextEdit {
                file_id: ctx.input.file_id,
                range: TextRange::new(*i as u32 - 1, *i as u32),
                replacement: String::new(),
            })
            .collect()
    } else {
        lf.iter()
            .map(|i| TextEdit {
                file_id: ctx.input.file_id,
                range: TextRange::empty(*i as u32),
                replacement: "\r".into(),
            })
            .collect()
    };
    ctx.report_with_fix(
        meta,
        sp,
        meta.summary,
        Fix {
            message: "normalize line endings".into(),
            applicability: FixApplicability::Safe,
            edits,
        },
    )
}
fn hyg504(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let lexed = ctx.shared_lexed();
    let mut spans = Vec::new();
    for token in lexed.tokens.iter().filter(|t| t.kind != TokenKind::Eof) {
        for trivia in token.leading_trivia.iter().chain(&token.trailing_trivia) {
            if trivia.kind == TriviaKind::LineStmtComment {
                spans.push(TextSpan::raw(ctx.input.file_id, trivia.range))
            }
        }
    }
    for sp in spans {
        report(ctx, meta, sp)
    }
}
