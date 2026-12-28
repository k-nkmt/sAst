use sast_source::{FileId, TextSpan};
use sast_syntax::{
    DoKindCst, ExprCst, MacroStmtCst, ProcBodyCst, ProgramCst, ProgramItemCst, SqlQueryBodyCst,
    SqlQueryCst, SqlStmtCst, StmtCst, Token, TokenKind,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeywordToken {
    pub span: TextSpan,
    pub text: String,
}

pub fn collect_role_confirmed_keywords(source: &str, cst: &ProgramCst) -> Vec<KeywordToken> {
    let mut out = Vec::new();
    collect_items(source, cst.file_id, &cst.items, &mut out);
    out.sort_by_key(|keyword| keyword.span.range.start);
    out.dedup_by_key(|keyword| keyword.span.range);
    out
}

fn push(source: &str, file: FileId, token: &Token, out: &mut Vec<KeywordToken>) {
    out.push(KeywordToken {
        span: TextSpan::raw(file, token.range),
        text: token.text(source).to_string(),
    });
}
fn push_opt(source: &str, file: FileId, token: Option<&Token>, out: &mut Vec<KeywordToken>) {
    if let Some(token) = token {
        push(source, file, token, out);
    }
}

fn collect_items(
    source: &str,
    file: FileId,
    items: &[ProgramItemCst],
    out: &mut Vec<KeywordToken>,
) {
    for item in items {
        match item {
            ProgramItemCst::DataStep(step) => {
                push(source, file, &step.data_kw, out);
                push_opt(source, file, step.run_kw.as_ref(), out);
                for stmt in &step.body {
                    collect_stmt(source, file, stmt, out);
                }
            }
            ProgramItemCst::ProcStep(step) => {
                push(source, file, &step.proc_kw, out);
                push_opt(source, file, step.name.as_ref(), out);
                if let Some(terminator) = &step.terminator {
                    push(source, file, &terminator.keyword, out);
                }
                if let ProcBodyCst::Sql(stmts) = &step.body {
                    for stmt in stmts {
                        collect_sql_stmt(source, file, stmt, out);
                    }
                }
            }
            ProgramItemCst::MacroDef(def) => {
                push(source, file, &def.macro_kw, out);
                push_opt(source, file, def.mend_kw.as_ref(), out);
                collect_items(source, file, &def.body, out);
            }
            ProgramItemCst::MacroStmt(stmt) => collect_macro_stmt(source, file, stmt, out),
            ProgramItemCst::GlobalStmt(stmt) => {
                if let Some(token) = stmt.tokens.first() {
                    push(source, file, token, out);
                }
            }
            ProgramItemCst::Empty(_) | ProgramItemCst::Error(_) => {}
        }
    }
}

fn collect_macro_stmt(
    source: &str,
    file: FileId,
    stmt: &MacroStmtCst,
    out: &mut Vec<KeywordToken>,
) {
    let (directive, head_is_keyword) = match stmt {
        MacroStmtCst::Let(node)
        | MacroStmtCst::Put(node)
        | MacroStmtCst::Local(node)
        | MacroStmtCst::Global(node)
        | MacroStmtCst::Call(node)
        | MacroStmtCst::Directive(node) => (node, true),
        MacroStmtCst::Generic(node) => (node, false),
    };
    if head_is_keyword {
        push(source, file, &directive.macro_token, out);
    }
    for token in &directive.tokens {
        if token.kind == TokenKind::MacroIdent
            && matches!(
                token.text(source).to_ascii_lowercase().as_str(),
                "%if"
                    | "%put"
                    | "%let"
                    | "%then"
                    | "%else"
                    | "%do"
                    | "%to"
                    | "%by"
                    | "%while"
                    | "%until"
                    | "%end"
                    | "%include"
                    | "%return"
                    | "%goto"
                    | "%abort"
                    | "%sysexec"
            )
        {
            push(source, file, token, out);
        }
    }
}

fn collect_stmt(source: &str, file: FileId, stmt: &StmtCst, out: &mut Vec<KeywordToken>) {
    match stmt {
        StmtCst::If(node) => {
            push(source, file, &node.if_kw, out);
            push_opt(source, file, node.then_kw.as_ref(), out);
            push_opt(source, file, node.else_kw.as_ref(), out);
            collect_expr(source, file, &node.condition, out);
            if let Some(branch) = &node.then_branch {
                collect_stmt(source, file, branch, out);
            }
            if let Some(branch) = &node.else_branch {
                collect_stmt(source, file, branch, out);
            }
        }
        StmtCst::Do(node) => {
            push(source, file, &node.do_kw, out);
            push_opt(source, file, node.end_kw.as_ref(), out);
            match &node.kind {
                DoKindCst::Block => {}
                DoKindCst::Iterative {
                    start,
                    to_kw,
                    stop,
                    by_kw,
                    step,
                    loop_cond,
                    ..
                } => {
                    push_opt(source, file, to_kw.as_ref(), out);
                    push_opt(source, file, by_kw.as_ref(), out);
                    collect_expr(source, file, start, out);
                    if let Some(stop) = stop {
                        collect_expr(source, file, stop, out);
                    }
                    if let Some(step) = step {
                        collect_expr(source, file, step, out);
                    }
                    if let Some(condition) = loop_cond {
                        push(source, file, &condition.kw, out);
                        collect_expr(source, file, &condition.condition, out);
                    }
                }
                DoKindCst::ValueList { items, .. } => {
                    for item in items {
                        push_opt(source, file, item.to_kw.as_ref(), out);
                        push_opt(source, file, item.by_kw.as_ref(), out);
                        collect_expr(source, file, &item.start, out);
                        if let Some(stop) = &item.stop {
                            collect_expr(source, file, stop, out);
                        }
                        if let Some(step) = &item.step {
                            collect_expr(source, file, step, out);
                        }
                        if let Some(condition) = &item.loop_cond {
                            push(source, file, &condition.kw, out);
                            collect_expr(source, file, &condition.condition, out);
                        }
                    }
                }
                DoKindCst::Over { over_kw, .. } => push(source, file, over_kw, out),
                DoKindCst::While {
                    while_kw,
                    condition,
                } => {
                    push(source, file, while_kw, out);
                    collect_expr(source, file, condition, out);
                }
                DoKindCst::Until {
                    until_kw,
                    condition,
                } => {
                    push(source, file, until_kw, out);
                    collect_expr(source, file, condition, out);
                }
            }
            for stmt in &node.body {
                collect_stmt(source, file, stmt, out);
            }
        }
        StmtCst::Select(node) => {
            push(source, file, &node.select_kw, out);
            push_opt(source, file, node.end_kw.as_ref(), out);
            if let Some(expr) = &node.expr {
                collect_expr(source, file, expr, out);
            }
            for when in &node.when_clauses {
                push(source, file, &when.when_kw, out);
                for condition in &when.conditions {
                    collect_expr(source, file, &condition.item, out);
                }
                if let Some(stmt) = &when.stmt {
                    collect_stmt(source, file, stmt, out);
                }
            }
            if let Some(otherwise) = &node.otherwise {
                push(source, file, &otherwise.otherwise_kw, out);
                if let Some(stmt) = &otherwise.stmt {
                    collect_stmt(source, file, stmt, out);
                }
            }
        }
        StmtCst::Where(node) => {
            push(source, file, &node.where_kw, out);
            collect_expr(source, file, &node.condition, out);
        }
        StmtCst::Macro(macro_stmt) => collect_macro_stmt(source, file, macro_stmt, out),
        StmtCst::MacroDef(def) => {
            push(source, file, &def.macro_kw, out);
            push_opt(source, file, def.mend_kw.as_ref(), out);
            collect_items(source, file, &def.body, out);
        }
        StmtCst::Goto(node) => {
            push(source, file, &node.keyword, out);
            if node.keyword.text(source).eq_ignore_ascii_case("go")
                && let Some(token) = node.tokens.get(1)
                && token.text(source).eq_ignore_ascii_case("to")
            {
                push(source, file, token, out);
            }
        }
        StmtCst::Leave(_)
        | StmtCst::Continue(_)
        | StmtCst::Set(_)
        | StmtCst::Merge(_)
        | StmtCst::Modify(_)
        | StmtCst::By(_)
        | StmtCst::Output(_)
        | StmtCst::Delete(_)
        | StmtCst::Stop(_)
        | StmtCst::Abort(_)
        | StmtCst::Link(_)
        | StmtCst::Return(_)
        | StmtCst::Replace(_)
        | StmtCst::Remove(_)
        | StmtCst::ErrorStmt(_)
        | StmtCst::List(_)
        | StmtCst::Lostcard(_)
        | StmtCst::Run(_)
        | StmtCst::Keep(_)
        | StmtCst::Drop(_)
        | StmtCst::Rename(_)
        | StmtCst::Retain(_)
        | StmtCst::Array(_)
        | StmtCst::Label(_)
        | StmtCst::Format(_)
        | StmtCst::Informat(_)
        | StmtCst::Length(_)
        | StmtCst::Attrib(_)
        | StmtCst::Input(_)
        | StmtCst::Put(_)
        | StmtCst::File(_)
        | StmtCst::Infile(_) => {
            if let Some(token) = stmt_tokens(stmt).first() {
                push(source, file, token, out);
            }
        }
        StmtCst::Assign(node) => {
            collect_expr(source, file, &node.target, out);
            collect_expr(source, file, &node.value, out);
        }
        StmtCst::Sum(node) => {
            collect_expr(source, file, &node.target, out);
            collect_expr(source, file, &node.value, out);
        }
        StmtCst::SubsettingIf(node) => {
            push(source, file, &node.if_kw, out);
            collect_expr(source, file, &node.condition, out);
        }
        StmtCst::Call(node) => {
            if let Some(token) = node.tokens.first() {
                push(source, file, token, out);
            }
            for arg in &node.args {
                collect_expr(source, file, &arg.item, out);
            }
        }
        StmtCst::Datalines(_) | StmtCst::Empty(_) | StmtCst::Generic(_) | StmtCst::Error(_) => {}
    }
}

fn collect_expr(source: &str, file: FileId, expr: &ExprCst, out: &mut Vec<KeywordToken>) {
    match expr {
        ExprCst::Paren { expr, .. } => collect_expr(source, file, expr, out),
        ExprCst::Unary { op, operand } => {
            if op.kind == TokenKind::Ident {
                push(source, file, op, out);
            }
            collect_expr(source, file, operand, out);
        }
        ExprCst::Binary {
            lhs,
            not_kw,
            op,
            rhs,
            ..
        } => {
            collect_expr(source, file, lhs, out);
            push_opt(source, file, not_kw.as_ref(), out);
            if op.kind == TokenKind::Ident {
                push(source, file, op, out);
            }
            collect_expr(source, file, rhs, out);
        }
        ExprCst::Between {
            lhs,
            not_kw,
            between_kw,
            low,
            and_kw,
            high,
        } => {
            collect_expr(source, file, lhs, out);
            push_opt(source, file, not_kw.as_ref(), out);
            push(source, file, between_kw, out);
            collect_expr(source, file, low, out);
            push_opt(source, file, and_kw.as_ref(), out);
            collect_expr(source, file, high, out);
        }
        ExprCst::Calculated { calculated_kw, .. } => push(source, file, calculated_kw, out),
        ExprCst::Distinct { distinct_kw, expr } => {
            push(source, file, distinct_kw, out);
            collect_expr(source, file, expr, out);
        }
        ExprCst::In {
            lhs,
            not_kw,
            in_kw,
            items,
            ..
        } => {
            collect_expr(source, file, lhs, out);
            push_opt(source, file, not_kw.as_ref(), out);
            push(source, file, in_kw, out);
            for item in items {
                collect_expr(source, file, &item.item, out);
            }
        }
        ExprCst::IsNull {
            lhs,
            is_kw,
            not_kw,
            target_kw,
        } => {
            collect_expr(source, file, lhs, out);
            push(source, file, is_kw, out);
            push_opt(source, file, not_kw.as_ref(), out);
            push(source, file, target_kw, out);
        }
        ExprCst::Case {
            case_kw,
            operand,
            when_clauses,
            else_clause,
            end_kw,
        } => {
            push(source, file, case_kw, out);
            if let Some(operand) = operand {
                collect_expr(source, file, operand, out);
            }
            for when in when_clauses {
                push(source, file, &when.when_kw, out);
                collect_expr(source, file, &when.condition, out);
                push_opt(source, file, when.then_kw.as_ref(), out);
                collect_expr(source, file, &when.value, out);
            }
            if let Some(else_clause) = else_clause {
                push(source, file, &else_clause.else_kw, out);
                collect_expr(source, file, &else_clause.value, out);
            }
            push_opt(source, file, end_kw.as_ref(), out);
        }
        ExprCst::Call { args, .. } => {
            for arg in args {
                collect_expr(source, file, &arg.item, out);
            }
        }
        ExprCst::Subscript { indices, .. } => {
            for index in indices {
                collect_expr(source, file, &index.item, out);
            }
        }
        ExprCst::Subquery { query, .. } | ExprCst::Exists { query, .. } => {
            collect_sql_query(source, file, query, out);
        }
        ExprCst::NamedArg { value, .. } => collect_expr(source, file, value, out),
        ExprCst::Literal(_)
        | ExprCst::FormatLiteral(_)
        | ExprCst::Name(_)
        | ExprCst::MacroCall(_)
        | ExprCst::Wildcard(_)
        | ExprCst::OfVarList { .. }
        | ExprCst::Omitted(_)
        | ExprCst::Error { .. } => {}
    }
}

fn collect_sql_stmt(source: &str, file: FileId, stmt: &SqlStmtCst, out: &mut Vec<KeywordToken>) {
    collect_sql_keywords_from_tokens(source, file, stmt.tokens(), out);
    match stmt {
        SqlStmtCst::Select { query, .. } => collect_sql_query(source, file, query, out),
        SqlStmtCst::CreateTable {
            kind: sast_syntax::SqlCreateKindCst::AsQuery { query, .. },
            ..
        } => {
            collect_sql_query(source, file, query, out);
        }
        SqlStmtCst::CreateView { query, .. } => collect_sql_query(source, file, query, out),
        SqlStmtCst::Insert {
            source: sast_syntax::SqlInsertSourceCst::Query { query, .. },
            ..
        } => {
            collect_sql_query(source, file, query, out);
        }
        _ => {}
    }
}

fn collect_sql_query(source: &str, file: FileId, query: &SqlQueryCst, out: &mut Vec<KeywordToken>) {
    collect_sql_keywords_from_tokens(source, file, &query.tokens, out);
    collect_sql_query_body(source, file, &query.body, out);
    for item in &query.order_by {
        collect_expr(source, file, &item.expr, out);
    }
}

fn collect_sql_query_body(
    source: &str,
    file: FileId,
    body: &SqlQueryBodyCst,
    out: &mut Vec<KeywordToken>,
) {
    match body {
        SqlQueryBodyCst::Select(select) => {
            collect_sql_keywords_from_tokens(source, file, &select.tokens, out);
            for item in &select.items {
                if let sast_syntax::SqlSelectItemCst::Expr { expr, .. } = item {
                    collect_expr(source, file, expr, out);
                }
            }
            if let Some(expr) = &select.where_clause {
                collect_expr(source, file, expr, out);
            }
            for expr in &select.group_by {
                collect_expr(source, file, expr, out);
            }
            if let Some(expr) = &select.having {
                collect_expr(source, file, expr, out);
            }
        }
        SqlQueryBodyCst::SetOp {
            op,
            outer_kw,
            all_kw,
            left,
            right,
            ..
        } => {
            push(source, file, op, out);
            push_opt(source, file, outer_kw.as_ref(), out);
            push_opt(source, file, all_kw.as_ref(), out);
            collect_sql_query_body(source, file, left, out);
            collect_sql_query_body(source, file, right, out);
        }
    }
}

fn collect_sql_keywords_from_tokens(
    source: &str,
    file: FileId,
    tokens: &[Token],
    out: &mut Vec<KeywordToken>,
) {
    for token in tokens {
        if token.kind != TokenKind::Ident {
            continue;
        }
        if matches!(
            token.text(source).to_ascii_lowercase().as_str(),
            "select"
                | "from"
                | "where"
                | "join"
                | "left"
                | "right"
                | "inner"
                | "outer"
                | "full"
                | "cross"
                | "on"
                | "group"
                | "by"
                | "having"
                | "order"
                | "create"
                | "table"
                | "view"
                | "as"
                | "insert"
                | "into"
                | "values"
                | "update"
                | "set"
                | "delete"
                | "drop"
                | "union"
                | "except"
                | "intersect"
                | "all"
                | "distinct"
        ) {
            push(source, file, token, out);
        }
    }
}

fn stmt_tokens(stmt: &StmtCst) -> &[Token] {
    match stmt {
        StmtCst::Assign(node) => &node.tokens,
        StmtCst::Sum(node) => &node.tokens,
        StmtCst::SubsettingIf(node) => &node.tokens,
        StmtCst::If(node) => &node.tokens,
        StmtCst::Do(node) => &node.tokens,
        StmtCst::Select(node) => &node.tokens,
        StmtCst::Leave(node)
        | StmtCst::Continue(node)
        | StmtCst::By(node)
        | StmtCst::Delete(node)
        | StmtCst::Stop(node)
        | StmtCst::Abort(node)
        | StmtCst::Goto(node)
        | StmtCst::Link(node)
        | StmtCst::Return(node)
        | StmtCst::Replace(node)
        | StmtCst::Remove(node)
        | StmtCst::ErrorStmt(node)
        | StmtCst::List(node)
        | StmtCst::Lostcard(node)
        | StmtCst::Run(node)
        | StmtCst::Keep(node)
        | StmtCst::Drop(node)
        | StmtCst::Rename(node)
        | StmtCst::Array(node)
        | StmtCst::Label(node)
        | StmtCst::Length(node)
        | StmtCst::Attrib(node)
        | StmtCst::Input(node)
        | StmtCst::Put(node)
        | StmtCst::File(node)
        | StmtCst::Infile(node) => &node.tokens,
        StmtCst::Set(node) | StmtCst::Merge(node) | StmtCst::Modify(node) => &node.tokens,
        StmtCst::Where(node) => &node.tokens,
        StmtCst::Output(node) => &node.tokens,
        StmtCst::Retain(node) => &node.tokens,
        StmtCst::Format(node) | StmtCst::Informat(node) => &node.tokens,
        StmtCst::Call(node) => &node.tokens,
        StmtCst::Datalines(node) => &node.tokens,
        StmtCst::Macro(_) => &[],
        StmtCst::MacroDef(node) => &node.tokens,
        StmtCst::Empty(_) => &[],
        StmtCst::Generic(node) => &node.tokens,
        StmtCst::Error(node) => &node.tokens,
    }
}
