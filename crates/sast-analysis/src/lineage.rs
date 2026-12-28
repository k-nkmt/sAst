use std::collections::{BTreeMap, BTreeSet};

use sast_source::TextSpan;
use sast_syntax::ast::{
    DataStep, DatasetListItem, DatasetOption, DatasetRef, Expr, ProcBody, ProcStep, Program,
    ProgramItem, SqlCreateKind, SqlInsertSource, SqlQuery, SqlQueryBody, SqlSelectItem, SqlStmt,
    SqlTableRef, Stmt,
};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum StepKind {
    DataStep,
    ProcStep,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum DatasetInputKind {
    Set,
    Merge,
    Modify,
    ProcData,
    SqlFrom,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatasetInput {
    pub raw_name: String,
    pub normalized: String,
    pub kind: DatasetInputKind,
    pub has_where: bool,
    pub has_keep: bool,
    pub has_drop: bool,
    pub has_rename: bool,
    pub in_var: Option<String>,
    pub is_range_or_prefix: bool,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatasetOutput {
    pub raw_name: String,
    pub normalized: String,
    pub has_keep: bool,
    pub has_drop: bool,
    pub has_rename: bool,
    pub has_where: bool,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplicitOutputSite {
    pub targets: Vec<String>,
    pub conditional: bool,
    pub enclosing_conditions: Vec<TextSpan>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OutputPathSummary {
    pub is_null_output: bool,
    pub has_explicit_output: bool,
    pub has_delete: bool,
    pub has_subsetting_if: bool,
    pub has_where_stmt: bool,
    pub explicit_outputs: Vec<ExplicitOutputSite>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StepLineage {
    pub step_index: usize,
    pub kind: StepKind,
    pub proc_name: Option<String>,
    pub inputs: Vec<DatasetInput>,
    pub outputs: Vec<DatasetOutput>,
    pub output_paths: OutputPathSummary,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatasetEdge {
    pub from_step: usize,
    pub to_step: usize,
    pub dataset: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProgramLineage {
    pub steps: Vec<StepLineage>,
    pub edges: Vec<DatasetEdge>,
}

pub fn normalize_dataset_name(name: &str) -> String {
    name.to_ascii_lowercase()
}

pub fn canonical_dataset_key(name: &str) -> String {
    let normalized = normalize_dataset_name(name);
    normalized
        .strip_prefix("work.")
        .unwrap_or(&normalized)
        .to_string()
}

pub fn analyze_data_step_lineage(step_index: usize, step: &DataStep) -> StepLineage {
    let is_null_output = step
        .outputs
        .iter()
        .any(|output| output.name.raw.eq_ignore_ascii_case("_null_"));
    let mut outputs = Vec::new();
    let mut output_keys = BTreeSet::new();
    for output in &step.outputs {
        let normalized = normalize_dataset_name(&output.name.raw);
        if normalized != "_null_" && output_keys.insert(normalized.clone()) {
            outputs.push(dataset_output(output));
        }
    }

    let mut walker = LineageWalker::default();
    for stmt in &step.body {
        walker.walk_stmt(stmt);
    }
    for output in walker.extra_outputs {
        let normalized = normalize_dataset_name(&output.name.raw);
        if !normalized.eq_ignore_ascii_case("_null_") && output_keys.insert(normalized) {
            outputs.push(dataset_output(&output));
        }
    }

    StepLineage {
        step_index,
        kind: StepKind::DataStep,
        proc_name: None,
        inputs: walker.inputs,
        outputs,
        output_paths: OutputPathSummary {
            is_null_output,
            has_explicit_output: !walker.output_paths.explicit_outputs.is_empty(),
            has_delete: walker.output_paths.has_delete,
            has_subsetting_if: walker.output_paths.has_subsetting_if,
            has_where_stmt: walker.output_paths.has_where_stmt,
            explicit_outputs: walker.output_paths.explicit_outputs,
        },
        span: step.span,
    }
}

pub fn analyze_program_lineage(program: &Program) -> ProgramLineage {
    let mut lineage = ProgramLineage::default();
    for item in &program.items {
        let step_index = lineage.steps.len();
        let step = match item {
            ProgramItem::DataStep(step) => analyze_data_step_lineage(step_index, step),
            ProgramItem::ProcStep(proc_step) => analyze_proc_step_lineage(step_index, proc_step),
            _ => continue,
        };
        lineage.steps.push(step);
    }

    let mut writers = BTreeMap::<String, usize>::new();
    let mut seen_edges = BTreeSet::new();
    for step in &lineage.steps {
        for input in &step.inputs {
            if input.is_range_or_prefix {
                continue;
            }
            let key = canonical_dataset_key(&input.normalized);
            if let Some(from_step) = writers.get(&key)
                && seen_edges.insert((*from_step, step.step_index, key.clone()))
            {
                lineage.edges.push(DatasetEdge {
                    from_step: *from_step,
                    to_step: step.step_index,
                    dataset: key,
                });
            }
        }
        for output in &step.outputs {
            let key = canonical_dataset_key(&output.normalized);
            if key != "_null_" {
                writers.insert(key, step.step_index);
            }
        }
    }
    lineage
}

fn analyze_proc_step_lineage(step_index: usize, proc_step: &ProcStep) -> StepLineage {
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    match &proc_step.body {
        ProcBody::Generic(_) => {
            if let Some(data) = extract_proc_option(&proc_step.header_text, "data") {
                inputs.push(DatasetInput {
                    normalized: normalize_dataset_name(&data),
                    raw_name: data,
                    kind: DatasetInputKind::ProcData,
                    has_where: false,
                    has_keep: false,
                    has_drop: false,
                    has_rename: false,
                    in_var: None,
                    is_range_or_prefix: false,
                    span: proc_step.span,
                });
            }
            if let Some(out) = extract_proc_option(&proc_step.header_text, "out") {
                outputs.push(DatasetOutput {
                    normalized: normalize_dataset_name(&out),
                    raw_name: out,
                    has_keep: false,
                    has_drop: false,
                    has_rename: false,
                    has_where: false,
                    span: proc_step.span,
                });
            }
        }
        ProcBody::Sql(stmts) => {
            for stmt in stmts {
                collect_sql_stmt_lineage(stmt, &mut inputs, &mut outputs);
            }
        }
    }
    StepLineage {
        step_index,
        kind: StepKind::ProcStep,
        proc_name: proc_step.name.as_ref().map(|name| name.normalized.clone()),
        inputs,
        outputs,
        output_paths: OutputPathSummary {
            is_null_output: false,
            has_explicit_output: false,
            has_delete: false,
            has_subsetting_if: false,
            has_where_stmt: false,
            explicit_outputs: Vec::new(),
        },
        span: proc_step.span,
    }
}

fn collect_sql_stmt_lineage(
    stmt: &SqlStmt,
    inputs: &mut Vec<DatasetInput>,
    outputs: &mut Vec<DatasetOutput>,
) {
    match stmt {
        SqlStmt::CreateTable { target, kind, .. } => {
            outputs.push(dataset_output(target));
            match kind {
                SqlCreateKind::AsQuery(query) => collect_sql_query_inputs(query, inputs),
                SqlCreateKind::Like(source) => {
                    inputs.push(dataset_input(source, DatasetInputKind::SqlFrom));
                }
                SqlCreateKind::Columns(_) => {}
            }
        }
        SqlStmt::CreateView { target, query, .. } => {
            outputs.push(dataset_output(target));
            collect_sql_query_inputs(query, inputs);
        }
        SqlStmt::Insert { target, source, .. } => {
            outputs.push(dataset_output(target));
            match source {
                SqlInsertSource::Query(query) => collect_sql_query_inputs(query, inputs),
                SqlInsertSource::Values(rows) => {
                    for row in rows {
                        for expr in row {
                            collect_sql_expr_inputs(expr, inputs);
                        }
                    }
                }
                SqlInsertSource::SetClauses(assignments) => {
                    for assignment in assignments {
                        collect_sql_expr_inputs(&assignment.value, inputs);
                    }
                }
            }
        }
        SqlStmt::Update {
            target,
            assignments,
            where_clause,
            ..
        } => {
            inputs.push(dataset_input(target, DatasetInputKind::SqlFrom));
            outputs.push(dataset_output(target));
            for assignment in assignments {
                collect_sql_expr_inputs(&assignment.value, inputs);
            }
            if let Some(expr) = where_clause {
                collect_sql_expr_inputs(expr, inputs);
            }
        }
        SqlStmt::Delete {
            target,
            where_clause,
            ..
        } => {
            inputs.push(dataset_input(target, DatasetInputKind::SqlFrom));
            outputs.push(dataset_output(target));
            if let Some(expr) = where_clause {
                collect_sql_expr_inputs(expr, inputs);
            }
        }
        SqlStmt::AlterTable { target, .. } => {
            inputs.push(dataset_input(target, DatasetInputKind::SqlFrom));
            outputs.push(dataset_output(target));
        }
        SqlStmt::Select { query, .. } => collect_sql_query_inputs(query, inputs),
        SqlStmt::Validate {
            query: Some(query), ..
        } => collect_sql_query_inputs(query, inputs),
        SqlStmt::CreateIndex { .. }
        | SqlStmt::Drop { .. }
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

fn collect_sql_query_inputs(query: &SqlQuery, inputs: &mut Vec<DatasetInput>) {
    collect_sql_query_body_inputs(&query.body, inputs);
    for item in &query.order_by {
        collect_sql_expr_inputs(&item.expr, inputs);
    }
}

fn collect_sql_query_body_inputs(body: &SqlQueryBody, inputs: &mut Vec<DatasetInput>) {
    match body {
        SqlQueryBody::Select(select) => {
            for table in &select.from {
                collect_sql_table_inputs(table, inputs);
            }
            for item in &select.items {
                if let SqlSelectItem::Expr { expr, .. } = item {
                    collect_sql_expr_inputs(expr, inputs);
                }
            }
            if let Some(expr) = &select.where_clause {
                collect_sql_expr_inputs(expr, inputs);
            }
            for expr in &select.group_by {
                collect_sql_expr_inputs(expr, inputs);
            }
            if let Some(expr) = &select.having {
                collect_sql_expr_inputs(expr, inputs);
            }
        }
        SqlQueryBody::SetOp { left, right, .. } => {
            collect_sql_query_body_inputs(left, inputs);
            collect_sql_query_body_inputs(right, inputs);
        }
    }
}

fn collect_sql_table_inputs(table: &SqlTableRef, inputs: &mut Vec<DatasetInput>) {
    match table {
        SqlTableRef::Table { dataset, .. } => {
            inputs.push(dataset_input(dataset, DatasetInputKind::SqlFrom));
        }
        SqlTableRef::Subquery { query, .. } => collect_sql_query_inputs(query, inputs),
        SqlTableRef::Join {
            left, right, on, ..
        } => {
            collect_sql_table_inputs(left, inputs);
            collect_sql_table_inputs(right, inputs);
            if let Some(expr) = on {
                collect_sql_expr_inputs(expr, inputs);
            }
        }
        SqlTableRef::Connection { .. } => {}
    }
}

fn collect_sql_expr_inputs(expr: &Expr, inputs: &mut Vec<DatasetInput>) {
    match expr {
        Expr::Literal { .. }
        | Expr::Var(_)
        | Expr::MacroCall { .. }
        | Expr::Calculated { .. }
        | Expr::Wildcard { .. }
        | Expr::OfVarList { .. }
        | Expr::Omitted { .. }
        | Expr::Error { .. } => {}
        Expr::Unary { operand, .. } => collect_sql_expr_inputs(operand, inputs),
        Expr::Binary { lhs, rhs, .. } => {
            collect_sql_expr_inputs(lhs, inputs);
            collect_sql_expr_inputs(rhs, inputs);
        }
        Expr::In { lhs, items, .. } => {
            collect_sql_expr_inputs(lhs, inputs);
            for item in items {
                collect_sql_expr_inputs(item, inputs);
            }
        }
        Expr::IsNull { lhs, .. } => collect_sql_expr_inputs(lhs, inputs),
        Expr::Between { lhs, low, high, .. } => {
            collect_sql_expr_inputs(lhs, inputs);
            collect_sql_expr_inputs(low, inputs);
            collect_sql_expr_inputs(high, inputs);
        }
        Expr::Distinct { expr, .. } => collect_sql_expr_inputs(expr, inputs),
        Expr::NamedArg { value, .. } => collect_sql_expr_inputs(value, inputs),
        Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
            collect_sql_query_inputs(query, inputs);
        }
        Expr::Case {
            operand,
            when_clauses,
            else_expr,
            ..
        } => {
            if let Some(operand) = operand {
                collect_sql_expr_inputs(operand, inputs);
            }
            for when in when_clauses {
                collect_sql_expr_inputs(&when.condition, inputs);
                collect_sql_expr_inputs(&when.value, inputs);
            }
            if let Some(else_expr) = else_expr {
                collect_sql_expr_inputs(else_expr, inputs);
            }
        }
        Expr::Call { args, .. } => {
            for arg in args {
                collect_sql_expr_inputs(arg, inputs);
            }
        }
        Expr::Subscript {
            target: _, indices, ..
        } => {
            for index in indices {
                collect_sql_expr_inputs(index, inputs);
            }
        }
    }
}

fn dataset_output(dataset: &DatasetRef) -> DatasetOutput {
    DatasetOutput {
        raw_name: dataset.name.raw.clone(),
        normalized: normalize_dataset_name(&dataset.name.raw),
        has_keep: has_option(dataset, |option| {
            matches!(option, DatasetOption::Keep { .. })
        }),
        has_drop: has_option(dataset, |option| {
            matches!(option, DatasetOption::Drop { .. })
        }),
        has_rename: has_option(dataset, |option| {
            matches!(option, DatasetOption::Rename { .. })
        }),
        has_where: has_option(dataset, |option| {
            matches!(option, DatasetOption::Where { .. })
        }),
        span: dataset.span,
    }
}

fn dataset_input(dataset: &DatasetRef, kind: DatasetInputKind) -> DatasetInput {
    let mut in_var = None;
    for option in &dataset.options {
        if let DatasetOption::In { var, .. } = option {
            in_var = Some(var.normalized.clone());
        }
    }
    DatasetInput {
        raw_name: dataset.name.raw.clone(),
        normalized: normalize_dataset_name(&dataset.name.raw),
        kind,
        has_where: has_option(dataset, |option| {
            matches!(option, DatasetOption::Where { .. })
        }),
        has_keep: has_option(dataset, |option| {
            matches!(option, DatasetOption::Keep { .. })
        }),
        has_drop: has_option(dataset, |option| {
            matches!(option, DatasetOption::Drop { .. })
        }),
        has_rename: has_option(dataset, |option| {
            matches!(option, DatasetOption::Rename { .. })
        }),
        in_var,
        is_range_or_prefix: false,
        span: dataset.span,
    }
}

fn has_option(dataset: &DatasetRef, predicate: impl Fn(&DatasetOption) -> bool) -> bool {
    dataset.options.iter().any(predicate)
}

#[derive(Default)]
struct LineageWalker {
    inputs: Vec<DatasetInput>,
    extra_outputs: Vec<DatasetRef>,
    output_paths: OutputPathSummary,
    conditional_depth: usize,
    enclosing_conditions: Vec<TextSpan>,
}

impl LineageWalker {
    fn walk_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Set { datasets, .. } => self.collect_inputs(datasets, DatasetInputKind::Set),
            Stmt::Merge { datasets, .. } => self.collect_inputs(datasets, DatasetInputKind::Merge),
            Stmt::Modify { datasets, .. } => {
                self.collect_inputs(datasets, DatasetInputKind::Modify);
                if let Some(DatasetListItem::Ref(dataset)) = datasets.first() {
                    self.extra_outputs.push(dataset.clone());
                }
            }
            Stmt::Output { targets, span } => {
                self.output_paths.explicit_outputs.push(ExplicitOutputSite {
                    targets: targets
                        .iter()
                        .map(|target| normalize_dataset_name(&target.name.raw))
                        .collect(),
                    conditional: self.conditional_depth > 0,
                    enclosing_conditions: self.enclosing_conditions.clone(),
                    span: *span,
                });
                self.extra_outputs.extend(targets.iter().cloned());
            }
            Stmt::Delete { .. } => self.output_paths.has_delete = true,
            Stmt::SubsettingIf { .. } => self.output_paths.has_subsetting_if = true,
            Stmt::Where { .. } => self.output_paths.has_where_stmt = true,
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.enclosing_conditions.push(condition.span());
                self.conditional_depth += 1;
                if let Some(branch) = then_branch {
                    self.walk_stmt(branch);
                }
                if let Some(branch) = else_branch {
                    self.walk_stmt(branch);
                }
                self.conditional_depth -= 1;
                self.enclosing_conditions.pop();
            }
            Stmt::Select {
                expr,
                when_clauses,
                otherwise,
                span,
                ..
            } => {
                let select_condition_span = expr.as_ref().map(|expr| expr.span()).unwrap_or(*span);
                self.enclosing_conditions.push(select_condition_span);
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
                self.enclosing_conditions.pop();
            }
            Stmt::DoBlock { body, .. } => {
                for stmt in body {
                    self.walk_stmt(stmt);
                }
            }
            Stmt::DoIterative { body, span, .. }
            | Stmt::DoValueList { body, span, .. }
            | Stmt::DoOver { body, span, .. }
            | Stmt::DoWhile { body, span, .. }
            | Stmt::DoUntil { body, span, .. } => {
                self.enclosing_conditions.push(*span);
                self.conditional_depth += 1;
                for stmt in body {
                    self.walk_stmt(stmt);
                }
                self.conditional_depth -= 1;
                self.enclosing_conditions.pop();
            }
            _ => {}
        }
    }

    fn collect_inputs(&mut self, datasets: &[DatasetListItem], kind: DatasetInputKind) {
        for dataset in datasets {
            match dataset {
                DatasetListItem::Ref(dataset) => self.inputs.push(dataset_input(dataset, kind)),
                DatasetListItem::NumberedRange { start, end, span } => {
                    self.inputs.push(DatasetInput {
                        raw_name: format!("{}-{}", start.raw, end.raw),
                        normalized: format!(
                            "{}-{}",
                            normalize_dataset_name(&start.raw),
                            normalize_dataset_name(&end.raw)
                        ),
                        kind,
                        has_where: false,
                        has_keep: false,
                        has_drop: false,
                        has_rename: false,
                        in_var: None,
                        is_range_or_prefix: true,
                        span: *span,
                    });
                }
                DatasetListItem::Prefix { prefix, span } => {
                    self.inputs.push(DatasetInput {
                        raw_name: format!("{}:", prefix.raw),
                        normalized: format!("{}:", normalize_dataset_name(&prefix.raw)),
                        kind,
                        has_where: false,
                        has_keep: false,
                        has_drop: false,
                        has_rename: false,
                        in_var: None,
                        is_range_or_prefix: true,
                        span: *span,
                    });
                }
            }
        }
    }
}

fn extract_proc_option(header_text: &str, option_name: &str) -> Option<String> {
    let bytes = header_text.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        if !is_ident_start(bytes[pos]) {
            pos += 1;
            continue;
        }
        let start = pos;
        pos += 1;
        while pos < bytes.len() && is_ident_continue(bytes[pos]) {
            pos += 1;
        }
        if !header_text[start..pos].eq_ignore_ascii_case(option_name) {
            continue;
        }
        let mut cursor = skip_ascii_whitespace(header_text, pos);
        if bytes.get(cursor) != Some(&b'=') {
            continue;
        }
        cursor = skip_ascii_whitespace(header_text, cursor + 1);
        let value_start = cursor;
        while cursor < bytes.len() && is_dataset_name_char(bytes[cursor]) {
            cursor += 1;
        }
        if cursor == value_start {
            continue;
        }
        return Some(header_text[value_start..cursor].to_string());
    }
    None
}

fn skip_ascii_whitespace(text: &str, mut pos: usize) -> usize {
    while pos < text.len() && text.as_bytes()[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_dataset_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'&' | b'%')
}
