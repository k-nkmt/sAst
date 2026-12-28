use sast_macro::{ExpandLimits, ExpandOptions, MacroTable, expand};
use sast_source::{FileId, LabelStyle, TextRange};

fn expand_src(source: &str) -> sast_macro::ExpandResult {
    expand(
        FileId(0),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
    )
}

fn expand_with_options(source: &str, options: &ExpandOptions) -> sast_macro::ExpandResult {
    expand(FileId(0), source, &MacroTable::new(), options)
}

fn expanded(source: &str) -> String {
    let result = expand_src(source);
    assert!(
        !result.has_errors(),
        "unexpected diagnostics for {source}: {:?}",
        result.diagnostics
    );
    result.expanded_text
}

fn has_code(result: &sast_macro::ExpandResult, code: &str) -> bool {
    result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == code && diagnostic.is_error())
}

fn assert_error_code(source: &str, code: &str) {
    let result = expand_src(source);
    assert!(
        has_code(&result, code),
        "expected {code} for {source}: {:?}",
        result.diagnostics
    );
}

#[test]
fn if_then_else_selects_only_the_taken_open_code_statement() {
    let result = expand_src("%let c=1;%if &c %then x=1;%else x=2;");
    assert_eq!(result.expanded_text.trim(), "x=1;");
    assert!(!result.has_errors());

    let result = expand_src("%let c=0;%if &c %then x=1;%else x=2;");
    assert_eq!(result.expanded_text.trim(), "x=2;");
    assert!(!result.has_errors());

    assert_eq!(
        expanded("%if 0 %then x=1;").trim(),
        "",
        "missing else should be a null action"
    );
    assert_eq!(expanded("%if 1 %then ;%else x=2;").trim(), "");
}

#[test]
fn untaken_branch_has_no_side_effects_or_variable_warnings() {
    let result = expand_src(
        "%let x=original;%if 0 %then %do;%let x=corrupted;%put SHOULD_NOT_RUN;&undefined;%end;%else ;after=&x;",
    );
    assert_eq!(result.expanded_text.trim(), "after=original;");
    assert_eq!(result.macro_table.get_value("x"), Some("original"));
    assert!(result.put_outputs.is_empty());
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-002"),
        "untaken branch emitted an undefined-variable diagnostic: {:?}",
        result.diagnostics
    );
    assert!(!result.has_errors());
}

#[test]
fn macro_statements_do_blocks_and_else_if_chains_are_actions() {
    let result = expand_src("%if 1 %then %let x=ok;%else %let x=bad;after=&x;");
    assert_eq!(result.expanded_text.trim(), "after=ok;");
    assert!(!result.has_errors());

    let result = expand_src("%if 1 %then %do;x=1;y=2;%end;%else z=0;");
    assert_eq!(result.expanded_text.trim(), "x=1;y=2;");
    assert!(!result.has_errors());

    let result = expand_src("%if 0 %then x=0;%else %if 1 %then y=1;%else z=1;");
    assert_eq!(result.expanded_text.trim(), "y=1;");
    assert!(!result.has_errors());
}

#[test]
fn asymmetric_fragments_generate_sas_syntax() {
    let result = expand_src("%let flag=1;%if &flag %then data out1;%else data out2;");
    assert_eq!(result.expanded_text.trim(), "data out1;");
    assert!(!result.has_errors());

    let result = expand_src("data out; x=1; %if &flag %then else x=2; run;");
    assert!(
        result.expanded_text.contains("x=1;"),
        "false asymmetric fragment should be suppressed: {:?}",
        result
    );
    assert!(!result.expanded_text.contains("else x=2"));
}

#[test]
fn control_macros_work_inside_macro_bodies_and_with_nested_macro_calls() {
    let result = expand_src("%macro m(c);%if &c %then %put YES;%else %put NO;%mend;%m(1)%m(0)");
    assert_eq!(
        result
            .put_outputs
            .iter()
            .map(|output| output.text.as_str())
            .collect::<Vec<_>>(),
        vec!["YES", "NO"]
    );
    assert!(!result.has_errors());

    let result = expand_src(
        "%macro inner(x);data d&x;run;%mend;%macro outer;%do i=1 %to 3;%inner(&i)%end;%mend;%outer",
    );
    assert_eq!(result.expanded_text, "data d1;run;data d2;run;data d3;run;");
    assert!(!result.has_errors());
}

#[test]
fn simple_and_iterative_do_blocks_expand_the_body_with_loop_variable_updates() {
    assert_eq!(expanded("%do;x=1;%end;"), "x=1;");
    assert_eq!(
        expanded("%do i=1 %to 3;x&i=&i;%end;after=&i;"),
        "x1=1;x2=2;x3=3;after=4;"
    );
    assert_eq!(
        expanded("%do i=5 %to 1 %by -2;x&i;&i;%end;after=&i;"),
        "x5;5;x3;3;x1;1;after=-1;"
    );
    assert_eq!(expanded("%do i=5 %to 1;x&i;%end;after=&i;"), "after=5;");
    assert_eq!(
        expanded(
            "%let start=2;%let n=2;%let step=2;%do i=&start %to %eval(&n + 2) %by &step;x&i;%end;"
        ),
        "x2;x4;"
    );
}

#[test]
fn iterative_do_reports_zero_step_and_expression_errors() {
    assert_error_code("%do i=1 %to 3 %by 0;x;%end;", "SAS-MAC-010");
    assert_error_code("%do i=a+ %to 3;x;%end;", "SAS-MAC-010");
    assert_error_code("%do i=1 %to nope;x;%end;", "SAS-MAC-010");
    assert_error_code("%do i=1 %to 3 %by;x;%end;", "SAS-MAC-010");
}

#[test]
fn while_and_until_loops_reevaluate_conditions_in_the_right_order() {
    assert_eq!(
        expanded("%let i=1;%do %while(&i <= 3);x&i=&i;%let i=%eval(&i+1);%end;"),
        "x1=1;x2=2;x3=3;"
    );
    assert_eq!(expanded("%let i=0;%do %while(&i);x=1;%end;"), "");

    assert_eq!(
        expanded("%let i=3;%do %until(&i >= 3);x=1;%end;"),
        "x=1;",
        "%until must execute once even when initially true"
    );
    assert_eq!(
        expanded("%let i=1;%do %until(&i >= 3);x&i=&i;%let i=%eval(&i+1);%end;"),
        "x1=1;x2=2;"
    );
}

#[test]
fn nested_do_blocks_and_nested_ifs_expand_in_open_code_and_macros() {
    assert_eq!(
        expanded("%do i=1 %to 2;%do j=1 %to 2;x&i&j=1;%end;%end;"),
        "x11=1;x12=1;x21=1;x22=1;"
    );
    assert_eq!(
        expanded("%do i=1 %to 2;%if &i = 2 %then x=two;%else x=&i;%end;")
            .split_whitespace()
            .collect::<String>(),
        "x=1;x=two;"
    );

    let result =
        expand_src("%macro outer;%do i=1 %to 2;%if &i = 2 %then y=2;%else y=1;%end;%mend;%outer");
    assert_eq!(
        result.expanded_text.split_whitespace().collect::<String>(),
        "y=1;y=2;"
    );
    assert!(!result.has_errors());
}

#[test]
fn infinite_loops_hit_the_step_limit() {
    let options = ExpandOptions {
        limits: ExpandLimits {
            max_steps: 12,
            ..ExpandLimits::default()
        },
        ..ExpandOptions::default()
    };
    let result = expand_with_options("%do %while(1);x=1;%end;", &options);
    assert!(has_code(&result, "SAS-MAC-005"));
    assert!(result.has_errors());
}

#[test]
fn condition_scanning_respects_quotes_comments_and_nested_parentheses() {
    let result = expand_src("%if '%then' = '%then' %then x=1;%else x=2;");
    assert_eq!(result.expanded_text.trim(), "x=1;");
    assert!(!result.has_errors());

    let result = expand_src("%if %eval((1 + 1) = 2) /* %then ignored */ %then x=1;");
    assert_eq!(result.expanded_text.trim(), "x=1;");
    assert!(!result.has_errors());

    let result = expand_src("%if 1 %* %then in comment; %then x=1;");
    assert_eq!(result.expanded_text.trim(), "x=1;");
    assert!(!result.has_errors());
}

#[test]
fn macro_definitions_as_if_actions_only_execute_when_taken() {
    let result = expand_src("%if 1 %then %macro m;x=1;%mend;%else %macro m;x=2;%mend;%m");
    assert_eq!(result.expanded_text.trim(), "x=1;");
    assert!(!result.has_errors());

    let result = expand_src("%if 0 %then %macro hidden;x=1;%mend;%hidden");
    assert!(result.macro_table.get_macro("hidden").is_none());
    assert_eq!(result.expanded_text.trim(), "%hidden");
    assert!(result.diagnostics.is_empty());
}

#[test]
fn structural_errors_are_sas_mac_011_and_unclosed_do_is_multi_span() {
    let result = expand_src("%do;x=1;");
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-011")
        .expect("expected SAS-MAC-011");
    assert!(diagnostic.labels.len() >= 2);
    assert_eq!(diagnostic.labels[0].style, LabelStyle::Primary);
    assert_eq!(diagnostic.labels[1].style, LabelStyle::Secondary);
    assert_eq!(diagnostic.labels[1].span.range.start, 0);

    for source in [
        "%end;",
        "%else x=1;",
        "%then x=1;",
        "%to",
        "%by",
        "%while",
        "%until",
        "%if 1 x=1;",
        "%do i = 1;x;%end;",
        "%do %while;x;%end;",
    ] {
        assert_error_code(source, "SAS-MAC-011");
    }
}

#[test]
fn missing_do_header_semicolon_reports_header_error_before_unclosed_block() {
    let result = expand_src("%do i = 1 %to 3");
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-011")
        .expect("expected SAS-MAC-011");
    assert_eq!(diagnostic.message, "expected `;` after `%do` header");
}

#[test]
fn invalid_conditions_are_sas_mac_010_and_do_not_execute_branches() {
    let result = expand_src("%if abc %then %let x=bad;%else %let x=also_bad;");
    assert!(has_code(&result, "SAS-MAC-010"));
    assert_eq!(result.macro_table.get_value("x"), None);
}

#[test]
fn emitted_control_body_text_maps_to_original_offsets() {
    let source = "%if 1 %then abc;%else xyz;";
    let result = expand_src(source);
    assert_eq!(result.expanded_text.trim(), "abc;");
    let output_abc = result.expanded_text.find("abc").unwrap() as u32;
    let mapped = result
        .source_map
        .map_range(TextRange::new(output_abc, output_abc + 3))
        .expect("if body text should map");
    let original_abc = source.find("abc").unwrap() as u32;
    assert_eq!(
        mapped.span.range,
        TextRange::new(original_abc, original_abc + 3)
    );

    let source = "%do i=1 %to 1;abc;%end;";
    let result = expand_src(source);
    assert_eq!(result.expanded_text, "abc;");
    let mapped = result
        .source_map
        .map_range(TextRange::new(0, 3))
        .expect("do body text should map");
    let original_abc = source.find("abc").unwrap() as u32;
    assert_eq!(
        mapped.span.range,
        TextRange::new(original_abc, original_abc + 3)
    );
}
