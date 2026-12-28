use std::collections::BTreeSet;

use sast_source::{Diagnostic, DiagnosticCategory, TextSpan};
use sast_syntax::VarListItem;
use sast_syntax::ast::{
    AssignTarget, DataStep, DatasetListItem, DatasetOption, DatasetRef, DottedName, Expr, Program,
    ProgramItem, Stmt,
};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum AnalysisContext {
    Program,
    DataStep,
    WhereOption,
    Expression,
    FilterExpr,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum CapabilityAction {
    #[default]
    Allow,
    Warn,
    Error,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CapabilityPolicy {
    pub unknown_dataset_options: CapabilityAction,
    pub proc_steps: CapabilityAction,
    pub allowed_procs: BTreeSet<String>,
    pub unexpanded_macros: CapabilityAction,
    pub colon_comparison_modifiers: CapabilityAction,
    pub var_list_ranges: CapabilityAction,
    pub dataset_list_ranges: CapabilityAction,
    pub file_io_stmts: CapabilityAction,
    pub metadata_stmts: CapabilityAction,
    pub call_stmts: CapabilityAction,
    pub allowed_call_routines: BTreeSet<String>,
    pub row_functions_in_where: CapabilityAction,
    pub case_expr_in_where: CapabilityAction,
}

impl CapabilityPolicy {
    pub fn permissive() -> Self {
        Self::default()
    }

    pub fn strict_subset() -> Self {
        Self {
            unknown_dataset_options: CapabilityAction::Error,
            proc_steps: CapabilityAction::Error,
            allowed_procs: BTreeSet::new(),
            unexpanded_macros: CapabilityAction::Error,
            colon_comparison_modifiers: CapabilityAction::Error,
            var_list_ranges: CapabilityAction::Allow,
            dataset_list_ranges: CapabilityAction::Error,
            file_io_stmts: CapabilityAction::Error,
            metadata_stmts: CapabilityAction::Warn,
            call_stmts: CapabilityAction::Error,
            allowed_call_routines: BTreeSet::new(),
            row_functions_in_where: CapabilityAction::Error,
            case_expr_in_where: CapabilityAction::Allow,
        }
    }

    pub fn allow_proc(&mut self, name: &str) -> &mut Self {
        self.allowed_procs.insert(name.to_ascii_lowercase());
        self
    }

    pub fn allow_call_routine(&mut self, name: &str) -> &mut Self {
        self.allowed_call_routines.insert(name.to_ascii_lowercase());
        self
    }
}

pub fn validate_program_capabilities(
    program: &Program,
    policy: &CapabilityPolicy,
) -> Vec<Diagnostic> {
    let mut validator = CapabilityValidator {
        policy,
        diagnostics: Vec::new(),
    };
    validator.validate_program(program);
    validator.diagnostics
}

pub fn validate_expression_capabilities(
    expr: &Expr,
    context: AnalysisContext,
    policy: &CapabilityPolicy,
) -> Vec<Diagnostic> {
    let mut validator = CapabilityValidator {
        policy,
        diagnostics: Vec::new(),
    };
    validator.validate_expr(expr, context);
    validator.diagnostics
}

struct CapabilityValidator<'a> {
    policy: &'a CapabilityPolicy,
    diagnostics: Vec<Diagnostic>,
}

impl CapabilityValidator<'_> {
    fn validate_program(&mut self, program: &Program) {
        for item in &program.items {
            match item {
                ProgramItem::DataStep(step) => self.validate_data_step(step),
                ProgramItem::ProcStep(proc_step) => {
                    let allowed = proc_step
                        .name
                        .as_ref()
                        .is_some_and(|name| self.policy.allowed_procs.contains(&name.normalized));
                    if !allowed {
                        let name = proc_step
                            .name
                            .as_ref()
                            .map(|name| name.raw.as_str())
                            .unwrap_or("<unknown>");
                        self.push_action(
                            self.policy.proc_steps,
                            "SAS-CAP-003",
                            format!("PROC `{name}` is outside the supported capability subset"),
                            proc_step.span,
                            "unsupported PROC step",
                        );
                    }
                }
                ProgramItem::MacroDef(macro_def) => {
                    self.push_action(
                        self.policy.unexpanded_macros,
                        "SAS-CAP-005",
                        "unexpanded macro definition remains in the program",
                        macro_def.span,
                        "unexpanded macro definition",
                    );
                }
                ProgramItem::MacroStmt(macro_stmt) => {
                    self.push_action(
                        self.policy.unexpanded_macros,
                        "SAS-CAP-005",
                        format!(
                            "unexpanded macro statement `%{}` remains in the program",
                            macro_stmt.name
                        ),
                        macro_stmt.span,
                        "unexpanded macro statement",
                    );
                }
                ProgramItem::GlobalStmt { .. }
                | ProgramItem::Empty { .. }
                | ProgramItem::Error { .. } => {}
            }
        }
    }

    fn validate_data_step(&mut self, step: &DataStep) {
        for output in &step.outputs {
            self.validate_dataset_ref(output);
        }
        for stmt in &step.body {
            self.validate_stmt(stmt);
        }
    }

    fn validate_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Assign { target, value, .. } => {
                self.validate_assign_target(target);
                self.validate_expr(value, AnalysisContext::DataStep);
            }
            Stmt::Sum { target, value, .. } => {
                self.validate_dotted_name(target);
                self.validate_expr(value, AnalysisContext::DataStep);
            }
            Stmt::SubsettingIf { condition, .. } => {
                self.validate_expr(condition, AnalysisContext::DataStep);
            }
            Stmt::Where { condition, .. } => {
                self.validate_expr(condition, AnalysisContext::WhereOption);
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.validate_expr(condition, AnalysisContext::DataStep);
                if let Some(branch) = then_branch {
                    self.validate_stmt(branch);
                }
                if let Some(branch) = else_branch {
                    self.validate_stmt(branch);
                }
            }
            Stmt::Select {
                expr,
                when_clauses,
                otherwise,
                ..
            } => {
                if let Some(expr) = expr {
                    self.validate_expr(expr, AnalysisContext::DataStep);
                }
                for when in when_clauses {
                    for condition in &when.conditions {
                        self.validate_expr(condition, AnalysisContext::DataStep);
                    }
                    if let Some(stmt) = &when.stmt {
                        self.validate_stmt(stmt);
                    }
                }
                if let Some(otherwise) = otherwise {
                    self.validate_stmt(otherwise);
                }
            }
            Stmt::DoBlock { body, .. } => {
                for stmt in body {
                    self.validate_stmt(stmt);
                }
            }
            Stmt::DoIterative {
                var,
                start,
                stop,
                step,
                condition,
                body,
                ..
            } => {
                self.validate_dotted_name(var);
                self.validate_expr(start, AnalysisContext::DataStep);
                if let Some(stop) = stop {
                    self.validate_expr(stop, AnalysisContext::DataStep);
                }
                if let Some(step) = step {
                    self.validate_expr(step, AnalysisContext::DataStep);
                }
                if let Some(condition) = condition {
                    self.validate_expr(&condition.condition, AnalysisContext::DataStep);
                }
                for stmt in body {
                    self.validate_stmt(stmt);
                }
            }
            Stmt::DoValueList {
                var, items, body, ..
            } => {
                self.validate_dotted_name(var);
                for item in items {
                    self.validate_expr(&item.start, AnalysisContext::DataStep);
                    if let Some(stop) = &item.stop {
                        self.validate_expr(stop, AnalysisContext::DataStep);
                    }
                    if let Some(step) = &item.step {
                        self.validate_expr(step, AnalysisContext::DataStep);
                    }
                    if let Some(condition) = &item.condition {
                        self.validate_expr(&condition.condition, AnalysisContext::DataStep);
                    }
                }
                for stmt in body {
                    self.validate_stmt(stmt);
                }
            }
            Stmt::DoOver { array, body, .. } => {
                self.validate_dotted_name(array);
                for stmt in body {
                    self.validate_stmt(stmt);
                }
            }
            Stmt::DoWhile {
                condition, body, ..
            } => {
                self.validate_expr(condition, AnalysisContext::DataStep);
                for stmt in body {
                    self.validate_stmt(stmt);
                }
            }
            Stmt::DoUntil {
                condition, body, ..
            } => {
                for stmt in body {
                    self.validate_stmt(stmt);
                }
                self.validate_expr(condition, AnalysisContext::DataStep);
            }
            Stmt::Set { datasets, .. }
            | Stmt::Merge { datasets, .. }
            | Stmt::Modify { datasets, .. } => {
                self.validate_dataset_list(datasets);
            }
            Stmt::Output { targets, .. } => {
                for target in targets {
                    self.validate_dataset_ref(target);
                }
            }
            Stmt::Keep { items, .. } | Stmt::Drop { items, .. } => {
                self.validate_var_list(items);
            }
            Stmt::Array { vars, .. } => {
                self.validate_var_list(vars);
            }
            Stmt::Call {
                routine,
                args,
                span,
            } => {
                self.validate_dotted_name(routine);
                for arg in args {
                    self.validate_expr(arg, AnalysisContext::DataStep);
                }
                let normalized = routine.raw.to_ascii_lowercase();
                if !self.policy.allowed_call_routines.contains(&normalized) {
                    self.push_action(
                        self.policy.call_stmts,
                        "SAS-CAP-001",
                        format!(
                            "CALL routine `{normalized}` is outside the supported capability subset"
                        ),
                        *span,
                        "unsupported CALL statement",
                    );
                }
            }
            Stmt::File { span, .. } => {
                self.unsupported_stmt("FILE", self.policy.file_io_stmts, *span)
            }
            Stmt::Infile { span, .. } => {
                self.unsupported_stmt("INFILE", self.policy.file_io_stmts, *span)
            }
            Stmt::Input { span, .. } => {
                self.unsupported_stmt("INPUT", self.policy.file_io_stmts, *span)
            }
            Stmt::Put { span, .. } => {
                self.unsupported_stmt("PUT", self.policy.file_io_stmts, *span)
            }
            Stmt::Datalines { span, .. } => {
                self.unsupported_stmt("DATALINES", self.policy.file_io_stmts, *span)
            }
            Stmt::Format { span, .. } => {
                self.unsupported_stmt("FORMAT", self.policy.metadata_stmts, *span)
            }
            Stmt::Informat { span, .. } => {
                self.unsupported_stmt("INFORMAT", self.policy.metadata_stmts, *span)
            }
            Stmt::Length { span, .. } => {
                self.unsupported_stmt("LENGTH", self.policy.metadata_stmts, *span)
            }
            Stmt::Attrib { span, .. } => {
                self.unsupported_stmt("ATTRIB", self.policy.metadata_stmts, *span)
            }
            Stmt::Macro(macro_stmt) => {
                self.push_action(
                    self.policy.unexpanded_macros,
                    "SAS-CAP-005",
                    format!(
                        "unexpanded macro statement `%{}` remains in the DATA step",
                        macro_stmt.name
                    ),
                    macro_stmt.span,
                    "unexpanded macro statement",
                );
            }
            Stmt::MacroDef(macro_def) => {
                self.push_action(
                    self.policy.unexpanded_macros,
                    "SAS-CAP-005",
                    "unexpanded macro definition remains in the DATA step",
                    macro_def.span,
                    "unexpanded macro definition",
                );
            }
            Stmt::Leave { .. }
            | Stmt::Continue { .. }
            | Stmt::By { .. }
            | Stmt::Delete { .. }
            | Stmt::Stop { .. }
            | Stmt::Abort { .. }
            | Stmt::Goto { .. }
            | Stmt::Link { .. }
            | Stmt::Return { .. }
            | Stmt::Replace { .. }
            | Stmt::Remove { .. }
            | Stmt::ErrorStmt { .. }
            | Stmt::List { .. }
            | Stmt::Lostcard { .. }
            | Stmt::Run { .. }
            | Stmt::Rename { .. }
            | Stmt::Retain { .. }
            | Stmt::Label { .. }
            | Stmt::Empty { .. }
            | Stmt::Error { .. } => {}
        }
    }

    fn validate_assign_target(&mut self, target: &AssignTarget) {
        match target {
            AssignTarget::Var(name) => self.validate_dotted_name(name),
            AssignTarget::Subscript {
                target, indices, ..
            } => {
                self.validate_dotted_name(target);
                for index in indices {
                    self.validate_expr(index, AnalysisContext::DataStep);
                }
            }
            AssignTarget::Call { target, args, .. } => {
                self.validate_dotted_name(target);
                for arg in args {
                    self.validate_expr(arg, AnalysisContext::DataStep);
                }
            }
            AssignTarget::Error { .. } => {}
        }
    }

    fn validate_dataset_list(&mut self, datasets: &[DatasetListItem]) {
        for dataset in datasets {
            match dataset {
                DatasetListItem::Ref(dataset) => self.validate_dataset_ref(dataset),
                DatasetListItem::NumberedRange { span, .. } => self.push_action(
                    self.policy.dataset_list_ranges,
                    "SAS-CAP-004",
                    "numbered dataset ranges are outside the supported capability subset",
                    *span,
                    "unsupported dataset range",
                ),
                DatasetListItem::Prefix { span, .. } => self.push_action(
                    self.policy.dataset_list_ranges,
                    "SAS-CAP-004",
                    "prefix dataset lists are outside the supported capability subset",
                    *span,
                    "unsupported dataset prefix range",
                ),
            }
        }
    }

    fn validate_dataset_ref(&mut self, dataset: &DatasetRef) {
        self.validate_dotted_name(&dataset.name);
        for option in &dataset.options {
            match option {
                DatasetOption::Unknown { name, span, .. } => self.push_action(
                    self.policy.unknown_dataset_options,
                    "SAS-CAP-002",
                    format!("dataset option `{}` is unknown", name.raw),
                    *span,
                    "unknown dataset option",
                ),
                DatasetOption::Where { expr, .. } => {
                    self.validate_expr(expr, AnalysisContext::WhereOption);
                }
                DatasetOption::Keep { items, .. } | DatasetOption::Drop { items, .. } => {
                    self.validate_var_list(items);
                }
                _ => {}
            }
        }
    }

    fn validate_var_list(&mut self, items: &[VarListItem]) {
        for item in items {
            let span = match item {
                VarListItem::Single(ident) => {
                    let _ = ident;
                    continue;
                }
                VarListItem::NumberedRange { span, .. }
                | VarListItem::NameRange { span, .. }
                | VarListItem::Prefix { span, .. }
                | VarListItem::Special { span, .. } => *span,
            };
            self.push_action(
                self.policy.var_list_ranges,
                "SAS-CAP-004",
                "variable-list range syntax is outside the supported capability subset",
                span,
                "unsupported variable-list range",
            );
        }
    }

    fn validate_dotted_name(&mut self, name: &DottedName) {
        if name.has_macro {
            self.push_action(
                self.policy.unexpanded_macros,
                "SAS-CAP-005",
                format!("unexpanded macro reference remains in `{}`", name.raw),
                name.span,
                "unexpanded macro reference",
            );
        }
    }

    fn validate_expr(&mut self, expr: &Expr, context: AnalysisContext) {
        match expr {
            Expr::Literal { .. }
            | Expr::Wildcard { .. }
            | Expr::OfVarList { .. }
            | Expr::Omitted { .. }
            | Expr::Error { .. } => {}
            Expr::Var(name) => self.validate_dotted_name(name),
            Expr::Calculated { name, .. } => self.validate_dotted_name(name),
            Expr::MacroCall { span, .. } => {
                self.push_action(
                    self.policy.unexpanded_macros,
                    "SAS-CAP-005",
                    "unexpanded macro call remains in an expression",
                    *span,
                    "unexpanded macro call",
                );
            }
            Expr::Unary { operand, .. } => self.validate_expr(operand, context),
            Expr::Binary {
                lhs,
                colon_modifier,
                rhs,
                span,
                ..
            } => {
                if *colon_modifier {
                    self.push_action(
                        self.policy.colon_comparison_modifiers,
                        "SAS-CAP-004",
                        "colon comparison modifiers are outside the supported capability subset",
                        *span,
                        "unsupported colon comparison modifier",
                    );
                }
                self.validate_expr(lhs, context);
                self.validate_expr(rhs, context);
            }
            Expr::In {
                lhs,
                colon_modifier,
                items,
                span,
                ..
            } => {
                if *colon_modifier {
                    self.push_action(
                        self.policy.colon_comparison_modifiers,
                        "SAS-CAP-004",
                        "colon IN modifiers are outside the supported capability subset",
                        *span,
                        "unsupported colon IN modifier",
                    );
                }
                self.validate_expr(lhs, context);
                for item in items {
                    self.validate_expr(item, context);
                }
            }
            Expr::IsNull { lhs, .. } => self.validate_expr(lhs, context),
            Expr::Between { lhs, low, high, .. } => {
                self.validate_expr(lhs, context);
                self.validate_expr(low, context);
                self.validate_expr(high, context);
            }
            Expr::Distinct { expr, .. } => self.validate_expr(expr, context),
            Expr::NamedArg { name, value, .. } => {
                let _ = name;
                self.validate_expr(value, context);
            }
            Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
                self.validate_sql_query(query, context);
            }
            Expr::Case {
                operand,
                when_clauses,
                else_expr,
                span,
                ..
            } => {
                if is_restricted_where_context(context) {
                    self.push_action(
                        self.policy.case_expr_in_where,
                        "SAS-CAP-006",
                        "CASE expressions are restricted in this filter context",
                        *span,
                        "restricted CASE expression",
                    );
                }
                if let Some(operand) = operand {
                    self.validate_expr(operand, context);
                }
                for when in when_clauses {
                    self.validate_expr(&when.condition, context);
                    self.validate_expr(&when.value, context);
                }
                if let Some(else_expr) = else_expr {
                    self.validate_expr(else_expr, context);
                }
            }
            Expr::Call { callee, args, span } => {
                self.validate_dotted_name(callee);
                if is_restricted_where_context(context) && is_lag_or_dif(&callee.raw) {
                    self.push_action(
                        self.policy.row_functions_in_where,
                        "SAS-CAP-006",
                        format!(
                            "row-dependent function `{}` is restricted in this filter context",
                            callee.raw
                        ),
                        *span,
                        "restricted row-dependent function",
                    );
                }
                for arg in args {
                    self.validate_expr(arg, context);
                }
            }
            Expr::Subscript {
                target, indices, ..
            } => {
                self.validate_dotted_name(target);
                for index in indices {
                    self.validate_expr(index, context);
                }
            }
        }
    }

    fn validate_sql_query(&mut self, query: &sast_syntax::ast::SqlQuery, context: AnalysisContext) {
        self.validate_sql_query_body(&query.body, context);
        for item in &query.order_by {
            self.validate_expr(&item.expr, context);
        }
    }

    fn validate_sql_query_body(
        &mut self,
        body: &sast_syntax::ast::SqlQueryBody,
        context: AnalysisContext,
    ) {
        match body {
            sast_syntax::ast::SqlQueryBody::Select(select) => {
                for item in &select.items {
                    if let sast_syntax::ast::SqlSelectItem::Expr { expr, .. } = item {
                        self.validate_expr(expr, context);
                    }
                }
                for table in &select.from {
                    self.validate_sql_table(table, context);
                }
                if let Some(expr) = &select.where_clause {
                    self.validate_expr(expr, context);
                }
                for expr in &select.group_by {
                    self.validate_expr(expr, context);
                }
                if let Some(expr) = &select.having {
                    self.validate_expr(expr, context);
                }
            }
            sast_syntax::ast::SqlQueryBody::SetOp { left, right, .. } => {
                self.validate_sql_query_body(left, context);
                self.validate_sql_query_body(right, context);
            }
        }
    }

    fn validate_sql_table(
        &mut self,
        table: &sast_syntax::ast::SqlTableRef,
        context: AnalysisContext,
    ) {
        match table {
            sast_syntax::ast::SqlTableRef::Subquery { query, .. } => {
                self.validate_sql_query(query, context);
            }
            sast_syntax::ast::SqlTableRef::Join {
                left, right, on, ..
            } => {
                self.validate_sql_table(left, context);
                self.validate_sql_table(right, context);
                if let Some(on) = on {
                    self.validate_expr(on, context);
                }
            }
            sast_syntax::ast::SqlTableRef::Table { .. }
            | sast_syntax::ast::SqlTableRef::Connection { .. } => {}
        }
    }

    fn unsupported_stmt(&mut self, name: &str, action: CapabilityAction, span: TextSpan) {
        self.push_action(
            action,
            "SAS-CAP-001",
            format!("`{name}` statement is outside the supported capability subset"),
            span,
            "unsupported statement",
        );
    }

    fn push_action(
        &mut self,
        action: CapabilityAction,
        code: &'static str,
        message: impl Into<String>,
        span: TextSpan,
        label: impl Into<String>,
    ) {
        let message = message.into();
        let label = label.into();
        let diagnostic = match action {
            CapabilityAction::Allow => return,
            CapabilityAction::Warn => {
                Diagnostic::warning(code, DiagnosticCategory::Capability, message)
                    .with_primary_label(span, label)
            }
            CapabilityAction::Error => {
                Diagnostic::error(code, DiagnosticCategory::Capability, message)
                    .with_primary_label(span, label)
            }
        };
        self.diagnostics.push(diagnostic);
    }
}

fn is_restricted_where_context(context: AnalysisContext) -> bool {
    matches!(
        context,
        AnalysisContext::WhereOption | AnalysisContext::FilterExpr
    )
}

pub(crate) fn is_lag_or_dif(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase();
    numbered_row_function_n(&normalized, "lag").is_some()
        || numbered_row_function_n(&normalized, "dif").is_some()
}

fn numbered_row_function_n(name: &str, prefix: &str) -> Option<u32> {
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
