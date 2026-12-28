use sast_source::TextSpan;
use sast_syntax::ast::{
    Expr, ProcBody, ProgramItem, SqlQuery, SqlQueryBody, SqlSelectItem, SqlStmt, SqlTableRef, Stmt,
};
use sast_syntax::{MacroStmtCst, ProgramItemCst, StmtCst};

use super::helpers::walk_stmt_exprs;
use crate::RuleMeta;
use crate::engine::LintContext;

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    match meta.id {
        "CMP301" => cmp301(meta, ctx),
        "CMP302" => cmp302(meta, ctx),
        "CMP303" => cmp303(meta, ctx),
        "CMP304" => cmp304(meta, ctx),
        _ => {}
    }
}
fn retain_outermost(spans: &mut Vec<TextSpan>) {
    let original = spans.clone();
    spans.retain(|span| {
        !original.iter().any(|other| {
            other.range.start <= span.range.start
                && span.range.end <= other.range.end
                && (other.range.start, other.range.end) != (span.range.start, span.range.end)
        })
    });
}
fn report(ctx: &mut LintContext<'_>, meta: &'static RuleMeta, span: TextSpan) {
    ctx.report(meta, span, meta.summary);
}

fn scan_call_depth(expr: &Expr, depth: usize, max: usize, spans: &mut Vec<TextSpan>) {
    match expr {
        Expr::Call { args, span, .. } => {
            let depth = depth + 1;
            if depth > max {
                spans.push(*span);
            }
            for arg in args {
                scan_call_depth(arg, depth, max, spans);
            }
        }
        Expr::Unary { operand, .. } => scan_call_depth(operand, depth, max, spans),
        Expr::Binary { lhs, rhs, .. } => {
            scan_call_depth(lhs, depth, max, spans);
            scan_call_depth(rhs, depth, max, spans);
        }
        Expr::In { lhs, items, .. } => {
            scan_call_depth(lhs, depth, max, spans);
            for item in items {
                scan_call_depth(item, depth, max, spans);
            }
        }
        Expr::IsNull { lhs, .. } => scan_call_depth(lhs, depth, max, spans),
        Expr::Case {
            operand,
            when_clauses,
            else_expr,
            ..
        } => {
            if let Some(expr) = operand {
                scan_call_depth(expr, depth, max, spans);
            }
            for when in when_clauses {
                scan_call_depth(&when.condition, depth, max, spans);
                scan_call_depth(&when.value, depth, max, spans);
            }
            if let Some(expr) = else_expr {
                scan_call_depth(expr, depth, max, spans);
            }
        }
        Expr::Subscript { indices, .. } => {
            for index in indices {
                scan_call_depth(index, depth, max, spans);
            }
        }
        Expr::Between { lhs, low, high, .. } => {
            scan_call_depth(lhs, depth, max, spans);
            scan_call_depth(low, depth, max, spans);
            scan_call_depth(high, depth, max, spans);
        }
        Expr::Distinct { expr, .. } | Expr::NamedArg { value: expr, .. } => {
            scan_call_depth(expr, depth, max, spans)
        }
        Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
            scan_query_calls(query, depth, max, spans)
        }
        _ => {}
    }
}
fn scan_query_calls(query: &SqlQuery, depth: usize, max: usize, spans: &mut Vec<TextSpan>) {
    if let SqlQueryBody::Select(select) = &query.body {
        for item in &select.items {
            if let SqlSelectItem::Expr { expr, .. } = item {
                scan_call_depth(expr, depth, max, spans);
            }
        }
        if let Some(expr) = &select.where_clause {
            scan_call_depth(expr, depth, max, spans);
        }
        for expr in &select.group_by {
            scan_call_depth(expr, depth, max, spans);
        }
        if let Some(expr) = &select.having {
            scan_call_depth(expr, depth, max, spans);
        }
        for table in &select.from {
            scan_table_calls(table, depth, max, spans);
        }
    }
    for item in &query.order_by {
        scan_call_depth(&item.expr, depth, max, spans);
    }
}
fn scan_table_calls(table: &SqlTableRef, depth: usize, max: usize, spans: &mut Vec<TextSpan>) {
    match table {
        SqlTableRef::Subquery { query, .. } => scan_query_calls(query, depth, max, spans),
        SqlTableRef::Join {
            left, right, on, ..
        } => {
            if let Some(expr) = on {
                scan_call_depth(expr, depth, max, spans);
            }
            scan_table_calls(left, depth, max, spans);
            scan_table_calls(right, depth, max, spans);
        }
        _ => {}
    }
}
fn cmp301(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let max = ctx.config.option_int(meta.id, "max_depth", 4).max(1) as usize;
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        match item {
            ProgramItem::DataStep(step) => {
                for stmt in &step.body {
                    walk_stmt_exprs(stmt, &mut |expr| scan_call_depth(expr, 0, max, &mut spans));
                }
            }
            ProgramItem::ProcStep(step) => {
                if let ProcBody::Sql(stmts) = &step.body {
                    for stmt in stmts {
                        match stmt {
                            SqlStmt::Select { query, .. } => {
                                scan_query_calls(query, 0, max, &mut spans)
                            }
                            SqlStmt::Update {
                                assignments,
                                where_clause,
                                ..
                            } => {
                                for assignment in assignments {
                                    scan_call_depth(&assignment.value, 0, max, &mut spans);
                                }
                                if let Some(expr) = where_clause {
                                    scan_call_depth(expr, 0, max, &mut spans);
                                }
                            }
                            SqlStmt::Delete {
                                where_clause: Some(expr),
                                ..
                            } => scan_call_depth(expr, 0, max, &mut spans),
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans.dedup();
    retain_outermost(&mut spans);
    for span in spans {
        report(ctx, meta, span);
    }
}

fn stmt_nesting(stmt: &Stmt, depth: usize, max: usize, spans: &mut Vec<TextSpan>) {
    let structural = matches!(
        stmt,
        Stmt::If { .. }
            | Stmt::DoBlock { .. }
            | Stmt::DoIterative { .. }
            | Stmt::DoValueList { .. }
            | Stmt::DoOver { .. }
            | Stmt::DoWhile { .. }
            | Stmt::DoUntil { .. }
            | Stmt::Select { .. }
    );
    let depth = if structural { depth + 1 } else { depth };
    if structural && depth > max {
        spans.push(stmt_span(stmt));
    }
    match stmt {
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            if let Some(branch) = then_branch {
                stmt_nesting(branch, depth, max, spans);
            }
            if let Some(branch) = else_branch {
                let child_depth = if matches!(branch.as_ref(), Stmt::If { .. }) {
                    depth - 1
                } else {
                    depth
                };
                stmt_nesting(branch, child_depth, max, spans);
            }
        }
        Stmt::DoBlock { body, .. }
        | Stmt::DoIterative { body, .. }
        | Stmt::DoValueList { body, .. }
        | Stmt::DoOver { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::DoUntil { body, .. } => {
            for child in body {
                stmt_nesting(child, depth, max, spans);
            }
        }
        Stmt::Select {
            when_clauses,
            otherwise,
            ..
        } => {
            for when in when_clauses {
                if let Some(stmt) = &when.stmt {
                    stmt_nesting(stmt, depth, max, spans);
                }
            }
            if let Some(stmt) = otherwise {
                stmt_nesting(stmt, depth, max, spans);
            }
        }
        _ => {}
    }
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
fn cmp302(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let max = ctx.config.option_int(meta.id, "max_depth", 4).max(1) as usize;
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        if let ProgramItem::DataStep(step) = item {
            for stmt in &step.body {
                stmt_nesting(stmt, 0, max, &mut spans);
            }
        }
    }
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans.dedup();
    retain_outermost(&mut spans);
    for span in spans {
        report(ctx, meta, span);
    }
}

pub(super) fn collect_macro_stmt_nodes<'a>(
    items: &'a [ProgramItemCst],
    out: &mut Vec<&'a MacroStmtCst>,
) {
    fn walk_node<'a>(node: &'a StmtCst, out: &mut Vec<&'a MacroStmtCst>) {
        match node {
            StmtCst::Macro(macro_stmt) => out.push(macro_stmt),
            StmtCst::MacroDef(def) => collect_macro_stmt_nodes(&def.body, out),
            StmtCst::If(node) => {
                if let Some(stmt) = &node.then_branch {
                    walk_node(stmt, out);
                }
                if let Some(stmt) = &node.else_branch {
                    walk_node(stmt, out);
                }
            }
            StmtCst::Do(node) => {
                for child in &node.body {
                    walk_node(child, out);
                }
            }
            StmtCst::Select(node) => {
                for when in &node.when_clauses {
                    if let Some(stmt) = &when.stmt {
                        walk_node(stmt, out);
                    }
                }
                if let Some(otherwise) = &node.otherwise
                    && let Some(stmt) = &otherwise.stmt
                {
                    walk_node(stmt, out);
                }
            }
            _ => {}
        }
    }
    for item in items {
        match item {
            ProgramItemCst::MacroStmt(macro_stmt) => out.push(macro_stmt),
            ProgramItemCst::MacroDef(def) => collect_macro_stmt_nodes(&def.body, out),
            ProgramItemCst::DataStep(step) => {
                for node in &step.body {
                    walk_node(node, out);
                }
            }
            _ => {}
        }
    }
}
fn macro_token(stmt: &MacroStmtCst) -> &sast_syntax::Token {
    match stmt {
        MacroStmtCst::Let(node)
        | MacroStmtCst::Put(node)
        | MacroStmtCst::Local(node)
        | MacroStmtCst::Global(node)
        | MacroStmtCst::Call(node)
        | MacroStmtCst::Directive(node)
        | MacroStmtCst::Generic(node) => &node.macro_token,
    }
}

fn cmp303(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let max = ctx.config.option_int(meta.id, "max_depth", 3).max(1) as usize;
    let mut nodes = Vec::new();
    collect_macro_stmt_nodes(&ctx.input.cst.items, &mut nodes);
    nodes.sort_by_key(|stmt| macro_token(stmt).range.start);
    let mut depth = 0usize;
    let mut spans = Vec::new();
    let mut previous_macro = String::new();
    for stmt in nodes {
        let token = macro_token(stmt);
        let name = token.text(ctx.input.source).to_ascii_lowercase();
        match name.as_str() {
            "%if" => {
                if previous_macro != "%else" {
                    depth += 1;
                    if depth > max {
                        spans.push(TextSpan::raw(ctx.input.file_id, token.range));
                    }
                }
            }
            "%do" => {
                depth += 1;
                if depth > max {
                    spans.push(TextSpan::raw(ctx.input.file_id, token.range));
                }
            }
            "%end" => depth = depth.saturating_sub(1),
            _ => {}
        }
        previous_macro = name;
    }
    spans.dedup();
    retain_outermost(&mut spans);
    for span in spans {
        report(ctx, meta, span);
    }
}

fn scan_query_depth(query: &SqlQuery, depth: usize, max: usize, spans: &mut Vec<TextSpan>) {
    if depth > max {
        spans.push(query.span);
    }
    if let SqlQueryBody::Select(select) = &query.body {
        for table in &select.from {
            scan_table_depth(table, depth, max, spans);
        }
        let mut exprs = Vec::new();
        for item in &select.items {
            if let SqlSelectItem::Expr { expr, .. } = item {
                exprs.push(expr);
            }
        }
        if let Some(expr) = &select.where_clause {
            exprs.push(expr);
        }
        for expr in &select.group_by {
            exprs.push(expr);
        }
        if let Some(expr) = &select.having {
            exprs.push(expr);
        }
        for expr in exprs {
            scan_expr_query_depth(expr, depth, max, spans);
        }
    }
}
fn scan_table_depth(table: &SqlTableRef, depth: usize, max: usize, spans: &mut Vec<TextSpan>) {
    match table {
        SqlTableRef::Subquery { query, .. } => scan_query_depth(query, depth + 1, max, spans),
        SqlTableRef::Join {
            left, right, on, ..
        } => {
            if let Some(expr) = on {
                scan_expr_query_depth(expr, depth, max, spans);
            }
            scan_table_depth(left, depth, max, spans);
            scan_table_depth(right, depth, max, spans);
        }
        _ => {}
    }
}
fn scan_expr_query_depth(expr: &Expr, depth: usize, max: usize, spans: &mut Vec<TextSpan>) {
    match expr {
        Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
            scan_query_depth(query, depth + 1, max, spans)
        }
        Expr::Unary { operand, .. } => scan_expr_query_depth(operand, depth, max, spans),
        Expr::Binary { lhs, rhs, .. } => {
            scan_expr_query_depth(lhs, depth, max, spans);
            scan_expr_query_depth(rhs, depth, max, spans);
        }
        Expr::Call { args, .. } => {
            for arg in args {
                scan_expr_query_depth(arg, depth, max, spans);
            }
        }
        Expr::In { lhs, items, .. } => {
            scan_expr_query_depth(lhs, depth, max, spans);
            for item in items {
                scan_expr_query_depth(item, depth, max, spans);
            }
        }
        _ => {}
    }
}
fn cmp304(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    let max = ctx.config.option_int(meta.id, "max_depth", 3).max(1) as usize;
    let mut spans = Vec::new();
    for item in &ctx.input.ast.items {
        if let ProgramItem::ProcStep(step) = item
            && let ProcBody::Sql(stmts) = &step.body
        {
            for stmt in stmts {
                match stmt {
                    SqlStmt::Select { query, .. } => scan_query_depth(query, 0, max, &mut spans),
                    SqlStmt::CreateTable {
                        kind: sast_syntax::ast::SqlCreateKind::AsQuery(query),
                        ..
                    }
                    | SqlStmt::CreateView { query, .. } => {
                        scan_query_depth(query, 0, max, &mut spans)
                    }
                    _ => {}
                }
            }
        }
    }
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans.dedup();
    retain_outermost(&mut spans);
    for span in spans {
        report(ctx, meta, span);
    }
}
