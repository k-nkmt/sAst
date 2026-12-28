use sast_syntax::{lower_expression, lower_program, parse_expression, parse_program};

fn assert_program_error(src: &str) {
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src, "round-trip failed for {src:?}");
    assert!(parsed.has_errors(), "expected program error for {src:?}");
    assert!(
        parsed.errors().count() >= 1,
        "expected at least one error diagnostic for {src:?}"
    );
    let _ = lower_program(&parsed.cst);
    assert!(
        parsed.into_ok_or_errors().is_err(),
        "expected into_ok_or_errors error for {src:?}"
    );
}

fn assert_expression_error(src: &str) {
    let parsed = parse_expression(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src, "round-trip failed for {src:?}");
    assert!(parsed.has_errors(), "expected expression error for {src:?}");
    assert!(
        parsed.errors().count() >= 1,
        "expected at least one error diagnostic for {src:?}"
    );
    let _ = lower_expression(&parsed.cst);
    assert!(
        parsed.into_ok_or_errors().is_err(),
        "expected into_ok_or_errors error for {src:?}"
    );
}

#[test]
fn lexical_errors_are_execution_gate_errors() {
    for src in [
        "'unclosed",
        "\"unclosed",
        "/* unclosed",
        "* unclosed",
        "%* unclosed",
        "`",
    ] {
        assert_program_error(src);
    }
}

#[test]
fn expression_errors_are_execution_gate_errors() {
    for src in [
        "",
        "a b",
        "a +",
        "((a + b)",
        "case when x then 1",
        "x in (",
        "x in (then)",
        "x is foo",
        "a = : 'b'",
        "a +: 1",
    ] {
        assert_expression_error(src);
    }
}

#[test]
fn control_flow_errors_are_execution_gate_errors() {
    for src in [
        "data x; do; y = 1; run;",
        "data x; select; when (1) output; run;",
        "data x; end; run;",
        "data x; else y = 1; run;",
        "data x; if x y = 1; run;",
    ] {
        assert_program_error(src);
    }
}

#[test]
fn data_step_statement_errors_are_execution_gate_errors() {
    for statement in [
        "delete foo;",
        "stop bar;",
        "leave 1;",
        "continue x;",
        "keep;",
        "keep 123;",
        "keep a1 - ;",
        "keep a -- ;",
        "keep a -foo- b;",
        "drop;",
        "rename a;",
        "rename a = ;",
        "by;",
        "by descending;",
        "output 123;",
        "output out(where=(x +));",
        "label x = 123;",
        "array;",
        "array 123;",
        "array a(3 x1;",
        "set a end=;",
        "retain a = 1;",
        "format a = b;",
        "file;",
        "infile;",
        "file log",
    ] {
        let src = format!("data x; {statement} run;");
        assert_program_error(&src);
    }
    for src in [
        "data x; set a b\nrun;",
        "data x; where x > 0\nrun;",
        "data a; x = 1; run",
    ] {
        assert_program_error(src);
    }
}

#[test]
fn dataset_option_errors_are_execution_gate_errors() {
    for src in [
        "data out(keep); run;",
        "data out(keep=); run;",
        "data out(in=); run;",
        "data out(rename=(a=)); run;",
        "data out(where=(x > 0); run;",
        "data out(firstobs=abc); run;",
        "data out(label=123); run;",
    ] {
        assert_program_error(src);
    }
}

#[test]
fn top_level_and_proc_errors_are_execution_gate_errors() {
    for src in [
        "x = 1;",
        "set a;",
        "foo bar;",
        "options mprint\ndata a; run;",
        "proc ; run;",
        "proc print data=a\nrun;",
        "proc sql; select * from a\nquit;",
        "proc print data=a; run",
    ] {
        assert_program_error(src);
    }
}

#[test]
fn macro_errors_are_execution_gate_errors() {
    for src in ["%macro m; data a; run;", "%macro m; %mend other;"] {
        assert_program_error(src);
    }
}

#[test]
fn valid_program_and_expression_pass_execution_gate() {
    let src = "options mprint;\ntitle1 'hello';\n%macro frag; y = x + 1; %mend;\ndata out(keep=a1-a3);\nset ds1 - ds3 lib.in:;\nkeep a1 - a3 a -- b c: _all_;\nrun;\nproc print data=out;\nrun;\n";
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src);
    assert!(!parsed.has_errors());
    assert_eq!(parsed.errors().count(), 0);
    let _ = lower_program(&parsed.cst);
    assert!(parsed.into_ok_or_errors().is_ok());

    let expr = "case when x = 1 then put(y, best12.) else trim(z) end";
    let parsed = parse_expression(sast_source::FileId(0), expr);
    assert_eq!(parsed.cst.text(), expr);
    assert!(!parsed.has_errors());
    assert_eq!(parsed.errors().count(), 0);
    let _ = lower_expression(&parsed.cst);
    assert!(parsed.into_ok_or_errors().is_ok());
}
