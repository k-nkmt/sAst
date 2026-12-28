use std::collections::BTreeSet;

use sast_source::TextSpan;
use sast_syntax::ast::{
    ArrayDim, AssignTarget, DataStep, DatasetListItem, DatasetOption, DottedName, Expr,
    LiteralKind, Stmt,
};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum LoopKind {
    Iterative,
    While,
    Until,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RowDependenceKind {
    UnconditionalLag { func_name: String, lag_n: u32 },
    ConditionalLag { func_name: String, lag_n: u32 },
    UnconditionalDif { func_name: String, dif_n: u32 },
    ConditionalDif { func_name: String, dif_n: u32 },
    Retain { vars: Vec<String> },
    SumStatement { target: String },
    FirstLast { var: String, is_first: bool },
    LoopDo { kind: LoopKind },
    DynamicArray { name: String },
    Stop,
    EndOption { var: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RowDependenceItem {
    pub kind: RowDependenceKind,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RowDependenceReport {
    pub items: Vec<RowDependenceItem>,
}

impl RowDependenceReport {
    pub fn is_row_independent(&self) -> bool {
        self.items.is_empty()
    }

    pub fn has_conditional_lag_or_dif(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item.kind,
                RowDependenceKind::ConditionalLag { .. } | RowDependenceKind::ConditionalDif { .. }
            )
        })
    }

    pub fn has_unconditional_lag_or_dif(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item.kind,
                RowDependenceKind::UnconditionalLag { .. }
                    | RowDependenceKind::UnconditionalDif { .. }
            )
        })
    }

    pub fn has_stateful_accumulation(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item.kind,
                RowDependenceKind::Retain { .. }
                    | RowDependenceKind::SumStatement { .. }
                    | RowDependenceKind::FirstLast { .. }
                    | RowDependenceKind::EndOption { .. }
            )
        })
    }
}

pub fn analyze_data_step_row_dependence(step: &DataStep) -> RowDependenceReport {
    let mut analyzer = RowDependenceAnalyzer {
        report: RowDependenceReport::default(),
        conditional_depth: 0,
        array_names: BTreeSet::new(),
    };
    analyzer.collect_array_names(&step.body);
    for stmt in &step.body {
        analyzer.walk_stmt(stmt);
    }
    analyzer.report
}

struct RowDependenceAnalyzer {
    report: RowDependenceReport,
    conditional_depth: usize,
    array_names: BTreeSet<String>,
}

impl RowDependenceAnalyzer {
    fn push(&mut self, kind: RowDependenceKind, span: TextSpan) {
        self.report.items.push(RowDependenceItem { kind, span });
    }

    fn collect_array_names(&mut self, body: &[Stmt]) {
        for stmt in body {
            match stmt {
                Stmt::Array {
                    name: Some(name), ..
                } => {
                    self.array_names.insert(name.normalized.clone());
                }
                Stmt::DoBlock { body, .. }
                | Stmt::DoIterative { body, .. }
                | Stmt::DoValueList { body, .. }
                | Stmt::DoOver { body, .. }
                | Stmt::DoWhile { body, .. }
                | Stmt::DoUntil { body, .. } => self.collect_array_names(body),
                Stmt::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    if let Some(branch) = then_branch {
                        self.collect_array_names(std::slice::from_ref(branch.as_ref()));
                    }
                    if let Some(branch) = else_branch {
                        self.collect_array_names(std::slice::from_ref(branch.as_ref()));
                    }
                }
                Stmt::Select {
                    when_clauses,
                    otherwise,
                    ..
                } => {
                    for when in when_clauses {
                        if let Some(stmt) = &when.stmt {
                            self.collect_array_names(std::slice::from_ref(stmt.as_ref()));
                        }
                    }
                    if let Some(otherwise) = otherwise {
                        self.collect_array_names(std::slice::from_ref(otherwise.as_ref()));
                    }
                }
                _ => {}
            }
        }
    }

    fn walk_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Assign { target, value, .. } => {
                self.walk_assign_target(target);
                self.walk_expr(value);
            }
            Stmt::Sum {
                target,
                value,
                span,
            } => {
                self.push(
                    RowDependenceKind::SumStatement {
                        target: target.raw.to_ascii_lowercase(),
                    },
                    *span,
                );
                self.walk_expr(value);
            }
            Stmt::SubsettingIf { condition, .. } | Stmt::Where { condition, .. } => {
                self.walk_expr(condition);
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.walk_expr(condition);
                self.conditional_depth += 1;
                if let Some(branch) = then_branch {
                    self.walk_stmt(branch);
                }
                if let Some(branch) = else_branch {
                    self.walk_stmt(branch);
                }
                self.conditional_depth -= 1;
            }
            Stmt::Select {
                expr,
                when_clauses,
                otherwise,
                ..
            } => {
                if let Some(expr) = expr {
                    self.walk_expr(expr);
                }
                for when in when_clauses {
                    for condition in &when.conditions {
                        self.walk_expr(condition);
                    }
                }
                self.conditional_depth += 1;
                for when in when_clauses {
                    if let Some(stmt) = &when.stmt {
                        self.walk_stmt(stmt);
                    }
                }
                if let Some(otherwise) = otherwise {
                    self.walk_stmt(otherwise);
                }
                self.conditional_depth -= 1;
            }
            Stmt::DoBlock { body, .. } => {
                for stmt in body {
                    self.walk_stmt(stmt);
                }
            }
            Stmt::DoIterative {
                start,
                stop,
                step,
                condition,
                body,
                span,
                ..
            } => {
                self.push(
                    RowDependenceKind::LoopDo {
                        kind: LoopKind::Iterative,
                    },
                    *span,
                );
                self.walk_expr(start);
                if let Some(stop) = stop {
                    self.walk_expr(stop);
                }
                if let Some(step) = step {
                    self.walk_expr(step);
                }
                if let Some(condition) = condition {
                    self.walk_expr(&condition.condition);
                }
                self.walk_loop_body(body);
            }
            Stmt::DoValueList {
                items, body, span, ..
            } => {
                self.push(
                    RowDependenceKind::LoopDo {
                        kind: LoopKind::Iterative,
                    },
                    *span,
                );
                for item in items {
                    self.walk_expr(&item.start);
                    if let Some(stop) = &item.stop {
                        self.walk_expr(stop);
                    }
                    if let Some(step) = &item.step {
                        self.walk_expr(step);
                    }
                    if let Some(condition) = &item.condition {
                        self.walk_expr(&condition.condition);
                    }
                }
                self.walk_loop_body(body);
            }
            Stmt::DoOver { array, body, span } => {
                let _ = array;
                self.push(
                    RowDependenceKind::LoopDo {
                        kind: LoopKind::Iterative,
                    },
                    *span,
                );
                self.walk_loop_body(body);
            }
            Stmt::DoWhile {
                condition,
                body,
                span,
            } => {
                self.push(
                    RowDependenceKind::LoopDo {
                        kind: LoopKind::While,
                    },
                    *span,
                );
                self.walk_expr(condition);
                self.walk_loop_body(body);
            }
            Stmt::DoUntil {
                condition,
                body,
                span,
            } => {
                self.push(
                    RowDependenceKind::LoopDo {
                        kind: LoopKind::Until,
                    },
                    *span,
                );
                self.walk_loop_body(body);
                self.walk_expr(condition);
            }
            Stmt::Set {
                datasets, end_var, ..
            }
            | Stmt::Merge {
                datasets, end_var, ..
            }
            | Stmt::Modify {
                datasets, end_var, ..
            } => {
                if let Some(var) = end_var {
                    self.push(
                        RowDependenceKind::EndOption {
                            var: var.normalized.clone(),
                        },
                        var.span,
                    );
                }
                for dataset in datasets {
                    if let DatasetListItem::Ref(dataset) = dataset {
                        for option in &dataset.options {
                            if let DatasetOption::Where { expr, .. } = option {
                                self.walk_expr(expr);
                            }
                        }
                    }
                }
            }
            Stmt::Retain { items, span } => {
                self.push(
                    RowDependenceKind::Retain {
                        vars: items
                            .iter()
                            .map(|item| item.var.normalized.clone())
                            .collect(),
                    },
                    *span,
                );
            }
            Stmt::Array {
                name, dim, span, ..
            } => {
                if let (Some(name), Some(ArrayDim::Asterisk { .. })) = (name, dim) {
                    self.push(
                        RowDependenceKind::DynamicArray {
                            name: name.normalized.clone(),
                        },
                        *span,
                    );
                }
            }
            Stmt::Stop { span } | Stmt::Abort { span, .. } => {
                self.push(RowDependenceKind::Stop, *span)
            }
            Stmt::Call { args, .. } => {
                for arg in args {
                    self.walk_expr(arg);
                }
            }
            _ => {}
        }
    }

    fn walk_loop_body(&mut self, body: &[Stmt]) {
        self.conditional_depth += 1;
        for stmt in body {
            self.walk_stmt(stmt);
        }
        self.conditional_depth -= 1;
    }

    fn walk_assign_target(&mut self, target: &AssignTarget) {
        match target {
            AssignTarget::Var(_) | AssignTarget::Error { .. } => {}
            AssignTarget::Subscript {
                target,
                indices,
                span,
            } => {
                self.detect_dynamic_array(target, indices, *span);
                for index in indices {
                    self.walk_expr(index);
                }
            }
            AssignTarget::Call { target, args, span } => {
                self.detect_dynamic_array(target, args, *span);
                for arg in args {
                    self.walk_expr(arg);
                }
            }
        }
    }

    fn walk_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Literal { .. }
            | Expr::MacroCall { .. }
            | Expr::Wildcard { .. }
            | Expr::OfVarList { .. }
            | Expr::Omitted { .. }
            | Expr::Error { .. } => {}
            Expr::Var(name) => self.detect_first_last(name),
            Expr::Calculated { name, .. } => self.detect_first_last(name),
            Expr::Unary { operand, .. } => self.walk_expr(operand),
            Expr::Binary { lhs, rhs, .. } => {
                self.walk_expr(lhs);
                self.walk_expr(rhs);
            }
            Expr::In { lhs, items, .. } => {
                self.walk_expr(lhs);
                for item in items {
                    self.walk_expr(item);
                }
            }
            Expr::IsNull { lhs, .. } => self.walk_expr(lhs),
            Expr::Between { lhs, low, high, .. } => {
                self.walk_expr(lhs);
                self.walk_expr(low);
                self.walk_expr(high);
            }
            Expr::Distinct { expr, .. } => self.walk_expr(expr),
            Expr::NamedArg { value, .. } => self.walk_expr(value),
            Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
                self.walk_sql_query(query);
            }
            Expr::Case {
                operand,
                when_clauses,
                else_expr,
                ..
            } => {
                if let Some(operand) = operand {
                    self.walk_expr(operand);
                }
                for when in when_clauses {
                    self.walk_expr(&when.condition);
                    self.walk_expr(&when.value);
                }
                if let Some(else_expr) = else_expr {
                    self.walk_expr(else_expr);
                }
            }
            Expr::Call { callee, args, span } => {
                self.detect_lag_or_dif(callee, *span);
                self.detect_dynamic_array(callee, args, *span);
                for arg in args {
                    self.walk_expr(arg);
                }
            }
            Expr::Subscript {
                target,
                indices,
                span,
            } => {
                self.detect_dynamic_array(target, indices, *span);
                for index in indices {
                    self.walk_expr(index);
                }
            }
        }
    }

    fn walk_sql_query(&mut self, query: &sast_syntax::ast::SqlQuery) {
        self.walk_sql_query_body(&query.body);
        for item in &query.order_by {
            self.walk_expr(&item.expr);
        }
    }

    fn walk_sql_query_body(&mut self, body: &sast_syntax::ast::SqlQueryBody) {
        match body {
            sast_syntax::ast::SqlQueryBody::Select(select) => {
                for item in &select.items {
                    if let sast_syntax::ast::SqlSelectItem::Expr { expr, .. } = item {
                        self.walk_expr(expr);
                    }
                }
                for table in &select.from {
                    self.walk_sql_table(table);
                }
                if let Some(expr) = &select.where_clause {
                    self.walk_expr(expr);
                }
                for expr in &select.group_by {
                    self.walk_expr(expr);
                }
                if let Some(expr) = &select.having {
                    self.walk_expr(expr);
                }
            }
            sast_syntax::ast::SqlQueryBody::SetOp { left, right, .. } => {
                self.walk_sql_query_body(left);
                self.walk_sql_query_body(right);
            }
        }
    }

    fn walk_sql_table(&mut self, table: &sast_syntax::ast::SqlTableRef) {
        match table {
            sast_syntax::ast::SqlTableRef::Subquery { query, .. } => self.walk_sql_query(query),
            sast_syntax::ast::SqlTableRef::Join {
                left, right, on, ..
            } => {
                self.walk_sql_table(left);
                self.walk_sql_table(right);
                if let Some(on) = on {
                    self.walk_expr(on);
                }
            }
            sast_syntax::ast::SqlTableRef::Table { .. }
            | sast_syntax::ast::SqlTableRef::Connection { .. } => {}
        }
    }

    fn detect_lag_or_dif(&mut self, callee: &DottedName, span: TextSpan) {
        let name = callee.raw.to_ascii_lowercase();
        if let Some(lag_n) = numbered_function_n(&name, "lag") {
            let kind = if self.conditional_depth > 0 {
                RowDependenceKind::ConditionalLag {
                    func_name: name,
                    lag_n,
                }
            } else {
                RowDependenceKind::UnconditionalLag {
                    func_name: name,
                    lag_n,
                }
            };
            self.push(kind, span);
            return;
        }
        if let Some(dif_n) = numbered_function_n(&name, "dif") {
            let kind = if self.conditional_depth > 0 {
                RowDependenceKind::ConditionalDif {
                    func_name: name,
                    dif_n,
                }
            } else {
                RowDependenceKind::UnconditionalDif {
                    func_name: name,
                    dif_n,
                }
            };
            self.push(kind, span);
        }
    }

    fn detect_first_last(&mut self, name: &DottedName) {
        if name.parts.len() != 2 {
            return;
        }
        let is_first = match name.parts[0].normalized.as_str() {
            "first" => true,
            "last" => false,
            _ => return,
        };
        self.push(
            RowDependenceKind::FirstLast {
                var: name.parts[1].normalized.clone(),
                is_first,
            },
            name.span,
        );
    }

    fn detect_dynamic_array(&mut self, target: &DottedName, indices: &[Expr], span: TextSpan) {
        let name = target.raw.to_ascii_lowercase();
        if !self.array_names.contains(&name) {
            return;
        }
        if indices.iter().any(|index| !is_numeric_literal(index)) {
            self.push(RowDependenceKind::DynamicArray { name }, span);
        }
    }
}

fn numbered_function_n(name: &str, prefix: &str) -> Option<u32> {
    if name == prefix {
        return Some(1);
    }
    let digits = name.strip_prefix(prefix)?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let n = digits.parse::<u32>().ok()?;
    (1..=100).contains(&n).then_some(n)
}

fn is_numeric_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Literal {
            kind: LiteralKind::Number(_),
            ..
        }
    )
}
