use sast_source::TextSpan;
use sast_syntax::{MacroStmtCst, Token, TokenKind};

use crate::RuleMeta;
use crate::engine::LintContext;

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let prefix = ctx
        .config
        .option_string(meta.id, "prefix")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let suffix = ctx
        .config
        .option_string(meta.id, "suffix")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if prefix.is_empty() && suffix.is_empty() {
        return;
    }
    let mut spans = Vec::new();
    let mut check_name = |token: &Token| {
        let name = token.text(ctx.input.source).to_ascii_lowercase();
        if !name.starts_with(&prefix) || !name.ends_with(&suffix) {
            spans.push(TextSpan::raw(ctx.input.file_id, token.range));
        }
    };
    if meta.id == "NAM301" {
        for def in super::mcr::macro_defs(ctx) {
            if let Some(name) = &def.name {
                check_name(name);
            }
        }
    } else {
        let mut statements = Vec::new();
        super::cmp::collect_macro_stmt_nodes(&ctx.input.cst.items, &mut statements);
        for stmt in statements {
            let node = match (meta.id, stmt) {
                ("NAM302", MacroStmtCst::Local(node)) | ("NAM303", MacroStmtCst::Global(node)) => {
                    node
                }
                _ => continue,
            };
            let Some((_, mut names)) = node.tokens.split_first() else {
                continue;
            };
            if let [slash, option, rest @ ..] = names
                && slash.kind == TokenKind::Slash
                && option.is_keyword(ctx.input.source, "readonly")
            {
                names = rest;
            }
            // Stop before a / readonly value and skip names built from macro references.
            let names = names
                .split(|t| matches!(t.kind, TokenKind::Eq | TokenKind::Semi))
                .next()
                .unwrap_or_default();
            for group in names.chunk_by(Token::is_adjacent_to) {
                if let [name] = group
                    && name.kind == TokenKind::Ident
                {
                    check_name(name);
                }
            }
        }
    }
    for span in spans {
        ctx.report(meta, span, meta.summary);
    }
}
