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

fn assert_no_pua(result: &sast_macro::ExpandResult) {
    let is_pua = |ch: char| ('\u{E000}'..='\u{E07F}').contains(&ch);
    assert!(
        !result.expanded_text.chars().any(is_pua),
        "PUA leaked into expanded text: {:?}",
        result.expanded_text
    );
    for output in &result.put_outputs {
        assert!(
            !output.text.chars().any(is_pua),
            "PUA leaked into put output: {:?}",
            output.text
        );
    }
    for entry in result.macro_table.globals().values() {
        assert!(
            !entry.value.chars().any(is_pua),
            "PUA leaked into public table value: {:?}",
            entry.value
        );
    }
}

fn expanded(source: &str) -> String {
    let result = expand_src(source);
    assert_no_pua(&result);
    assert!(
        !result.has_errors(),
        "unexpected diagnostics for {source}: {:?}",
        result.diagnostics
    );
    result.expanded_text
}

#[test]
fn str_protects_semicolons_in_let_output_and_put_without_leaking_masks() {
    let result = expand_src("%let x=%str(a;b);data out; x=\"&x\"; run;%put &x;");
    assert_no_pua(&result);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.macro_table.get_value("x"), Some("a;b"));
    assert_eq!(result.expanded_text, "data out; x=\"a;b\"; run;");
    assert_eq!(result.put_outputs[0].text, "a;b");
}

#[test]
fn str_protects_commas_in_macro_arguments() {
    let result = expand_src("%macro m(p1,p2);[&p1][&p2]%mend;%m(%str(a,b), c)");
    assert_no_pua(&result);
    assert_eq!(result.expanded_text, "[a,b][c]");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}

#[test]
fn str_percent_escapes_unbalanced_quotes_and_parentheses() {
    assert_eq!(expanded("%let x=%str(don%'t);&x"), "don't");
    assert_eq!(expanded("%let x=%str(a%(b);&x"), "a(b");
    assert_eq!(expanded("%let x=%str(a%)b);&x"), "a)b");
    assert_eq!(expanded("%let x=%str(%%);&x"), "%");
}

#[test]
fn nrstr_suppresses_macro_triggers_until_final_output() {
    let result = expand_src("%let v=%nrstr(&missing %missing);&v");
    assert_no_pua(&result);
    assert_eq!(result.macro_table.get_value("v"), Some("&missing %missing"));
    assert_eq!(result.expanded_text, "&missing %missing");
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-003" || diagnostic.code == "SAS-MAC-004"),
        "nrstr contents were expanded: {:?}",
        result.diagnostics
    );

    let result = expand_src("%macro m(p1,p2);[&p1][&p2]%mend;%m(%nrstr(&x,%foo), c)");
    assert_no_pua(&result);
    assert_eq!(result.expanded_text, "[&x,%foo][c]");
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-003" || diagnostic.code == "SAS-MAC-004"),
        "nrstr macro argument was expanded: {:?}",
        result.diagnostics
    );
}

#[test]
fn bquote_expands_then_masks_unmatched_quotes_for_if_comparisons() {
    let result =
        expand_src("%let x=%str(don%'t);%if %bquote(&x) = %bquote(don't) %then ok;%else bad;");
    assert_no_pua(&result);
    assert_eq!(result.expanded_text.trim(), "ok;");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);

    let result = expand_src("%let x=%str(a,b);%macro m(v);[&v]%mend;%m(%bquote(&x))");
    assert_eq!(result.expanded_text, "[a,b]");
}

#[test]
fn nrbquote_masks_expanded_macro_triggers_and_delimiters() {
    let result = expand_src("%let x=%nrbquote(&missing %missing;a,b);&x");
    assert_no_pua(&result);
    assert_eq!(result.expanded_text, "&missing %missing;a,b");
    assert_eq!(
        result.macro_table.get_value("x"),
        Some("&missing %missing;a,b")
    );
}

#[test]
fn superq_fetches_without_reexpanding_and_masks_the_complete_value() {
    let result = expand_src("%let x=%nrstr(&y;a,b);%let z=%superq(x);&z");
    assert_no_pua(&result);
    assert_eq!(result.macro_table.get_value("z"), Some("&y;a,b"));
    assert_eq!(result.expanded_text, "&y;a,b");
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-003"),
        "superq re-expanded the stored value: {:?}",
        result.diagnostics
    );

    let result = expand_src("%let x=%nrstr(&y;a,b);%if %superq(x) = %superq(x) %then ok;");
    assert_eq!(result.expanded_text.trim(), "ok;");

    let result = expand_src("%let x=%nrstr(&y;a,b);%put %superq(x);");
    assert_no_pua(&result);
    assert_eq!(result.put_outputs[0].text, "&y;a,b");
}

#[test]
fn unquote_reactivates_masked_operators_for_eval_and_if() {
    assert_eq!(expanded("%eval(%unquote(%str(1+1)))"), "2");
    assert_eq!(expanded("%eval(%str(1+1))"), "1+1");

    let result = expand_src("%if %str(1+1) = 2 %then yes;%else no;");
    assert_eq!(result.expanded_text.trim(), "no;");
    let result = expand_src("%if %unquote(%str(1+1)) = 2 %then yes;%else no;");
    assert_eq!(result.expanded_text.trim(), "yes;");
}

#[test]
fn qstring_functions_unmask_inputs_and_remask_results() {
    let result = expand_src("%let x=%qscan(a;b c, 1,  );&x");
    assert_no_pua(&result);
    assert_eq!(result.macro_table.get_value("x"), Some("a;b"));
    assert_eq!(result.expanded_text, "a;b");

    assert_eq!(expanded("%qsubstr(%str(a;bcd), 1, 3)"), "a;b");
    assert_eq!(expanded("%qupcase(%str(a;b))"), "A;B");
    assert_eq!(expanded("%qlowcase(%str(A;B))"), "a;b");

    let result = expand_src("%macro m(v);[&v]%mend;%m(%qscan(%str(a,b c), 1,  ))");
    assert_eq!(result.expanded_text, "[a,b]");
}

#[test]
fn str_expands_inner_macro_calls_and_bquote_accepts_unmatched_double_quotes() {
    let result = expand_src("%macro m;X,Y%mend;%put %str(%m);");
    assert_no_pua(&result);
    assert_eq!(result.put_outputs[0].text, "X,Y");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);

    assert_eq!(expanded("%bquote(a\"b)"), "a\"b");
    assert_eq!(expanded("%nrbquote(a,b%nrstr(&x))"), "a,b&x");
}

#[test]
fn quoting_calls_do_not_confuse_control_structure_scanners() {
    let result = expand_src("%macro m;%do;%put %nrstr(%end);%end;%mend;%m");
    assert_no_pua(&result);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.put_outputs[0].text, "%end");

    let result = expand_src("%if 1 %then %put %str(%%end);%else %put bad;");
    assert_no_pua(&result);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.put_outputs[0].text, "%end");
}

#[test]
fn undefined_superq_follows_undefined_variable_policy() {
    let result = expand_src("%superq(missing)");
    assert_eq!(result.expanded_text, "%superq(missing)");
    assert!(result.diagnostics.is_empty());
    let result = expand(
        FileId(0),
        "%superq(missing)",
        &MacroTable::new(),
        &ExpandOptions::strict(),
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-003")
    );
    assert_eq!(result.expanded_text, "");
}

#[test]
fn bquote_and_nrbquote_do_not_treat_percent_as_an_escape() {
    let result = expand_src(
        "%macro m(a=%nrbquote (0 1 2), b=%nrbquote(Change rate from baseline (%)));\
         [&a][&b]%mend;\
         %m",
    );
    assert_no_pua(&result);
    assert!(
        !result.has_errors(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    assert_eq!(
        result.expanded_text,
        "[0 1 2][Change rate from baseline (%)]"
    );

    let result = expand_src("%macro n(x=);[&x]%mend;%n(x=%nrbquote(%))");
    assert_no_pua(&result);
    assert!(
        !result.has_errors(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    assert_eq!(result.expanded_text, "[%]");
}

#[test]
fn str_and_nrstr_continue_to_honor_percent_escapes() {
    assert_eq!(expanded("%str(%')"), "'");
    assert_eq!(expanded("%nrstr(%))"), ")");
    assert_eq!(expanded("%str(%% %) %&)"), "% ) &");
}
