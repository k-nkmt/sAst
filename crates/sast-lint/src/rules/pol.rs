use sast_source::TextSpan;
use sast_syntax::ast::{
    BinaryOp, DatasetListItem, DatasetOption, DatasetRef, Expr, LiteralKind, ProcBody, ProgramItem,
    SqlInsertSource, SqlQuery, SqlQueryBody, SqlSelect, SqlSelectItem, SqlStmt, SqlTableRef, Stmt,
};
use sast_syntax::{LexerMode, ProgramItemCst, StmtCst, Token, TokenKind, lex};

use super::helpers::{unquote_sas_string, walk_stmt, walk_stmt_exprs};
use crate::RuleMeta;
use crate::engine::LintContext;

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    match meta.id {
        "POL101" => pol101(meta, ctx),
        "POL102" => pol102(meta, ctx),
        "POL301" => pol301(meta, ctx),
        "POL302" => pol302(meta, ctx),
        "POL303" => pol303(meta, ctx),
        "POL304" => pol304(meta, ctx),
        "POL305" => pol305(meta, ctx),
        "POL306" => pol306(meta, ctx),
        "POL307" => pol307(meta, ctx),
        _ => {}
    }
}
fn report(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, span: TextSpan) {
    ctx.report(meta, span, meta.summary)
}
fn reports(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, spans: Vec<TextSpan>) {
    for span in spans {
        report(ctx, meta, span)
    }
}

fn pol101(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        match item {
            ProgramItem::GlobalStmt {
                keyword,
                raw_text,
                span,
            } => {
                if keyword.as_ref().is_some_and(|k| k.normalized == "x") {
                    spans.push(*span)
                }
                if keyword.as_ref().is_some_and(|k| k.normalized == "filename") {
                    let lx = lex(ctx.input.file_id, raw_text, LexerMode::Expression);
                    if lx.tokens.iter().any(|t| {
                        t.kind == TokenKind::Ident && t.text(raw_text).eq_ignore_ascii_case("pipe")
                    }) {
                        spans.push(*span)
                    }
                }
            }
            ProgramItem::MacroStmt(m)
                if m.name.eq_ignore_ascii_case("%sysexec")
                    || m.name.eq_ignore_ascii_case("sysexec") =>
            {
                spans.push(m.span)
            }
            ProgramItem::DataStep(step) => {
                for st in &step.body {
                    walk_stmt(st, &mut |st| match st {
                        Stmt::Call { routine, span, .. }
                            if routine.raw.to_ascii_lowercase().as_str() == "system" =>
                        {
                            spans.push(*span)
                        }
                        Stmt::Macro(m)
                            if m.name.eq_ignore_ascii_case("%sysexec")
                                || m.name.eq_ignore_ascii_case("sysexec") =>
                        {
                            spans.push(m.span)
                        }
                        _ => {}
                    })
                }
            }
            _ => {}
        }
    }
    fn scan_stmt(
        stmt: &StmtCst,
        source: &str,
        file: sast_source::FileId,
        spans: &mut Vec<TextSpan>,
    ) {
        let unstructured = match stmt {
            StmtCst::Generic(node) => Some(&node.tokens),
            StmtCst::Error(node) => Some(&node.tokens),
            _ => None,
        };
        if let Some(tokens) = unstructured {
            let first = tokens.iter().find(|token| token.kind == TokenKind::Ident);
            if let Some(first) = first
                && (first.text(source).eq_ignore_ascii_case("x")
                    || (first.text(source).eq_ignore_ascii_case("filename")
                        && tokens.iter().any(|token| {
                            token.kind == TokenKind::Ident
                                && token.text(source).eq_ignore_ascii_case("pipe")
                        })))
            {
                spans.push(TextSpan::raw(file, first.range));
            }
        }
        match stmt {
            StmtCst::If(node) => {
                if let Some(stmt) = &node.then_branch {
                    scan_stmt(stmt, source, file, spans);
                }
                if let Some(stmt) = &node.else_branch {
                    scan_stmt(stmt, source, file, spans);
                }
            }
            StmtCst::Do(node) => {
                for stmt in &node.body {
                    scan_stmt(stmt, source, file, spans);
                }
            }
            StmtCst::MacroDef(def) => scan_items(&def.body, source, file, spans),
            _ => {}
        }
    }
    fn scan_items(
        items: &[ProgramItemCst],
        source: &str,
        file: sast_source::FileId,
        spans: &mut Vec<TextSpan>,
    ) {
        for item in items {
            match item {
                ProgramItemCst::DataStep(step) => {
                    for stmt in &step.body {
                        scan_stmt(stmt, source, file, spans);
                    }
                }
                ProgramItemCst::MacroDef(def) => scan_items(&def.body, source, file, spans),
                _ => {}
            }
        }
    }
    scan_items(
        &ctx.input.cst.items,
        &ctx.input.cst.source,
        ctx.input.file_id,
        &mut spans,
    );
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans.dedup();
    reports(ctx, meta, spans)
}

fn token_group_span(file: sast_source::FileId, tokens: &[Token]) -> Option<TextSpan> {
    let first = tokens.first()?;
    let last = tokens.last()?;
    Some(TextSpan::raw(
        file,
        sast_source::TextRange::new(first.range.start, last.range.end),
    ))
}

pub(crate) fn is_loopback_target(raw_quoted_literal: &str, url_mode: bool) -> bool {
    let Some(value) = unquote_sas_string(raw_quoted_literal) else {
        return false;
    };
    if value.contains('&') || value.contains('%') {
        return false;
    }
    let target = value.trim();
    if target.is_empty() {
        return false;
    }

    let mut authority = target;
    let mut has_scheme = false;
    if url_mode && let Some((_scheme, rest)) = target.split_once("://") {
        authority = rest;
        has_scheme = true;
    }
    if has_scheme {
        authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
        authority = authority
            .rsplit_once('@')
            .map_or(authority, |(_userinfo, host)| host);
    }
    if authority.is_empty() {
        return false;
    }
    if !url_mode {
        return authority.eq_ignore_ascii_case("localhost")
            || authority == "127.0.0.1"
            || authority == "::1";
    }

    let host = if let Some(rest) = authority.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return false;
        };
        let after = &rest[end + 1..];
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
                return false;
            }
        }
        &rest[..end]
    } else if authority.matches(':').count() == 1 {
        let Some((host, port)) = authority.split_once(':') else {
            return false;
        };
        if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) {
            host
        } else {
            authority
        }
    } else {
        authority
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn assigned_string<'a>(tokens: &'a [Token], source: &str, name: &str) -> Option<&'a Token> {
    tokens.windows(3).find_map(|window| {
        (window[0].kind == TokenKind::Ident
            && window[0].text(source).eq_ignore_ascii_case(name)
            && window[1].kind == TokenKind::Eq
            && window[2].kind == TokenKind::String)
            .then_some(&window[2])
    })
}

fn first_string_after(tokens: &[Token], index: usize) -> Option<&Token> {
    tokens[index + 1..]
        .iter()
        .find(|token| token.kind == TokenKind::String)
}

fn filename_device(tokens: &[Token], source: &str) -> Option<(usize, String)> {
    let first = tokens
        .iter()
        .position(|token| token.kind != TokenKind::Eof)?;
    if tokens[first].kind != TokenKind::Ident
        || !tokens[first].text(source).eq_ignore_ascii_case("filename")
    {
        return None;
    }
    let device_index = first + 2;
    let device_token = tokens.get(device_index)?;
    if device_token.kind != TokenKind::Ident {
        return None;
    }
    let device = device_token.text(source).to_ascii_lowercase();
    Some((device_index, device))
}

fn filename_localhost_allowed(
    tokens: &[Token],
    source: &str,
    device_index: usize,
    device: &str,
) -> bool {
    match device {
        "url" | "socket" => first_string_after(tokens, device_index)
            .is_some_and(|token| is_loopback_target(token.text(source), true)),
        "ftp" | "sftp" | "webdav" => assigned_string(tokens, source, "host")
            .is_some_and(|token| is_loopback_target(token.text(source), false)),
        _ => false,
    }
}

fn scan_filename_tokens(
    tokens: &[Token],
    source: &str,
    file: sast_source::FileId,
    allow_localhost: bool,
    spans: &mut Vec<TextSpan>,
) {
    let Some((device_index, device)) = filename_device(tokens, source) else {
        return;
    };
    if !matches!(
        device.as_str(),
        "url" | "ftp" | "sftp" | "socket" | "email" | "webdav" | "s3" | "azure" | "gcs"
    ) {
        return;
    }
    let allowed =
        allow_localhost && filename_localhost_allowed(tokens, source, device_index, &device);
    if !allowed && let Some(span) = token_group_span(file, tokens) {
        spans.push(span);
    }
}

fn proc_http_localhost_allowed(tokens: &[Token], source: &str) -> bool {
    assigned_string(tokens, source, "url")
        .is_some_and(|token| is_loopback_target(token.text(source), true))
}

fn scan_cst_stmt_pol102(
    stmt: &StmtCst,
    source: &str,
    file: sast_source::FileId,
    allow_localhost: bool,
    spans: &mut Vec<TextSpan>,
) {
    match stmt {
        StmtCst::Generic(node) => {
            scan_filename_tokens(&node.tokens, source, file, allow_localhost, spans);
        }
        StmtCst::Error(node) => {
            scan_filename_tokens(&node.tokens, source, file, allow_localhost, spans);
        }
        StmtCst::If(node) => {
            if let Some(stmt) = &node.then_branch {
                scan_cst_stmt_pol102(stmt, source, file, allow_localhost, spans);
            }
            if let Some(stmt) = &node.else_branch {
                scan_cst_stmt_pol102(stmt, source, file, allow_localhost, spans);
            }
        }
        StmtCst::Do(node) => {
            for stmt in &node.body {
                scan_cst_stmt_pol102(stmt, source, file, allow_localhost, spans);
            }
        }
        StmtCst::Select(node) => {
            for when in &node.when_clauses {
                if let Some(stmt) = &when.stmt {
                    scan_cst_stmt_pol102(stmt, source, file, allow_localhost, spans);
                }
            }
            if let Some(otherwise) = &node.otherwise
                && let Some(stmt) = &otherwise.stmt
            {
                scan_cst_stmt_pol102(stmt, source, file, allow_localhost, spans);
            }
        }
        StmtCst::MacroDef(def) => {
            scan_cst_items_pol102(&def.body, source, file, allow_localhost, spans);
        }
        _ => {}
    }
}

fn scan_cst_items_pol102(
    items: &[ProgramItemCst],
    source: &str,
    file: sast_source::FileId,
    allow_localhost: bool,
    spans: &mut Vec<TextSpan>,
) {
    for item in items {
        match item {
            ProgramItemCst::ProcStep(step) => {
                if step
                    .name
                    .as_ref()
                    .is_some_and(|name| name.text(source).eq_ignore_ascii_case("http"))
                {
                    let allowed =
                        allow_localhost && proc_http_localhost_allowed(&step.header_tokens, source);
                    if !allowed && let Some(span) = token_group_span(file, &step.tokens) {
                        spans.push(span);
                    }
                }
            }
            ProgramItemCst::GlobalStmt(node) => {
                scan_filename_tokens(&node.tokens, source, file, allow_localhost, spans);
            }
            ProgramItemCst::DataStep(step) => {
                for stmt in &step.body {
                    scan_cst_stmt_pol102(stmt, source, file, allow_localhost, spans);
                }
            }
            ProgramItemCst::MacroDef(def) => {
                scan_cst_items_pol102(&def.body, source, file, allow_localhost, spans);
            }
            ProgramItemCst::Error(node) => {
                scan_filename_tokens(&node.tokens, source, file, allow_localhost, spans);
            }
            ProgramItemCst::MacroStmt(_) | ProgramItemCst::Empty(_) => {}
        }
    }
}

fn pol102(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let allow_localhost = ctx.config.option_bool(meta.id, "allow_localhost", false);
    let mut spans = Vec::new();
    scan_cst_items_pol102(
        &ctx.input.cst.items,
        ctx.input.source,
        ctx.input.file_id,
        allow_localhost,
        &mut spans,
    );
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans.dedup();
    reports(ctx, meta, spans);
}

fn scan_dataset_ref_concat(dataset: &DatasetRef, spans: &mut Vec<TextSpan>) {
    for option in &dataset.options {
        if let DatasetOption::Where { expr, .. } = option {
            scan_expr_concat(expr, spans);
        }
    }
}

fn scan_expr_concat(expr: &Expr, spans: &mut Vec<TextSpan>) {
    if matches!(
        expr,
        Expr::Binary {
            op: BinaryOp::Concat,
            ..
        }
    ) {
        spans.push(expr.span());
    }
    match expr {
        Expr::Unary { operand, .. } => scan_expr_concat(operand, spans),
        Expr::Binary { lhs, rhs, .. } => {
            scan_expr_concat(lhs, spans);
            scan_expr_concat(rhs, spans);
        }
        Expr::In { lhs, items, .. } => {
            scan_expr_concat(lhs, spans);
            for item in items {
                scan_expr_concat(item, spans);
            }
        }
        Expr::IsNull { lhs, .. } => scan_expr_concat(lhs, spans),
        Expr::Case {
            operand,
            when_clauses,
            else_expr,
            ..
        } => {
            if let Some(operand) = operand {
                scan_expr_concat(operand, spans);
            }
            for when in when_clauses {
                scan_expr_concat(&when.condition, spans);
                scan_expr_concat(&when.value, spans);
            }
            if let Some(expr) = else_expr {
                scan_expr_concat(expr, spans);
            }
        }
        Expr::Call { args, .. } | Expr::Subscript { indices: args, .. } => {
            for arg in args {
                scan_expr_concat(arg, spans);
            }
        }
        Expr::Between { lhs, low, high, .. } => {
            scan_expr_concat(lhs, spans);
            scan_expr_concat(low, spans);
            scan_expr_concat(high, spans);
        }
        Expr::Distinct { expr, .. } => scan_expr_concat(expr, spans),
        Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
            scan_sql_query_concat(query, spans);
        }
        Expr::NamedArg { value, .. } => scan_expr_concat(value, spans),
        Expr::Literal { .. }
        | Expr::Var(_)
        | Expr::MacroCall { .. }
        | Expr::Calculated { .. }
        | Expr::Wildcard { .. }
        | Expr::OfVarList { .. }
        | Expr::Omitted { .. }
        | Expr::Error { .. } => {}
    }
}

fn scan_table_ref_concat(table: &SqlTableRef, spans: &mut Vec<TextSpan>) {
    match table {
        SqlTableRef::Subquery { query, .. } => scan_sql_query_concat(query, spans),
        SqlTableRef::Join {
            left, right, on, ..
        } => {
            scan_table_ref_concat(left, spans);
            scan_table_ref_concat(right, spans);
            if let Some(expr) = on {
                scan_expr_concat(expr, spans);
            }
        }
        SqlTableRef::Table { .. } | SqlTableRef::Connection { .. } => {}
    }
}

fn scan_sql_select_concat(select: &SqlSelect, spans: &mut Vec<TextSpan>) {
    for item in &select.items {
        if let SqlSelectItem::Expr { expr, .. } = item {
            scan_expr_concat(expr, spans);
        }
    }
    for table in &select.from {
        scan_table_ref_concat(table, spans);
    }
    if let Some(expr) = &select.where_clause {
        scan_expr_concat(expr, spans);
    }
    for expr in &select.group_by {
        scan_expr_concat(expr, spans);
    }
    if let Some(expr) = &select.having {
        scan_expr_concat(expr, spans);
    }
}

fn scan_sql_query_concat(query: &SqlQuery, spans: &mut Vec<TextSpan>) {
    scan_sql_query_body_concat(&query.body, spans);
    for item in &query.order_by {
        scan_expr_concat(&item.expr, spans);
    }
}

fn scan_sql_query_body_concat(body: &SqlQueryBody, spans: &mut Vec<TextSpan>) {
    match body {
        SqlQueryBody::Select(select) => scan_sql_select_concat(select, spans),
        SqlQueryBody::SetOp { left, right, .. } => {
            scan_sql_query_body_concat(left, spans);
            scan_sql_query_body_concat(right, spans);
        }
    }
}

fn scan_sql_stmt_concat(stmt: &SqlStmt, spans: &mut Vec<TextSpan>) {
    match stmt {
        SqlStmt::CreateTable {
            kind: sast_syntax::ast::SqlCreateKind::AsQuery(query),
            ..
        } => scan_sql_query_concat(query, spans),
        SqlStmt::CreateView { query, .. } | SqlStmt::Select { query, .. } => {
            scan_sql_query_concat(query, spans);
        }
        SqlStmt::Insert { source, .. } => match source {
            SqlInsertSource::Query(query) => scan_sql_query_concat(query, spans),
            SqlInsertSource::Values(rows) => {
                for row in rows {
                    for expr in row {
                        scan_expr_concat(expr, spans);
                    }
                }
            }
            SqlInsertSource::SetClauses(assignments) => {
                for assignment in assignments {
                    scan_expr_concat(&assignment.value, spans);
                }
            }
        },
        SqlStmt::Update {
            assignments,
            where_clause,
            ..
        } => {
            for assignment in assignments {
                scan_expr_concat(&assignment.value, spans);
            }
            if let Some(expr) = where_clause {
                scan_expr_concat(expr, spans);
            }
        }
        SqlStmt::Delete {
            where_clause: Some(expr),
            ..
        } => scan_expr_concat(expr, spans),
        SqlStmt::Validate {
            query: Some(query), ..
        } => scan_sql_query_concat(query, spans),
        _ => {}
    }
}

fn scan_dataset_list_item_concat(item: &DatasetListItem, spans: &mut Vec<TextSpan>) {
    if let DatasetListItem::Ref(dataset) = item {
        scan_dataset_ref_concat(dataset, spans);
    }
}

fn scan_data_step_concat(step: &sast_syntax::ast::DataStep, spans: &mut Vec<TextSpan>) {
    for output in &step.outputs {
        scan_dataset_ref_concat(output, spans);
    }
    for stmt in &step.body {
        walk_stmt_exprs(stmt, &mut |expr| {
            if matches!(
                expr,
                Expr::Binary {
                    op: BinaryOp::Concat,
                    ..
                }
            ) {
                spans.push(expr.span());
            }
        });
        walk_stmt(stmt, &mut |stmt| match stmt {
            Stmt::Set { datasets, .. }
            | Stmt::Merge { datasets, .. }
            | Stmt::Modify { datasets, .. } => {
                for dataset in datasets {
                    scan_dataset_list_item_concat(dataset, spans);
                }
            }
            Stmt::Output { targets, .. } => {
                for target in targets {
                    scan_dataset_ref_concat(target, spans);
                }
            }
            Stmt::MacroDef(def) => scan_program_items_concat(&def.body, spans),
            _ => {}
        });
    }
}

fn scan_program_items_concat(items: &[ProgramItem], spans: &mut Vec<TextSpan>) {
    for item in items {
        match item {
            ProgramItem::DataStep(step) => scan_data_step_concat(step, spans),
            ProgramItem::ProcStep(step) => {
                if let ProcBody::Sql(statements) = &step.body {
                    for statement in statements {
                        scan_sql_stmt_concat(statement, spans);
                    }
                }
            }
            ProgramItem::MacroDef(def) => scan_program_items_concat(&def.body, spans),
            _ => {}
        }
    }
}

fn pol307(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    scan_program_items_concat(&ctx.input.ast.items, &mut spans);
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans.dedup();
    reports(ctx, meta, spans);
}

fn pol301(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        if let ProgramItem::DataStep(step) = item {
            for st in &step.body {
                walk_stmt_exprs(st, &mut |e| {
                    if matches!(
                        e,
                        Expr::Literal {
                            kind: LiteralKind::Missing,
                            ..
                        }
                    ) {
                        spans.push(e.span())
                    }
                })
            }
        }
    }
    reports(ctx, meta, spans)
}

fn format_base(fmt: &str) -> String {
    let f = fmt
        .trim()
        .trim_start_matches('$')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let cut = f.find(char::is_numeric).unwrap_or(f.len());
    f[..cut].to_string()
}
fn flagged_format(raw: &str) -> bool {
    matches!(
        format_base(raw).as_str(),
        "date"
            | "ddmmyy"
            | "ddmmyyb"
            | "ddmmyyc"
            | "ddmmyyd"
            | "ddmmyyn"
            | "ddmmyyp"
            | "ddmmyys"
            | "mmddyy"
            | "mmddyyb"
            | "mmddyyc"
            | "mmddyyd"
            | "mmddyyn"
            | "mmddyyp"
            | "mmddyys"
            | "yymmdd"
            | "yymmddb"
            | "yymmddc"
            | "yymmddd"
            | "yymmddn"
            | "yymmddp"
            | "yymmdds"
            | "worddate"
            | "worddatx"
            | "monyy"
            | "weekdate"
            | "nldate"
            | "datetime"
            | "mdyampm"
            | "time"
            | "timeampm"
            | "tod"
            | "hhmm"
            | "mmss"
    )
}
fn pol302(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        match item {
            ProgramItem::DataStep(step) => {
                for st in &step.body {
                    match st {
                        Stmt::Format { formats, span, .. }
                        | Stmt::Informat { formats, span, .. }
                            if formats.iter().any(|f| flagged_format(f)) =>
                        {
                            spans.push(*span)
                        }
                        _ => {}
                    }
                    walk_stmt_exprs(st, &mut |e| {
                        if let Expr::Literal {
                            kind: LiteralKind::Format(f),
                            span,
                        } = e
                            && flagged_format(f)
                        {
                            spans.push(*span)
                        }
                    })
                }
            }
            ProgramItem::ProcStep(step) if matches!(&step.body, ProcBody::Sql(_)) => {
                if let ProcBody::Sql(stmts) = &step.body {
                    for stmt in stmts {
                        let raw = match stmt {
                            sast_syntax::ast::SqlStmt::Generic { raw_text, .. }
                            | sast_syntax::ast::SqlStmt::AlterTable { raw_text, .. }
                            | sast_syntax::ast::SqlStmt::Connect { raw_text, .. }
                            | sast_syntax::ast::SqlStmt::Execute { raw_text, .. }
                            | sast_syntax::ast::SqlStmt::Describe { raw_text, .. }
                            | sast_syntax::ast::SqlStmt::Reset { raw_text, .. } => {
                                Some(raw_text.as_str())
                            }
                            _ => None,
                        };
                        if let Some(raw) = raw {
                            let lx = lex(ctx.input.file_id, raw, LexerMode::Expression);
                            for pair in lx.tokens.windows(3) {
                                if pair[0].kind == TokenKind::Ident
                                    && pair[0].text(raw).eq_ignore_ascii_case("format")
                                    && pair[1].kind == TokenKind::Eq
                                    && flagged_format(pair[2].text(raw))
                                {
                                    spans.push(stmt.span())
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for item in &ctx.input.cst.items {
        let ProgramItemCst::ProcStep(step) = item else {
            continue;
        };
        let sast_syntax::ProcBodyCst::Sql(statements) = &step.body else {
            continue;
        };
        for statement in statements {
            for window in statement.tokens().windows(3) {
                if window[0].is_keyword(&ctx.input.cst.source, "format")
                    && window[1].kind == TokenKind::Eq
                    && window[2].kind == TokenKind::Ident
                    && flagged_format(window[2].text(&ctx.input.cst.source))
                {
                    spans.push(TextSpan::raw(ctx.input.file_id, window[2].range));
                }
            }
        }
    }
    reports(ctx, meta, spans)
}
fn pol303(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let spans = ctx
        .input
        .ast
        .items
        .iter()
        .filter_map(|i| match i {
            ProgramItem::ProcStep(step)
                if step.name.as_ref().is_some_and(|n| n.normalized == "sql") =>
            {
                Some(step.span)
            }
            _ => None,
        })
        .collect();
    reports(ctx, meta, spans)
}
fn pol304(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    fn scan_stmt(stmt: &StmtCst, source: &str, file: sast_source::FileId, out: &mut Vec<TextSpan>) {
        let unstructured = match stmt {
            StmtCst::Generic(n) => Some(&n.tokens),
            StmtCst::Error(n) => Some(&n.tokens),
            _ => None,
        };
        if let Some(tokens) = unstructured {
            let ids: Vec<_> = tokens
                .iter()
                .filter(|t| t.kind == TokenKind::Ident)
                .collect();
            if ids.len() >= 2
                && ids[0].text(source).eq_ignore_ascii_case("declare")
                && matches!(
                    ids[1].text(source).to_ascii_lowercase().as_str(),
                    "hash" | "hiter"
                )
            {
                out.push(TextSpan::raw(file, ids[0].range))
            }
        }
        match stmt {
            StmtCst::If(n) => {
                if let Some(s) = &n.then_branch {
                    scan_stmt(s, source, file, out)
                }
                if let Some(s) = &n.else_branch {
                    scan_stmt(s, source, file, out)
                }
            }
            StmtCst::Do(n) => {
                for s in &n.body {
                    scan_stmt(s, source, file, out)
                }
            }
            StmtCst::MacroDef(d) => scan_items(&d.body, source, file, out),
            _ => {}
        }
    }
    fn scan_items(
        items: &[ProgramItemCst],
        source: &str,
        file: sast_source::FileId,
        out: &mut Vec<TextSpan>,
    ) {
        for item in items {
            match item {
                ProgramItemCst::DataStep(step) => {
                    for st in &step.body {
                        scan_stmt(st, source, file, out)
                    }
                }
                ProgramItemCst::MacroDef(def) => scan_items(&def.body, source, file, out),
                _ => {}
            }
        }
    }
    let mut spans = Vec::new();
    scan_items(
        &ctx.input.cst.items,
        &ctx.input.cst.source,
        ctx.input.file_id,
        &mut spans,
    );
    reports(ctx, meta, spans)
}
fn pol305(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        if let ProgramItem::DataStep(step) = item {
            for st in &step.body {
                walk_stmt(st, &mut |st| {
                    if let Stmt::Call { routine, span, .. } = st
                        && routine.raw.to_ascii_lowercase().as_str().starts_with("prx")
                    {
                        spans.push(*span)
                    }
                });
                walk_stmt_exprs(st, &mut |e| {
                    if let Expr::Call { callee, span, .. } = e
                        && callee.raw.to_ascii_lowercase().as_str().starts_with("prx")
                    {
                        spans.push(*span)
                    }
                })
            }
        }
    }
    spans.sort_by_key(|s| (s.range.start, s.range.end));
    spans.dedup();
    reports(ctx, meta, spans)
}
fn pol306(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        match item {
            ProgramItem::MacroDef(def) => spans.push(def.span),
            ProgramItem::DataStep(step) => {
                for st in &step.body {
                    walk_stmt(st, &mut |st| {
                        if let Stmt::MacroDef(def) = st {
                            spans.push(def.span)
                        }
                    })
                }
            }
            _ => {}
        }
    }
    reports(ctx, meta, spans)
}
