use sast_lint::*;
use sast_source::FileId;
use sast_syntax::{lower_program, parse_program};

fn all_config() -> LintConfig {
    let mut config = LintConfig::default();
    config.select.push("ALL".into());
    config
}
fn run(src: &str, config: &LintConfig) -> LintResult {
    let parsed = parse_program(FileId(0), src);
    let ast = lower_program(&parsed.cst);
    lint(
        LintInput {
            file_id: FileId(0),
            source: src,
            cst: &parsed.cst,
            ast: &ast,
            parse_diagnostics: &parsed.diagnostics,
            analysis: &[],
            workspace: None,
            lexed: None,
        },
        config,
        &RuleRegistry::with_builtin(),
    )
}
fn has(result: &LintResult, code: &str) -> bool {
    result.diagnostics.iter().any(|d| d.code == code)
}
fn fires(code: &str, src: &str) {
    let result = run(src, &all_config());
    assert!(
        has(&result, code),
        "{code} did not fire for {src:?}: {:?}",
        result
            .diagnostics
            .iter()
            .map(|d| &d.code)
            .collect::<Vec<_>>()
    );
}
fn clean(code: &str, src: &str) {
    let result = run(src, &all_config());
    assert!(!has(&result, code), "{code} unexpectedly fired for {src:?}");
}

#[test]
fn dat001_division_by_zero() {
    fires("DAT001", "data x; y = 1 / 0; run;");
    fires("DAT001", "data x; y = 1 / -0.0; run;");
    clean("DAT001", "data x; y = 1 / 0.5; run;");
    clean("DAT001", "/* 1/0 */ data x; y='1/0'; run;");
    clean("DAT001", "data x; datalines; 1/0 ;;;;");
}

#[test]
fn dat002_empty_branch() {
    fires("DAT002", "data x; if a then; run;");
    fires("DAT002", "data x; if a then b=1; else; run;");
    clean("DAT002", "data x; if a then b=1; else b=2; run;");
}

#[test]
fn dat003_multiple_where_requires_same_or_also() {
    fires("DAT003", "data x; set a; where age=10; where sex='F'; run;");
    clean(
        "DAT003",
        "data x; set a; where age=10; where also sex='F'; run;",
    );
    clean(
        "DAT003",
        "data x; set a; where age=10; where same sex='F'; run;",
    );
}

#[test]
fn dat101_adjacent_string_and_ident() {
    let result = run("data x; y='abc'z; run;", &all_config());
    assert!(has(&result, "DAT101"));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "DAT101" && !d.fixes.is_empty())
    );
    clean("DAT101", "data x; y='01jan2020'd; run;");
    clean("DAT101", "/* 'abc'z */ data x; run;");
}

#[test]
fn dat102_data_step_without_output() {
    fires("DAT102", "data; x=1; run;");
    clean("DAT102", "data x; x=1; run;");
}

#[test]
fn dat103_missing_step_terminator() {
    let result = run("data x; x=1;", &all_config());
    assert!(has(&result, "DAT103"));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "DAT103" && !d.fixes.is_empty())
    );
    fires("DAT103", "proc print data=x;");
    clean("DAT103", "data x; x=1; run;");
    clean("DAT103", "proc print data=x; run;");
}

#[test]
fn dat104_global_statement_inside_step() {
    fires("DAT104", "data x; title 'inside'; run;");
    fires("DAT104", "proc print data=x; footnote 'inside'; run;");
    clean("DAT104", "title 'outside'; data x; run;");
}

#[test]
fn dat105_missing_equality() {
    fires("DAT105", "data x; if age = . then y=1; run;");
    fires("DAT105", "data x; if age ne . then y=1; run;");
    clean("DAT105", "data x; if missing(age) then y=1; run;");
    clean("DAT105", "/* age = . */ data x; run;");
}

#[test]
fn dat106_missing_range_comparison() {
    fires("DAT106", "data x; if x < 10 then y=1; run;");
    clean("DAT106", "data x; if . < x < 10 then y=1; run;");
    clean(
        "DAT106",
        "data x; if not missing(x) and x < 10 then y=1; run;",
    );
    clean("DAT106", "data x; if x > . and x < 10 then y=1; run;");
    clean(
        "DAT106",
        "data x; if nmiss(x) = 0 and x < 10 then y=1; run;",
    );
    clean(
        "DAT106",
        "data x; if x is not missing and x < 10 then y=1; run;",
    );
    clean("DAT106", "data x; if _n_ < 10 then y=1; run;");
    clean("DAT106", "/* x < 10 */ data x; run;");
}

#[test]
fn dat107_select_without_otherwise() {
    fires("DAT107", "data x; select(a); when(1) y=1; end; run;");
    clean(
        "DAT107",
        "data x; select(a); when(1) y=1; otherwise y=2; end; run;",
    );
}

#[test]
fn dat108_implicit_last_dataset() {
    fires("DAT108", "data x; set _last_; run;");
    fires("DAT108", "proc sort; run;");
    clean("DAT108", "proc sort data=x; run;");
    clean("DAT108", "data x; set y; run;");
}

#[test]
fn dat109_duplicate_branch_condition() {
    fires(
        "DAT109",
        "data x; if a=1 then y=1; else if a=1 then y=2; run;",
    );
    clean(
        "DAT109",
        "data x; if a=1 then y=1; else if a=2 then y=2; run;",
    );
}

#[test]
fn dat110_statement_after_stop_delete() {
    fires("DAT110", "data x; stop; x=1; run;");
    fires("DAT110", "data x; delete; x=1; run;");
    clean("DAT110", "data x; stop; run;");
    fires("DAT110", "data x; abort return; x=1; run;");
    clean("DAT110", "data x; stop; done: x=1; run;");
}

#[test]
fn dat111_conditional_lag() {
    fires("DAT111", "data x; set a; if a then y=lag(x); run;");
    clean("DAT111", "data x; set a; y=lag(x); run;");
    clean("DAT111", "data x; set a; y=mean(x); run;");
}

#[test]
fn dat112_invalid_literal_function_arguments() {
    fires("DAT112", "data x; y=sqrt(-1); run;");
    fires("DAT112", "data x; y=scan(x,0); run;");
    fires("DAT112", "data x; y=mod(x,0); run;");
    clean("DAT112", "data x; y=sqrt(4); z=scan(x,1); run;");
    clean("DAT112", "/* sqrt(-1) */ data x; run;");
}

#[test]
fn dat113_length_after_assignment() {
    fires("DAT113", "data x; y=1; length y 8; run;");
    clean("DAT113", "data x; length y 8; y=1; run;");
}

#[test]
fn dat114_literal_type_mismatch() {
    fires("DAT114", "data x; length y $ 8; y=1; run;");
    fires("DAT114", "data x; length y 8; y='abc'; run;");
    clean("DAT114", "data x; length y $ 8; y='abc'; run;");
    clean("DAT114", "data x; length y $ 8; y=''; run;");
}

#[test]
fn dat115_merge_without_by() {
    fires("DAT115", "data x; merge a b; run;");
    clean("DAT115", "data x; merge a b; by id; run;");
}

#[test]
fn dat116_conditional_input_without_unconditional_template() {
    fires("DAT116", "data x; if a then set src; run;");
    clean("DAT116", "data x; if 0 then set template; set actual; run;");
    clean("DAT116", "data x; set actual; run;");
}

#[test]
fn dat301_unreferenced_label() {
    fires("DAT301", "data x; done: x=1; run;");
    clean("DAT301", "data x; done: x=1; goto done; run;");
    clean("DAT301", "data x; done: x=1; go to done; run;");
    clean("DAT301", "data x; done: x=1; link done; run;");
}

#[test]
fn dat302_duplicate_variable_list_item() {
    fires("DAT302", "data x; set a; by id id; run;");
    fires("DAT302", "data x; keep x x; run;");
    clean("DAT302", "data x; set a; by id; run;");
}

#[test]
fn dat303_rename_before_keep_or_drop() {
    fires("DAT303", "data x; rename a=b; keep a; run;");
    clean("DAT303", "data x; keep a; rename a=b; run;");
    fires("DAT303", "data x(rename=(a=b) keep=(a)); run;");
    clean("DAT303", "data x(keep=(a) rename=(a=b)); run;");
}

#[test]
fn dat304_declaration_order() {
    fires("DAT304", "data x; y=1; length y 8; run;");
    fires("DAT304", "data x; keep y; y=1; run;");
    clean("DAT304", "data x; length y 8; y=1; keep y; run;");
}

#[test]
fn dat305_single_dataset_options() {
    fires("DAT305", "data x(keep=a); y=1; run;");
    fires("DAT305", "data x; set y(keep=a); run;");
    clean("DAT305", "data x; merge a(keep=x) b(keep=x); by id; run;");
    clean("DAT305", "data x; set y(obs=1); run;");
}

#[test]
fn dat306_one_level_dataset_name() {
    fires("DAT306", "data x; y=1; run;");
    clean("DAT306", "data work.x; y=1; run;");
    clean("DAT306", "data _null_; y=1; run;");
    let mut config = LintConfig::default();
    config
        .rule_options
        .entry("DAT306".into())
        .or_default()
        .insert(
            "ignore".into(),
            RuleOptionValue::StringList(vec!["x".into()]),
        );
    let result = run("data x; y=1; run;", &config);
    assert!(!has(&result, "DAT306"));
}

#[test]
fn dat307_input_overwritten_by_output() {
    fires("DAT307", "data x; set x; run;");
    fires("DAT307", "data work.x; set x; run;");
    clean("DAT307", "data x; set y; run;");
}

#[test]
fn dat308_assignment_of_comparison() {
    fires("DAT308", "data x; flag = (a > 0); run;");
    clean("DAT308", "data x; if a > 0 then flag=1; run;");
}
