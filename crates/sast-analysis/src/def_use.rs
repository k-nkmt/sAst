use std::collections::{BTreeMap, BTreeSet};

use sast_source::{Diagnostic, DiagnosticCategory, DiagnosticOrigin, Severity, TextSpan};
use sast_syntax::ast::{
    AssignTarget, ByItem, DataStep, DatasetListItem, DatasetOption, DatasetRef, DottedName, Expr,
    LiteralKind, ProcBody, ProcStep, RenamePair, RetainInit, SelectWhen, SqlCreateKind,
    SqlInsertSource, SqlQuery, SqlQueryBody, SqlSelect, SqlSelectItem, SqlStmt, SqlTableRef, Stmt,
};

use crate::schema::{ColumnSchema, ColumnType, SchemaCatalog, expand_var_list};
use crate::symbols::{SymbolOrigin, SymbolTable};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConditionMutation {
    pub var: String,
    pub raw_var: String,
    pub condition_span: TextSpan,
    pub write_span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DynamicMacroTarget {
    Static(String),
    Dynamic,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DynamicMacroWrite {
    pub routine: String,
    pub target: DynamicMacroTarget,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DefUseResult {
    pub symbols: SymbolTable,
    pub condition_mutations: Vec<ConditionMutation>,
    pub dynamic_macro_writes: Vec<DynamicMacroWrite>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug)]
struct ActiveCondition {
    span: TextSpan,
    vars: BTreeSet<String>,
}

pub fn analyze_data_step_def_use(step: &DataStep, schemas: Option<&SchemaCatalog>) -> DefUseResult {
    let mut analyzer = DefUseAnalyzer {
        symbols: SymbolTable::new(),
        condition_mutations: Vec::new(),
        dynamic_macro_writes: Vec::new(),
        diagnostics: Vec::new(),
        by_vars: BTreeSet::new(),
        active_conditions: Vec::new(),
        loop_depth: 0,
        has_input_source: false,
        all_input_schemas_known: false,
    };
    analyzer.pre_pass(step, schemas);
    for stmt in &step.body {
        analyzer.walk_stmt(stmt);
    }
    analyzer.emit_uninitialized_reads();
    DefUseResult {
        symbols: analyzer.symbols,
        condition_mutations: analyzer.condition_mutations,
        dynamic_macro_writes: analyzer.dynamic_macro_writes,
        diagnostics: analyzer.diagnostics,
    }
}

pub fn analyze_proc_step_dynamic_macros(
    step: &ProcStep,
) -> (Vec<DynamicMacroWrite>, Vec<Diagnostic>) {
    let mut collector = ProcSqlDynamicMacroCollector::default();
    if let ProcBody::Sql(stmts) = &step.body {
        for stmt in stmts {
            collector.walk_stmt(stmt);
        }
    }
    (collector.writes, collector.diagnostics)
}

#[derive(Default)]
struct ProcSqlDynamicMacroCollector {
    writes: Vec<DynamicMacroWrite>,
    diagnostics: Vec<Diagnostic>,
}

impl ProcSqlDynamicMacroCollector {
    fn walk_stmt(&mut self, stmt: &SqlStmt) {
        match stmt {
            SqlStmt::CreateTable { kind, .. } => {
                if let SqlCreateKind::AsQuery(query) = kind {
                    self.walk_query(query);
                }
            }
            SqlStmt::CreateView { query, .. } | SqlStmt::Select { query, .. } => {
                self.walk_query(query);
            }
            SqlStmt::Insert { source, .. } => match source {
                SqlInsertSource::Query(query) => self.walk_query(query),
                SqlInsertSource::Values(rows) => {
                    for row in rows {
                        for expr in row {
                            self.walk_expr(expr);
                        }
                    }
                }
                SqlInsertSource::SetClauses(assignments) => {
                    for assignment in assignments {
                        self.walk_expr(&assignment.value);
                    }
                }
            },
            SqlStmt::Update {
                assignments,
                where_clause,
                ..
            } => {
                for assignment in assignments {
                    self.walk_expr(&assignment.value);
                }
                if let Some(expr) = where_clause {
                    self.walk_expr(expr);
                }
            }
            SqlStmt::Delete { where_clause, .. } => {
                if let Some(expr) = where_clause {
                    self.walk_expr(expr);
                }
            }
            SqlStmt::Validate {
                query: Some(query), ..
            } => self.walk_query(query),
            SqlStmt::CreateIndex { .. }
            | SqlStmt::Drop { .. }
            | SqlStmt::AlterTable { .. }
            | SqlStmt::Reset { .. }
            | SqlStmt::Describe { .. }
            | SqlStmt::Validate { query: None, .. }
            | SqlStmt::Connect { .. }
            | SqlStmt::Execute { .. }
            | SqlStmt::Disconnect { .. }
            | SqlStmt::Macro(_)
            | SqlStmt::Empty { .. }
            | SqlStmt::Generic { .. }
            | SqlStmt::Error { .. } => {}
        }
    }

    fn walk_query(&mut self, query: &SqlQuery) {
        self.walk_query_body(&query.body);
        for item in &query.order_by {
            self.walk_expr(&item.expr);
        }
    }

    fn walk_query_body(&mut self, body: &SqlQueryBody) {
        match body {
            SqlQueryBody::Select(select) => self.walk_select(select),
            SqlQueryBody::SetOp { left, right, .. } => {
                self.walk_query_body(left);
                self.walk_query_body(right);
            }
        }
    }

    fn walk_select(&mut self, select: &SqlSelect) {
        for target in &select.into {
            if let Some(end) = &target.range_end {
                self.writes.push(DynamicMacroWrite {
                    routine: "proc sql into".to_string(),
                    target: DynamicMacroTarget::Dynamic,
                    span: target.span,
                });
                self.diagnostics.push(
                    Diagnostic::warning(
                        "SAS-SEM-005",
                        DiagnosticCategory::Semantic,
                        format!(
                            "PROC SQL SELECT INTO dynamically writes macro variable range `:{}-:{}`",
                            target.name.raw, end.raw
                        ),
                    )
                    .with_primary_label(
                        target.span,
                        "dynamic macro variable range write cannot be resolved statically",
                    ),
                );
            } else {
                self.writes.push(DynamicMacroWrite {
                    routine: "proc sql into".to_string(),
                    target: DynamicMacroTarget::Static(target.name.normalized.clone()),
                    span: target.span,
                });
                self.diagnostics.push(
                    Diagnostic::warning(
                        "SAS-SEM-005",
                        DiagnosticCategory::Semantic,
                        format!(
                            "PROC SQL SELECT INTO dynamically writes macro variable `{}`",
                            target.name.raw
                        ),
                    )
                    .with_primary_label(
                        target.span,
                        "dynamic macro variable write cannot be resolved statically",
                    ),
                );
            }
        }

        for table in &select.from {
            self.walk_table(table);
        }
        for item in &select.items {
            if let SqlSelectItem::Expr { expr, .. } = item {
                self.walk_expr(expr);
            }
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

    fn walk_table(&mut self, table: &SqlTableRef) {
        match table {
            SqlTableRef::Subquery { query, .. } => self.walk_query(query),
            SqlTableRef::Join {
                left, right, on, ..
            } => {
                self.walk_table(left);
                self.walk_table(right);
                if let Some(expr) = on {
                    self.walk_expr(expr);
                }
            }
            SqlTableRef::Table { .. } | SqlTableRef::Connection { .. } => {}
        }
    }

    fn walk_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Literal { .. }
            | Expr::Var(_)
            | Expr::MacroCall { .. }
            | Expr::Calculated { .. }
            | Expr::Wildcard { .. }
            | Expr::OfVarList { .. }
            | Expr::Omitted { .. }
            | Expr::Error { .. } => {}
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
            Expr::Subquery { query, .. } | Expr::Exists { query, .. } => self.walk_query(query),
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
            Expr::Call { args, .. } => {
                for arg in args {
                    self.walk_expr(arg);
                }
            }
            Expr::Subscript { indices, .. } => {
                for index in indices {
                    self.walk_expr(index);
                }
            }
        }
    }
}

struct DefUseAnalyzer {
    symbols: SymbolTable,
    condition_mutations: Vec<ConditionMutation>,
    dynamic_macro_writes: Vec<DynamicMacroWrite>,
    diagnostics: Vec<Diagnostic>,
    by_vars: BTreeSet<String>,
    active_conditions: Vec<ActiveCondition>,
    loop_depth: usize,
    has_input_source: bool,
    all_input_schemas_known: bool,
}

impl DefUseAnalyzer {
    fn pre_pass(&mut self, step: &DataStep, schemas: Option<&SchemaCatalog>) {
        for output in &step.outputs {
            self.check_duplicate_renames_in_dataset(output);
        }

        let mut saw_dataset_input = false;
        let mut all_dataset_inputs_known = true;
        let mut input_columns = Vec::new();

        for stmt in &step.body {
            match stmt {
                Stmt::Set {
                    datasets,
                    end_var,
                    indsname_var,
                    ..
                }
                | Stmt::Merge {
                    datasets,
                    end_var,
                    indsname_var,
                    ..
                } => {
                    self.has_input_source = true;
                    saw_dataset_input = true;
                    for dataset in datasets {
                        match dataset {
                            DatasetListItem::Ref(dataset) => {
                                self.check_duplicate_renames_in_dataset(dataset);
                                self.register_dataset_option_defs(dataset);
                                if let Some(catalog) = schemas {
                                    if let Some(schema) = catalog.get(&dataset.name.raw) {
                                        input_columns
                                            .extend(input_columns_with_options(schema, dataset));
                                    } else {
                                        all_dataset_inputs_known = false;
                                    }
                                } else {
                                    all_dataset_inputs_known = false;
                                }
                            }
                            DatasetListItem::NumberedRange { .. }
                            | DatasetListItem::Prefix { .. } => {
                                all_dataset_inputs_known = false;
                            }
                        }
                    }
                    if let Some(var) = end_var {
                        self.symbols.record_def(
                            &var.raw,
                            SymbolOrigin::EndOption,
                            ColumnType::Numeric,
                            var.span,
                        );
                    }
                    if let Some(var) = indsname_var {
                        self.symbols.record_def(
                            &var.raw,
                            SymbolOrigin::IndsnameOption,
                            ColumnType::Character,
                            var.span,
                        );
                    }
                }
                Stmt::Modify {
                    datasets, end_var, ..
                } => {
                    self.has_input_source = true;
                    saw_dataset_input = true;
                    for dataset in datasets {
                        match dataset {
                            DatasetListItem::Ref(dataset) => {
                                self.check_duplicate_renames_in_dataset(dataset);
                                self.register_dataset_option_defs(dataset);
                                if let Some(catalog) = schemas {
                                    if let Some(schema) = catalog.get(&dataset.name.raw) {
                                        input_columns
                                            .extend(input_columns_with_options(schema, dataset));
                                    } else {
                                        all_dataset_inputs_known = false;
                                    }
                                } else {
                                    all_dataset_inputs_known = false;
                                }
                            }
                            DatasetListItem::NumberedRange { .. }
                            | DatasetListItem::Prefix { .. } => {
                                all_dataset_inputs_known = false;
                            }
                        }
                    }
                    if let Some(var) = end_var {
                        self.symbols.record_def(
                            &var.raw,
                            SymbolOrigin::EndOption,
                            ColumnType::Numeric,
                            var.span,
                        );
                    }
                }
                Stmt::Input { .. } | Stmt::Datalines { .. } => {
                    self.has_input_source = true;
                }
                Stmt::Output { targets, .. } => {
                    for target in targets {
                        self.check_duplicate_renames_in_dataset(target);
                    }
                }
                Stmt::By { items, .. } => {
                    self.by_vars
                        .extend(items.iter().map(|item| item.var.normalized.clone()));
                }
                Stmt::Retain { items, .. } => {
                    for item in items {
                        let ty = match item.initial {
                            Some(RetainInit::Number(_)) => ColumnType::Numeric,
                            Some(RetainInit::String(_)) => ColumnType::Character,
                            Some(RetainInit::Missing) | None => ColumnType::Unknown,
                        };
                        self.symbols.record_def(
                            &item.var.raw,
                            SymbolOrigin::Retained,
                            ty,
                            item.span,
                        );
                    }
                }
                Stmt::Array {
                    name,
                    is_char,
                    vars,
                    span,
                    ..
                } => {
                    if let Some(name) = name {
                        self.symbols.record_def(
                            &name.raw,
                            SymbolOrigin::Array,
                            ColumnType::Unknown,
                            name.span,
                        );
                    }
                    let expanded = expand_var_list(vars, None);
                    let ty = if *is_char {
                        ColumnType::Character
                    } else {
                        ColumnType::Numeric
                    };
                    for var in expanded.resolved {
                        self.symbols
                            .record_def(&var, SymbolOrigin::Assigned, ty, *span);
                    }
                }
                _ => {}
            }
        }

        for column in input_columns {
            self.symbols.register_input_column(&column);
        }
        self.all_input_schemas_known =
            schemas.is_some() && saw_dataset_input && all_dataset_inputs_known;
    }

    fn register_dataset_option_defs(&mut self, dataset: &DatasetRef) {
        for option in &dataset.options {
            if let DatasetOption::In { var, .. } = option {
                self.symbols.record_def(
                    &var.raw,
                    SymbolOrigin::InOption,
                    ColumnType::Numeric,
                    var.span,
                );
            }
        }
    }

    fn check_duplicate_renames_in_dataset(&mut self, dataset: &DatasetRef) {
        for option in &dataset.options {
            if let DatasetOption::Rename { pairs, .. } = option {
                self.check_duplicate_rename_pairs(pairs);
            }
        }
    }

    fn check_duplicate_rename_pairs(&mut self, pairs: &[RenamePair]) {
        let mut seen = BTreeMap::<String, TextSpan>::new();
        for pair in pairs {
            if seen
                .insert(pair.new.normalized.clone(), pair.new.span)
                .is_some()
            {
                self.push_warning(
                    "SAS-SEM-004",
                    format!("duplicate `RENAME` target `{}`", pair.new.raw),
                    pair.new.span,
                    "duplicate rename target",
                );
            }
        }
    }

    fn walk_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Assign { target, value, .. } => {
                self.walk_expr(value);
                let ty = infer_literal_type(value);
                match target {
                    AssignTarget::Var(name) => {
                        self.record_write(&name.raw, SymbolOrigin::Assigned, ty, name.span);
                    }
                    AssignTarget::Subscript {
                        target, indices, ..
                    } => {
                        for index in indices {
                            self.walk_expr(index);
                        }
                        self.symbols.record_read(&target.raw, target.span);
                        self.record_write(&target.raw, SymbolOrigin::Assigned, ty, target.span);
                    }
                    AssignTarget::Call {
                        target: _, args, ..
                    } => {
                        for arg in args {
                            self.walk_expr(arg);
                        }
                        if let Some(Expr::Var(var)) = args.first() {
                            self.record_write(&var.raw, SymbolOrigin::Assigned, ty, var.span);
                        }
                    }
                    AssignTarget::Error { .. } => {}
                }
            }
            Stmt::Sum { target, value, .. } => {
                self.walk_expr(value);
                self.record_write(
                    &target.raw,
                    SymbolOrigin::Retained,
                    ColumnType::Numeric,
                    target.span,
                );
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.walk_expr(condition);
                let vars = collect_expr_vars(condition);
                self.active_conditions.push(ActiveCondition {
                    span: condition.span(),
                    vars,
                });
                if let Some(branch) = then_branch {
                    self.walk_stmt(branch);
                }
                if let Some(branch) = else_branch {
                    self.walk_stmt(branch);
                }
                self.active_conditions.pop();
            }
            Stmt::Select {
                expr,
                when_clauses,
                otherwise,
                span,
                ..
            } => {
                let mut select_vars = BTreeSet::new();
                let select_span = if let Some(expr) = expr {
                    self.walk_expr(expr);
                    select_vars.extend(collect_expr_vars(expr));
                    expr.span()
                } else {
                    *span
                };
                let mut when_vars = BTreeSet::new();
                for when in when_clauses {
                    self.walk_select_when(when, &select_vars, select_span, expr.is_some());
                    for condition in &when.conditions {
                        when_vars.extend(collect_expr_vars(condition));
                    }
                }
                if let Some(otherwise) = otherwise {
                    let mut vars = select_vars;
                    vars.extend(when_vars);
                    if !vars.is_empty() {
                        self.active_conditions.push(ActiveCondition {
                            span: select_span,
                            vars,
                        });
                        self.walk_stmt(otherwise);
                        self.active_conditions.pop();
                    } else {
                        self.walk_stmt(otherwise);
                    }
                }
            }
            Stmt::DoBlock { body, .. } => {
                for stmt in body {
                    self.walk_stmt(stmt);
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
                self.record_write(
                    &var.raw,
                    SymbolOrigin::LoopVar,
                    ColumnType::Numeric,
                    var.span,
                );
                self.loop_depth += 1;
                for stmt in body {
                    self.walk_stmt(stmt);
                }
                self.loop_depth -= 1;
            }
            Stmt::DoValueList {
                var, items, body, ..
            } => {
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
                self.record_write(
                    &var.raw,
                    SymbolOrigin::LoopVar,
                    ColumnType::Numeric,
                    var.span,
                );
                self.loop_depth += 1;
                for stmt in body {
                    self.walk_stmt(stmt);
                }
                self.loop_depth -= 1;
            }
            Stmt::DoOver { array, body, .. } => {
                self.symbols.record_read(&array.raw, array.span);
                self.loop_depth += 1;
                for stmt in body {
                    self.walk_stmt(stmt);
                }
                self.loop_depth -= 1;
            }
            Stmt::DoWhile {
                condition, body, ..
            } => {
                self.walk_expr(condition);
                self.loop_depth += 1;
                for stmt in body {
                    self.walk_stmt(stmt);
                }
                self.loop_depth -= 1;
            }
            Stmt::DoUntil {
                condition, body, ..
            } => {
                self.loop_depth += 1;
                for stmt in body {
                    self.walk_stmt(stmt);
                }
                self.loop_depth -= 1;
                self.walk_expr(condition);
            }
            Stmt::Leave { span } => {
                if self.loop_depth == 0 {
                    self.push_error(
                        "SAS-SEM-001",
                        "LEAVE/CONTINUE statement is only valid inside a DO loop",
                        *span,
                        "`LEAVE` outside a loop",
                    );
                }
            }
            Stmt::Continue { span } => {
                if self.loop_depth == 0 {
                    self.push_error(
                        "SAS-SEM-001",
                        "LEAVE/CONTINUE statement is only valid inside a DO loop",
                        *span,
                        "`CONTINUE` outside a loop",
                    );
                }
            }
            Stmt::SubsettingIf { condition, .. } | Stmt::Where { condition, .. } => {
                self.walk_expr(condition);
            }
            Stmt::Set { datasets, .. }
            | Stmt::Merge { datasets, .. }
            | Stmt::Modify { datasets, .. } => {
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
            Stmt::By { items, .. } => {
                for ByItem { var, .. } in items {
                    self.symbols.record_read(&var.raw, var.span);
                }
            }
            Stmt::Keep { items, .. } | Stmt::Drop { items, .. } => {
                for item in items {
                    if let sast_syntax::VarListItem::Single(var) = item {
                        self.symbols.record_read(&var.raw, var.span);
                    }
                }
            }
            Stmt::Rename { pairs, .. } => {
                self.check_duplicate_rename_pairs(pairs);
                for pair in pairs {
                    self.symbols.record_read(&pair.old.raw, pair.old.span);
                    self.record_write(
                        &pair.new.raw,
                        SymbolOrigin::Renamed,
                        ColumnType::Unknown,
                        pair.new.span,
                    );
                }
            }
            Stmt::Call {
                routine,
                args,
                span,
            } => {
                for arg in args {
                    self.walk_expr(arg);
                }
                let routine_name = routine.raw.to_ascii_lowercase();
                if matches!(routine_name.as_str(), "symput" | "symputx") {
                    let target = match args.first() {
                        Some(Expr::Literal {
                            kind: LiteralKind::String(raw),
                            ..
                        }) => DynamicMacroTarget::Static(
                            strip_string_literal(raw).trim().to_ascii_lowercase(),
                        ),
                        _ => DynamicMacroTarget::Dynamic,
                    };
                    self.dynamic_macro_writes.push(DynamicMacroWrite {
                        routine: routine_name.clone(),
                        target,
                        span: *span,
                    });
                    self.push_info(
                        "SAS-SEM-005",
                        format!(
                            "`CALL {}` writes macro variables dynamically at runtime",
                            routine_name.to_ascii_uppercase()
                        ),
                        *span,
                        "dynamic macro variable write",
                    );
                }
            }
            Stmt::Retain { .. } | Stmt::Array { .. } => {}
            Stmt::Output { .. }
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
            | Stmt::Label { .. }
            | Stmt::Format { .. }
            | Stmt::Informat { .. }
            | Stmt::Length { .. }
            | Stmt::Attrib { .. }
            | Stmt::Input { .. }
            | Stmt::Put { .. }
            | Stmt::File { .. }
            | Stmt::Infile { .. }
            | Stmt::Datalines { .. }
            | Stmt::Macro(_)
            | Stmt::MacroDef(_)
            | Stmt::Empty { .. }
            | Stmt::Error { .. } => {}
        }
    }

    fn walk_select_when(
        &mut self,
        when: &SelectWhen,
        select_vars: &BTreeSet<String>,
        select_span: TextSpan,
        has_select_expr: bool,
    ) {
        let mut vars = select_vars.clone();
        let mut condition_span = select_span;
        for condition in &when.conditions {
            self.walk_expr(condition);
            vars.extend(collect_expr_vars(condition));
            if !has_select_expr {
                condition_span = condition.span();
            }
        }
        if vars.is_empty() {
            if let Some(stmt) = &when.stmt {
                self.walk_stmt(stmt);
            }
            return;
        }
        self.active_conditions.push(ActiveCondition {
            span: condition_span,
            vars,
        });
        if let Some(stmt) = &when.stmt {
            self.walk_stmt(stmt);
        }
        self.active_conditions.pop();
    }

    fn walk_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Literal { .. }
            | Expr::MacroCall { .. }
            | Expr::Wildcard { .. }
            | Expr::OfVarList { .. }
            | Expr::Omitted { .. }
            | Expr::Error { .. } => {}
            Expr::Var(name) => self.walk_var_expr(name),
            Expr::Calculated { name, .. } => self.walk_var_expr(name),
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
            Expr::Call { args, .. } => {
                for arg in args {
                    self.walk_expr(arg);
                }
            }
            Expr::Subscript {
                target, indices, ..
            } => {
                self.symbols.record_read(&target.raw, target.span);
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

    fn walk_var_expr(&mut self, name: &DottedName) {
        if name.parts.len() == 2 && matches!(name.parts[0].normalized.as_str(), "first" | "last") {
            let target = &name.parts[1];
            self.symbols.record_def(
                &name.raw,
                SymbolOrigin::FirstLast,
                ColumnType::Numeric,
                name.span,
            );
            self.symbols.record_read(&target.raw, target.span);
            if !self.by_vars.contains(&target.normalized) {
                self.push_warning(
                    "SAS-SEM-002",
                    format!(
                        "`{}` used without a corresponding `BY {}` statement",
                        name.raw, target.raw
                    ),
                    name.span,
                    "missing corresponding `BY` variable",
                );
            }
            return;
        }
        self.symbols.record_read(&name.raw, name.span);
    }

    fn record_write(
        &mut self,
        raw_name: &str,
        origin: SymbolOrigin,
        ty: ColumnType,
        span: TextSpan,
    ) {
        let normalized = SymbolTable::normalize_key(raw_name);
        for condition in &self.active_conditions {
            if condition.vars.contains(&normalized) {
                self.condition_mutations.push(ConditionMutation {
                    var: normalized.clone(),
                    raw_var: raw_name.to_string(),
                    condition_span: condition.span,
                    write_span: span,
                });
            }
        }
        self.symbols.record_def(raw_name, origin, ty, span);
    }

    fn emit_uninitialized_reads(&mut self) {
        if !(self.all_input_schemas_known || !self.has_input_source) {
            return;
        }
        let unread: Vec<(String, TextSpan)> = self
            .symbols
            .uninitialized_reads()
            .filter_map(|symbol| {
                symbol
                    .reads
                    .first()
                    .map(|span| (symbol.name.clone(), *span))
            })
            .collect();
        for (name, span) in unread {
            self.push_warning(
                "SAS-SEM-003",
                format!("variable `{name}` is read before it is assigned"),
                span,
                "read before assignment",
            );
        }
    }

    fn push_error(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        span: TextSpan,
        label: impl Into<String>,
    ) {
        self.diagnostics.push(
            Diagnostic::error(code, DiagnosticCategory::Semantic, message)
                .with_primary_label(span, label),
        );
    }

    fn push_warning(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        span: TextSpan,
        label: impl Into<String>,
    ) {
        self.diagnostics.push(
            Diagnostic::warning(code, DiagnosticCategory::Semantic, message)
                .with_primary_label(span, label),
        );
    }

    fn push_info(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        span: TextSpan,
        label: impl Into<String>,
    ) {
        self.diagnostics.push(Diagnostic {
            code,
            category: DiagnosticCategory::Semantic,
            severity: Severity::Info,
            message: message.into(),
            labels: vec![sast_source::Label::primary(span, label)],
            notes: Vec::new(),
            help: None,
            origin: DiagnosticOrigin::Raw,
            fixes: Vec::new(),
        });
    }
}

fn input_columns_with_options(
    schema: &crate::schema::DatasetSchema,
    dataset: &DatasetRef,
) -> Vec<ColumnSchema> {
    let mut columns = schema.columns_in_order().to_vec();
    for option in &dataset.options {
        match option {
            DatasetOption::Keep { items, .. } => {
                let keep: BTreeSet<String> = expand_var_list(items, Some(schema))
                    .resolved
                    .into_iter()
                    .collect();
                columns.retain(|column| keep.contains(&column.normalized));
            }
            DatasetOption::Drop { items, .. } => {
                let drop: BTreeSet<String> = expand_var_list(items, Some(schema))
                    .resolved
                    .into_iter()
                    .collect();
                columns.retain(|column| !drop.contains(&column.normalized));
            }
            _ => {}
        }
    }
    for option in &dataset.options {
        if let DatasetOption::Rename { pairs, .. } = option {
            for pair in pairs {
                if let Some(column) = columns
                    .iter_mut()
                    .find(|column| column.normalized == pair.old.normalized)
                {
                    column.name = pair.new.raw.clone();
                    column.normalized = pair.new.normalized.clone();
                }
            }
        }
    }
    columns
}

fn infer_literal_type(expr: &Expr) -> ColumnType {
    match expr {
        Expr::Literal { kind, .. } => match kind {
            LiteralKind::Number(_)
            | LiteralKind::Date(_)
            | LiteralKind::Datetime(_)
            | LiteralKind::Time(_) => ColumnType::Numeric,
            LiteralKind::String(_) => ColumnType::Character,
            LiteralKind::Missing | LiteralKind::Format(_) => ColumnType::Unknown,
        },
        _ => ColumnType::Unknown,
    }
}

fn strip_string_literal(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"'))
    {
        &raw[1..raw.len() - 1]
    } else {
        raw
    }
}

fn collect_expr_vars(expr: &Expr) -> BTreeSet<String> {
    let mut vars = BTreeSet::new();
    collect_expr_vars_into(expr, &mut vars);
    vars
}

fn collect_expr_vars_into(expr: &Expr, vars: &mut BTreeSet<String>) {
    match expr {
        Expr::Literal { .. }
        | Expr::MacroCall { .. }
        | Expr::Wildcard { .. }
        | Expr::OfVarList { .. }
        | Expr::Omitted { .. }
        | Expr::Error { .. } => {}
        Expr::Var(name) => {
            if name.parts.len() == 2
                && matches!(name.parts[0].normalized.as_str(), "first" | "last")
            {
                vars.insert(name.parts[1].normalized.clone());
            } else {
                vars.insert(name.raw.to_ascii_lowercase());
            }
        }
        Expr::Calculated { name, .. } => {
            vars.insert(name.raw.to_ascii_lowercase());
        }
        Expr::Unary { operand, .. } => collect_expr_vars_into(operand, vars),
        Expr::Binary { lhs, rhs, .. } => {
            collect_expr_vars_into(lhs, vars);
            collect_expr_vars_into(rhs, vars);
        }
        Expr::In { lhs, items, .. } => {
            collect_expr_vars_into(lhs, vars);
            for item in items {
                collect_expr_vars_into(item, vars);
            }
        }
        Expr::IsNull { lhs, .. } => collect_expr_vars_into(lhs, vars),
        Expr::Between { lhs, low, high, .. } => {
            collect_expr_vars_into(lhs, vars);
            collect_expr_vars_into(low, vars);
            collect_expr_vars_into(high, vars);
        }
        Expr::Distinct { expr, .. } => collect_expr_vars_into(expr, vars),
        Expr::NamedArg { value, .. } => collect_expr_vars_into(value, vars),
        Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
            collect_sql_query_vars_into(query, vars);
        }
        Expr::Case {
            operand,
            when_clauses,
            else_expr,
            ..
        } => {
            if let Some(operand) = operand {
                collect_expr_vars_into(operand, vars);
            }
            for when in when_clauses {
                collect_expr_vars_into(&when.condition, vars);
                collect_expr_vars_into(&when.value, vars);
            }
            if let Some(else_expr) = else_expr {
                collect_expr_vars_into(else_expr, vars);
            }
        }
        Expr::Call { args, .. } => {
            for arg in args {
                collect_expr_vars_into(arg, vars);
            }
        }
        Expr::Subscript {
            target, indices, ..
        } => {
            vars.insert(target.raw.to_ascii_lowercase());
            for index in indices {
                collect_expr_vars_into(index, vars);
            }
        }
    }
}

fn collect_sql_query_vars_into(query: &sast_syntax::ast::SqlQuery, vars: &mut BTreeSet<String>) {
    collect_sql_query_body_vars_into(&query.body, vars);
    for item in &query.order_by {
        collect_expr_vars_into(&item.expr, vars);
    }
}

fn collect_sql_query_body_vars_into(
    body: &sast_syntax::ast::SqlQueryBody,
    vars: &mut BTreeSet<String>,
) {
    match body {
        sast_syntax::ast::SqlQueryBody::Select(select) => {
            for item in &select.items {
                if let sast_syntax::ast::SqlSelectItem::Expr { expr, .. } = item {
                    collect_expr_vars_into(expr, vars);
                }
            }
            for table in &select.from {
                collect_sql_table_vars_into(table, vars);
            }
            if let Some(expr) = &select.where_clause {
                collect_expr_vars_into(expr, vars);
            }
            for expr in &select.group_by {
                collect_expr_vars_into(expr, vars);
            }
            if let Some(expr) = &select.having {
                collect_expr_vars_into(expr, vars);
            }
        }
        sast_syntax::ast::SqlQueryBody::SetOp { left, right, .. } => {
            collect_sql_query_body_vars_into(left, vars);
            collect_sql_query_body_vars_into(right, vars);
        }
    }
}

fn collect_sql_table_vars_into(table: &sast_syntax::ast::SqlTableRef, vars: &mut BTreeSet<String>) {
    match table {
        sast_syntax::ast::SqlTableRef::Subquery { query, .. } => {
            collect_sql_query_vars_into(query, vars);
        }
        sast_syntax::ast::SqlTableRef::Join {
            left, right, on, ..
        } => {
            collect_sql_table_vars_into(left, vars);
            collect_sql_table_vars_into(right, vars);
            if let Some(on) = on {
                collect_expr_vars_into(on, vars);
            }
        }
        sast_syntax::ast::SqlTableRef::Table { .. }
        | sast_syntax::ast::SqlTableRef::Connection { .. } => {}
    }
}
