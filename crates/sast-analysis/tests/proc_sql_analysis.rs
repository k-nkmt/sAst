use sast_analysis::{
    AnalysisOptions, CapabilityPolicy, DatasetInputKind, DynamicMacroTarget, StepKind,
    analyze_program, analyze_program_lineage, validate_program_capabilities,
};
use sast_source::{FileId, Severity};
use sast_syntax::ast::Program;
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

fn analysis(source: &str) -> sast_analysis::ProgramAnalysis {
    analyze_program(&program(source), &AnalysisOptions::default())
}

#[test]
fn proc_sql_create_table_lineage_preserves_dataset_options_and_subquery_inputs() {
    let source = "data raw;\nset src;\nrun;\nproc sql;\ncreate table joined(drop=tmp) as\nselect a.id, b.val\nfrom raw(where=(x > 0) keep=id x) as a\nleft join ref(rename=(k=id)) as b on a.id = b.id\nwhere a.id in (select id from allowlist(keep=id));\nquit;\ndata final;\nset joined;\nrun;\n";
    let lineage = analyze_program_lineage(&program(source));

    assert_eq!(lineage.steps.len(), 3);
    let sql = &lineage.steps[1];
    assert_eq!(sql.kind, StepKind::ProcStep);
    assert_eq!(sql.proc_name.as_deref(), Some("sql"));

    assert_eq!(sql.outputs.len(), 1);
    assert_eq!(sql.outputs[0].normalized, "joined");
    assert!(sql.outputs[0].has_drop);
    assert!(!sql.outputs[0].has_keep);
    assert!(!sql.outputs[0].has_where);
    assert!(!sql.outputs[0].has_rename);

    assert_eq!(
        sql.inputs
            .iter()
            .map(|input| input.normalized.as_str())
            .collect::<Vec<_>>(),
        vec!["raw", "ref", "allowlist"]
    );
    assert!(
        sql.inputs
            .iter()
            .all(|input| input.kind == DatasetInputKind::SqlFrom)
    );
    assert!(sql.inputs[0].has_where);
    assert!(sql.inputs[0].has_keep);
    assert!(!sql.inputs[0].has_rename);
    assert!(sql.inputs[1].has_rename);
    assert!(!sql.inputs[1].has_where);
    assert!(sql.inputs[2].has_keep);

    let edges = lineage
        .edges
        .iter()
        .map(|edge| (edge.from_step, edge.to_step, edge.dataset.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(edges, vec![(0, 1, "raw"), (1, 2, "joined")]);
}

#[test]
fn proc_sql_update_and_delete_read_before_writing_without_self_edges() {
    let source = "data t;\nx = 1;\nrun;\nproc sql;\nupdate t set x = x + 1 where x > 0;\ndelete from t where x < 0;\nquit;\ndata out;\nset t;\nrun;\n";
    let lineage = analyze_program_lineage(&program(source));
    let sql = &lineage.steps[1];

    assert_eq!(
        sql.inputs
            .iter()
            .map(|input| input.normalized.as_str())
            .collect::<Vec<_>>(),
        vec!["t", "t"]
    );
    assert_eq!(
        sql.outputs
            .iter()
            .map(|output| output.normalized.as_str())
            .collect::<Vec<_>>(),
        vec!["t", "t"]
    );
    let edges = lineage
        .edges
        .iter()
        .map(|edge| (edge.from_step, edge.to_step, edge.dataset.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(edges, vec![(0, 1, "t"), (1, 2, "t")]);
    assert!(!edges.iter().any(|(from, to, _)| from == to));
}

#[test]
fn proc_sql_lineage_covers_views_like_insert_union_exists_and_derived_tables() {
    let source = "proc sql;\ncreate view v as select id from view_src;\ncreate table copy_tbl like template;\ninsert into tgt select * from insert_src;\nselect * from left_src union select * from right_src;\nselect * from outer_src where exists (select 1 from exists_src where exists_src.id = outer_src.id);\nselect * from (select id from derived_src) as d;\nquit;\n";
    let lineage = analyze_program_lineage(&program(source));
    let sql = &lineage.steps[0];

    assert_eq!(
        sql.outputs
            .iter()
            .map(|output| output.normalized.as_str())
            .collect::<Vec<_>>(),
        vec!["v", "copy_tbl", "tgt"]
    );
    assert_eq!(
        sql.inputs
            .iter()
            .map(|input| input.normalized.as_str())
            .collect::<Vec<_>>(),
        vec![
            "view_src",
            "template",
            "insert_src",
            "left_src",
            "right_src",
            "outer_src",
            "exists_src",
            "derived_src",
        ]
    );
    assert!(
        sql.inputs
            .iter()
            .all(|input| input.kind == DatasetInputKind::SqlFrom)
    );
}

#[test]
fn select_into_static_targets_are_dynamic_macro_writes() {
    let result = analysis(
        "proc sql;\nselect count(*) into :n trimmed, id into :id_list separated by ',' from raw;\nquit;\n",
    );

    assert_eq!(result.proc_dynamic_macro_writes.len(), 2);
    assert_eq!(result.proc_dynamic_macro_writes[0].routine, "proc sql into");
    assert_eq!(
        result.proc_dynamic_macro_writes[0].target,
        DynamicMacroTarget::Static("n".to_string())
    );
    assert_eq!(
        result.proc_dynamic_macro_writes[1].target,
        DynamicMacroTarget::Static("id_list".to_string())
    );
    let warnings = result
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "SAS-SEM-005")
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 2);
    assert!(warnings.iter().all(|d| d.severity == Severity::Warning));
    assert!(warnings[0].message.contains("`n`"));
    assert!(warnings[1].message.contains("`id_list`"));
}

#[test]
fn select_into_range_is_a_dynamic_macro_write() {
    let result = analysis("proc sql;\nselect id into :id1 - :id5 from raw;\nquit;\n");

    assert_eq!(result.proc_dynamic_macro_writes.len(), 1);
    assert_eq!(
        result.proc_dynamic_macro_writes[0].target,
        DynamicMacroTarget::Dynamic
    );
    let warnings = result
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "SAS-SEM-005")
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].severity, Severity::Warning);
    assert!(warnings[0].message.contains(":id1-:id5"));
}

#[test]
fn strict_subset_flags_proc_sql_as_cap003_and_allow_proc_sql_permits_it() {
    let source = "proc sql;\nselect * from raw;\nquit;\n";
    let strict =
        validate_program_capabilities(&program(source), &CapabilityPolicy::strict_subset());
    let cap005 = strict
        .iter()
        .filter(|diagnostic| diagnostic.code == "SAS-CAP-003")
        .collect::<Vec<_>>();
    assert_eq!(cap005.len(), 1);
    assert_eq!(cap005[0].severity, Severity::Error);

    let mut allowed = CapabilityPolicy::strict_subset();
    allowed.allow_proc("sql");
    let diagnostics = validate_program_capabilities(&program(source), &allowed);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
}
