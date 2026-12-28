use sast_syntax::{ProgramItemCst, StmtCst, parse_program};

fn roundtrip(src: &str) -> sast_syntax::ParseResult<sast_syntax::ProgramCst> {
    let result = parse_program(sast_source::FileId(0), src);
    assert_eq!(result.cst.text(), src, "round-trip failed");
    result
}

#[test]
fn parses_data_step_statements_and_roundtrips() {
    let src = r#"data work.out(keep=x y where=(x > 0) rename=(a=b) firstobs=1 obs=100 label='out');
    set in.a(in=ina end=eof indsname=dsn) in.b;
    merge m1 m2(end=last);
    by descending id;
    where x > 0;
    keep x y;
    drop z;
    rename old=new other=newer;
    retain a b 0 c 'hi' d;
    array arr(3) x1 x2 x3;
    label x = 'x label' y = 'y label';
    format x best12. y $char.;
    informat z z8.2;
    length x 8 y $20;
    attrib x label='x';
    call missing(x);
    output work.out;
    delete;
    stop;
run;
"#;
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    assert!(step.body.iter().any(|stmt| matches!(stmt, StmtCst::Set(_))));
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Merge(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Where(_)))
    );
    assert!(step.body.iter().any(|stmt| matches!(stmt, StmtCst::By(_))));
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Keep(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Drop(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Rename(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Retain(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Array(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Label(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Format(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Informat(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Length(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Attrib(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Call(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Output(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Delete(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Stop(_)))
    );
}

#[test]
fn keyword_named_variables_can_be_assignment_targets() {
    let src = "data x; label = 'a'; set = 1; end = 2; arr(i) = 3; arr[i] = 4; arr{i} = 5; total + 1; run;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    let assigns = step
        .body
        .iter()
        .filter(|stmt| matches!(stmt, StmtCst::Assign(_)))
        .count();
    assert_eq!(assigns, 6);
    assert!(step.body.iter().any(|stmt| matches!(stmt, StmtCst::Sum(_))));
}

#[test]
fn parses_nested_control_flow() {
    let src = r#"data x;
    if x then do;
        do i = 1 to 10 by 2;
            if i = 4 then leave;
            else continue;
        end;
    end;
    else if x = 0 then stop;
    if missing(x);
    do while(x < 10);
        x + 1;
    end;
    do until(x >= 10);
        x + 1;
    end;
    select (x);
        when (1, 2) output;
        when (3) do;
            x = 4;
        end;
        otherwise delete;
    end;
run;
"#;
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    assert!(step.body.iter().any(|stmt| matches!(stmt, StmtCst::If(_))));
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::SubsettingIf(_)))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Select(_)))
    );
}

#[test]
fn parses_datalines_and_cards4() {
    let src = "data x;\ninput x y;\ndatalines;\n1 2\n3 4\n;\nrun;\ndata y;\ncards4;\na;;;;b\n;;;;\nrun;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    let ProgramItemCst::DataStep(first) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    assert!(
        first
            .body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Datalines(_)))
    );
}

#[test]
fn parses_proc_steps_and_global_statements() {
    let src = "options mprint;\nlibname x 'path';\nproc sort data=x out=y;\nby id;\nrun;\nproc sql;\nselect * from x;\nquit;\nproc print data=x;\nrun;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    assert!(matches!(result.cst.items[0], ProgramItemCst::GlobalStmt(_)));
    assert!(matches!(result.cst.items[1], ProgramItemCst::GlobalStmt(_)));
    assert!(
        result
            .cst
            .items
            .iter()
            .filter(|item| matches!(item, ProgramItemCst::ProcStep(_)))
            .count()
            == 3
    );
}

#[test]
fn parses_implicit_step_boundaries() {
    let src = "data a;\nx = 1;\ndata b;\ny = 2;\nrun;\nproc print data=b;\ndata c;\nz = 3;\nrun;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    assert_eq!(result.cst.items.len(), 4);
}

#[test]
fn parses_mode_a_macro_constructs() {
    let src = "%let lib = work;\n%put &=lib;\n%local a b;\n%global c;\n%macro outer(x, y=1);\n%if &x %then %put x;\n%call test(1, (2));\ndata &lib..out;\nset &prefix.col;\nv = ds_&i._v2;\nrun;\n%mend outer;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    assert!(
        result
            .cst
            .items
            .iter()
            .any(|item| matches!(item, ProgramItemCst::MacroDef(_)))
    );
    assert!(
        result
            .cst
            .items
            .iter()
            .any(|item| matches!(item, ProgramItemCst::MacroStmt(_)))
    );
}

#[test]
fn reports_block_and_macro_errors_with_expected_codes() {
    let src = "data x;\ndo;\nx = 1;\nrun;\n";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::SYN_UNCLOSED_BLOCK)
    );

    let src = "data x;\nend;\nelse x = 1;\nrun;\n";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::SYN_ORPHAN_END)
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::SYN_ORPHAN_ELSE)
    );

    let src = "%macro a;\n%put x;\n";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::MAC_UNCLOSED_MACRO)
    );

    let src = "%macro a;\n%put x;\n%mend b;\n";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::MAC_MEND_NAME_MISMATCH)
    );
}

#[test]
fn recovers_unknown_statement_and_preserves_following_statement() {
    let src = "data x;\n??? bad;\nx = 1;\nrun;\n";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::SYN_UNEXPECTED_TOKEN)
    );
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, StmtCst::Assign(_)))
    );
}

#[test]
fn suppresses_cascading_expression_errors_in_one_statement() {
    let src = "data x;\nx = (1 2;\ny = 3;\nrun;\n";
    let result = roundtrip(src);
    let syntax_errors = result
        .diagnostics
        .iter()
        .filter(|diagnostic| matches!(diagnostic.category, sast_source::DiagnosticCategory::Syntax))
        .count();
    assert_eq!(syntax_errors, 1, "{:?}", result.diagnostics);
}

#[test]
fn reports_unclosed_select_and_preserves_roundtrip() {
    let src = "data x;\nselect;\nwhen (1) output;\nrun;\n";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::SYN_UNCLOSED_BLOCK)
    );
}

#[test]
fn parses_unknown_nested_dataset_option_safely() {
    let src =
        "data x;\nset a(unknown=(a (b c)) where=(x in ('a b', 'c')) keep=x y drop=z);\nrun;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
}

#[test]
fn macro_call_can_end_without_semicolon() {
    let src = "%call test(1) %put after;\n";
    let result = roundtrip(src);
    assert!(result.cst.items.len() >= 2);
}

#[test]
fn exposes_format_literals_and_macro_directive_structure() {
    let src = "data x;\nformat a best12. b $char.;\nrun;\n";
    let result = roundtrip(src);
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    let format = step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            StmtCst::Format(node) => Some(node),
            _ => None,
        })
        .expect("format statement");
    assert_eq!(format.formats.len(), 2, "{:?}", format.formats);

    let src = "%macro m;\n%if &x %then %put x;\n%mend m;\n";
    let result = roundtrip(src);
    let ProgramItemCst::MacroDef(macro_def) = &result.cst.items[0] else {
        panic!("expected macro definition")
    };
    assert!(macro_def.body.iter().any(|item| matches!(
        item,
        ProgramItemCst::MacroStmt(sast_syntax::MacroStmtCst::Directive(_))
    )));
}

#[test]
fn exposes_variable_and_dataset_range_items_in_cst() {
    let src = "data x; set ds1 - ds3 lib.in:; keep a1 - a3 a -- b c -numeric- d e: _all_; run;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    let set = step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            StmtCst::Set(node) => Some(node),
            _ => None,
        })
        .expect("set");
    assert!(matches!(
        &set.datasets[0],
        sast_syntax::DatasetListItemCst::NumberedRange { end: Some(_), .. }
    ));
    assert!(matches!(
        &set.datasets[1],
        sast_syntax::DatasetListItemCst::Prefix { .. }
    ));
    let keep = step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            StmtCst::Keep(node) => Some(node),
            _ => None,
        })
        .expect("keep");
    assert_eq!(keep.var_items.len(), 5);
    assert!(matches!(
        &keep.var_items[0],
        sast_syntax::VarListItemCst::NumberedRange { end: Some(_), .. }
    ));
    assert!(matches!(
        &keep.var_items[1],
        sast_syntax::VarListItemCst::NameRange {
            type_filter: None,
            end: Some(_),
            ..
        }
    ));
    assert!(matches!(
        &keep.var_items[2],
        sast_syntax::VarListItemCst::NameRange {
            type_filter: Some(_),
            end: Some(_),
            ..
        }
    ));
    assert!(matches!(
        &keep.var_items[3],
        sast_syntax::VarListItemCst::Prefix { .. }
    ));
    assert!(matches!(
        &keep.var_items[4],
        sast_syntax::VarListItemCst::Special(_)
    ));
}

#[test]
fn parses_known_global_statements_and_macro_body_fragments() {
    let src = "options mprint;\nlibname x 'p';\ntitle1 'hello';\nfootnote2 'end';\nods html close;\n%macro frag; y = x + 1; %mend;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    assert!(
        result
            .cst
            .items
            .iter()
            .filter(|item| matches!(item, ProgramItemCst::GlobalStmt(_)))
            .count()
            == 5
    );
    assert!(
        result
            .cst
            .items
            .iter()
            .any(|item| matches!(item, ProgramItemCst::MacroDef(_)))
    );
}

#[test]
fn reports_unexpected_statements_outside_steps() {
    for src in ["x = 1;", "set a;", "foo bar;"] {
        let result = roundtrip(src);
        assert!(
            result.diagnostics.iter().any(|d| d.is_error()),
            "expected error for {src:?}"
        );
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.message == "unexpected statement outside DATA or PROC step")
        );
        assert!(matches!(result.cst.items[0], ProgramItemCst::Error(_)));
    }
}

#[test]
fn missing_global_statement_semicolon_does_not_swallow_data_step() {
    let src = "options mprint\ndata a; x = 1; run;";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.is_error() && d.message == "expected `;` after global statement")
    );
    assert!(matches!(result.cst.items[0], ProgramItemCst::GlobalStmt(_)));
    assert!(matches!(result.cst.items[1], ProgramItemCst::DataStep(_)));
}

#[test]
fn reports_strict_proc_and_run_semicolon_errors() {
    for src in [
        "proc ; run;",
        "proc 123; run;",
        "proc",
        "proc print data=a\nrun;",
        "proc sql; select * from a\nquit;",
        "data a; x = 1; run",
        "proc print data=a; run",
    ] {
        let result = roundtrip(src);
        assert!(
            result.diagnostics.iter().any(|d| d.is_error()),
            "expected error for {src:?}"
        );
    }

    let result = roundtrip("proc ; run;");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message == "expected procedure name after PROC")
    );
    let result = roundtrip("proc print data=a\nrun;");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message == "expected `;` after PROC header")
    );
    let result = roundtrip("proc sql; select * from a\nquit;");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message == "expected `;` after PROC statement")
    );
    let result = roundtrip("data a; x = 1; run");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message == "expected `;` after RUN")
    );
    let result = roundtrip("proc print data=a; run");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message == "expected `;` after RUN/QUIT")
    );
}

#[test]
fn parses_output_dataset_options_and_roundtrips() {
    for output_stmt in [
        "output;",
        "output out(keep=value);",
        "output out(keep=id rename=(id=key) label='Shared');",
        "output first(keep=x) second(drop=y);",
    ] {
        let src = format!("data x; {output_stmt} run;\n");
        let result = roundtrip(&src);
        assert_eq!(
            result.diagnostics,
            [],
            "unexpected diagnostics for {output_stmt}"
        );
        let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
            panic!("expected data step")
        };
        let output = step
            .body
            .iter()
            .find_map(|stmt| match stmt {
                StmtCst::Output(node) => Some(node),
                _ => None,
            })
            .expect("expected OUTPUT statement");
        assert!(output.keyword.text(&src).eq_ignore_ascii_case("output"));
        assert!(output.semi.is_some());
    }

    let src = "data x; output out(keep=id rename=(id=key) label='Shared'); run;\n";
    let result = roundtrip(src);
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    let StmtCst::Output(output) = &step.body[0] else {
        panic!("expected output")
    };
    assert_eq!(output.targets.len(), 1);
    let options = output.targets[0]
        .options
        .as_ref()
        .expect("expected dataset options");
    assert_eq!(options.options.len(), 3);
}

#[test]
fn parses_bare_array_dimensions_and_roundtrips() {
    for array_stmt in [
        "array names 3 $ first second third;",
        "array nums 3 a b c;",
        "array names 3 $ 12 first second third;",
        "array arr * a b c;",
        "array a[3] x1-x3;",
        "array a[*] $ 8 x1 x2;",
        "array a(*) x y;",
        "array a $ 12 x y;",
    ] {
        let src = format!("data x; {array_stmt} run;\n");
        let result = roundtrip(&src);
        assert_eq!(
            result.diagnostics,
            [],
            "unexpected diagnostics for {array_stmt}"
        );
        let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
            panic!("expected data step")
        };
        assert!(
            step.body
                .iter()
                .any(|stmt| matches!(stmt, StmtCst::Array(_))),
            "expected ARRAY statement for {array_stmt}"
        );
    }
}

#[test]
fn parses_file_infile_and_colon_comparison_statements() {
    for statement in [
        "file log;",
        "infile datalines dsd;",
        "infile 'path/to/file.csv' dlm=',';",
        "if name =: 'a' then output;",
    ] {
        let src = format!("data x; {statement} run;\n");
        let result = roundtrip(&src);
        assert_eq!(
            result.diagnostics,
            [],
            "unexpected diagnostics for {statement}"
        );
    }

    let src = "data x; file log; infile datalines dsd; file = 1; run;\n";
    let result = roundtrip(src);
    assert_eq!(result.diagnostics, []);
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected data step")
    };
    assert!(matches!(step.body[0], StmtCst::File(_)));
    assert!(matches!(step.body[1], StmtCst::Infile(_)));
    assert!(
        matches!(step.body[2], StmtCst::Assign(_)),
        "file = 1 must remain an assignment"
    );
}
