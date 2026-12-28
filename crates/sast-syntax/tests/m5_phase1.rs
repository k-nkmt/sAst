use sast_syntax::ast::{DoLoopConditionKind, Expr, ProgramItem, Stmt};
use sast_syntax::{ProgramItemCst, StmtCst, lower_program, parse_program};

fn parse(src: &str) -> sast_syntax::ParseResult<sast_syntax::ProgramCst> {
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src, "round-trip failed for {src:?}");
    parsed
}

fn program(src: &str) -> sast_syntax::ast::Program {
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, Vec::new(), "diagnostics for {src:?}");
    lower_program(&parsed.cst)
}

fn data_step_body(ast: &sast_syntax::ast::Program) -> &[Stmt] {
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected DATA step")
    };
    &step.body
}

#[test]
fn parses_and_lowers_remaining_data_step_statements() {
    let src = concat!(
        "data out;\n",
        "modify master trans(keep=x) key=idx / unique nobs=n end=eof curobs=c point=p ",
        "updatemode=nomissingcheck open=defer;\n",
        "abort abend 12;\n",
        "goto done;\n",
        "go to other;\n",
        "link calc;\n",
        "return;\n",
        "replace;\n",
        "remove;\n",
        "error 'x';\n",
        "list;\n",
        "lostcard;\n",
        "done: x = 1;\n",
        "run;\n"
    );
    let ast = program(src);
    let body = data_step_body(&ast);

    let Stmt::Modify {
        datasets, end_var, ..
    } = &body[0]
    else {
        panic!("expected MODIFY, got {:?}", body[0])
    };
    assert_eq!(datasets.len(), 2);
    assert_eq!(end_var.as_ref().map(|var| var.raw.as_str()), Some("eof"));

    assert!(matches!(&body[1], Stmt::Abort { raw_text, .. } if raw_text == "abort abend 12;"));
    assert!(
        matches!(&body[2], Stmt::Goto { target: Some(target), .. } if target.raw == "done"),
        "goto target mismatch: {:?}",
        body[2]
    );
    assert!(
        matches!(&body[3], Stmt::Goto { target: Some(target), .. } if target.raw == "other"),
        "go to target mismatch: {:?}",
        body[3]
    );
    assert!(
        matches!(&body[4], Stmt::Link { target: Some(target), .. } if target.raw == "calc"),
        "link target mismatch: {:?}",
        body[4]
    );
    assert!(matches!(body[5], Stmt::Return { .. }));
    assert!(matches!(&body[6], Stmt::Replace { raw_text, .. } if raw_text == "replace;"));
    assert!(matches!(&body[7], Stmt::Remove { raw_text, .. } if raw_text == "remove;"));
    assert!(matches!(&body[8], Stmt::ErrorStmt { raw_text, .. } if raw_text == "error 'x';"));
    assert!(matches!(&body[9], Stmt::List { raw_text, .. } if raw_text == "list;"));
    assert!(matches!(body[10], Stmt::Lostcard { .. }));

    let keyed = program("data x;\nmodify master key=idx / unique end=eof;\nrun;\n");
    let keyed_body = data_step_body(&keyed);
    assert!(
        matches!(&keyed_body[0], Stmt::Modify { datasets, .. } if datasets.len() == 1),
        "MODIFY options were treated as datasets: {:?}",
        keyed_body[0]
    );
}

#[test]
fn go_and_goto_assignments_are_not_confused_with_goto_statements() {
    let src = "data x;\ngo = 1;\ngoto = 2;\ngo to done;\ngoto other;\nrun;\n";
    let ast = program(src);
    let body = data_step_body(&ast);
    assert!(matches!(body[0], Stmt::Assign { .. }));
    assert!(matches!(body[1], Stmt::Assign { .. }));
    assert!(matches!(body[2], Stmt::Goto { .. }));
    assert!(matches!(body[3], Stmt::Goto { .. }));

    let dynamic = program("data x;\ngoto &label.;\nlink &label.;\nrun;\n");
    let dynamic_body = data_step_body(&dynamic);
    assert!(matches!(&dynamic_body[0], Stmt::Goto { target: None, .. }));
    assert!(matches!(&dynamic_body[1], Stmt::Link { target: None, .. }));
}

fn iterative_parts(
    stmt: &Stmt,
) -> (
    &Option<Expr>,
    &Option<Expr>,
    &Option<sast_syntax::ast::DoLoopCondition>,
) {
    let Stmt::DoIterative {
        stop,
        step,
        condition,
        ..
    } = stmt
    else {
        panic!("expected iterative DO, got {stmt:?}")
    };
    (stop, step, condition)
}

#[test]
fn parses_iterative_do_to_by_while_and_until_in_either_order() {
    let src = concat!(
        "data x;\n",
        "do lineinfile = 1 by 1 until(EOF);\nend;\n",
        "do i = 1 to max(lengthn(digest),lengthn(providedHash)) while(pos=0);\nend;\n",
        "do try = 1 to &try. while(leave=0);\nend;\n",
        "do i = 1 by 2 to 10;\nend;\n",
        "do i = 1 while(i < 5);\nend;\n",
        "run;\n"
    );
    let ast = program(src);
    let body = data_step_body(&ast);

    let (stop, step, condition) = iterative_parts(&body[0]);
    assert!(stop.is_none());
    assert!(step.is_some());
    assert_eq!(
        condition.as_ref().map(|c| c.kind),
        Some(DoLoopConditionKind::Until)
    );

    let (stop, step, condition) = iterative_parts(&body[1]);
    assert!(matches!(stop, Some(Expr::Call { .. })));
    assert!(step.is_none());
    assert_eq!(
        condition.as_ref().map(|c| c.kind),
        Some(DoLoopConditionKind::While)
    );

    let (stop, step, condition) = iterative_parts(&body[2]);
    assert!(stop.is_some());
    assert!(step.is_none());
    assert_eq!(
        condition.as_ref().map(|c| c.kind),
        Some(DoLoopConditionKind::While)
    );

    let (stop, step, condition) = iterative_parts(&body[3]);
    assert!(stop.is_some());
    assert!(step.is_some());
    assert!(condition.is_none());

    let (stop, step, condition) = iterative_parts(&body[4]);
    assert!(stop.is_none());
    assert!(step.is_none());
    assert_eq!(
        condition.as_ref().map(|c| c.kind),
        Some(DoLoopConditionKind::While)
    );
}

#[test]
fn parses_do_value_list_item_loop_parts_and_keeps_single_expression_error() {
    let src = "data x;\ndo x = 1 to 3 while(ok), 10 to 20 by 2;\nend;\nrun;\n";
    let ast = program(src);
    let body = data_step_body(&ast);
    let Stmt::DoValueList { items, .. } = &body[0] else {
        panic!("expected value-list DO, got {:?}", body[0])
    };
    assert_eq!(items.len(), 2);
    assert!(items[0].stop.is_some());
    assert_eq!(
        items[0].condition.as_ref().map(|condition| condition.kind),
        Some(DoLoopConditionKind::While)
    );
    assert!(items[1].stop.is_some());
    assert!(items[1].step.is_some());
    assert!(items[1].condition.is_none());
    assert_eq!(items[0].span.range.slice(src), "1 to 3 while(ok)");

    let bad = parse("data x;\ndo i = 1;\nend;\nrun;\n");
    assert!(
        bad.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message == "expected TO in iterative DO"),
        "missing iterative DO diagnostic: {:?}",
        bad.diagnostics
    );
}

#[test]
fn macroamp_compound_names_and_object_dot_calls_parse_cleanly() {
    let src = concat!(
        "data x;\n",
        "a = &st._FID;\n",
        "b = &st.FileRef;\n",
        "&stH..DefineKey(\"level\");\n",
        "if &stH..NUM_ITEMS = 0 then x=1;\n",
        "do while(&stI..next() = 0);\nend;\n",
        "c = &&var&i.;\n",
        "d = &lib..&ds;\n",
        "e = &a.&b;\n",
        "run;\n"
    );
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, Vec::new());
    let ast = lower_program(&parsed.cst);
    let body = data_step_body(&ast);

    let Stmt::Assign { value, .. } = &body[0] else {
        panic!("expected assignment")
    };
    assert!(matches!(value, Expr::Var(name) if name.raw == "&st._FID"));
    let Stmt::Assign { value, .. } = &body[1] else {
        panic!("expected assignment")
    };
    assert!(matches!(value, Expr::Var(name) if name.raw == "&st.FileRef"));

    let Stmt::If { condition, .. } = &body[3] else {
        panic!("expected IF, got {:?}", body[3])
    };
    assert!(matches!(
        condition,
        Expr::Binary { lhs, .. } if matches!(lhs.as_ref(), Expr::Var(name) if name.raw == "&stH..NUM_ITEMS")
    ));
    let Stmt::DoWhile { condition, .. } = &body[4] else {
        panic!("expected DO WHILE, got {:?}", body[4])
    };
    assert!(matches!(
        condition,
        Expr::Binary { lhs, .. } if matches!(lhs.as_ref(), Expr::Call { callee, .. } if callee.raw == "&stI..next")
    ));
    for (index, expected) in [(5, "&&var&i."), (6, "&lib..&ds"), (7, "&a.&b")] {
        let Stmt::Assign { value, .. } = &body[index] else {
            panic!("expected assignment at {index}")
        };
        assert!(
            matches!(value, Expr::Var(name) if name.raw == expected),
            "{value:?}"
        );
    }
}

#[test]
fn macroamp_name_requires_adjacency() {
    let src = "data x;\n&st. = 1;\nrun;\n";
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, Vec::new());
    let ast = lower_program(&parsed.cst);
    let body = data_step_body(&ast);
    assert!(
        matches!(&body[0], Stmt::Assign { target: sast_syntax::ast::AssignTarget::Var(name), .. } if name.raw == "&st."),
        "unexpected target: {:?}",
        body[0]
    );
}

#[test]
fn macroamp_compound_names_work_in_select_when_and_assignment_target() {
    let src = concat!(
        "data x;\n",
        "select;\n",
        "when (&st.Device in (\"ZIP\")) &st._HASHING = HASHING_FILE(\"x\");\n",
        "otherwise;\n",
        "end;\n",
        "run;\n"
    );
    let ast = program(src);
    let body = data_step_body(&ast);
    let Stmt::Select { when_clauses, .. } = &body[0] else {
        panic!("expected SELECT, got {:?}", body[0])
    };
    assert_eq!(when_clauses.len(), 1);
    assert!(matches!(
        when_clauses[0].stmt.as_deref(),
        Some(Stmt::Assign {
            target: sast_syntax::ast::AssignTarget::Var(name),
            ..
        }) if name.raw == "&st._HASHING"
    ));
}

#[test]
fn object_dot_statement_is_generic_cst_not_error_cst() {
    let src = "data x;\n&stH..DefineKey(\"level\");\nrun;\n";
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, Vec::new());
    let ProgramItemCst::DataStep(step) = &parsed.cst.items[0] else {
        panic!("expected DATA step")
    };
    assert!(
        matches!(&step.body[0], StmtCst::Generic(_)),
        "expected generic object-dot statement, got {:?}",
        step.body[0]
    );
}

#[test]
fn parse_program_with_lexed_reuses_tokens_without_changing_parse() {
    let src = "data x; set y; value = 1; run;\n";
    let lexed = sast_syntax::lex(sast_source::FileId(0), src, sast_syntax::LexerMode::Program);
    let reused = sast_syntax::parse_program_with_lexed(
        sast_source::FileId(0),
        src,
        &lexed,
        sast_syntax::ParseOptions::default(),
    );
    let regular = parse(src);
    assert_eq!(reused.diagnostics.len(), regular.diagnostics.len());
    assert_eq!(reused.cst.text(), src);
    assert_eq!(reused.cst.text(), regular.cst.text());
}
