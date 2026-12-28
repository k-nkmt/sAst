use sast_macro::{ExpandLimits, ExpandOptions, MacroTable, expand};
use sast_source::{ExpansionKind, FileId, LabelStyle, Severity, TextRange};

fn file() -> FileId {
    FileId(0)
}

fn expand_src(source: &str) -> sast_macro::ExpandResult {
    expand(
        file(),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
    )
}

fn expand_with_options(source: &str, options: &ExpandOptions) -> sast_macro::ExpandResult {
    expand(file(), source, &MacroTable::new(), options)
}

fn has_code(result: &sast_macro::ExpandResult, code: &str) -> bool {
    result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == code)
}

fn diagnostic<'a>(result: &'a sast_macro::ExpandResult, code: &str) -> &'a sast_source::Diagnostic {
    result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == code)
        .expect("expected diagnostic")
}

#[test]
fn parameterless_and_expression_macros_expand_without_definition_text() {
    let result = expand_src("%macro step;data out;x=1;run;%mend;%step;");
    assert_eq!(result.expanded_text, "data out;x=1;run;;");
    assert!(!result.has_errors());
    assert!(result.macro_table.get_macro("STEP").is_some());

    let result = expand_src("%macro col;x + 1%mend;y = %col;");
    assert_eq!(result.expanded_text, "y = x + 1;");
    assert!(!result.has_errors());
}

#[test]
fn positional_keyword_default_and_case_insensitive_parameters_bind() {
    let result = expand_src("%macro calc(a,b=2,z=);x=&a;y=&b;z=&z;%mend;%CALC(1);");
    assert_eq!(result.expanded_text, "x=1;y=2;z=;;");
    assert!(!result.has_errors());

    let result = expand_src("%macro calc(a,b=2,z=);x=&a;y=&b;z=&z;%mend;%calc(1,z=last,B=9);");
    assert_eq!(result.expanded_text, "x=1;y=9;z=last;;");
    assert!(!result.has_errors());

    let result = expand_src("%macro xyz(x,y,z);[&x][&y][&z]%mend;%xyz(1,,3);");
    assert_eq!(result.expanded_text, "[1][][3];");
    assert!(!result.has_errors());
}

#[test]
fn parameterless_macro_only_consumes_adjacent_parentheses() {
    let result = expand_src("%macro zero;Z%mend;%zero (a + b)");
    assert_eq!(result.expanded_text, "Z (a + b)");
    assert!(!result.has_errors());

    let result = expand_src("%macro zero;Z%mend;%zero()");
    assert_eq!(result.expanded_text, "Z");
    assert!(!result.has_errors());
}

#[test]
fn arguments_support_commas_nested_parentheses_and_caller_expansion() {
    let result = expand_src("%macro m(a=,b=);[&a][&b]%mend;%m(a=\"1,2\", b='3,4');");
    assert_eq!(result.expanded_text, "[\"1,2\"]['3,4'];");
    assert!(!result.has_errors());

    let result = expand_src("%macro m(expr=);[&expr]%mend;%m(expr=sum(a, b));");
    assert_eq!(result.expanded_text, "[sum(a, b)];");
    assert!(!result.has_errors());

    let result = expand_src("%let x=9;%macro inner;IN%mend;%macro m(v);&v%mend;%m(&x%inner);");
    assert_eq!(result.expanded_text, "9IN;");
    assert!(!result.has_errors());

    let result = expand_src("%let g=G;%macro m(x=&g);&x%mend;%m");
    assert_eq!(result.expanded_text, "G");
    assert!(!result.has_errors());

    let result =
        expand_src("%macro m(v);&v%mend;%macro outer;%local v;%let v=L;%m(&v)%mend;%outer");
    assert_eq!(result.expanded_text, "L");
    assert!(!result.has_errors());
}

#[test]
fn macro_headers_support_quoted_nested_defaults_comments_and_options() {
    let result = expand_src("%macro m(a='x,y', b=(1,2), c=);[&a][&b][&c]%mend;%m;");
    assert_eq!(result.expanded_text, "['x,y'][(1,2)][];");
    assert!(!result.has_errors());
    let definition = result.macro_table.get_macro("m").expect("macro definition");
    assert_eq!(definition.params[2].default_value.as_deref(), Some(""));
    assert!(definition.params[2].is_keyword);

    let result = expand_src("%macro m /* c */ (a) / store;[&a]%mend;%m(1);");
    assert_eq!(result.expanded_text, "[1];");
    assert!(!result.has_errors());
    assert_eq!(
        result.macro_table.get_macro("m").expect("macro").options,
        vec!["store".to_string()]
    );
}

#[test]
fn nested_macro_calls_record_parent_chain() {
    let result = expand_src("%macro inner;I%mend;%macro outer;%inner%mend;%outer");
    assert_eq!(result.expanded_text, "I");
    assert!(!result.has_errors());

    let macro_calls: Vec<_> = result
        .source_map
        .records()
        .iter()
        .filter(|record| record.kind == ExpansionKind::MacroCall)
        .collect();
    assert_eq!(macro_calls.len(), 2);
    assert_eq!(macro_calls[0].macro_name.as_deref(), Some("outer"));
    assert_eq!(macro_calls[1].macro_name.as_deref(), Some("inner"));
    assert_eq!(macro_calls[1].parent, Some(macro_calls[0].id));
}

#[test]
fn nested_macro_definitions_are_created_when_outer_macro_executes() {
    let result = expand_src("%macro outer;%macro inner;I%mend inner;%inner%mend outer;%outer");
    assert_eq!(result.expanded_text, "I");
    assert!(!result.has_errors());
    assert!(result.macro_table.get_macro("inner").is_some());
}

#[test]
fn macro_scopes_shadow_globals_and_discard_locals() {
    let result = expand_src(
        "%let g=top;%macro m;%local g;%let g=inner;%global created;%let created=yes;%let h=local;%put [&g][&created][&h];%mend;%m;%put after:[&g][&created][&h];",
    );
    assert!(!result.has_errors());
    assert_eq!(result.put_outputs.len(), 2);
    assert_eq!(result.put_outputs[0].text, "[inner][yes][local]");
    assert_eq!(result.put_outputs[1].text, "after:[top][yes][&h]");
    assert_eq!(result.macro_table.get_value("g"), Some("top"));
    assert_eq!(result.macro_table.get_value("created"), Some("yes"));
    assert_eq!(result.macro_table.get_value("h"), None);
}

#[test]
fn macro_calls_expand_in_double_quotes_but_not_single_quotes() {
    let result = expand_src("%macro getv;V%mend;\"val=%getv\" 'val=%getv'");
    assert_eq!(result.expanded_text, "\"val=V\" 'val=%getv'");
    assert!(!result.has_errors());
}

#[test]
fn macro_definition_errors_are_multi_span() {
    let result = expand_src("%macro open;x=1;");
    let missing = diagnostic(&result, "SAS-MAC-001");
    assert_eq!(missing.severity, Severity::Error);
    assert!(missing.labels.len() >= 2);
    assert_eq!(missing.labels[0].style, LabelStyle::Primary);
    assert_eq!(missing.labels[1].style, LabelStyle::Secondary);

    let result = expand_src("%macro open;x=1;%mend other;");
    let mismatch = diagnostic(&result, "SAS-MAC-002");
    assert_eq!(mismatch.severity, Severity::Error);
    assert!(mismatch.labels.len() >= 2);
    assert_eq!(mismatch.labels[0].style, LabelStyle::Primary);
    assert_eq!(mismatch.labels[1].style, LabelStyle::Secondary);

    let stray = expand_src("%mend;");
    assert!(has_code(&stray, "SAS-MAC-007"));
}

#[test]
fn undefined_and_unsupported_macros_follow_policy() {
    let result = expand_src("%nope");
    assert!(result.diagnostics.is_empty());
    assert_eq!(result.expanded_text, "%nope");
    assert!(!result.has_errors());

    let nested = expand_src("%let ds=class;%unknown(&ds.,%nested()); &ds.");
    assert_eq!(nested.expanded_text, "%unknown(&ds.,%nested()); class");
    assert!(nested.diagnostics.is_empty());

    for directive in ["%goto", "%nrquote", "%quote", "%abort", "%return"] {
        let result = expand_src(directive);
        let unsupported = diagnostic(&result, "SAS-MAC-009");
        assert_eq!(unsupported.severity, Severity::Warning);
        assert_eq!(result.expanded_text, directive);
    }

    let strict = expand_with_options("%nope %goto", &ExpandOptions::strict());
    assert!(strict.has_errors());
    assert!(strict.diagnostics.iter().any(
        |diagnostic| diagnostic.code == "SAS-MAC-004" && diagnostic.severity == Severity::Error
    ));
    assert!(strict.diagnostics.iter().any(
        |diagnostic| diagnostic.code == "SAS-MAC-009" && diagnostic.severity == Severity::Error
    ));

    let shadowed = expand_src("%macro goto;ok%mend;%goto");
    assert_eq!(shadowed.expanded_text, "ok");
    assert!(!has_code(&shadowed, "SAS-MAC-009"));
}

#[test]
fn macro_calls_expand_inside_let_rhs_and_put() {
    let result = expand_src("%macro one;1%mend;%let x=%one;%put value=&x;&x");
    assert_eq!(result.expanded_text, "1");
    assert_eq!(result.put_outputs[0].text, "value=1");
    assert!(!result.has_errors());
}

#[test]
fn macro_body_output_maps_to_original_macro_body_coordinates() {
    let source = "%macro m;abc%mend;%m";
    let result = expand_src(source);
    assert_eq!(result.expanded_text, "abc");
    let body_start = source.find("abc").unwrap() as u32;
    let mapped = result
        .source_map
        .map_range(sast_source::TextRange::new(0, 3))
        .expect("expanded macro body should map");
    assert_eq!(
        mapped.span.range,
        sast_source::TextRange::new(body_start, body_start + 3)
    );
    assert!(mapped.span.expansion.is_some());
    assert!(mapped.touched_expansion);
}

#[test]
fn invalid_macro_calls_report_sas_mac_007() {
    for source in [
        "%macro m(a=);&a%mend;%m(unknown=1)",
        "%macro m(a);&a%mend;%m(1,2)",
        "%macro m(a);&a%mend;%m(1",
        "%macro m(a=,b);x%mend;",
        "%macro m(x,X);x%mend;",
        "%macro ;x%mend;",
        "%macro m(a=1);&a%mend;%m(x=1,2)",
    ] {
        assert!(
            has_code(&expand_src(source), "SAS-MAC-007"),
            "source did not report SAS-MAC-007: {source}"
        );
    }
}

#[test]
fn recursion_and_output_blowup_are_limited_without_stack_overflow() {
    let recursive = expand_src("%macro a;%a%mend;%a");
    assert!(has_code(&recursive, "SAS-MAC-005"));
    assert!(recursive.has_errors());

    let mutual = expand_src("%macro a;%b%mend;%macro b;%a%mend;%a");
    assert!(has_code(&mutual, "SAS-MAC-005"));

    let options = ExpandOptions {
        limits: ExpandLimits {
            max_recursion_depth: 64,
            max_steps: 10_000,
            max_output_bytes: 10,
            max_indirect_passes: 16,
        },
        ..ExpandOptions::default()
    };
    let blowup = expand_with_options("%macro m;abcdefghijklmnopqrstuvwxyz%mend;%m", &options);
    assert!(has_code(&blowup, "SAS-MAC-005"));
    assert!(blowup.has_errors());
}

fn nested_depth_source() -> &'static str {
    "%macro inner(v);I[&v];%mend;%macro mid(v);M[&v];%inner(&v.);%mend;%macro outer;O;%mid(&col.);%mend;%let col=amount;%let g=G;&col.;%outer();&g.;"
}

fn expand_nested_depth(max_expand_depth: Option<usize>) -> sast_macro::ExpandResult {
    let options = ExpandOptions {
        max_expand_depth,
        ..ExpandOptions::default()
    };
    expand_with_options(nested_depth_source(), &options)
}

#[test]
fn max_expand_depth_none_expands_all_nested_macro_calls() {
    let result = expand_nested_depth(None);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert!(result.expanded_text.contains("O;"));
    assert!(result.expanded_text.contains("M[amount];"));
    assert!(result.expanded_text.contains("I[amount];"));
    assert!(!result.expanded_text.contains("%mid"));
    assert!(!result.expanded_text.contains("%inner"));
}

#[test]
fn max_expand_depth_zero_keeps_top_level_macro_literal_without_diagnostic() {
    let result = expand_nested_depth(Some(0));
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert_eq!(result.expanded_text, "amount;%outer();G;");
}

#[test]
fn max_expand_depth_one_expands_outer_and_keeps_mid_literal_in_outer_origin() {
    let result = expand_nested_depth(Some(1));
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert!(result.expanded_text.contains("O;"));
    assert!(result.expanded_text.contains("%mid(amount)"));
    assert!(!result.expanded_text.contains("M[amount]"));
    assert!(!result.expanded_text.contains("I[amount]"));

    let literal_start = result
        .expanded_text
        .find("%mid(amount)")
        .expect("depth-limited macro call") as u32;
    let literal_end = literal_start + "%mid(amount)".len() as u32;
    let origin = result
        .source_map
        .resolve_origin(TextRange::new(literal_start, literal_end))
        .expect("literal nested macro call should resolve to outer macro");
    assert_eq!(origin.macro_stack, vec!["outer".to_string()]);
    assert_eq!(origin.format_compact_macro(), Some("%outer".to_string()));
}

#[test]
fn max_expand_depth_two_expands_outer_and_mid_but_keeps_inner_literal() {
    let result = expand_nested_depth(Some(2));
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert!(result.expanded_text.contains("O;"));
    assert!(result.expanded_text.contains("M[amount];"));
    assert!(result.expanded_text.contains("%inner(amount)"));
    assert!(!result.expanded_text.contains("I[amount]"));
}

#[test]
fn scoped_vars_are_case_insensitive_scoped_and_do_not_leak() {
    let mut table = MacroTable::new();
    table.set_scoped_var("add_flag", "limit", "100", None);
    table.set_scoped_var("%ADD_FLAG", "LIMIT", "200", None);
    assert_eq!(table.scoped_vars().len(), 1);
    assert_eq!(
        table
            .scoped_vars_for("%add_flag")
            .and_then(|entries| entries.get("limit"))
            .map(|entry| entry.value.as_str()),
        Some("200")
    );

    let result = expand(
        file(),
        "%macro add_flag(limit=50);inside=&limit.;%mend;%macro other(limit=50);other=&limit.;%mend;%add_flag();&limit.;%other();",
        &table,
        &ExpandOptions::default(),
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert!(result.expanded_text.contains("inside=200;"));
    assert!(result.expanded_text.contains("&limit.;"));
    assert!(result.expanded_text.contains("other=50;"));
    assert_eq!(result.macro_table.get_value("limit"), None);
    assert!(
        result
            .macro_table
            .scoped_vars_for("add_flag")
            .is_some_and(|entries| entries.contains_key("limit"))
    );
}

#[test]
fn scoped_var_precedence_and_reuse_across_calls() {
    let mut table = MacroTable::new();
    table.set_scoped_var("add_flag", "limit", "200", None);
    let result = expand(
        file(),
        "%macro add_flag(limit=50);[&limit.]%mend;%add_flag(limit=9);%add_flag();%add_flag();",
        &table,
        &ExpandOptions::default(),
    );
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert_eq!(result.expanded_text, "[9];[200];[200];");
    assert!(
        result
            .macro_table
            .scoped_vars_for("add_flag")
            .is_some_and(|entries| entries.contains_key("limit"))
    );
}
