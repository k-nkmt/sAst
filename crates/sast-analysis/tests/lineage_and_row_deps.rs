use sast_analysis::{
    DatasetInputKind, LoopKind, ProgramLineage, RowDependenceKind, StepKind,
    analyze_data_step_row_dependence, analyze_program_lineage, canonical_dataset_key,
};
use sast_source::FileId;
use sast_syntax::ast::{DataStep, ProgramItem};
use sast_syntax::{lower_program, parse_program};

fn program(source: &str) -> sast_syntax::ast::Program {
    let parsed = parse_program(FileId(0), source.to_string());
    assert_eq!(
        parsed.diagnostics,
        Vec::new(),
        "parse diagnostics for {source}"
    );
    lower_program(&parsed.cst)
}

fn data_step(source: &str) -> DataStep {
    program(source)
        .items
        .into_iter()
        .find_map(|item| match item {
            ProgramItem::DataStep(step) => Some(step),
            _ => None,
        })
        .expect("expected a DATA step")
}

fn lineage(source: &str) -> ProgramLineage {
    analyze_program_lineage(&program(source))
}

#[test]
fn multi_step_lineage_connects_data_proc_data_and_conditional_outputs() {
    let source = "data work.step1;\nset raw;\nrun;\nproc sort data=step1 out=sorted;\nby id;\nrun;\ndata final1 final2;\nset sorted;\nif x > 0 then output final1;\nelse output final2;\nrun;\n";
    let lineage = lineage(source);

    assert_eq!(lineage.steps.len(), 3);
    assert_eq!(lineage.steps[0].kind, StepKind::DataStep);
    assert_eq!(lineage.steps[0].outputs[0].normalized, "work.step1");
    assert_eq!(lineage.steps[0].inputs[0].normalized, "raw");
    assert_eq!(lineage.steps[0].inputs[0].kind, DatasetInputKind::Set);

    assert_eq!(lineage.steps[1].kind, StepKind::ProcStep);
    assert_eq!(lineage.steps[1].proc_name.as_deref(), Some("sort"));
    assert_eq!(lineage.steps[1].inputs[0].normalized, "step1");
    assert_eq!(lineage.steps[1].inputs[0].kind, DatasetInputKind::ProcData);
    assert_eq!(lineage.steps[1].outputs[0].normalized, "sorted");

    assert_eq!(lineage.steps[2].inputs[0].normalized, "sorted");
    assert_eq!(
        lineage.steps[2]
            .outputs
            .iter()
            .map(|output| output.normalized.as_str())
            .collect::<Vec<_>>(),
        vec!["final1", "final2"]
    );
    assert!(lineage.steps[2].output_paths.has_explicit_output);
    assert_eq!(lineage.steps[2].output_paths.explicit_outputs.len(), 2);
    for (site, target) in lineage.steps[2]
        .output_paths
        .explicit_outputs
        .iter()
        .zip(["final1", "final2"])
    {
        assert_eq!(site.targets, vec![target.to_string()]);
        assert!(site.conditional);
        assert_eq!(site.enclosing_conditions.len(), 1);
        assert_eq!(site.enclosing_conditions[0].range.slice(source), "x > 0");
    }

    let edges = lineage
        .edges
        .iter()
        .map(|edge| (edge.from_step, edge.to_step, edge.dataset.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(edges, vec![(0, 1, "step1"), (1, 2, "sorted")]);
}

#[test]
fn null_output_is_not_a_lineage_producer() {
    let lineage =
        lineage("data _null_;\nset raw;\nx = 1;\nrun;\ndata downstream;\nset _null_;\nrun;\n");
    assert!(lineage.steps[0].output_paths.is_null_output);
    assert!(lineage.steps[0].outputs.is_empty());
    assert!(lineage.edges.is_empty());
}

#[test]
fn dataset_options_and_output_path_controls_are_recorded() {
    let source = "data out(keep=x drop=z rename=(a=b) where=(x > 1));\nmerge a(in=ina keep=x drop=y rename=(z=zz) where=(x > 0)) b;\nwhere x > 0;\nif y then delete;\nif z;\nrun;\n";
    let lineage = lineage(source);
    let step = &lineage.steps[0];

    let output = &step.outputs[0];
    assert!(output.has_keep);
    assert!(output.has_drop);
    assert!(output.has_rename);
    assert!(output.has_where);

    let input = &step.inputs[0];
    assert_eq!(input.kind, DatasetInputKind::Merge);
    assert_eq!(input.normalized, "a");
    assert_eq!(input.in_var.as_deref(), Some("ina"));
    assert!(input.has_keep);
    assert!(input.has_drop);
    assert!(input.has_rename);
    assert!(input.has_where);
    assert!(!input.is_range_or_prefix);
    assert_eq!(step.inputs[1].normalized, "b");

    assert!(step.output_paths.has_where_stmt);
    assert!(step.output_paths.has_delete);
    assert!(step.output_paths.has_subsetting_if);
}

#[test]
fn proc_dataset_options_are_stripped_and_unconditional_output_is_marked() {
    let lineage = lineage(
        "data a;\nrun;\nproc sort data=work.a(keep=x) out=work.sorted;\nrun;\ndata b;\nset sorted;\noutput;\nrun;\n",
    );
    assert_eq!(lineage.steps[1].inputs[0].normalized, "work.a");
    assert_eq!(lineage.steps[1].outputs[0].normalized, "work.sorted");
    assert_eq!(
        lineage
            .edges
            .iter()
            .map(|edge| (edge.from_step, edge.to_step, edge.dataset.as_str()))
            .collect::<Vec<_>>(),
        vec![(0, 1, "a"), (1, 2, "sorted")]
    );
    let output = &lineage.steps[2].output_paths.explicit_outputs[0];
    assert!(!output.conditional);
    assert!(output.enclosing_conditions.is_empty());
}

#[test]
fn nonconstant_assignment_target_array_subscript_is_dynamic() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\narray arr{3} a1-a3;\narr[i] = 1;\nrun;\n",
    ));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::DynamicArray { ref name } if name == "arr"
    )));
}

#[test]
fn nested_set_and_output_statements_are_found() {
    let source =
        "data out;\nif a then do;\nset nested;\ndo i = 1 to 2;\noutput;\nend;\nend;\nrun;\n";
    let lineage = lineage(source);
    let step = &lineage.steps[0];
    assert_eq!(step.inputs[0].normalized, "nested");
    assert_eq!(step.output_paths.explicit_outputs.len(), 1);
    let output = &step.output_paths.explicit_outputs[0];
    assert!(output.targets.is_empty());
    assert!(output.conditional);
    assert_eq!(output.enclosing_conditions.len(), 2);
}

#[test]
fn canonical_dataset_key_strips_only_work_prefix() {
    assert_eq!(canonical_dataset_key("WORK.Sales"), "sales");
    assert_eq!(canonical_dataset_key("sales"), "sales");
    assert_eq!(canonical_dataset_key("lib.sales"), "lib.sales");
}

#[test]
fn pure_rowwise_step_is_row_independent() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\nset in;\ny = x * 2;\nif y > 10 then flag = 1;\nrun;\n",
    ));
    assert!(report.items.is_empty());
    assert!(report.is_row_independent());
    assert!(!report.has_conditional_lag_or_dif());
    assert!(!report.has_unconditional_lag_or_dif());
}

#[test]
fn unconditional_lag_and_dif_are_classified_with_numbers() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\nset in;\na = lag(x);\nb = lag2(x);\nc = dif(x);\nd = dif3(x);\nrun;\n",
    ));
    assert!(report.has_unconditional_lag_or_dif());
    assert!(!report.has_conditional_lag_or_dif());
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::UnconditionalLag { ref func_name, lag_n: 1 } if func_name == "lag"
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::UnconditionalLag { ref func_name, lag_n: 2 } if func_name == "lag2"
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::UnconditionalDif { ref func_name, dif_n: 1 } if func_name == "dif"
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::UnconditionalDif { ref func_name, dif_n: 3 } if func_name == "dif3"
    )));
}

#[test]
fn conditional_if_lag_is_distinguished() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\nset in;\nif a > 0 then prev = lag(x);\nrun;\n",
    ));
    assert_eq!(report.items.len(), 1);
    assert!(matches!(
        report.items[0].kind,
        RowDependenceKind::ConditionalLag { ref func_name, lag_n: 1 } if func_name == "lag"
    ));
    assert!(report.has_conditional_lag_or_dif());
    assert!(!report.has_unconditional_lag_or_dif());
}

#[test]
fn lag_inside_loop_is_conditional_and_loop_is_recorded() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\nset in;\ndo i = 1 to 3;\nprev = lag(x);\nend;\nrun;\n",
    ));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::LoopDo {
            kind: LoopKind::Iterative
        }
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::ConditionalLag { ref func_name, lag_n: 1 } if func_name == "lag"
    )));
}

#[test]
fn nested_lag_dif_arguments_are_both_detected() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\nset in;\nx = lag(dif(y));\nrun;\n",
    ));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::UnconditionalLag { lag_n: 1, .. }
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::UnconditionalDif { dif_n: 1, .. }
    )));
}

#[test]
fn retain_sum_first_last_stop_and_end_option_are_recorded() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\nset a end=eof;\nretain total 0;\ntotal + x;\nf = first.id;\nl = last.id;\nif done then stop;\nrun;\n",
    ));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::EndOption { ref var } if var == "eof"
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::Retain { ref vars } if vars == &vec!["total".to_string()]
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::SumStatement { ref target } if target == "total"
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::FirstLast { ref var, is_first: true } if var == "id"
    )));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::FirstLast { ref var, is_first: false } if var == "id"
    )));
    assert!(
        report
            .items
            .iter()
            .any(|item| matches!(item.kind, RowDependenceKind::Stop))
    );
    assert!(report.has_stateful_accumulation());
}

#[test]
fn all_loop_kinds_are_recorded() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\ndo i = 1 to 3;\nend;\ndo while(x < 3);\nx + 1;\nend;\ndo until(x >= 3);\nx + 1;\nend;\nrun;\n",
    ));
    for kind in [LoopKind::Iterative, LoopKind::While, LoopKind::Until] {
        assert!(report.items.iter().any(|item| matches!(
            item.kind,
            RowDependenceKind::LoopDo { kind: item_kind } if item_kind == kind
        )));
    }
}

#[test]
fn static_array_subscript_is_not_dynamic() {
    let report = analyze_data_step_row_dependence(&data_step(
        "data out;\narray arr{3} a1-a3;\nx = arr[1];\nrun;\n",
    ));
    assert!(
        !report
            .items
            .iter()
            .any(|item| matches!(item.kind, RowDependenceKind::DynamicArray { .. }))
    );
    assert!(report.is_row_independent());
}

#[test]
fn nonconstant_array_subscript_and_call_syntax_are_dynamic() {
    let subscript = analyze_data_step_row_dependence(&data_step(
        "data out;\narray arr{3} a1-a3;\nx = arr[i];\nrun;\n",
    ));
    assert!(subscript.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::DynamicArray { ref name } if name == "arr"
    )));

    let call = analyze_data_step_row_dependence(&data_step(
        "data out;\narray arr{3} a1-a3;\nx = arr(i);\nrun;\n",
    ));
    assert!(call.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::DynamicArray { ref name } if name == "arr"
    )));
}

#[test]
fn asterisk_array_dimension_is_dynamic() {
    let report =
        analyze_data_step_row_dependence(&data_step("data out;\narray arr{*} a1-a3;\nrun;\n"));
    assert!(report.items.iter().any(|item| matches!(
        item.kind,
        RowDependenceKind::DynamicArray { ref name } if name == "arr"
    )));
}

#[test]
fn modify_is_both_input_and_in_place_output_in_lineage() {
    let lineage = lineage("data _null_;\nmodify work.master work.trans end=eof;\nrun;\n");
    let step = &lineage.steps[0];

    assert_eq!(step.inputs.len(), 2);
    assert_eq!(step.inputs[0].kind, DatasetInputKind::Modify);
    assert_eq!(step.inputs[0].normalized, "work.master");
    assert_eq!(step.inputs[1].normalized, "work.trans");
    assert!(
        step.outputs
            .iter()
            .any(|output| output.normalized == "work.master"),
        "MODIFY target missing from outputs: {:?}",
        step.outputs
    );
    assert!(
        !step
            .outputs
            .iter()
            .any(|output| output.normalized == "work.trans"),
        "transaction input must not become an in-place output: {:?}",
        step.outputs
    );
}
