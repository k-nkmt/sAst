use sast_syntax::ast::{DottedName, Expr, Program, Stmt, UnaryOp};
use sast_syntax::{LexerMode, ProgramCst, TokenKind, lex};

pub use crate::engine::{ExcludedRanges, collect_excluded_ranges_with_tokens};

pub fn normalize_dataset_name(name: &DottedName) -> Option<String> {
    if name.has_macro || name.parts.is_empty() {
        return None;
    }
    let text = name
        .parts
        .iter()
        .map(|part| part.normalized.as_str())
        .collect::<Vec<_>>()
        .join(".");
    Some(if text.contains('.') {
        text
    } else {
        format!("work.{text}")
    })
}

pub fn extract_numeric_literal(expr: &Expr) -> Option<f64> {
    match expr {
        Expr::Literal {
            kind: sast_syntax::ast::LiteralKind::Number(text),
            ..
        } => text.parse().ok(),
        Expr::Unary { op, operand, .. } => {
            let value = extract_numeric_literal(operand)?;
            match op {
                UnaryOp::Minus => Some(-value),
                UnaryOp::Plus => Some(value),
                UnaryOp::Not => None,
            }
        }
        _ => None,
    }
}

pub fn walk_expr(expr: &Expr, f: &mut impl FnMut(&Expr)) {
    f(expr);
    match expr {
        Expr::Unary { operand, .. } => walk_expr(operand, f),
        Expr::Binary { lhs, rhs, .. } => {
            walk_expr(lhs, f);
            walk_expr(rhs, f);
        }
        Expr::In { lhs, items, .. } => {
            walk_expr(lhs, f);
            for item in items {
                walk_expr(item, f);
            }
        }
        Expr::IsNull { lhs, .. } => walk_expr(lhs, f),
        Expr::Case {
            operand,
            when_clauses,
            else_expr,
            ..
        } => {
            if let Some(operand) = operand {
                walk_expr(operand, f);
            }
            for when in when_clauses {
                walk_expr(&when.condition, f);
                walk_expr(&when.value, f);
            }
            if let Some(expr) = else_expr {
                walk_expr(expr, f);
            }
        }
        Expr::Call { args, .. } | Expr::Subscript { indices: args, .. } => {
            for arg in args {
                walk_expr(arg, f);
            }
        }
        Expr::Between { lhs, low, high, .. } => {
            walk_expr(lhs, f);
            walk_expr(low, f);
            walk_expr(high, f);
        }
        Expr::Distinct { expr, .. } => walk_expr(expr, f),
        Expr::NamedArg { value, .. } => walk_expr(value, f),
        Expr::Literal { .. }
        | Expr::Var(_)
        | Expr::MacroCall { .. }
        | Expr::Calculated { .. }
        | Expr::Wildcard { .. }
        | Expr::Subquery { .. }
        | Expr::Exists { .. }
        | Expr::OfVarList { .. }
        | Expr::Omitted { .. }
        | Expr::Error { .. } => {}
    }
}

pub fn walk_stmt(stmt: &Stmt, f: &mut impl FnMut(&Stmt)) {
    f(stmt);
    match stmt {
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            if let Some(stmt) = then_branch {
                walk_stmt(stmt, f);
            }
            if let Some(stmt) = else_branch {
                walk_stmt(stmt, f);
            }
        }
        Stmt::DoBlock { body, .. }
        | Stmt::DoIterative { body, .. }
        | Stmt::DoValueList { body, .. }
        | Stmt::DoOver { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::DoUntil { body, .. } => {
            for stmt in body {
                walk_stmt(stmt, f);
            }
        }
        Stmt::Select {
            when_clauses,
            otherwise,
            ..
        } => {
            for when in when_clauses {
                if let Some(stmt) = &when.stmt {
                    walk_stmt(stmt, f);
                }
            }
            if let Some(stmt) = otherwise {
                walk_stmt(stmt, f);
            }
        }
        _ => {}
    }
}

pub fn walk_stmt_exprs(stmt: &Stmt, f: &mut impl FnMut(&Expr)) {
    walk_stmt(stmt, &mut |stmt| match stmt {
        Stmt::Assign { value, .. } | Stmt::Sum { value, .. } => walk_expr(value, f),
        Stmt::SubsettingIf { condition, .. } | Stmt::If { condition, .. } => {
            walk_expr(condition, f)
        }
        Stmt::DoIterative {
            start,
            stop,
            step,
            condition,
            ..
        } => {
            walk_expr(start, f);
            if let Some(stop) = stop {
                walk_expr(stop, f);
            }
            if let Some(step) = step {
                walk_expr(step, f);
            }
            if let Some(condition) = condition {
                walk_expr(&condition.condition, f);
            }
        }
        Stmt::DoValueList { items, .. } => {
            for item in items {
                walk_expr(&item.start, f);
                if let Some(stop) = &item.stop {
                    walk_expr(stop, f);
                }
                if let Some(step) = &item.step {
                    walk_expr(step, f);
                }
                if let Some(condition) = &item.condition {
                    walk_expr(&condition.condition, f);
                }
            }
        }
        Stmt::DoWhile { condition, .. } | Stmt::DoUntil { condition, .. } => {
            walk_expr(condition, f)
        }
        Stmt::Select {
            expr, when_clauses, ..
        } => {
            if let Some(expr) = expr {
                walk_expr(expr, f);
            }
            for when in when_clauses {
                for condition in &when.conditions {
                    walk_expr(condition, f);
                }
            }
        }
        Stmt::Where { condition, .. } => walk_expr(condition, f),
        Stmt::Call { args, .. } => {
            for arg in args {
                walk_expr(arg, f);
            }
        }
        _ => {}
    });
}

pub fn unquote_sas_string(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let quote = raw.as_bytes().first().copied()?;
    if !matches!(quote, b'\'' | b'"') || raw.len() < 2 || raw.as_bytes().last() != Some(&quote) {
        return None;
    }
    let inner = &raw[1..raw.len() - 1];
    let doubled = match quote {
        b'\'' => "''",
        b'"' => "\"\"",
        _ => unreachable!(),
    };
    let quote_char = quote as char;
    Some(inner.replace(doubled, &quote_char.to_string()))
}

pub fn walk_program_stmts(program: &Program, f: &mut impl FnMut(&Stmt)) {
    for item in &program.items {
        if let sast_syntax::ast::ProgramItem::DataStep(step) = item {
            for stmt in &step.body {
                walk_stmt(stmt, f);
            }
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum DeclaredType {
    Char,
    Num,
}

pub fn parse_length_or_attrib_vars(raw_text: &str) -> Vec<(String, DeclaredType)> {
    let lexed = lex(sast_source::FileId(0), raw_text, LexerMode::Expression);
    let tokens: Vec<_> = lexed
        .tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .collect();
    let mut out: Vec<(String, DeclaredType)> = Vec::new();
    let mut current_group: Vec<usize> = Vec::new();
    for token in tokens {
        match token.kind {
            TokenKind::Ident => {
                let text = token.text(raw_text).to_ascii_lowercase();
                if !matches!(text.as_str(), "length" | "attrib" | "char" | "numeric") {
                    current_group.push(out.len());
                    out.push((text, DeclaredType::Num));
                }
            }
            TokenKind::Dollar => {
                for index in &current_group {
                    out[*index].1 = DeclaredType::Char;
                }
            }
            TokenKind::Number | TokenKind::Semi => current_group.clear(),
            TokenKind::Comma => {}
            _ => {}
        }
    }
    out
}

pub fn collect_excluded_ranges(source: &str, cst: &ProgramCst) -> ExcludedRanges {
    let lexed = lex(cst.file_id, source, LexerMode::Program);
    collect_excluded_ranges_with_tokens(&lexed.tokens)
}
