use sast_analysis::{
    AnalysisContext, AnalysisOptions, CapabilityAction, CapabilityPolicy, ColumnSchema, ColumnType,
    DatasetSchema, LoopKind, RowDependenceKind, SchemaCatalog, StepKind, analyze_expression,
    analyze_program, validate_expression_capabilities, validate_program_capabilities,
};
use sast_source::{Diagnostic, DiagnosticCategory, FileId, Severity};
use sast_syntax::ast::{Expr, Program, ProgramItem, Stmt};
use sast_syntax::{lower_program, parse_program};

fn program(source: &str) -> Program {
    let parsed = parse_program(FileId(0), source.to_string());
    assert_eq!(
        parsed.diagnostics,
        Vec::new(),
        "parse diagnostics for {source}"
    );
    lower_program(&parsed.cst)
}

fn validate(source: &str, policy: &CapabilityPolicy) -> Vec<Diagnostic> {
    validate_program_capabilities(&program(source), policy)
}

fn with_code<'a>(diagnostics: &'a [Diagnostic], code: &str) -> Vec<&'a Diagnostic> {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == code)
        .collect()
}

fn assignment_expr(source: &str) -> Expr {
    program(source)
        .items
        .into_iter()
        .find_map(|item| match item {
            ProgramItem::DataStep(step) => step.body.into_iter().find_map(|stmt| match stmt {
                Stmt::Assign { value, .. } => Some(value),
                _ => None,
            }),
            _ => None,
        })
        .expect("expected assignment expression")
}

#[test]
fn permissive_policy_emits_no_capability_diagnostics() {
    let source = "%let x = 1;\ndata out;\nfile log;\nset a(compress=yes);\nif name =: 'A' then output;\nwhere lag(x) > 0;\nrun;\nproc sort data=out;\nby id;\nrun;\n";
    let diagnostics = validate(source, &CapabilityPolicy::permissive());
    assert_eq!(diagnostics, Vec::new());
}

#[test]
fn strict_subset_flags_file_io_and_metadata_statements() {
    let source = "data out;\nfile log;\ninfile 'x';\ninput a;\nput a;\ndatalines;\n1\n;\nrun;\n";
    let diagnostics = validate(source, &CapabilityPolicy::strict_subset());
    let cap001 = with_code(&diagnostics, "SAS-CAP-001");
    assert_eq!(cap001.len(), 5);
    assert!(
        cap001
            .iter()
            .all(|diagnostic| diagnostic.severity == Severity::Error)
    );
    assert!(
        cap001
            .iter()
            .all(|diagnostic| diagnostic.category == DiagnosticCategory::Capability)
    );

    let metadata = validate(
        "data out;\nformat x 8.2;\nlength a $10;\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    let cap001 = with_code(&metadata, "SAS-CAP-001");
    assert_eq!(cap001.len(), 2);
    assert!(
        cap001
            .iter()
            .all(|diagnostic| diagnostic.severity == Severity::Warning)
    );
}

#[test]
fn strict_subset_flags_call_unless_explicitly_allowed() {
    let source = "data out;\ncall symputx('a', 1);\nrun;\n";
    let strict = validate(source, &CapabilityPolicy::strict_subset());
    assert_eq!(with_code(&strict, "SAS-CAP-001").len(), 1);
    assert_eq!(strict[0].severity, Severity::Error);

    let mut allowed = CapabilityPolicy::strict_subset();
    allowed.allow_call_routine("SYMPUTX");
    let diagnostics = validate(source, &allowed);
    assert!(with_code(&diagnostics, "SAS-CAP-001").is_empty());
}

#[test]
fn strict_subset_flags_unknown_dataset_options() {
    let diagnostics = validate(
        "data out;\nset a(compress=yes);\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    let cap002 = with_code(&diagnostics, "SAS-CAP-002");
    assert_eq!(cap002.len(), 1);
    assert_eq!(cap002[0].severity, Severity::Error);
    assert!(cap002[0].message.contains("compress"));
}

#[test]
fn strict_subset_flags_proc_unless_explicitly_allowed() {
    let source = "data a;\nrun;\nproc sort data=a;\nby id;\nrun;\n";
    let strict = validate(source, &CapabilityPolicy::strict_subset());
    let cap003 = with_code(&strict, "SAS-CAP-003");
    assert_eq!(cap003.len(), 1);
    assert_eq!(cap003[0].severity, Severity::Error);

    let mut allowed = CapabilityPolicy::strict_subset();
    allowed.allow_proc("SORT");
    let diagnostics = validate(source, &allowed);
    assert!(with_code(&diagnostics, "SAS-CAP-003").is_empty());
}

#[test]
fn strict_subset_flags_colon_modifier_and_dataset_range_as_cap004() {
    let colon = validate(
        "data out;\nif name =: 'A' then output;\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    assert_eq!(with_code(&colon, "SAS-CAP-004").len(), 1);

    let ranges = validate(
        "data out;\nset ds1 - ds3 lib.in:;\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    assert_eq!(with_code(&ranges, "SAS-CAP-004").len(), 2);
}

#[test]
fn configurable_var_list_ranges_use_cap004() {
    let mut policy = CapabilityPolicy::strict_subset();
    policy.var_list_ranges = CapabilityAction::Error;
    let diagnostics = validate(
        "data out(keep=a1-a3);\nkeep x -- z score: _numeric_;\nrun;\n",
        &policy,
    );
    assert_eq!(with_code(&diagnostics, "SAS-CAP-004").len(), 4);
}

#[test]
fn strict_subset_flags_unexpanded_macro_constructs() {
    let top_level = validate(
        "%let x = 1;\n%foo;\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    assert!(!with_code(&top_level, "SAS-CAP-005").is_empty());
    assert!(
        with_code(&top_level, "SAS-CAP-005")
            .iter()
            .all(|diagnostic| diagnostic.severity == Severity::Error)
    );

    let reference = validate(
        "data out;\nx = &value;\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    assert!(!with_code(&reference, "SAS-CAP-005").is_empty());
}

#[test]
fn strict_subset_flags_lag_and_dif_in_where_contexts() {
    let standalone = validate(
        "data out;\nset a;\nwhere lag(x) > 0;\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    assert_eq!(with_code(&standalone, "SAS-CAP-006").len(), 1);
    assert_eq!(standalone[0].severity, Severity::Error);

    let dataset = validate(
        "data out;\nset a(where=(dif(x) > 1));\nrun;\n",
        &CapabilityPolicy::strict_subset(),
    );
    assert_eq!(with_code(&dataset, "SAS-CAP-006").len(), 1);
}

#[test]
fn analyze_expression_applies_where_and_filter_restrictions() {
    let expr = assignment_expr("data out;\ny = lag(x);\nrun;\n");
    let options = AnalysisOptions {
        capability: Some(CapabilityPolicy::strict_subset()),
        ..AnalysisOptions::default()
    };

    let normal = analyze_expression(&expr, AnalysisContext::Expression, &options);
    assert_eq!(normal.referenced_vars, vec!["x".to_string()]);
    assert!(normal.has_lag_or_dif);
    assert!(with_code(&normal.diagnostics, "SAS-CAP-006").is_empty());

    let where_option = analyze_expression(&expr, AnalysisContext::WhereOption, &options);
    assert_eq!(with_code(&where_option.diagnostics, "SAS-CAP-006").len(), 1);
    assert!(where_option.has_errors());

    let filter = analyze_expression(&expr, AnalysisContext::FilterExpr, &options);
    assert_eq!(with_code(&filter.diagnostics, "SAS-CAP-006").len(), 1);
}

#[test]
fn analyze_expression_collects_unique_vars_in_first_seen_order() {
    let expr = assignment_expr("data out;\nz = x + y + x + lag2(y);\nrun;\n");
    let analysis = analyze_expression(
        &expr,
        AnalysisContext::Expression,
        &AnalysisOptions::default(),
    );
    assert_eq!(
        analysis.referenced_vars,
        vec!["x".to_string(), "y".to_string()]
    );
    assert!(analysis.has_lag_or_dif);
    assert!(analysis.diagnostics.is_empty());
}

#[test]
fn case_expression_in_where_is_controlled_by_policy() {
    let expr = assignment_expr("data out;\ny = case when x > 0 then 1 else 0 end;\nrun;\n");
    let mut policy = CapabilityPolicy::strict_subset();
    policy.case_expr_in_where = CapabilityAction::Error;
    let diagnostics =
        validate_expression_capabilities(&expr, AnalysisContext::WhereOption, &policy);
    assert_eq!(with_code(&diagnostics, "SAS-CAP-006").len(), 1);
}

#[test]
fn analyze_program_combines_all_analysis_passes() {
    let mut catalog = SchemaCatalog::new();
    catalog.insert(DatasetSchema::new(
        "raw",
        vec![ColumnSchema::new("amount", ColumnType::Numeric)],
    ));
    let mut options = AnalysisOptions {
        schemas: Some(catalog),
        capability: Some(CapabilityPolicy::strict_subset()),
    };
    options
        .capability
        .as_mut()
        .expect("capability")
        .allow_proc("sort");

    let parsed = program(
        "data out;\nset raw;\nif amount > 0 then do;\namount = -1;\ntotal + amount;\ncall symputx('total', amount);\nend;\nrun;\n",
    );
    let analysis = analyze_program(&parsed, &options);

    assert_eq!(analysis.steps.len(), 1);
    let step = &analysis.steps[0];
    assert_eq!(step.step_index, 0);
    assert_eq!(step.lineage.kind, StepKind::DataStep);
    assert_eq!(step.lineage.inputs[0].normalized, "raw");
    assert_eq!(step.lineage.outputs[0].normalized, "out");
    assert_eq!(step.condition_mutations.len(), 1);
    assert_eq!(step.condition_mutations[0].var, "amount");
    assert_eq!(step.dynamic_macro_writes.len(), 1);
    assert!(step.row_dependence.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::SumStatement { ref target } if target == "total"
    )));
    assert!(!step.row_dependence.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::LoopDo {
            kind: LoopKind::Iterative
        }
    )));
    assert!(analysis.lineage.steps.len() == 1);
    assert!(analysis.has_errors());
    assert!(
        analysis
            .errors()
            .any(|diagnostic| diagnostic.code == "SAS-CAP-001")
    );
    assert!(analysis.diagnostics.iter().any(
        |diagnostic| diagnostic.code == "SAS-SEM-005" && diagnostic.severity == Severity::Info
    ));
    assert!(
        !analysis
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-SEM-003")
    );
}

#[test]
fn analyze_program_matches_data_step_lineage_indexes_across_procs() {
    let parsed = program("data a;\nrun;\nproc print data=a;\nrun;\ndata b;\nset a;\nrun;\n");
    let analysis = analyze_program(&parsed, &AnalysisOptions::default());
    assert_eq!(analysis.steps.len(), 2);
    assert_eq!(analysis.steps[0].step_index, 0);
    assert_eq!(analysis.steps[1].step_index, 2);
    assert_eq!(analysis.steps[1].lineage.step_index, 2);
}
