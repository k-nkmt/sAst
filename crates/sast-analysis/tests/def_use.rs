use sast_analysis::{
    ColumnSchema, ColumnType, DatasetSchema, DefUseResult, DynamicMacroTarget, SchemaCatalog,
    SymbolOrigin, analyze_data_step_def_use,
};
use sast_source::{DiagnosticCategory, FileId, Severity};
use sast_syntax::ast::{DataStep, ProgramItem};
use sast_syntax::{lower_program, parse_program};

fn data_step(source: &str) -> DataStep {
    let parsed = parse_program(FileId(0), source.to_string());
    assert_eq!(
        parsed.diagnostics,
        Vec::new(),
        "parse diagnostics for {source}"
    );
    let program = lower_program(&parsed.cst);
    program
        .items
        .into_iter()
        .find_map(|item| match item {
            ProgramItem::DataStep(step) => Some(step),
            _ => None,
        })
        .expect("expected a DATA step")
}

fn analyze(source: &str) -> DefUseResult {
    analyze_data_step_def_use(&data_step(source), None)
}

fn analyze_with_catalog(source: &str, catalog: &SchemaCatalog) -> DefUseResult {
    analyze_data_step_def_use(&data_step(source), Some(catalog))
}

fn raw_catalog() -> SchemaCatalog {
    let mut catalog = SchemaCatalog::new();
    catalog.insert(DatasetSchema::new(
        "raw",
        vec![
            ColumnSchema::new("amount", ColumnType::Numeric),
            ColumnSchema::new("name", ColumnType::Character),
            ColumnSchema::new("old", ColumnType::Numeric),
            ColumnSchema::new("other", ColumnType::Numeric),
        ],
    ));
    catalog
}

fn diagnostics_with_code<'a>(
    result: &'a DefUseResult,
    code: &str,
) -> Vec<&'a sast_source::Diagnostic> {
    result
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == code)
        .collect()
}

#[test]
fn registers_input_columns_and_input_statement_options_with_schema() {
    let source = "data out;\nset work.raw(in=flag keep=amount name old drop=name rename=(old=renamed) where=(amount > 0)) end=eof indsname=src;\nrun;\n";
    let result = analyze_with_catalog(source, &raw_catalog());

    let amount = result.symbols.get("amount").expect("amount");
    assert_eq!(amount.origin, SymbolOrigin::InputDataset);
    assert_eq!(amount.ty, ColumnType::Numeric);
    assert!(!amount.read_before_def);

    let renamed = result.symbols.get("renamed").expect("renamed");
    assert_eq!(renamed.origin, SymbolOrigin::InputDataset);
    assert_eq!(renamed.ty, ColumnType::Numeric);
    assert!(result.symbols.get("name").is_none());
    assert!(result.symbols.get("other").is_none());
    assert!(result.symbols.get("old").is_none());

    assert_eq!(
        result.symbols.get("flag").expect("flag").origin,
        SymbolOrigin::InOption
    );
    assert_eq!(
        result.symbols.get("flag").expect("flag").ty,
        ColumnType::Numeric
    );
    assert_eq!(
        result.symbols.get("eof").expect("eof").origin,
        SymbolOrigin::EndOption
    );
    assert_eq!(
        result.symbols.get("src").expect("src").origin,
        SymbolOrigin::IndsnameOption
    );
    assert_eq!(
        result.symbols.get("src").expect("src").ty,
        ColumnType::Character
    );
    assert!(diagnostics_with_code(&result, "SAS-SEM-003").is_empty());
}

#[test]
fn suppresses_uninitialized_read_when_input_schema_is_unknown() {
    let result = analyze("data out;\nset raw;\nx = y;\nrun;\n");
    assert!(diagnostics_with_code(&result, "SAS-SEM-003").is_empty());
}

#[test]
fn reports_uninitialized_read_without_input_source() {
    let result = analyze("data out;\nx = y;\nrun;\n");
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-003");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(diagnostics[0].category, DiagnosticCategory::Semantic);
    assert!(diagnostics[0].message.contains("`y`"));
}

#[test]
fn reports_uninitialized_read_when_all_input_schemas_are_known() {
    let result = analyze_with_catalog("data out;\nset raw;\nx = y;\nrun;\n", &raw_catalog());
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-003");
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].message.contains("`y`"));
}

#[test]
fn does_not_report_input_columns_as_uninitialized_when_schema_is_known() {
    let result = analyze_with_catalog(
        "data out;\nset raw;\nx = amount + 1;\nrun;\n",
        &raw_catalog(),
    );
    assert!(diagnostics_with_code(&result, "SAS-SEM-003").is_empty());
}

#[test]
fn leave_and_continue_outside_loop_are_errors() {
    let result = analyze("data out;\nleave;\ncontinue;\nrun;\n");
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-001");
    assert_eq!(diagnostics.len(), 2);
    assert!(diagnostics.iter().all(|d| d.severity == Severity::Error));
    assert!(
        diagnostics
            .iter()
            .all(|d| d.category == DiagnosticCategory::Semantic)
    );
}

#[test]
fn leave_and_continue_inside_iterative_loop_are_valid() {
    let result =
        analyze("data out;\ndo i = 1 to 3;\nif i = 2 then leave;\nelse continue;\nend;\nrun;\n");
    assert!(diagnostics_with_code(&result, "SAS-SEM-001").is_empty());
}

#[test]
fn leave_inside_plain_do_block_is_still_an_error() {
    let result = analyze("data out;\ndo;\nleave;\nend;\nrun;\n");
    assert_eq!(diagnostics_with_code(&result, "SAS-SEM-001").len(), 1);
}

#[test]
fn first_and_last_without_matching_by_variable_warn() {
    let result = analyze("data out;\nx = first.id + last.id;\nrun;\n");
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-002");
    assert_eq!(diagnostics.len(), 2);
    assert!(diagnostics.iter().all(|d| d.severity == Severity::Warning));
    assert!(diagnostics[0].message.contains("BY id"));
    assert_eq!(
        result.symbols.get("first.id").expect("first.id").origin,
        SymbolOrigin::FirstLast
    );
    assert!(
        !result
            .symbols
            .get("first.id")
            .expect("first.id")
            .read_before_def
    );
}

#[test]
fn first_and_last_with_matching_by_variable_do_not_warn() {
    let result = analyze("data out;\nby id;\nx = first.id + last.id;\nrun;\n");
    assert!(diagnostics_with_code(&result, "SAS-SEM-002").is_empty());
}

#[test]
fn duplicate_rename_targets_warn() {
    let result = analyze("data out;\nrename a=x b=x;\nrun;\n");
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-004");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert!(diagnostics[0].message.contains("x"));
}

#[test]
fn expanded_rename_numbered_ranges_participate_in_duplicate_target_detection() {
    let result = analyze("data out;\nset in;\nrename v1-v3 = var1-var3 a = var2;\nrun;\n");
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-004");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("`var2`"));
}

#[test]
fn duplicate_rename_targets_warn_on_input_and_explicit_output_datasets() {
    let input = analyze("data out;\nset raw(rename=(a=x b=x));\nrun;\n");
    assert_eq!(diagnostics_with_code(&input, "SAS-SEM-004").len(), 1);

    let output = analyze("data out;\noutput out2(rename=(c=y d=y));\nrun;\n");
    assert_eq!(diagnostics_with_code(&output, "SAS-SEM-004").len(), 1);
}

#[test]
fn detects_condition_mutation_inside_if_with_exact_spans() {
    let source = "data out;\nif a > 0 then do;\n  a = -1;\n  b = a + 10;\nend;\nrun;\n";
    let result = analyze(source);
    assert_eq!(result.condition_mutations.len(), 1);
    let mutation = &result.condition_mutations[0];
    assert_eq!(mutation.var, "a");
    assert_eq!(mutation.raw_var, "a");
    assert_eq!(mutation.condition_span.range.slice(source), "a > 0");
    assert_eq!(mutation.write_span.range.slice(source), "a");
}

#[test]
fn detects_nested_if_mutation_of_outer_condition_variable() {
    let source = "data out;\nif a > 0 then do;\n  if b > 0 then a = 2;\nend;\nrun;\n";
    let result = analyze(source);
    assert_eq!(result.condition_mutations.len(), 1);
    assert_eq!(result.condition_mutations[0].var, "a");
    assert_eq!(
        result.condition_mutations[0]
            .condition_span
            .range
            .slice(source),
        "a > 0"
    );
}

#[test]
fn detects_select_condition_mutation() {
    let source = "data out;\nselect (x);\n  when (1) x = 2;\nend;\nrun;\n";
    let result = analyze(source);
    assert_eq!(result.condition_mutations.len(), 1);
    assert_eq!(result.condition_mutations[0].var, "x");
    assert_eq!(
        result.condition_mutations[0]
            .condition_span
            .range
            .slice(source),
        "x"
    );
}

#[test]
fn assignment_to_non_condition_variable_has_no_condition_mutation() {
    let result = analyze("data out;\nif a > 0 then b = 1;\nrun;\n");
    assert!(result.condition_mutations.is_empty());
}

#[test]
fn symputx_with_literal_target_is_static_and_informs() {
    let result = analyze("data out;\ncall symputx('total', n);\nrun;\n");
    assert_eq!(result.dynamic_macro_writes.len(), 1);
    let write = &result.dynamic_macro_writes[0];
    assert_eq!(write.routine, "symputx");
    assert_eq!(
        write.target,
        DynamicMacroTarget::Static("total".to_string())
    );
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-005");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].severity, Severity::Info);
    assert_eq!(diagnostics[0].category, DiagnosticCategory::Semantic);
}

#[test]
fn symput_with_nonliteral_target_is_dynamic_and_informs() {
    let result = analyze("data out;\ncall symput(var_name, val);\nrun;\n");
    assert_eq!(result.dynamic_macro_writes.len(), 1);
    let write = &result.dynamic_macro_writes[0];
    assert_eq!(write.routine, "symput");
    assert_eq!(write.target, DynamicMacroTarget::Dynamic);
    assert_eq!(diagnostics_with_code(&result, "SAS-SEM-005").len(), 1);
}

#[test]
fn sum_statement_target_is_implicitly_retained_not_uninitialized() {
    let result = analyze("data out;\nx + 1;\nrun;\n");
    let x = result.symbols.get("x").expect("x");
    assert_eq!(x.origin, SymbolOrigin::Retained);
    assert_eq!(x.ty, ColumnType::Numeric);
    assert!(!x.read_before_def);
    assert!(diagnostics_with_code(&result, "SAS-SEM-003").is_empty());
}

#[test]
fn array_registers_array_name_and_expanded_elements() {
    let result = analyze("data out;\narray vals{3} v1-v3;\nrun;\n");
    assert!(result.symbols.get("vals").expect("vals").is_array);
    assert_eq!(
        result.symbols.get("vals").expect("vals").origin,
        SymbolOrigin::Array
    );
    for name in ["v1", "v2", "v3"] {
        assert_eq!(
            result.symbols.get(name).expect(name).origin,
            SymbolOrigin::Assigned
        );
    }
}

#[test]
fn modify_registers_input_columns_and_end_variable() {
    let mut catalog = raw_catalog();
    catalog.insert(DatasetSchema::new(
        "work.master",
        vec![ColumnSchema::new("amount", ColumnType::Numeric)],
    ));
    let result = analyze_with_catalog(
        "data work.master;\nmodify work.master end=eof;\nrun;\n",
        &catalog,
    );

    assert_eq!(
        result.symbols.get("amount").expect("amount").origin,
        SymbolOrigin::InputDataset
    );
    assert_eq!(
        result.symbols.get("eof").expect("eof").origin,
        SymbolOrigin::EndOption
    );
}

#[test]
fn iterative_do_while_condition_is_walked_for_def_use() {
    let result = analyze("data out;\ndo i = 1 to 10 while(missingcond = 0);\nend;\nrun;\n");
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-003");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("`missingcond`")),
        "missing condition-use diagnostic: {:?}",
        result.diagnostics
    );
}

#[test]
fn value_list_do_until_condition_is_walked_for_def_use() {
    let result = analyze("data out;\ndo i = 1, 2 until(missingcond = 0);\nend;\nrun;\n");
    let diagnostics = diagnostics_with_code(&result, "SAS-SEM-003");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("`missingcond`")),
        "missing condition-use diagnostic: {:?}",
        result.diagnostics
    );
}
