use std::collections::{BTreeMap, BTreeSet};

use sast_source::{Fix, FixApplicability, TextEdit, TextRange, TextSpan};
use sast_syntax::ast::{
    AssignTarget, BinaryOp, DatasetListItem, DatasetOption, Expr, LiteralKind, ProgramItem, Stmt,
    UnaryOp, VarListItem,
};
use sast_syntax::{ProgramItemCst, StmtCst, TokenKind};

use super::helpers::{
    DeclaredType, extract_numeric_literal, normalize_dataset_name, parse_length_or_attrib_vars,
    walk_stmt, walk_stmt_exprs,
};
use crate::RuleMeta;
use crate::engine::LintContext;

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    match meta.id {
        "DAT001" => dat001(meta, ctx),
        "DAT002" => dat002(meta, ctx),
        "DAT003" => dat003(meta, ctx),
        "DAT101" => dat101(meta, ctx),
        "DAT102" => dat102(meta, ctx),
        "DAT103" => dat103(meta, ctx),
        "DAT104" => dat104(meta, ctx),
        "DAT105" => dat105(meta, ctx),
        "DAT106" => dat106(meta, ctx),
        "DAT107" => dat107(meta, ctx),
        "DAT108" => dat108(meta, ctx),
        "DAT109" => dat109(meta, ctx),
        "DAT110" => dat110(meta, ctx),
        "DAT111" => dat111(meta, ctx),
        "DAT112" => dat112(meta, ctx),
        "DAT113" => dat113(meta, ctx),
        "DAT114" => dat114(meta, ctx),
        "DAT115" => dat115(meta, ctx),
        "DAT116" => dat116(meta, ctx),
        "DAT301" => dat301(meta, ctx),
        "DAT302" => dat302(meta, ctx),
        "DAT303" => dat303(meta, ctx),
        "DAT304" => dat304(meta, ctx),
        "DAT305" => dat305(meta, ctx),
        "DAT306" => dat306(meta, ctx),
        "DAT307" => dat307(meta, ctx),
        "DAT308" => dat308(meta, ctx),
        _ => {}
    }
}

fn report(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, span: TextSpan) {
    ctx.report(meta, span, meta.summary);
}
fn report_many(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, spans: Vec<TextSpan>) {
    for span in spans {
        report(ctx, meta, span);
    }
}
fn text<'a>(ctx: &'a LintContext<'_>, span: TextSpan) -> &'a str {
    &ctx.input.source[span.range.start as usize..span.range.end as usize]
}
fn norm_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}
fn expr_key(ctx: &LintContext<'_>, expr: &Expr) -> String {
    norm_text(text(ctx, expr.span()))
}
fn expr_missing(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Literal {
            kind: LiteralKind::Missing,
            ..
        }
    )
}
fn expr_var(expr: &Expr) -> Option<&str> {
    if let Expr::Var(name) = expr {
        Some(name.raw.as_str())
    } else {
        None
    }
}
fn is_missing_call(expr: &Expr, var: &mut Option<String>) -> bool {
    if let Expr::Call { callee, args, .. } = expr
        && callee.raw.eq_ignore_ascii_case("missing")
        && args.len() == 1
        && let Some(name) = expr_var(&args[0])
    {
        *var = Some(name.to_ascii_lowercase());
        return true;
    }
    false
}
fn collect_and_guards(expr: &Expr, out: &mut BTreeSet<String>) {
    if let Expr::Binary {
        lhs,
        op: BinaryOp::And,
        rhs,
        ..
    } = expr
    {
        collect_and_guards(lhs, out);
        collect_and_guards(rhs, out);
        return;
    }
    let mut var = None;
    match expr {
        Expr::Unary {
            op: UnaryOp::Not,
            operand,
            ..
        } if is_missing_call(operand, &mut var) => {
            out.insert(var.unwrap());
        }
        Expr::Binary { lhs, op, rhs, .. } => {
            let mut missing_var = None;
            if is_missing_call(expr, &mut missing_var) {
                out.insert(missing_var.unwrap());
                return;
            }
            if matches!(op, BinaryOp::Eq)
                && extract_numeric_literal(rhs) == Some(0.0)
                && let Expr::Call { callee, args, .. } = &**lhs
                && callee.raw.eq_ignore_ascii_case("nmiss")
                && args.len() == 1
                && let Some(name) = expr_var(&args[0])
            {
                out.insert(name.to_ascii_lowercase());
            }
            if matches!(op, BinaryOp::Gt | BinaryOp::Ne)
                && expr_missing(rhs)
                && let Some(name) = expr_var(lhs)
            {
                out.insert(name.to_ascii_lowercase());
            }
            if matches!(op, BinaryOp::Lt)
                && expr_missing(lhs)
                && let Some(name) = expr_var(rhs)
            {
                out.insert(name.to_ascii_lowercase());
            }
        }
        Expr::IsNull { lhs, negated, .. } if *negated => {
            if let Some(name) = expr_var(lhs) {
                out.insert(name.to_ascii_lowercase());
            }
        }
        _ => {}
    }
}

fn each_data_step<'a>(ctx: &'a LintContext<'_>) -> Vec<&'a sast_syntax::ast::DataStep> {
    ctx.input
        .ast
        .items
        .iter()
        .filter_map(|item| match item {
            ProgramItem::DataStep(step) => Some(step),
            _ => None,
        })
        .collect()
}

fn dat001(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt_exprs(stmt, &mut |expr| {
                if let Expr::Binary {
                    op: BinaryOp::Div,
                    rhs,
                    ..
                } = expr
                    && extract_numeric_literal(rhs) == Some(0.0)
                {
                    spans.push(expr.span());
                }
            });
        }
    }
    report_many(ctx, meta, spans);
}

fn dat002(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| {
                if let Stmt::If {
                    then_branch,
                    else_branch,
                    span,
                    ..
                } = stmt
                    && (matches!(then_branch.as_deref(), Some(Stmt::Empty { .. }))
                        || matches!(else_branch.as_deref(), Some(Stmt::Empty { .. })))
                {
                    spans.push(*span);
                }
            });
        }
    }
    report_many(ctx, meta, spans);
}

fn dat003(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.cst.items {
        let ProgramItemCst::DataStep(step) = item else {
            continue;
        };
        let mut seen = false;
        for stmt in &step.body {
            if let StmtCst::Where(node) = stmt {
                if seen {
                    let modifier = node.tokens.get(1).is_some_and(|token| {
                        token.is_keyword(&ctx.input.cst.source, "same")
                            || token.is_keyword(&ctx.input.cst.source, "also")
                    });
                    if !modifier {
                        spans.push(TextSpan::raw(ctx.input.file_id, node.where_kw.range));
                    }
                }
                seen = true;
            }
        }
    }
    report_many(ctx, meta, spans);
}

fn dat101(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let lexed = ctx.shared_lexed();
    let mut hits = Vec::new();
    for pair in lexed.tokens.windows(2) {
        let [left, right] = pair else { continue };
        if left.kind == TokenKind::String
            && right.kind == TokenKind::Ident
            && left.is_adjacent_to(right)
            && !matches!(
                right.text(ctx.input.source).to_ascii_lowercase().as_str(),
                "d" | "t" | "dt" | "x" | "b" | "n"
            )
        {
            hits.push((left.range, right.range));
        }
    }
    for (left, right) in hits {
        ctx.report_with_fix(
            meta,
            TextSpan::raw(ctx.input.file_id, TextRange::new(left.start, right.end)),
            meta.summary,
            Fix {
                message: "insert a space".into(),
                applicability: FixApplicability::Safe,
                edits: vec![TextEdit {
                    file_id: ctx.input.file_id,
                    range: TextRange::empty(right.start),
                    replacement: " ".into(),
                }],
            },
        );
    }
}

fn dat102(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let spans = each_data_step(ctx)
        .into_iter()
        .filter(|step| step.outputs.is_empty())
        .map(|step| step.span)
        .collect();
    report_many(ctx, meta, spans);
}

fn dat103(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut hits = Vec::new();
    for item in &ctx.input.ast.items {
        let (missing, span, quit) = match item {
            ProgramItem::DataStep(step) => (!step.has_run, step.span, false),
            ProgramItem::ProcStep(step) => (
                step.terminator.is_none(),
                step.span,
                matches!(
                    step.name.as_ref().map(|n| n.normalized.as_str()),
                    Some("sql" | "datasets")
                ),
            ),
            _ => continue,
        };
        let overlaps_error = ctx.input.parse_diagnostics.iter().any(|diagnostic| {
            diagnostic.labels.iter().any(|label| {
                label.span.range.start < span.range.end && span.range.start < label.span.range.end
            })
        });
        if missing && !overlaps_error {
            hits.push((span, quit));
        }
    }
    for (span, quit) in hits {
        ctx.report_with_fix(
            meta,
            span,
            meta.summary,
            Fix {
                message: "append step terminator".into(),
                applicability: FixApplicability::Safe,
                edits: vec![TextEdit {
                    file_id: ctx.input.file_id,
                    range: TextRange::empty(span.range.end),
                    replacement: if quit { "\nquit;" } else { "\nrun;" }.into(),
                }],
            },
        );
    }
}

fn first_stmt_token(stmt: &StmtCst) -> Option<&sast_syntax::Token> {
    match stmt {
        StmtCst::Assign(n) => n.tokens.first(),
        StmtCst::Sum(n) => n.tokens.first(),
        StmtCst::SubsettingIf(n) => n.tokens.first(),
        StmtCst::If(n) => n.tokens.first(),
        StmtCst::Do(n) => n.tokens.first(),
        StmtCst::Select(n) => n.tokens.first(),
        StmtCst::Leave(n)
        | StmtCst::Continue(n)
        | StmtCst::By(n)
        | StmtCst::Delete(n)
        | StmtCst::Stop(n)
        | StmtCst::Abort(n)
        | StmtCst::Goto(n)
        | StmtCst::Link(n)
        | StmtCst::Return(n)
        | StmtCst::Replace(n)
        | StmtCst::Remove(n)
        | StmtCst::ErrorStmt(n)
        | StmtCst::List(n)
        | StmtCst::Lostcard(n)
        | StmtCst::Run(n)
        | StmtCst::Keep(n)
        | StmtCst::Drop(n)
        | StmtCst::Rename(n)
        | StmtCst::Array(n)
        | StmtCst::Label(n)
        | StmtCst::Length(n)
        | StmtCst::Attrib(n)
        | StmtCst::Input(n)
        | StmtCst::Put(n)
        | StmtCst::File(n)
        | StmtCst::Infile(n) => n.tokens.first(),
        StmtCst::Set(n) | StmtCst::Merge(n) | StmtCst::Modify(n) => n.tokens.first(),
        StmtCst::Where(n) => n.tokens.first(),
        StmtCst::Output(n) => n.tokens.first(),
        StmtCst::Retain(n) => n.tokens.first(),
        StmtCst::Format(n) | StmtCst::Informat(n) => n.tokens.first(),
        StmtCst::Call(n) => n.tokens.first(),
        StmtCst::Datalines(n) => n.tokens.first(),
        StmtCst::MacroDef(n) => n.tokens.first(),
        StmtCst::Generic(n) => n.tokens.first(),
        StmtCst::Error(n) => n.tokens.first(),
        StmtCst::Macro(_) | StmtCst::Empty(_) => None,
    }
}

fn is_global_keyword(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.starts_with("title")
        || lower.starts_with("footnote")
        || matches!(
            lower.as_str(),
            "options" | "option" | "goptions" | "libname" | "filename" | "ods"
        )
}
fn dat104(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.cst.items {
        match item {
            ProgramItemCst::DataStep(step) => {
                for stmt in &step.body {
                    if let Some(token) = first_stmt_token(stmt).filter(|token| {
                        token.kind == TokenKind::Ident
                            && is_global_keyword(token.text(&ctx.input.cst.source))
                    }) {
                        spans.push(TextSpan::raw(ctx.input.file_id, token.range));
                    }
                }
            }
            ProgramItemCst::ProcStep(step) => {
                if let sast_syntax::ProcBodyCst::Generic(statements) = &step.body {
                    for stmt in statements {
                        if let Some(token) = stmt.tokens.first().filter(|token| {
                            token.kind == TokenKind::Ident
                                && is_global_keyword(token.text(&ctx.input.cst.source))
                        }) {
                            spans.push(TextSpan::raw(ctx.input.file_id, token.range));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    report_many(ctx, meta, spans);
}

fn dat105(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt_exprs(stmt, &mut |expr| {
                if let Expr::Binary {
                    op: BinaryOp::Eq | BinaryOp::Ne,
                    lhs,
                    rhs,
                    ..
                } = expr
                    && (expr_missing(lhs) || expr_missing(rhs))
                {
                    spans.push(expr.span());
                }
            });
        }
    }
    report_many(ctx, meta, spans);
}

fn dat106(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            let mut guards = BTreeSet::new();
            walk_stmt_exprs(stmt, &mut |expr| collect_and_guards(expr, &mut guards));
            let mut local = Vec::new();
            walk_stmt_exprs(stmt, &mut |expr| check_lt_chain(expr, &guards, &mut local));
            local.sort_by_key(|span| (span.range.start, span.range.end));
            local.dedup();
            spans.extend(local);
        }
    }
    report_many(ctx, meta, spans);
}
fn check_lt_chain(expr: &Expr, inherited: &BTreeSet<String>, spans: &mut Vec<TextSpan>) {
    if let Expr::Binary { lhs, op, rhs, .. } = expr {
        if matches!(op, BinaryOp::Lt | BinaryOp::Le) {
            let right_var = expr_var(rhs).map(str::to_ascii_lowercase);
            let left_var = expr_var(lhs).map(str::to_ascii_lowercase);
            let mut chain_guard = false;
            if let Expr::Binary {
                lhs: lower,
                op: BinaryOp::Lt,
                rhs: middle,
                ..
            } = &**lhs
                && expr_missing(lower)
                && let Some(name) = expr_var(middle)
            {
                chain_guard = !name.is_empty();
            }
            let guarded = chain_guard
                || right_var.as_ref().is_some_and(|v| inherited.contains(v))
                || left_var.as_ref().is_some_and(|v| inherited.contains(v));
            if !expr_missing(lhs)
                && !(matches!(&**lhs, Expr::Literal { .. })
                    && matches!(&**rhs, Expr::Literal { .. }))
                && !left_var
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case("_n_"))
                && !right_var
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case("_n_"))
                && !guarded
            {
                spans.push(expr.span());
            }
        }
        check_lt_chain(lhs, inherited, spans);
        check_lt_chain(rhs, inherited, spans);
    }
}

fn dat107(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| {
                if let Stmt::Select {
                    otherwise: None,
                    span,
                    ..
                } = stmt
                {
                    spans.push(*span);
                }
            });
        }
    }
    report_many(ctx, meta, spans);
}

fn dataset_refs(item: &DatasetListItem) -> Vec<&sast_syntax::ast::DatasetRef> {
    match item {
        DatasetListItem::Ref(reference) => vec![reference],
        _ => Vec::new(),
    }
}
fn dat108(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| {
                let datasets = match stmt {
                    Stmt::Set { datasets, .. }
                    | Stmt::Merge { datasets, .. }
                    | Stmt::Modify { datasets, .. } => datasets,
                    _ => return,
                };
                for item in datasets {
                    for reference in dataset_refs(item) {
                        if reference.name.raw.eq_ignore_ascii_case("_last_")
                            || reference.name.raw.eq_ignore_ascii_case("&syslast.")
                        {
                            spans.push(reference.span);
                        }
                    }
                }
            });
        }
    }
    for item in &ctx.input.cst.items {
        if let ProgramItemCst::ProcStep(step) = item {
            let input_proc = step.name.as_ref().is_some_and(|name| {
                matches!(
                    name.text(&ctx.input.cst.source)
                        .to_ascii_lowercase()
                        .as_str(),
                    "sort"
                        | "means"
                        | "summary"
                        | "freq"
                        | "print"
                        | "transpose"
                        | "univariate"
                        | "corr"
                        | "reg"
                        | "glm"
                        | "sgplot"
                        | "contents"
                        | "report"
                        | "tabulate"
                        | "lifetest"
                        | "phreg"
                        | "logistic"
                )
            });
            let has_data = step.header_tokens.windows(2).any(|pair| {
                pair[0].is_keyword(&ctx.input.cst.source, "data") && pair[1].kind == TokenKind::Eq
            });
            if input_proc && !has_data {
                spans.push(TextSpan::raw(ctx.input.file_id, step.proc_kw.range));
            }
        }
    }
    report_many(ctx, meta, spans);
}

fn dat109(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| match stmt {
                Stmt::If {
                    condition,
                    else_branch,
                    span,
                    ..
                } => {
                    let mut seen = BTreeSet::new();
                    seen.insert(expr_key(ctx, condition));
                    let mut branch = else_branch.as_deref();
                    while let Some(Stmt::If {
                        condition,
                        else_branch: next,
                        ..
                    }) = branch
                    {
                        if !seen.insert(expr_key(ctx, condition)) {
                            spans.push(*span);
                            break;
                        }
                        branch = next.as_deref();
                    }
                }
                Stmt::Select {
                    when_clauses, span, ..
                } => {
                    let mut seen = BTreeSet::new();
                    for clause in when_clauses {
                        for condition in &clause.conditions {
                            if !seen.insert(expr_key(ctx, condition)) {
                                spans.push(*span);
                            }
                        }
                    }
                }
                _ => {}
            });
        }
    }
    report_many(ctx, meta, spans);
}

fn executable(stmt: &Stmt) -> bool {
    !matches!(
        stmt,
        Stmt::Empty { .. }
            | Stmt::Keep { .. }
            | Stmt::Drop { .. }
            | Stmt::Rename { .. }
            | Stmt::Length { .. }
            | Stmt::Attrib { .. }
            | Stmt::Retain { .. }
            | Stmt::Array { .. }
    )
}
fn unstructured_tokens(stmt: &StmtCst) -> Option<&Vec<sast_syntax::Token>> {
    match stmt {
        StmtCst::Generic(node) => Some(&node.tokens),
        StmtCst::Error(node) => Some(&node.tokens),
        _ => None,
    }
}

fn dat110(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.cst.items {
        let ProgramItemCst::DataStep(step) = item else {
            continue;
        };
        let mut blocked = false;
        for stmt in &step.body {
            if let Some(tokens) = unstructured_tokens(stmt) {
                let is_label = tokens.len() >= 2
                    && tokens[0].kind == TokenKind::Ident
                    && tokens[1].kind == TokenKind::Colon;
                if is_label {
                    blocked = false;
                    continue;
                }
                if blocked && !tokens.is_empty() {
                    spans.push(TextSpan::raw(ctx.input.file_id, tokens[0].range));
                }
                if tokens
                    .first()
                    .is_some_and(|token| token.is_keyword(&ctx.input.cst.source, "abort"))
                {
                    blocked = true;
                }
                continue;
            }
            if let Some(token) = first_stmt_token(stmt) {
                if blocked && !matches!(stmt, StmtCst::Empty(_) | StmtCst::Error(_)) {
                    spans.push(TextSpan::raw(ctx.input.file_id, token.range));
                }
                if matches!(
                    stmt,
                    StmtCst::Stop(_) | StmtCst::Delete(_) | StmtCst::Abort(_)
                ) {
                    blocked = true;
                }
            }
        }
    }
    report_many(ctx, meta, spans);
}

fn stmt_span(stmt: &Stmt) -> TextSpan {
    match stmt {
        Stmt::Assign { span, .. }
        | Stmt::Sum { span, .. }
        | Stmt::SubsettingIf { span, .. }
        | Stmt::If { span, .. }
        | Stmt::DoBlock { span, .. }
        | Stmt::DoIterative { span, .. }
        | Stmt::DoValueList { span, .. }
        | Stmt::DoOver { span, .. }
        | Stmt::DoWhile { span, .. }
        | Stmt::DoUntil { span, .. }
        | Stmt::Select { span, .. }
        | Stmt::Leave { span }
        | Stmt::Continue { span }
        | Stmt::Set { span, .. }
        | Stmt::Merge { span, .. }
        | Stmt::Modify { span, .. }
        | Stmt::Where { span, .. }
        | Stmt::By { span, .. }
        | Stmt::Output { span, .. }
        | Stmt::Delete { span }
        | Stmt::Stop { span }
        | Stmt::Abort { span, .. }
        | Stmt::Goto { span, .. }
        | Stmt::Link { span, .. }
        | Stmt::Return { span }
        | Stmt::Replace { span, .. }
        | Stmt::Remove { span, .. }
        | Stmt::ErrorStmt { span, .. }
        | Stmt::List { span, .. }
        | Stmt::Lostcard { span }
        | Stmt::Run { span }
        | Stmt::Keep { span, .. }
        | Stmt::Drop { span, .. }
        | Stmt::Rename { span, .. }
        | Stmt::Retain { span, .. }
        | Stmt::Array { span, .. }
        | Stmt::Label { span, .. }
        | Stmt::Format { span, .. }
        | Stmt::Informat { span, .. }
        | Stmt::Length { span, .. }
        | Stmt::Attrib { span, .. }
        | Stmt::Call { span, .. }
        | Stmt::Input { span, .. }
        | Stmt::Put { span, .. }
        | Stmt::File { span, .. }
        | Stmt::Infile { span, .. }
        | Stmt::Datalines { span, .. }
        | Stmt::Empty { span }
        | Stmt::Error { span } => *span,
        Stmt::Macro(v) => v.span,
        Stmt::MacroDef(v) => v.span,
    }
}

fn dat111(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    fn scan(stmt: &Stmt, conditional: bool, spans: &mut Vec<TextSpan>) {
        walk_stmt_exprs(stmt, &mut |expr| {
            if conditional
                && let Expr::Call { callee, .. } = expr
                && (callee.raw.starts_with("lag") || callee.raw.starts_with("dif"))
            {
                spans.push(expr.span());
            }
        });
        match stmt {
            Stmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                if let Some(branch) = then_branch {
                    scan(branch, true, spans);
                }
                if let Some(branch) = else_branch {
                    scan(branch, true, spans);
                }
            }
            Stmt::Select {
                when_clauses,
                otherwise,
                ..
            } => {
                for clause in when_clauses {
                    if let Some(branch) = &clause.stmt {
                        scan(branch, true, spans);
                    }
                }
                if let Some(branch) = otherwise {
                    scan(branch, true, spans);
                }
            }
            Stmt::DoBlock { body, .. }
            | Stmt::DoIterative { body, .. }
            | Stmt::DoValueList { body, .. }
            | Stmt::DoOver { body, .. }
            | Stmt::DoWhile { body, .. }
            | Stmt::DoUntil { body, .. } => {
                for child in body {
                    scan(child, conditional, spans);
                }
            }
            _ => {}
        }
    }
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            scan(stmt, false, &mut spans);
        }
    }
    report_many(ctx, meta, spans);
}

fn dat112(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt_exprs(stmt, &mut |expr| {
                if let Expr::Call { callee, args, .. } = expr {
                    let name = callee.raw.to_ascii_lowercase();
                    let numeric = |idx: usize| args.get(idx).and_then(extract_numeric_literal);
                    let bad = match name.as_str() {
                        "substr" | "substrn" => numeric(1).is_some_and(|v| v < 1.0),
                        "scan" => numeric(1) == Some(0.0),
                        "repeat" => numeric(1).is_some_and(|v| v < 0.0),
                        "log" | "log10" | "log2" => numeric(0).is_some_and(|v| v <= 0.0),
                        "sqrt" => numeric(0).is_some_and(|v| v < 0.0),
                        "mod" | "divide" => numeric(1) == Some(0.0),
                        "mdy" => {
                            numeric(0).is_some_and(|v| !(1.0..=12.0).contains(&v))
                                || numeric(1).is_some_and(|v| v < 1.0 || v > 31.0)
                        }
                        "hms" => numeric(0).is_some_and(|v| !(0.0..=24.0).contains(&v)),
                        "year" | "month" | "day" | "weekday" | "qtr" | "datepart" | "timepart" => {
                            args.iter().any(|a| {
                                matches!(
                                    a,
                                    Expr::Literal {
                                        kind: LiteralKind::Missing,
                                        ..
                                    }
                                )
                            })
                        }
                        _ => false,
                    };
                    if bad {
                        spans.push(expr.span())
                    }
                }
            })
        }
    }
    report_many(ctx, meta, spans);
}

fn assign_target_name(target: &AssignTarget) -> Option<String> {
    match target {
        AssignTarget::Var(name) => Some(name.raw.to_ascii_lowercase()),
        AssignTarget::Call { target, .. } | AssignTarget::Subscript { target, .. } => {
            Some(target.raw.to_ascii_lowercase())
        }
        _ => None,
    }
}
fn dat113(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        let mut assigned = BTreeSet::new();
        for stmt in &step.body {
            match stmt {
                Stmt::Assign { target, .. } => {
                    if let Some(name) = assign_target_name(target) {
                        assigned.insert(name);
                    }
                }
                Stmt::Sum { target, .. } => {
                    assigned.insert(target.raw.to_ascii_lowercase());
                }
                Stmt::Length { raw_text, span } => {
                    for (name, _) in parse_length_or_attrib_vars(raw_text) {
                        if assigned.contains(&name) {
                            spans.push(*span)
                        }
                    }
                }
                _ => {}
            }
        }
    }
    report_many(ctx, meta, spans)
}
fn dat114(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        let mut types = BTreeMap::new();
        for stmt in &step.body {
            match stmt {
                Stmt::Length { raw_text, .. } | Stmt::Attrib { raw_text, .. } => {
                    for (name, ty) in parse_length_or_attrib_vars(raw_text) {
                        types.insert(name, ty);
                    }
                }
                Stmt::Assign {
                    target,
                    value,
                    span,
                } => {
                    if let Some(name) = assign_target_name(target)
                        && let Some(ty) = types.get(&name)
                    {
                        let bad = match (ty, value) {
                            (
                                DeclaredType::Char,
                                Expr::Literal {
                                    kind: LiteralKind::Number(_),
                                    ..
                                },
                            ) => true,
                            (
                                DeclaredType::Num,
                                Expr::Literal {
                                    kind: LiteralKind::String(s),
                                    ..
                                },
                            ) => !s.trim().is_empty(),
                            _ => false,
                        };
                        if bad {
                            spans.push(*span)
                        }
                    }
                }
                _ => {}
            }
        }
    }
    report_many(ctx, meta, spans)
}
fn dat115(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let spans = each_data_step(ctx)
        .into_iter()
        .filter(|step| {
            step.body.iter().any(|s| matches!(s, Stmt::Merge { .. }))
                && !step.body.iter().any(|s| matches!(s, Stmt::By { .. }))
        })
        .map(|s| s.span)
        .collect();
    report_many(ctx, meta, spans)
}
fn has_conditional_io(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            then_branch.as_deref().is_some_and(has_io_tree)
                || else_branch.as_deref().is_some_and(has_io_tree)
        }
        Stmt::Select {
            when_clauses,
            otherwise,
            ..
        } => {
            when_clauses
                .iter()
                .filter_map(|w| w.stmt.as_deref())
                .any(has_io_tree)
                || otherwise.as_deref().is_some_and(has_io_tree)
        }
        _ => false,
    }
}
fn has_io_tree(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Set { .. } | Stmt::Merge { .. } | Stmt::Modify { .. } => true,
        Stmt::DoBlock { body, .. }
        | Stmt::DoIterative { body, .. }
        | Stmt::DoValueList { body, .. }
        | Stmt::DoOver { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::DoUntil { body, .. } => body.iter().any(has_io_tree),
        _ => false,
    }
}
fn dat116(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let spans = each_data_step(ctx)
        .into_iter()
        .filter(|step| {
            step.body.iter().any(has_conditional_io)
                && !step.body.iter().any(|s| {
                    matches!(
                        s,
                        Stmt::Set { .. }
                            | Stmt::Merge { .. }
                            | Stmt::Modify { .. }
                            | Stmt::Input { .. }
                            | Stmt::Stop { .. }
                    )
                })
        })
        .map(|s| s.span)
        .collect();
    report_many(ctx, meta, spans)
}

fn dat301(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.cst.items {
        if let ProgramItemCst::DataStep(step) = item {
            let raw = step
                .tokens
                .iter()
                .map(|t| t.text(&ctx.input.cst.source))
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            for stmt in &step.body {
                if let Some(ts) = unstructured_tokens(stmt)
                    && ts.len() >= 2
                    && ts[0].kind == TokenKind::Ident
                    && ts[1].kind == TokenKind::Colon
                {
                    let label = ts[0].text(&ctx.input.cst.source).to_ascii_lowercase();
                    if !raw.contains(&format!("goto {label}"))
                        && !raw.contains(&format!("go to {label}"))
                        && !raw.contains(&format!("link {label}"))
                    {
                        spans.push(TextSpan::raw(ctx.input.file_id, ts[0].range))
                    }
                }
            }
        }
    }
    report_many(ctx, meta, spans)
}
fn var_item_name(item: &VarListItem) -> Option<String> {
    match item {
        VarListItem::Single(id) => Some(id.normalized.clone()),
        _ => None,
    }
}
fn dat302(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            let items: Vec<String> = match stmt {
                Stmt::By { items, .. } => items.iter().map(|i| i.var.normalized.clone()).collect(),
                Stmt::Keep { items, .. } | Stmt::Drop { items, .. } => {
                    items.iter().filter_map(var_item_name).collect()
                }
                Stmt::Retain { items, .. } => {
                    items.iter().map(|i| i.var.normalized.clone()).collect()
                }
                _ => continue,
            };
            let mut seen = BTreeSet::new();
            for name in items {
                if !seen.insert(name) {
                    spans.push(stmt_span(stmt));
                    break;
                }
            }
        }
    }
    report_many(ctx, meta, spans)
}
fn dat303(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        let mut rename = None;
        for stmt in &step.body {
            match stmt {
                Stmt::Rename { span, .. } => rename = Some(*span),
                Stmt::Keep { span, .. } | Stmt::Drop { span, .. } if rename.is_some() => {
                    spans.push(*span)
                }
                _ => {}
            }
        }
        let mut check_reference = |reference: &sast_syntax::ast::DatasetRef| {
            let mut rename_index = None;
            for (index, option) in reference.options.iter().enumerate() {
                match option {
                    DatasetOption::Rename { .. } => rename_index = Some(index),
                    DatasetOption::Keep { .. } | DatasetOption::Drop { .. }
                        if rename_index.is_some_and(|rename| rename < index) =>
                    {
                        spans.push(reference.span)
                    }
                    _ => {}
                }
            }
        };
        for output in &step.outputs {
            check_reference(output);
        }
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| {
                let datasets = match stmt {
                    Stmt::Set { datasets, .. }
                    | Stmt::Merge { datasets, .. }
                    | Stmt::Modify { datasets, .. } => datasets,
                    _ => return,
                };
                for item in datasets {
                    for reference in dataset_refs(item) {
                        check_reference(reference);
                    }
                }
            });
        }
    }
    report_many(ctx, meta, spans)
}
fn dat304(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        let mut executable_seen = false;
        let mut restrictive_seen = false;
        for stmt in &step.body {
            match stmt {
                Stmt::Attrib { span, .. }
                | Stmt::Length { span, .. }
                | Stmt::Retain { span, .. }
                | Stmt::Array { span, .. }
                    if executable_seen =>
                {
                    spans.push(*span)
                }
                Stmt::Keep { .. } | Stmt::Drop { .. } | Stmt::Rename { .. } => {
                    restrictive_seen = true
                }
                _ if restrictive_seen && executable(stmt) => spans.push(stmt_span(stmt)),
                _ if executable(stmt) => executable_seen = true,
                _ => {}
            }
        }
    }
    report_many(ctx, meta, spans)
}
fn interesting_option(option: &DatasetOption) -> bool {
    matches!(
        option,
        DatasetOption::Keep { .. }
            | DatasetOption::Drop { .. }
            | DatasetOption::Rename { .. }
            | DatasetOption::Where { .. }
            | DatasetOption::Label { .. }
    )
}
fn dat305(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        if step.outputs.len() == 1 {
            for option in &step.outputs[0].options {
                if interesting_option(option) {
                    spans.push(step.outputs[0].span)
                }
            }
        }
        for stmt in &step.body {
            if let Stmt::Set { datasets, .. } | Stmt::Modify { datasets, .. } = stmt
                && datasets.len() == 1
            {
                for reference in dataset_refs(&datasets[0]) {
                    if reference.options.iter().any(interesting_option) {
                        spans.push(reference.span)
                    }
                }
            }
        }
    }
    report_many(ctx, meta, spans)
}
fn dat306(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let ignored: Vec<String> = ctx
        .config
        .option_string_list(meta.id, "ignore")
        .unwrap_or(&[])
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut spans = Vec::new();
    let mut visit = |reference: &sast_syntax::ast::DatasetRef| {
        if reference.name.parts.len() == 1
            && !reference.name.has_macro
            && !matches!(
                reference.name.raw.to_ascii_lowercase().as_str(),
                "_null_" | "_data_" | "_last_"
            )
            && !ignored.contains(&reference.name.raw.to_ascii_lowercase())
        {
            spans.push(reference.span)
        }
    };
    for step in each_data_step(ctx) {
        for output in &step.outputs {
            visit(output)
        }
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| {
                let datasets = match stmt {
                    Stmt::Set { datasets, .. }
                    | Stmt::Merge { datasets, .. }
                    | Stmt::Modify { datasets, .. } => datasets,
                    _ => return,
                };
                for item in datasets {
                    for r in dataset_refs(item) {
                        visit(r)
                    }
                }
            })
        }
    }
    report_many(ctx, meta, spans)
}
fn dat307(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        let outputs: Vec<_> = step
            .outputs
            .iter()
            .filter_map(|r| normalize_dataset_name(&r.name))
            .collect();
        if outputs.is_empty() {
            continue;
        }
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| {
                let datasets = match stmt {
                    Stmt::Set { datasets, .. }
                    | Stmt::Merge { datasets, .. }
                    | Stmt::Modify { datasets, .. } => datasets,
                    _ => return,
                };
                for item in datasets {
                    for r in dataset_refs(item) {
                        if normalize_dataset_name(&r.name)
                            .is_some_and(|name| outputs.contains(&name))
                        {
                            spans.push(r.span)
                        }
                    }
                }
            })
        }
    }
    report_many(ctx, meta, spans)
}
fn dat308(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for step in each_data_step(ctx) {
        for stmt in &step.body {
            walk_stmt(stmt, &mut |stmt| {
                if let Stmt::Assign {
                    value:
                        Expr::Binary {
                            op: BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Gt | BinaryOp::Ge,
                            ..
                        },
                    span,
                    ..
                } = stmt
                {
                    spans.push(*span)
                }
            })
        }
    }
    report_many(ctx, meta, spans)
}
