use sast_macro::{ExpandOptions, MacroTable, expand};
use sast_source::{ExpansionKind, FileId};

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

fn assert_eval(source: &str, expected: &str) {
    assert_eq!(expanded(&format!("%eval({source})")), expected);
}

fn assert_eval_error(source: &str) {
    let result = expand_src(&format!("%eval({source})"));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-010" && diagnostic.is_error()),
        "expected SAS-MAC-010 for {source}: {:?}",
        result.diagnostics
    );
}

fn assert_sysevalf_error(source: &str) {
    let result = expand_src(&format!("%sysevalf({source})"));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-010" && diagnostic.is_error()),
        "expected SAS-MAC-010 for {source}: {:?}",
        result.diagnostics
    );
}

#[test]
fn eval_integer_arithmetic_precedence_parentheses_and_unary_operators() {
    for (expression, expected) in [
        ("1 + 2", "3"),
        ("7 - 10", "-3"),
        ("3 * 4", "12"),
        ("7 / 2", "3"),
        ("-7 / 2", "-3"),
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("-3 + +2", "-1"),
        ("not 0", "1"),
        ("-0", "0"),
        ("not 5", "0"),
        ("^ 0", "1"),
        ("~ 1", "0"),
        ("¬ 1", "0"),
    ] {
        assert_eval(expression, expected);
    }
}

#[test]
fn eval_numeric_string_and_quoted_comparisons() {
    for (expression, expected) in [
        ("10 > 2", "1"),
        ("2 > 10", "0"),
        ("1 != 2", "1"),
        ("1 ^= 1", "0"),
        ("1 ~= 2", "1"),
        ("1 ¬= 1", "0"),
        ("1 < 2", "1"),
        ("1 <= 1", "1"),
        ("2 >= 2", "1"),
        ("1 eq 1", "1"),
        ("1 ne 1", "0"),
        ("2 gt 1", "1"),
        ("2 ge 2", "1"),
        ("1 lt 2", "1"),
        ("1 le 1", "1"),
        ("abc = abc", "1"),
        ("abc = abd", "0"),
        ("a < b", "1"),
        ("b > a", "1"),
        ("'a' = 'a'", "1"),
        ("'a' = 'b'", "0"),
        ("'a' = a", "0"),
        ("1.5 = 1.5", "1"),
        ("1.5 != 1.5", "0"),
    ] {
        assert_eval(expression, expected);
    }
}

#[test]
fn eval_logical_operators_and_in_operator() {
    for (expression, expected) in [
        ("1 and 2", "1"),
        ("1 and 0", "0"),
        ("0 or 2", "1"),
        ("0 or 0", "0"),
        ("1 & 1", "1"),
        ("0 | 1", "1"),
        ("b in (a b c)", "1"),
        ("z in (a b c)", "0"),
        ("2 in (1, 2, 3)", "1"),
        ("4 in (1, 2, 3)", "0"),
    ] {
        assert_eval(expression, expected);
    }
}

#[test]
fn eval_expands_variables_nested_eval_and_works_in_all_inline_contexts() {
    assert_eq!(expanded("%let x=3;%eval(&x + 2)"), "5");
    assert_eq!(expanded("%eval(%eval(1+2)*3)"), "9");

    let result = expand_src("%let x=%eval(1+2);data out;y=&x;run;");
    assert_eq!(result.expanded_text, "data out;y=3;run;");
    assert!(!result.has_errors());

    let result = expand_src("%put value=%eval(2+3);");
    assert_eq!(result.put_outputs[0].text, "value=5");
    assert!(!result.has_errors());

    assert_eq!(expanded("\"x=%eval(1+2)\""), "\"x=3\"");
    assert_eq!(
        expanded("data out;x=%eval(2*4)+1;run;"),
        "data out;x=8+1;run;"
    );
}

#[test]
fn eval_records_macro_call_expansion_in_source_map() {
    let source = "data out;x=%eval(1+2);run;";
    let result = expand_src(source);
    assert_eq!(result.expanded_text, "data out;x=3;run;");
    let record = result
        .source_map
        .records()
        .iter()
        .find(|record| record.macro_name.as_deref() == Some("eval"))
        .expect("expected eval expansion record");
    assert_eq!(record.kind, ExpansionKind::MacroCall);
    assert_eq!(record.def_site, None);
    let call_start = source.find("%eval(1+2)").unwrap() as u32;
    assert_eq!(record.call_site.range.start, call_start);
    assert!(
        result
            .source_map
            .segments()
            .iter()
            .any(|segment| !segment.linear && segment.expanded_range.start == 11)
    );
}

#[test]
fn eval_reports_expression_errors_as_sas_mac_010() {
    assert_eq!(expanded("%eval()"), "");
    for expression in [
        "1.5 + 1",
        "10 / 0",
        "1 + ",
        "2 ** 3",
        "9223372036854775807 + 1",
    ] {
        assert_eval_error(expression);
    }

    let malformed = expand_src("%eval(1 +");
    assert!(
        malformed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-007" && diagnostic.is_error())
    );
    let missing_paren = expand_src("%eval 1+2");
    assert!(
        missing_paren
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-007" && diagnostic.is_error())
    );
}

#[test]
fn sysevalf_evaluates_float_arithmetic_power_comparisons_and_logic() {
    for (expression, expected) in [
        ("1.5 + 2.25", "3.75"),
        ("7 / 2", "3.5"),
        ("2 ** 3 ** 2", "512"),
        ("(2 ** 3) ** 2", "64"),
        ("1.5 = 1.5", "1"),
        ("1.5 < 2", "1"),
        ("2 gt 1", "1"),
        ("1 and 0.5", "1"),
        ("0 or 0", "0"),
        ("not 0", "1"),
        ("1e3 + 1", "1001"),
    ] {
        assert_eq!(expanded(&format!("%sysevalf({expression})")), expected);
    }
}

#[test]
fn sysevalf_conversion_types_are_supported_case_insensitively() {
    for (args, expected) in [
        ("1.5, boolean", "1"),
        ("0, boolean", "0"),
        ("1.2, ceil", "2"),
        ("-1.2, ceil", "-1"),
        ("1.8, floor", "1"),
        ("-1.2, floor", "-2"),
        ("1.8, integer", "1"),
        ("-1.8, integer", "-1"),
        ("1.2, CEIL", "2"),
    ] {
        assert_eq!(expanded(&format!("%sysevalf({args})")), expected);
    }
}

#[test]
fn sysevalf_reports_errors_as_sas_mac_010() {
    for args in ["1 / 0", "1, nonsense", "1, boolean, extra", "1 + "] {
        assert_sysevalf_error(args);
    }
}
