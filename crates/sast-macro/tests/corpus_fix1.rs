use sast_macro::{ExpandOptions, MacroTable, expand};
use sast_source::FileId;

fn expand_src(source: &str) -> sast_macro::ExpandResult {
    expand(
        FileId(0),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
    )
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

#[test]
fn macro_parameter_lists_ignore_block_comment_punctuation_at_boundaries() {
    let result = expand_src(
        "%macro derive_basetype_records(\n\
             \x20   dataset=,\n\
             \x20   basetypes=,   /* pipe-delimited list: RUN-IN|DOUBLE-BLIND, e.g. a=1 */\n\
             \x20   conditions=,  /* pipe-delimited list of conditions */\n\
             \x20   outdata=\n\
             );\n\
             [&dataset][&basetypes][&conditions][&outdata]\n\
             %mend;",
    );
    assert!(
        result.diagnostics.is_empty(),
        "commented parameter header emitted diagnostics: {:?}",
        result.diagnostics
    );
    let definition = result
        .macro_table
        .get_macro("derive_basetype_records")
        .expect("macro definition");
    let names: Vec<_> = definition
        .params
        .iter()
        .map(|param| param.name.as_str())
        .collect();
    assert_eq!(names, ["dataset", "basetypes", "conditions", "outdata"]);
    assert!(definition.params.iter().all(|param| param.is_keyword));

    let result = expand_src(
        "%macro commented(\n\
             \x20   first /* commas, equals=(x), parens */,\n\
             \x20   /* comment-only slot, with = and (paren) */,\n\
             \x20   second /* before eq,=(x) */ = /* leading default,=(x) */ abc /* trailing default,=(x) */,\n\
             \x20   third=\n\
             );\n\
             %mend;",
    );
    assert!(
        !result.has_errors(),
        "boundary comments in parameters emitted diagnostics: {:?}",
        result.diagnostics
    );
    let definition = result
        .macro_table
        .get_macro("commented")
        .expect("macro definition");
    let names: Vec<_> = definition
        .params
        .iter()
        .map(|param| param.name.as_str())
        .collect();
    assert_eq!(names, ["first", "second", "third"]);
    assert_eq!(definition.params[1].default_value.as_deref(), Some("abc"));
}

#[test]
fn macro_call_arguments_ignore_block_comments_between_arguments_and_around_keywords() {
    let result = expand_src(
        "%macro derive(dataset=, basetypes=, conditions=, outdata=);\n\
             [&dataset][&basetypes][&conditions][&outdata]\n\
             %mend;\n\
             %derive(\n\
             \x20   dataset=in,\n\
             \x20   /* comment with comma, equals=(x), and parens */\n\
             \x20   basetypes /* before eq,=(x) */ = /* leading value,=(x) */ RUN-IN|DOUBLE-BLIND /* trailing value,=(x) */,\n\
             \x20   conditions=,\n\
             \x20   outdata=out\n\
             );",
    );
    assert!(
        !result.has_errors(),
        "commented macro call emitted diagnostics: {:?}",
        result.diagnostics
    );
    assert!(
        result
            .expanded_text
            .contains("[in][RUN-IN|DOUBLE-BLIND][][out]"),
        "unexpected expansion: {:?}",
        result.expanded_text
    );
}

#[test]
fn empty_operands_in_superq_comparison_chains_evaluate_as_empty_strings() {
    let result = expand_src(
        "%let aval_var=AVAL;%let base_var=;%let chg_var=CHG;\n\
         %if %superq(aval_var)= or %superq(base_var)= or %superq(chg_var)= %then yes;%else no;",
    );
    assert_eq!(result.expanded_text.trim(), "yes;");
    assert!(!result.has_errors());

    let result = expand_src(
        "%let aval_var=AVAL;%let base_var=BASE;%let chg_var=CHG;\n\
         %if %superq(aval_var)= or %superq(base_var)= or %superq(chg_var)= %then yes;%else no;",
    );
    assert_eq!(result.expanded_text.trim(), "no;");
    assert!(!result.has_errors());
}

#[test]
fn empty_numeric_comparison_operands_use_sas_string_comparison() {
    assert_eq!(
        expanded("%let digits=;%if &digits ge 1 %then yes;%else no;").trim(),
        "no;"
    );
    assert_eq!(
        expanded("%let digits=2;%if &digits ge 1 %then yes;%else no;").trim(),
        "yes;"
    );
    assert_eq!(expanded("%if = %then yes;%else no;").trim(), "yes;");
}

#[test]
fn empty_ne_comparison_and_parenthesized_empty_comparison_are_supported() {
    assert_eq!(
        expanded("%let x=abc;%if &x ne %then yes;%else no;").trim(),
        "yes;"
    );
    assert_eq!(
        expanded("%let x=;%if &x ne %then yes;%else no;").trim(),
        "no;"
    );
    assert_eq!(expanded("%if (=) %then yes;%else no;").trim(), "yes;");
}

#[test]
fn malformed_expressions_remain_errors() {
    for source in ["%eval(1 +)", "%eval(1 and or 2)"] {
        let result = expand_src(source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SAS-MAC-010" && diagnostic.is_error()),
            "expected SAS-MAC-010 for {source}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn eval_comparison_semantics_treat_empty_text_as_a_sas_string() {
    for (expression, expected) in [("=", "1"), ("< 1", "1"), (">= 1", "0"), ("AVAL =", "0")] {
        let result = expand_src(&format!("%eval({expression})"));
        assert!(
            !result.has_errors(),
            "unexpected diagnostics for %eval({expression}): {:?}",
            result.diagnostics
        );
        assert_eq!(result.expanded_text, expected);
    }
}

#[test]
fn superq_masks_complete_multiword_text_and_operator_text_in_comparisons() {
    let result =
        expand_src("%let by_vars=USUBJID PARAMCD;%if %superq(by_vars)= %then yes;%else no;");
    assert_eq!(result.expanded_text.trim(), "no;");
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );

    let result = expand_src(
        "%let cond=A > 0 and B < 1;%let empty=;%if %superq(cond)= or %superq(empty)= %then yes;%else no;",
    );
    assert_eq!(result.expanded_text.trim(), "yes;");
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
}

#[test]
fn unquoted_multiword_text_operands_compare_as_single_text_values() {
    let result = expand_src(
        "%let by_vars=USUBJID PARAMCD;%if &by_vars = USUBJID PARAMCD %then yes;%else no;",
    );
    assert_eq!(result.expanded_text.trim(), "yes;");
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );

    let result = expand_src("%eval(1 2)");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-010" && diagnostic.is_error()),
        "malformed adjacent numbers must remain an error: {:?}",
        result.diagnostics
    );
}

#[test]
fn string_builtins_unmask_superq_values() {
    assert_eq!(
        expanded("%let by_vars=USUBJID PARAMCD;%length(%superq(by_vars))"),
        "15"
    );
    assert_eq!(
        expanded("%let by_vars=USUBJID PARAMCD;%scan(%superq(by_vars), 2)"),
        "PARAMCD"
    );
    assert_eq!(
        expanded("%let mixed=Abc Def;%upcase(%superq(mixed))"),
        "ABC DEF"
    );
}
