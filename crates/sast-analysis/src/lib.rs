pub mod capability;
pub mod def_use;
pub mod lineage;
pub mod row_deps;
pub mod schema;
pub mod symbols;

use std::collections::BTreeSet;

use sast_source::{Diagnostic, TextSpan};
use sast_syntax::ast::{Expr, Program, ProgramItem};

pub use capability::{
    AnalysisContext, CapabilityAction, CapabilityPolicy, validate_expression_capabilities,
    validate_program_capabilities,
};
pub use def_use::{
    ConditionMutation, DefUseResult, DynamicMacroTarget, DynamicMacroWrite,
    analyze_data_step_def_use, analyze_proc_step_dynamic_macros,
};
pub use lineage::{
    DatasetEdge, DatasetInput, DatasetInputKind, DatasetOutput, ExplicitOutputSite,
    OutputPathSummary, ProgramLineage, StepKind, StepLineage, analyze_data_step_lineage,
    analyze_program_lineage, canonical_dataset_key,
};
pub use row_deps::{
    LoopKind, RowDependenceItem, RowDependenceKind, RowDependenceReport,
    analyze_data_step_row_dependence,
};
pub use schema::{
    ColumnSchema, ColumnType, DatasetSchema, ExpandedVarList, SchemaCatalog, expand_var_list,
    normalize_dataset_name,
};
pub use symbols::{SymbolInfo, SymbolOrigin, SymbolTable};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AnalysisOptions {
    pub schemas: Option<SchemaCatalog>,
    pub capability: Option<CapabilityPolicy>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataStepAnalysis {
    pub step_index: usize,
    pub span: TextSpan,
    pub symbols: SymbolTable,
    pub condition_mutations: Vec<ConditionMutation>,
    pub dynamic_macro_writes: Vec<DynamicMacroWrite>,
    pub row_dependence: RowDependenceReport,
    pub lineage: StepLineage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProgramAnalysis {
    pub steps: Vec<DataStepAnalysis>,
    pub lineage: ProgramLineage,
    pub proc_dynamic_macro_writes: Vec<DynamicMacroWrite>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ProgramAnalysis {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is_error())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExpressionAnalysis {
    pub referenced_vars: Vec<String>,
    pub has_lag_or_dif: bool,
    pub diagnostics: Vec<Diagnostic>,
}

impl ExpressionAnalysis {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is_error())
    }
}

pub fn analyze_program(program: &Program, options: &AnalysisOptions) -> ProgramAnalysis {
    let lineage = analyze_program_lineage(program);
    let mut steps = Vec::new();
    let mut diagnostics = Vec::new();
    let mut proc_dynamic_macro_writes = Vec::new();
    let mut step_index = 0usize;

    for item in &program.items {
        match item {
            ProgramItem::DataStep(step) => {
                let step_lineage = lineage
                    .steps
                    .iter()
                    .find(|lineage_step| {
                        lineage_step.step_index == step_index
                            && lineage_step.kind == StepKind::DataStep
                    })
                    .expect("program lineage must contain every DATA step")
                    .clone();
                let def_use = analyze_data_step_def_use(step, options.schemas.as_ref());
                let row_dependence = analyze_data_step_row_dependence(step);
                diagnostics.extend(def_use.diagnostics);
                steps.push(DataStepAnalysis {
                    step_index,
                    span: step.span,
                    symbols: def_use.symbols,
                    condition_mutations: def_use.condition_mutations,
                    dynamic_macro_writes: def_use.dynamic_macro_writes,
                    row_dependence,
                    lineage: step_lineage,
                });
                step_index += 1;
            }
            ProgramItem::ProcStep(proc_step) => {
                let (writes, proc_diagnostics) = analyze_proc_step_dynamic_macros(proc_step);
                proc_dynamic_macro_writes.extend(writes);
                diagnostics.extend(proc_diagnostics);
                step_index += 1;
            }
            _ => {}
        }
    }

    if let Some(policy) = &options.capability {
        diagnostics.extend(validate_program_capabilities(program, policy));
    }

    ProgramAnalysis {
        steps,
        lineage,
        proc_dynamic_macro_writes,
        diagnostics,
    }
}

pub fn analyze_expression(
    expr: &Expr,
    context: AnalysisContext,
    options: &AnalysisOptions,
) -> ExpressionAnalysis {
    let mut collector = ExpressionCollector::default();
    collector.walk(expr);
    let diagnostics = options
        .capability
        .as_ref()
        .map(|policy| validate_expression_capabilities(expr, context, policy))
        .unwrap_or_default();
    ExpressionAnalysis {
        referenced_vars: collector.vars,
        has_lag_or_dif: collector.has_lag_or_dif,
        diagnostics,
    }
}

#[derive(Default)]
struct ExpressionCollector {
    vars: Vec<String>,
    seen: BTreeSet<String>,
    has_lag_or_dif: bool,
}

impl ExpressionCollector {
    fn push_var(&mut self, name: &str) {
        let normalized = name.to_ascii_lowercase();
        if self.seen.insert(normalized.clone()) {
            self.vars.push(normalized);
        }
    }

    fn walk(&mut self, expr: &Expr) {
        match expr {
            Expr::Literal { .. }
            | Expr::MacroCall { .. }
            | Expr::Wildcard { .. }
            | Expr::OfVarList { .. }
            | Expr::Omitted { .. }
            | Expr::Error { .. } => {}
            Expr::Var(name) => self.push_var(&name.raw),
            Expr::Calculated { name, .. } => self.push_var(&name.raw),
            Expr::Unary { operand, .. } => self.walk(operand),
            Expr::Binary { lhs, rhs, .. } => {
                self.walk(lhs);
                self.walk(rhs);
            }
            Expr::In { lhs, items, .. } => {
                self.walk(lhs);
                for item in items {
                    self.walk(item);
                }
            }
            Expr::IsNull { lhs, .. } => self.walk(lhs),
            Expr::Between { lhs, low, high, .. } => {
                self.walk(lhs);
                self.walk(low);
                self.walk(high);
            }
            Expr::Distinct { expr, .. } => self.walk(expr),
            Expr::NamedArg { value, .. } => self.walk(value),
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
                    self.walk(operand);
                }
                for when in when_clauses {
                    self.walk(&when.condition);
                    self.walk(&when.value);
                }
                if let Some(else_expr) = else_expr {
                    self.walk(else_expr);
                }
            }
            Expr::Call { callee, args, .. } => {
                self.has_lag_or_dif |= capability::is_lag_or_dif(&callee.raw);
                for arg in args {
                    self.walk(arg);
                }
            }
            Expr::Subscript {
                target, indices, ..
            } => {
                self.push_var(&target.raw);
                for index in indices {
                    self.walk(index);
                }
            }
        }
    }

    fn walk_sql_query(&mut self, query: &sast_syntax::ast::SqlQuery) {
        self.walk_sql_query_body(&query.body);
        for item in &query.order_by {
            self.walk(&item.expr);
        }
    }

    fn walk_sql_query_body(&mut self, body: &sast_syntax::ast::SqlQueryBody) {
        match body {
            sast_syntax::ast::SqlQueryBody::Select(select) => {
                for item in &select.items {
                    if let sast_syntax::ast::SqlSelectItem::Expr { expr, .. } = item {
                        self.walk(expr);
                    }
                }
                for table in &select.from {
                    self.walk_sql_table(table);
                }
                if let Some(expr) = &select.where_clause {
                    self.walk(expr);
                }
                for expr in &select.group_by {
                    self.walk(expr);
                }
                if let Some(expr) = &select.having {
                    self.walk(expr);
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
                    self.walk(on);
                }
            }
            sast_syntax::ast::SqlTableRef::Table { .. }
            | sast_syntax::ast::SqlTableRef::Connection { .. } => {}
        }
    }
}
