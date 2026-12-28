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

fn assert_error_code(source: &str, code: &str) {
    let result = expand_src(source);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == code && diagnostic.is_error()),
        "expected {code} for {source}: {:?}",
        result.diagnostics
    );
}

#[test]
fn upcase_and_lowcase_handle_ascii_utf8_empty_and_inline_contexts() {
    assert_eq!(expanded("%upcase(hello)"), "HELLO");
    assert_eq!(expanded("%upcase( hello )"), "HELLO");
    assert_eq!(expanded("%lowcase(HeLLo)"), "hello");
    assert_eq!(expanded("%upcase(héllo 世界)"), "HÉLLO 世界");
    assert_eq!(expanded("%lowcase(HÉLLO 世界)"), "héllo 世界");
    assert_eq!(expanded("[%upcase()]"), "[]");
    assert_eq!(expanded("[%lowcase()]"), "[]");

    let result = expand_src("%let x=%upcase(abc);%put v=&x;");
    assert_eq!(result.put_outputs[0].text, "v=ABC");
    assert!(!result.has_errors());
    assert_eq!(expanded("\"%upcase(abc)\""), "\"ABC\"");
    assert_eq!(
        expanded("data out;x=%lowcase(ABC);run;"),
        "data out;x=abc;run;"
    );
}

#[test]
fn length_counts_unicode_characters_not_bytes() {
    assert_eq!(expanded("%length()"), "0");
    assert_eq!(expanded("%length(abc)"), "3");
    assert_eq!(expanded("%length( abc )"), "3");
    assert_eq!(expanded("%length(こんにちは)"), "5");
    assert_eq!(expanded("%length(a🙂b)"), "3");
}

#[test]
fn index_returns_one_based_unicode_positions() {
    assert_eq!(expanded("%index(hello, llo)"), "3");
    assert_eq!(expanded("%index(hello, z)"), "0");
    assert_eq!(expanded("%index(hello, )"), "0");
    assert_eq!(expanded("%index(あいうえお, うえ)"), "3");
    assert_eq!(expanded("%index(a🙂b, 🙂)"), "2");
}

#[test]
fn substr_supports_expression_indices_and_unicode_text() {
    assert_eq!(expanded("%substr(hello, 2)"), "ello");
    assert_eq!(expanded("%substr(hello, 2, 3)"), "ell");
    assert_eq!(expanded("%substr(こんにちは, 2, 3)"), "んにち");
    assert_eq!(expanded("%substr(a🙂b, 2, 1)"), "🙂");
    assert_eq!(expanded("[%substr(abc, 2, 0)]"), "[]");

    let result = expand_src("%let s=abcdef;%let i=1;%substr(&s, &i+1, %eval(2+1))");
    assert_eq!(result.expanded_text, "bcd");
    assert!(!result.has_errors());
}

#[test]
fn substr_reports_range_errors_as_sas_mac_010() {
    for source in [
        "%substr(abc, 0)",
        "%substr(abc, 4)",
        "%substr(abc, 1, -1)",
        "%substr(abc, 2, 3)",
    ] {
        assert_error_code(source, "SAS-MAC-010");
    }
}

#[test]
fn scan_supports_default_custom_positive_negative_and_unicode_words() {
    assert_eq!(expanded("%scan(a b c, 1)"), "a");
    assert_eq!(expanded("%scan(a b c, 2)"), "b");
    assert_eq!(expanded("%scan(a b c, -1)"), "c");
    assert_eq!(expanded("%scan(a b c, -2)"), "b");
    assert_eq!(expanded("[%scan(a b c, 4)]"), "[]");
    assert_eq!(expanded("[%scan(a b c, 0)]"), "[]");
    assert_eq!(expanded("%scan(a.b/c-d, 2)"), "b");
    assert_eq!(expanded("%scan(a.b/c-d, 4)"), "d");
    assert_eq!(expanded("%scan(alpha 世 界, 2)"), "世");
}

#[test]
fn scan_custom_delimiters_trim_blanks_but_explicit_space_is_preserved() {
    assert_eq!(expanded("%scan(a:b:c, 2, :)"), "b");
    assert_eq!(expanded("%scan(a::b, 2, :)"), "b");
    assert_eq!(expanded("%scan(a;b c, 2,  )"), "c");
    assert_eq!(expanded("%scan(a|b|c, -1, |)"), "c");
}

#[test]
fn builtins_compose_with_eval_variables_and_nested_builtins() {
    let source = "%let vars=alpha beta gamma;%let i=1;%upcase(%scan(&vars, %eval(&i + 1)))";
    assert_eq!(expanded(source), "BETA");

    let source = "%let name=abcdef;%let prefix=ab;%substr(%upcase(&name), 1, %length(&prefix))";
    assert_eq!(expanded(source), "AB");
}

#[test]
fn builtins_record_macro_call_expansion_in_source_map() {
    let source = "x=%upcase(abc);";
    let result = expand_src(source);
    assert_eq!(result.expanded_text, "x=ABC;");
    assert!(
        result
            .source_map
            .records()
            .iter()
            .any(|record| record.macro_name.as_deref() == Some("upcase")
                && record.def_site.is_none())
    );
    assert!(
        result
            .source_map
            .segments()
            .iter()
            .any(|segment| !segment.linear && segment.expanded_range.start == 2)
    );
}

#[test]
fn builtin_argument_count_and_parenthesis_errors_are_reported() {
    for source in ["%upcase(a, b)", "%index(a)", "%scan(a)"] {
        assert_error_code(source, "SAS-MAC-010");
    }
    for source in ["%upcase abc", "%scan(a, 2"] {
        assert_error_code(source, "SAS-MAC-007");
    }
}
