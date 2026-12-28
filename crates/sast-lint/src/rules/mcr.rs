use std::collections::BTreeSet;

use sast_source::{Fix, FixApplicability, TextEdit, TextRange, TextSpan};
use sast_syntax::ast::{Expr, LiteralKind, ProgramItem, Stmt};
use sast_syntax::{MacroDefCst, MacroStmtCst, ProgramItemCst, StmtCst, TokenKind};

use super::helpers::{unquote_sas_string, walk_stmt};
use crate::RuleMeta;
use crate::engine::LintContext;
use crate::{FileRole, analyze_macro_def};

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    match meta.id {
        "MCR101" => mcr101(meta, ctx),
        "MCR102" => mcr102(meta, ctx),
        "MCR103" => mcr103(meta, ctx),
        "MCR104" => mcr104(meta, ctx),
        "MCR105" => mcr105(meta, ctx),
        "MCR301" => mcr301(meta, ctx),
        "MCR302" => mcr302(meta, ctx),
        "MCR303" => mcr303(meta, ctx),
        "MCR304" => mcr304(meta, ctx),
        "MCR305" => mcr305(meta, ctx),
        _ => {}
    }
}
fn report(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, span: TextSpan) {
    ctx.report(meta, span, meta.summary);
}
fn macro_tokens(stmt: &MacroStmtCst) -> &Vec<sast_syntax::Token> {
    match stmt {
        MacroStmtCst::Let(node)
        | MacroStmtCst::Put(node)
        | MacroStmtCst::Local(node)
        | MacroStmtCst::Global(node)
        | MacroStmtCst::Call(node)
        | MacroStmtCst::Directive(node)
        | MacroStmtCst::Generic(node) => &node.tokens,
    }
}
fn mcr101(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    fn scan_items(items: &[ProgramItem], nested: bool, spans: &mut Vec<TextSpan>) {
        for item in items {
            match item {
                ProgramItem::MacroDef(def) => {
                    if nested {
                        spans.push(def.span);
                    }
                    scan_items(&def.body, true, spans);
                }
                ProgramItem::DataStep(step) => scan_stmts(&step.body, nested, spans),
                _ => {}
            }
        }
    }
    fn scan_stmts(stmts: &[Stmt], nested: bool, spans: &mut Vec<TextSpan>) {
        for stmt in stmts {
            match stmt {
                Stmt::MacroDef(def) => {
                    if nested {
                        spans.push(def.span);
                    }
                    scan_items(&def.body, true, spans);
                }
                Stmt::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    if let Some(stmt) = then_branch {
                        scan_stmts(std::slice::from_ref(stmt), nested, spans);
                    }
                    if let Some(stmt) = else_branch {
                        scan_stmts(std::slice::from_ref(stmt), nested, spans);
                    }
                }
                Stmt::DoBlock { body, .. }
                | Stmt::DoIterative { body, .. }
                | Stmt::DoValueList { body, .. }
                | Stmt::DoOver { body, .. }
                | Stmt::DoWhile { body, .. }
                | Stmt::DoUntil { body, .. } => {
                    scan_stmts(body, nested, spans);
                }
                _ => {}
            }
        }
    }
    let mut spans = Vec::new();
    scan_items(&ctx.input.ast.items, false, &mut spans);
    for span in spans {
        report(ctx, meta, span);
    }
}

#[derive(Default)]
struct SymputHits {
    legacy: Vec<TextSpan>,
    missing_scope: Vec<TextSpan>,
}

fn valid_symputx_scope(args: &[Expr]) -> bool {
    if args.len() < 3 {
        return false;
    }
    let Expr::Literal {
        kind: LiteralKind::String(raw),
        ..
    } = &args[2]
    else {
        return false;
    };
    unquote_sas_string(raw)
        .is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "l" | "g" | "f"))
}

fn scan_symput_stmts(stmts: &[Stmt], in_macro: bool, hits: &mut SymputHits) {
    for stmt in stmts {
        walk_stmt(stmt, &mut |stmt| match stmt {
            Stmt::Call {
                routine,
                args,
                span,
            } => {
                let routine = routine.raw.to_ascii_lowercase();
                if matches!(routine.as_str(), "symput" | "symputn") {
                    hits.legacy.push(*span);
                }
                if in_macro && routine == "symputx" && !valid_symputx_scope(args) {
                    hits.missing_scope.push(*span);
                }
            }
            Stmt::MacroDef(def) => scan_symput_items(&def.body, true, hits),
            _ => {}
        });
    }
}

fn scan_symput_items(items: &[ProgramItem], in_macro: bool, hits: &mut SymputHits) {
    for item in items {
        match item {
            ProgramItem::MacroDef(def) => scan_symput_items(&def.body, true, hits),
            ProgramItem::DataStep(step) => scan_symput_stmts(&step.body, in_macro, hits),
            _ => {}
        }
    }
}

fn symput_hits(ctx: &LintContext<'_>) -> SymputHits {
    let mut hits = SymputHits::default();
    scan_symput_items(&ctx.input.ast.items, false, &mut hits);
    hits.legacy
        .sort_by_key(|span| (span.range.start, span.range.end));
    hits.legacy.dedup();
    hits.missing_scope
        .sort_by_key(|span| (span.range.start, span.range.end));
    hits.missing_scope.dedup();
    hits
}

fn mcr103(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    for span in symput_hits(ctx).legacy {
        report(ctx, meta, span);
    }
}

fn mcr104(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    for span in symput_hits(ctx).missing_scope {
        report(ctx, meta, span);
    }
}

fn mcr105(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let duplicates = ctx
        .workspace()
        .duplicates_in_file(ctx.input.file_id)
        .into_iter()
        .map(|(dup, first)| {
            (
                dup.def_span,
                dup.raw_name.clone(),
                first.def_span,
                first.raw_name.clone(),
            )
        })
        .collect::<Vec<_>>();
    for (dup_span, dup_name, first_span, first_name) in duplicates {
        ctx.report_with_secondary(
            meta,
            dup_span,
            format!("duplicate %macro definition `%{dup_name}`"),
            first_span,
            format!("macro `%{first_name}` first defined here"),
        );
    }
}

fn collect_stmt_macro_defs<'a>(stmt: &'a StmtCst, out: &mut Vec<&'a MacroDefCst>) {
    match stmt {
        StmtCst::MacroDef(def) => {
            out.push(def);
            collect_macro_defs(&def.body, out);
        }
        StmtCst::If(node) => {
            if let Some(stmt) = &node.then_branch {
                collect_stmt_macro_defs(stmt, out);
            }
            if let Some(stmt) = &node.else_branch {
                collect_stmt_macro_defs(stmt, out);
            }
        }
        StmtCst::Do(node) => {
            for stmt in &node.body {
                collect_stmt_macro_defs(stmt, out);
            }
        }
        StmtCst::Select(node) => {
            for when in &node.when_clauses {
                if let Some(stmt) = &when.stmt {
                    collect_stmt_macro_defs(stmt, out);
                }
            }
            if let Some(otherwise) = &node.otherwise
                && let Some(stmt) = &otherwise.stmt
            {
                collect_stmt_macro_defs(stmt, out);
            }
        }
        _ => {}
    }
}
fn collect_macro_defs<'a>(items: &'a [ProgramItemCst], out: &mut Vec<&'a MacroDefCst>) {
    for item in items {
        match item {
            ProgramItemCst::MacroDef(def) => {
                out.push(def);
                collect_macro_defs(&def.body, out);
            }
            ProgramItemCst::DataStep(step) => {
                for stmt in &step.body {
                    collect_stmt_macro_defs(stmt, out);
                }
            }
            _ => {}
        }
    }
}
pub(super) fn macro_defs<'a>(ctx: &'a LintContext<'_>) -> Vec<&'a MacroDefCst> {
    let mut out = Vec::new();
    collect_macro_defs(&ctx.input.cst.items, &mut out);
    out
}
fn collect_macro_stmts_in_def<'a>(def: &'a MacroDefCst, out: &mut Vec<&'a MacroStmtCst>) {
    for item in &def.body {
        match item {
            ProgramItemCst::MacroStmt(stmt) => out.push(stmt),
            ProgramItemCst::DataStep(step) => {
                for stmt in &step.body {
                    if let StmtCst::Macro(macro_stmt) = stmt {
                        out.push(macro_stmt);
                    }
                }
            }
            _ => {}
        }
    }
}
fn macro_def_summary(
    ctx: &LintContext<'_>,
    def: &MacroDefCst,
    lexed: &sast_syntax::LexResult,
) -> crate::MacroDefSummary {
    let def_span = def
        .name
        .as_ref()
        .map_or(def.macro_kw.range, |token| token.range);
    if let Some(summary) = ctx
        .workspace()
        .defs_for_file(ctx.input.file_id)
        .into_iter()
        .find(|summary| summary.def_span.range == def_span)
    {
        return summary.clone();
    }
    analyze_macro_def(
        ctx.input.file_id,
        FileRole::Target,
        ctx.input.source,
        def,
        lexed,
    )
}

fn mcr102(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    let lexed = ctx.shared_lexed();
    for def in macro_defs(ctx) {
        let summary = macro_def_summary(ctx, def, &lexed);
        let mut declared = summary
            .params
            .iter()
            .map(|param| param.name.clone())
            .collect::<BTreeSet<_>>();
        let mut macro_stmts = Vec::new();
        collect_macro_stmts_in_def(def, &mut macro_stmts);
        for stmt in &macro_stmts {
            if matches!(stmt, MacroStmtCst::Local(_) | MacroStmtCst::Global(_)) {
                for token in macro_tokens(stmt) {
                    if token.kind == TokenKind::Ident {
                        declared.insert(token.text(&ctx.input.cst.source).to_ascii_lowercase());
                    }
                }
            }
        }
        for stmt in macro_stmts {
            let MacroStmtCst::Let(node) = stmt else {
                continue;
            };
            let tokens = &node.tokens;
            for index in 1..tokens.len() {
                let token = &tokens[index];
                if token.kind != TokenKind::Ident {
                    continue;
                }
                let dynamic = tokens[..index]
                    .iter()
                    .next_back()
                    .is_some_and(|prior| prior.kind == TokenKind::MacroAmp);
                let name = token.text(&ctx.input.cst.source).to_ascii_lowercase();
                if !dynamic && !declared.contains(&name) && !name.starts_with("sys") {
                    spans.push(TextSpan::raw(ctx.input.file_id, token.range));
                }
                break;
            }
        }
    }
    for span in spans {
        report(ctx, meta, span);
    }
}

fn mcr301(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut hits = Vec::new();
    for def in macro_defs(ctx) {
        if let (Some(mend), Some(name), None) = (&def.mend_kw, &def.name, &def.mend_name) {
            hits.push((
                TextSpan::raw(ctx.input.file_id, mend.range),
                mend.range.end,
                name.text(&ctx.input.cst.source).to_string(),
            ));
        }
    }
    for (span, insert_at, name) in hits {
        ctx.report_with_fix(
            meta,
            span,
            meta.summary,
            Fix {
                message: "add macro name after %mend".into(),
                applicability: FixApplicability::Safe,
                edits: vec![TextEdit {
                    file_id: ctx.input.file_id,
                    range: TextRange::empty(insert_at),
                    replacement: format!(" {name}"),
                }],
            },
        );
    }
}

fn mcr302(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let spans = macro_defs(ctx)
        .into_iter()
        .filter_map(|def| {
            (!def
                .header_tokens
                .iter()
                .any(|token| token.kind == TokenKind::LParen))
            .then_some(TextSpan::raw(ctx.input.file_id, def.macro_kw.range))
        })
        .collect::<Vec<_>>();
    for span in spans {
        report(ctx, meta, span);
    }
}

fn macro_header_option_tokens(def: &MacroDefCst) -> &[sast_syntax::Token] {
    let Some(open_index) = def
        .header_tokens
        .iter()
        .position(|token| token.kind == TokenKind::LParen)
    else {
        return &def.header_tokens;
    };
    let mut depth = 0usize;
    for (index, token) in def.header_tokens[open_index..].iter().enumerate() {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return &def.header_tokens[open_index + index + 1..];
                }
            }
            _ => {}
        }
    }
    &[]
}

fn macro_has_description_option(def: &MacroDefCst, source: &str) -> bool {
    let options = macro_header_option_tokens(def);
    let Some(slash_index) = options
        .iter()
        .position(|token| token.kind == TokenKind::Slash)
    else {
        return false;
    };
    options[slash_index + 1..].windows(3).any(|window| {
        window[0].kind == TokenKind::Ident
            && window[1].kind == TokenKind::Eq
            && window[2].kind == TokenKind::String
            && matches!(
                window[0].text(source).to_ascii_lowercase().as_str(),
                "des" | "description"
            )
            && unquote_sas_string(window[2].text(source))
                .is_some_and(|value| !value.trim().is_empty())
    })
}

fn mcr303(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    for edit in crate::formatter::pass::macro_var_dot_edits(
        ctx.input.source,
        ctx.input.file_id,
        ctx.lexed(),
        ctx.format_guards(),
        &ctx.config.style,
    ) {
        ctx.report_with_fix(
            meta,
            TextSpan::raw(edit.file_id, edit.range),
            meta.summary,
            Fix {
                message: "terminate macro variable reference with '.'".into(),
                applicability: FixApplicability::Safe,
                edits: vec![edit],
            },
        );
    }
}

fn mcr305(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let spans = macro_defs(ctx)
        .into_iter()
        .filter(|def| !macro_has_description_option(def, &ctx.input.cst.source))
        .map(|def| {
            TextSpan::raw(
                ctx.input.file_id,
                def.name
                    .as_ref()
                    .map_or(def.macro_kw.range, |token| token.range),
            )
        })
        .collect::<Vec<_>>();
    for span in spans {
        report(ctx, meta, span);
    }
}

fn mcr304(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let skip_on_macro_calls = ctx
        .config
        .option_bool("MCR304", "skip_on_macro_calls", true);
    let lexed = ctx.shared_lexed();
    let mut hits = Vec::new();
    for def in macro_defs(ctx) {
        let summary = macro_def_summary(ctx, def, &lexed);
        if summary.params.is_empty() || summary.has_dynamic_escape {
            continue;
        }
        let transitive = ctx
            .workspace()
            .resolve_transitive_reads(&summary.called_macros);
        if transitive.has_opaque_call && skip_on_macro_calls {
            continue;
        }
        for param in &summary.params {
            if !summary.used_vars.contains(&param.name)
                && !transitive.implicit_reads.contains(&param.name)
            {
                hits.push((param.span, param.raw_name.clone()));
            }
        }
    }
    for (span, raw_name) in hits {
        ctx.report(meta, span, format!("unused macro parameter `{raw_name}`"));
    }
}
