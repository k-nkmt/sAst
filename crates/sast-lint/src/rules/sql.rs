use std::collections::BTreeSet;

use sast_source::{Fix, FixApplicability, TextEdit, TextSpan};
use sast_syntax::ast::{
    Expr, LiteralKind, ProcBody, ProgramItem, SqlCreateKind, SqlJoinKind, SqlQuery, SqlQueryBody,
    SqlSelect, SqlSelectItem, SqlStmt, SqlTableRef,
};
use sast_syntax::{LexerMode, TokenKind, lex};

use super::helpers::{normalize_dataset_name, walk_expr};
use crate::RuleMeta;
use crate::engine::LintContext;

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    match meta.id {
        "SQL001" => sql001(meta, ctx),
        "SQL101" => sql101(meta, ctx),
        "SQL102" => sql102(meta, ctx),
        "SQL103" => sql103(meta, ctx),
        "SQL104" => sql104(meta, ctx),
        "SQL105" => sql105(meta, ctx),
        "SQL106" => sql106(meta, ctx),
        "SQL301" => sql301(meta, ctx),
        "SQL302" => sql302(meta, ctx),
        _ => {}
    }
}

fn report(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, span: TextSpan) {
    ctx.report(meta, span, meta.summary);
}
fn sql_procs<'a>(ctx: &'a LintContext<'_>) -> Vec<&'a sast_syntax::ast::ProcStep> {
    ctx.input
        .ast
        .items
        .iter()
        .filter_map(|item| match item {
            ProgramItem::ProcStep(step)
                if step
                    .name
                    .as_ref()
                    .is_some_and(|name| name.normalized == "sql") =>
            {
                Some(step)
            }
            _ => None,
        })
        .collect()
}
fn sql_stmts<'a>(ctx: &'a LintContext<'_>) -> Vec<&'a SqlStmt> {
    let mut out = Vec::new();
    for proc_step in sql_procs(ctx) {
        if let ProcBody::Sql(stmts) = &proc_step.body {
            out.extend(stmts);
        }
    }
    out
}
fn walk_query(query: &SqlQuery, f: &mut impl FnMut(&SqlQuery)) {
    f(query);
    match &query.body {
        SqlQueryBody::Select(select) => {
            for table in &select.from {
                walk_table(table, &mut |table| {
                    if let SqlTableRef::Subquery { query, .. } = table {
                        walk_query(query, f);
                    }
                });
            }
        }
        SqlQueryBody::SetOp { left, right, .. } => {
            walk_query_body(left, f);
            walk_query_body(right, f);
        }
    }
}
fn walk_query_body(body: &SqlQueryBody, f: &mut impl FnMut(&SqlQuery)) {
    match body {
        SqlQueryBody::Select(select) => {
            for table in &select.from {
                walk_table(table, &mut |table| {
                    if let SqlTableRef::Subquery { query, .. } = table {
                        walk_query(query, f);
                    }
                });
            }
        }
        SqlQueryBody::SetOp { left, right, .. } => {
            walk_query_body(left, f);
            walk_query_body(right, f);
        }
    }
}
fn walk_table(table: &SqlTableRef, f: &mut impl FnMut(&SqlTableRef)) {
    f(table);
    if let SqlTableRef::Join { left, right, .. } = table {
        walk_table(left, f);
        walk_table(right, f);
    }
}
fn select_exprs<'a>(select: &'a SqlSelect, out: &mut Vec<&'a Expr>) {
    for item in &select.items {
        if let SqlSelectItem::Expr { expr, .. } = item {
            out.push(expr);
        }
    }
    if let Some(expr) = &select.where_clause {
        out.push(expr);
    }
    out.extend(&select.group_by);
    if let Some(expr) = &select.having {
        out.push(expr);
    }
    for table in &select.from {
        collect_join_exprs(table, out);
    }
}
fn collect_join_exprs<'a>(table: &'a SqlTableRef, out: &mut Vec<&'a Expr>) {
    if let SqlTableRef::Join {
        left, right, on, ..
    } = table
    {
        if let Some(expr) = on {
            out.push(expr);
        }
        collect_join_exprs(left, out);
        collect_join_exprs(right, out);
    }
}
fn collect_subquery_exprs<'a>(table: &'a SqlTableRef, out: &mut Vec<&'a Expr>) {
    match table {
        SqlTableRef::Subquery { query, .. } => walk_query_exprs(query, out),
        SqlTableRef::Join { left, right, .. } => {
            collect_subquery_exprs(left, out);
            collect_subquery_exprs(right, out);
        }
        _ => {}
    }
}
fn walk_query_exprs<'a>(query: &'a SqlQuery, out: &mut Vec<&'a Expr>) {
    match &query.body {
        SqlQueryBody::Select(select) => select_exprs(select, out),
        SqlQueryBody::SetOp { left, right, .. } => {
            walk_query_body_exprs(left, out);
            walk_query_body_exprs(right, out);
        }
    }
    for item in &query.order_by {
        out.push(&item.expr);
    }
    if let SqlQueryBody::Select(select) = &query.body {
        for table in &select.from {
            collect_subquery_exprs(table, out);
        }
    }
}
fn walk_query_body_exprs<'a>(body: &'a SqlQueryBody, out: &mut Vec<&'a Expr>) {
    match body {
        SqlQueryBody::Select(select) => select_exprs(select, out),
        SqlQueryBody::SetOp { left, right, .. } => {
            walk_query_body_exprs(left, out);
            walk_query_body_exprs(right, out);
        }
    }
}
fn collect_tables(query: &SqlQuery, out: &mut BTreeSet<String>) {
    if let SqlQueryBody::Select(select) = &query.body {
        for table in &select.from {
            walk_table(table, &mut |table| match table {
                SqlTableRef::Table { dataset, .. } => {
                    if let Some(name) = normalize_dataset_name(&dataset.name) {
                        out.insert(name);
                    }
                }
                SqlTableRef::Subquery { query, .. } => collect_tables(query, out),
                _ => {}
            });
        }
    }
    if let SqlQueryBody::SetOp { left, right, .. } = &query.body {
        collect_body_tables(left, out);
        collect_body_tables(right, out);
    }
}
fn collect_body_tables(body: &SqlQueryBody, out: &mut BTreeSet<String>) {
    match body {
        SqlQueryBody::Select(select) => {
            for table in &select.from {
                walk_table(table, &mut |table| match table {
                    SqlTableRef::Table { dataset, .. } => {
                        if let Some(name) = normalize_dataset_name(&dataset.name) {
                            out.insert(name);
                        }
                    }
                    SqlTableRef::Subquery { query, .. } => collect_tables(query, out),
                    _ => {}
                });
            }
        }
        SqlQueryBody::SetOp { left, right, .. } => {
            collect_body_tables(left, out);
            collect_body_tables(right, out);
        }
    }
}

fn stmt_queries(stmt: &SqlStmt) -> Vec<&SqlQuery> {
    match stmt {
        SqlStmt::Select { query, .. } => vec![&**query],
        SqlStmt::CreateTable {
            kind: SqlCreateKind::AsQuery(query),
            ..
        } => vec![&**query],
        SqlStmt::CreateView { query, .. } => vec![&**query],
        SqlStmt::Validate {
            query: Some(query), ..
        } => vec![&**query],
        SqlStmt::Insert {
            source: sast_syntax::ast::SqlInsertSource::Query(query),
            ..
        } => vec![&**query],
        _ => Vec::new(),
    }
}
fn collect_stmt_exprs<'a>(stmt: &'a SqlStmt, out: &mut Vec<&'a Expr>) {
    match stmt {
        SqlStmt::Update {
            assignments,
            where_clause,
            ..
        } => {
            for assignment in assignments {
                out.push(&assignment.value);
            }
            if let Some(expr) = where_clause {
                out.push(expr);
            }
        }
        SqlStmt::Delete {
            where_clause: Some(expr),
            ..
        } => out.push(expr),
        SqlStmt::Insert {
            source: sast_syntax::ast::SqlInsertSource::Values(rows),
            ..
        } => {
            for row in rows {
                out.extend(row);
            }
        }
        SqlStmt::Insert {
            source: sast_syntax::ast::SqlInsertSource::SetClauses(assignments),
            ..
        } => {
            for assignment in assignments {
                out.push(&assignment.value);
            }
        }
        _ => {}
    }
    for query in stmt_queries(stmt) {
        walk_query_exprs(query, out);
    }
}

fn sql001(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let spans = sql_stmts(ctx)
        .into_iter()
        .filter_map(|stmt| match stmt {
            SqlStmt::Update {
                where_clause: None,
                span,
                ..
            }
            | SqlStmt::Delete {
                where_clause: None,
                span,
                ..
            } => Some(*span),
            _ => None,
        })
        .collect::<Vec<_>>();
    for span in spans {
        report(ctx, meta, span);
    }
}

fn sql101(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for proc_step in sql_procs(ctx) {
        let lexed = lex(
            ctx.input.file_id,
            &proc_step.header_text,
            LexerMode::Expression,
        );
        if lexed.tokens.iter().any(|token| {
            token.kind == TokenKind::Ident
                && token
                    .text(&proc_step.header_text)
                    .eq_ignore_ascii_case("noexec")
        }) {
            spans.push(proc_step.span);
        }
    }
    for span in spans {
        report(ctx, meta, span);
    }
}

fn sql102(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut hits = Vec::new();
    for proc_step in sql_procs(ctx) {
        if let Some(term) = &proc_step.terminator
            && term.normalized == "run"
        {
            hits.push((proc_step.span, term.span));
        }
    }
    for (span, term_span) in hits {
        ctx.report_with_fix(
            meta,
            span,
            meta.summary,
            Fix {
                message: "replace RUN with QUIT".into(),
                applicability: FixApplicability::Safe,
                edits: vec![TextEdit {
                    file_id: ctx.input.file_id,
                    range: term_span.range,
                    replacement: "quit".into(),
                }],
            },
        );
    }
}

fn sql103(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for stmt in sql_stmts(ctx) {
        let mut exprs = Vec::new();
        collect_stmt_exprs(stmt, &mut exprs);
        for expr in exprs {
            walk_expr(expr, &mut |expr| {
                if let Expr::Case {
                    else_expr: None,
                    span,
                    ..
                } = expr
                {
                    spans.push(*span);
                }
            });
        }
    }
    for span in spans {
        report(ctx, meta, span);
    }
}

fn sql104(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for stmt in sql_stmts(ctx) {
        if let SqlStmt::CreateTable {
            target,
            kind: SqlCreateKind::AsQuery(query),
            span,
        } = stmt
            && let Some(target_name) = normalize_dataset_name(&target.name)
        {
            let mut referenced = BTreeSet::new();
            collect_tables(query, &mut referenced);
            if referenced.contains(&target_name) {
                spans.push(*span);
            }
        }
    }
    for span in spans {
        report(ctx, meta, span);
    }
}

fn sql105(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for stmt in sql_stmts(ctx) {
        for query in stmt_queries(stmt) {
            walk_query(query, &mut |query| {
                if let SqlQueryBody::Select(select) = &query.body {
                    for table in &select.from {
                        walk_table(table, &mut |table| {
                            if let SqlTableRef::Join {
                                kind,
                                on: None,
                                span,
                                ..
                            } = table
                                && !matches!(kind, SqlJoinKind::Cross | SqlJoinKind::Natural)
                            {
                                spans.push(*span);
                            }
                        });
                    }
                    if select.from.len() >= 2 && select.where_clause.is_none() {
                        spans.push(select.span);
                    }
                }
            });
        }
    }
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans.dedup();
    for span in spans {
        report(ctx, meta, span);
    }
}

fn is_summary(expr: &Expr) -> bool {
    let mut found = false;
    walk_expr(expr, &mut |expr| {
        if let Expr::Call { callee, .. } = expr
            && matches!(
                callee.raw.to_ascii_lowercase().as_str(),
                "count"
                    | "sum"
                    | "avg"
                    | "mean"
                    | "min"
                    | "max"
                    | "n"
                    | "nmiss"
                    | "std"
                    | "var"
                    | "median"
                    | "css"
                    | "uss"
                    | "cv"
                    | "prt"
                    | "range"
                    | "stderr"
                    | "t"
                    | "freq"
            )
        {
            found = true;
        }
    });
    found
}
fn sql106(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for stmt in sql_stmts(ctx) {
        for query in stmt_queries(stmt) {
            walk_query(query, &mut |query| {
                if let SqlQueryBody::Select(select) = &query.body
                    && !select.group_by.is_empty()
                {
                    let mut exprs = Vec::new();
                    for item in &select.items {
                        if let SqlSelectItem::Expr { expr, .. } = item {
                            exprs.push(expr);
                        }
                    }
                    if let Some(having) = &select.having {
                        exprs.push(having);
                    }
                    if !exprs.into_iter().any(is_summary) {
                        spans.push(select.span);
                    }
                }
            });
        }
    }
    for span in spans {
        report(ctx, meta, span);
    }
}

fn sql301(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    fn scan_select(select: &SqlSelect, in_exists: bool, spans: &mut Vec<TextSpan>) {
        if !in_exists {
            for item in &select.items {
                if let SqlSelectItem::Wildcard { span, .. } = item {
                    spans.push(*span);
                }
            }
        }
        for table in &select.from {
            scan_table(table, in_exists, spans);
        }
        let mut exprs = Vec::new();
        select_exprs(select, &mut exprs);
        for expr in exprs {
            scan_expr_for_subqueries(expr, in_exists, spans);
        }
    }
    fn scan_table(table: &SqlTableRef, in_exists: bool, spans: &mut Vec<TextSpan>) {
        match table {
            SqlTableRef::Subquery { query, .. } => scan_query(query, in_exists, spans),
            SqlTableRef::Join { left, right, .. } => {
                scan_table(left, in_exists, spans);
                scan_table(right, in_exists, spans);
            }
            _ => {}
        }
    }
    fn scan_query(query: &SqlQuery, in_exists: bool, spans: &mut Vec<TextSpan>) {
        scan_body(&query.body, in_exists, spans);
    }
    fn scan_body(body: &SqlQueryBody, in_exists: bool, spans: &mut Vec<TextSpan>) {
        match body {
            SqlQueryBody::Select(select) => scan_select(select, in_exists, spans),
            SqlQueryBody::SetOp { left, right, .. } => {
                scan_body(left, in_exists, spans);
                scan_body(right, in_exists, spans);
            }
        }
    }
    fn scan_expr_for_subqueries(expr: &Expr, in_exists: bool, spans: &mut Vec<TextSpan>) {
        match expr {
            Expr::Subquery { query, .. } => scan_query(query, in_exists, spans),
            Expr::Exists { .. } => {}
            Expr::Unary { operand, .. } => scan_expr_for_subqueries(operand, in_exists, spans),
            Expr::Binary { lhs, rhs, .. } => {
                scan_expr_for_subqueries(lhs, in_exists, spans);
                scan_expr_for_subqueries(rhs, in_exists, spans);
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    scan_expr_for_subqueries(arg, in_exists, spans);
                }
            }
            Expr::In { lhs, items, .. } => {
                scan_expr_for_subqueries(lhs, in_exists, spans);
                for item in items {
                    scan_expr_for_subqueries(item, in_exists, spans);
                }
            }
            _ => {}
        }
    }
    let mut spans = Vec::new();
    for stmt in sql_stmts(ctx) {
        for query in stmt_queries(stmt) {
            scan_query(query, false, &mut spans);
        }
    }
    for span in spans {
        report(ctx, meta, span);
    }
}

fn sql302(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for stmt in sql_stmts(ctx) {
        for query in stmt_queries(stmt) {
            walk_query(query, &mut |query| {
                if let SqlQueryBody::Select(select) = &query.body {
                    for expr in &select.group_by {
                        if matches!(
                            expr,
                            Expr::Literal {
                                kind: LiteralKind::Number(_),
                                ..
                            }
                        ) {
                            spans.push(expr.span());
                        }
                    }
                }
                for item in &query.order_by {
                    if matches!(
                        item.expr,
                        Expr::Literal {
                            kind: LiteralKind::Number(_),
                            ..
                        }
                    ) {
                        spans.push(item.expr.span());
                    }
                }
            });
        }
    }
    for span in spans {
        report(ctx, meta, span);
    }
}
