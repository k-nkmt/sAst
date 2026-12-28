use sast_syntax::ast::{DatasetListItem, DatasetOption, ProgramItem, Stmt};
use sast_syntax::{lower_program, parse_program};

fn lowered(src: &str) -> sast_syntax::ast::Program {
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src, "round-trip failed for {src:?}");
    assert!(
        parsed.diagnostics.is_empty(),
        "unexpected diagnostics for {src:?}: {:?}",
        parsed.diagnostics
    );
    lower_program(&parsed.cst)
}

fn first_data_step(ast: &sast_syntax::ast::Program) -> &sast_syntax::ast::DataStep {
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected DATA step")
    };
    step
}

fn pair_texts(pairs: &[sast_syntax::ast::RenamePair]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|pair| (pair.old.raw.clone(), pair.new.raw.clone()))
        .collect()
}

#[test]
fn rename_statement_expands_numbered_ranges() {
    let ast = lowered("data x; rename v1-v3 = var1 - var3; run;");
    let step = first_data_step(&ast);
    let Stmt::Rename { pairs, .. } = &step.body[0] else {
        panic!("expected RENAME")
    };
    assert_eq!(
        pair_texts(pairs),
        vec![
            ("v1".to_string(), "var1".to_string()),
            ("v2".to_string(), "var2".to_string()),
            ("v3".to_string(), "var3".to_string()),
        ]
    );
}

#[test]
fn parenthesized_dataset_rename_mixes_ranges_and_single_pairs() {
    let ast = lowered("data x; set b(rename=(v1-v3 = var1 - var3 a = b)); run;");
    let step = first_data_step(&ast);
    let Stmt::Set { datasets, .. } = &step.body[0] else {
        panic!("expected SET")
    };
    let DatasetListItem::Ref(input) = &datasets[0] else {
        panic!("expected dataset reference")
    };
    let DatasetOption::Rename { pairs, .. } = &input.options[0] else {
        panic!("expected RENAME option")
    };
    assert_eq!(pairs.len(), 4);
    assert_eq!(
        pair_texts(pairs),
        vec![
            ("v1".to_string(), "var1".to_string()),
            ("v2".to_string(), "var2".to_string()),
            ("v3".to_string(), "var3".to_string()),
            ("a".to_string(), "b".to_string()),
        ]
    );
}

#[test]
fn omitted_parentheses_dataset_rename_preserves_zero_padding() {
    let ast = lowered("data a(rename = v01-v03 = new01-new03 keep = new01); x = 1; run;");
    let step = first_data_step(&ast);
    assert_eq!(step.outputs[0].options.len(), 2);
    let DatasetOption::Rename { pairs, .. } = &step.outputs[0].options[0] else {
        panic!("expected RENAME option")
    };
    assert_eq!(
        pair_texts(pairs),
        vec![
            ("v01".to_string(), "new01".to_string()),
            ("v02".to_string(), "new02".to_string()),
            ("v03".to_string(), "new03".to_string()),
        ]
    );
    assert!(matches!(
        step.outputs[0].options[1],
        DatasetOption::Keep { .. }
    ));
}

#[test]
fn numbered_range_width_growth_formats_naturally() {
    let ast = lowered("data x; rename v9-v11 = var9-var11; run;");
    let step = first_data_step(&ast);
    let Stmt::Rename { pairs, .. } = &step.body[0] else {
        panic!("expected RENAME")
    };
    assert_eq!(
        pair_texts(pairs),
        vec![
            ("v9".to_string(), "var9".to_string()),
            ("v10".to_string(), "var10".to_string()),
            ("v11".to_string(), "var11".to_string()),
        ]
    );
}

#[test]
fn invalid_numbered_ranges_are_syntax_errors() {
    for statement in [
        "rename v1-v3 = var1-var5;",
        "rename v3-v1 = var1-var3;",
        "rename v1-v3 = var1;",
        "rename a1-b3 = c1-c3;",
        "rename v1--v3 = var1-var3;",
        "rename v1-vx = var1-var3;",
    ] {
        let src = format!("data x; {statement} run;");
        let parsed = parse_program(sast_source::FileId(0), src.as_str());
        assert_eq!(parsed.cst.text(), src);
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SAS-SYN-001"),
            "expected SAS-SYN-001 for {src:?}: {:?}",
            parsed.diagnostics
        );
    }
}

#[test]
fn dynamic_macro_numbered_ranges_lower_as_raw_ranges_without_panicking() {
    let ast = lowered("data x; rename v1-v&n. = var1-var&n.; run;");
    let step = first_data_step(&ast);
    let Stmt::Rename { pairs, .. } = &step.body[0] else {
        panic!("expected RENAME")
    };
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].old.raw, "v1-v&n.");
    assert_eq!(pairs[0].new.raw, "var1-var&n.");

    let spaced = lowered("data x; rename v1 - v&n. = var1 - var&n.; run;");
    let step = first_data_step(&spaced);
    let Stmt::Rename { pairs, .. } = &step.body[0] else {
        panic!("expected RENAME")
    };
    assert_eq!(pairs[0].old.raw, "v1 - v&n.");
    assert_eq!(pairs[0].new.raw, "var1 - var&n.");
}

#[test]
fn oversized_static_ranges_lower_as_raw_ranges_without_expansion() {
    let ast = lowered("data x; rename v1-v1025 = n1-n1025; run;");
    let step = first_data_step(&ast);
    let Stmt::Rename { pairs, .. } = &step.body[0] else {
        panic!("expected RENAME")
    };
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].old.raw, "v1-v1025");
    assert_eq!(pairs[0].new.raw, "n1-n1025");

    let huge = lowered("data x; rename v0-v18446744073709551615 = n0-n18446744073709551615; run;");
    let step = first_data_step(&huge);
    let Stmt::Rename { pairs, .. } = &step.body[0] else {
        panic!("expected RENAME")
    };
    assert_eq!(pairs.len(), 1);
}

#[test]
fn macro_containing_single_rename_pairs_are_supported() {
    let ast = lowered("data x; rename &old. = &new.; run;");
    let step = first_data_step(&ast);
    let Stmt::Rename { pairs, .. } = &step.body[0] else {
        panic!("expected RENAME")
    };
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].old.raw, "&old.");
    assert_eq!(pairs[0].new.raw, "&new.");
}
