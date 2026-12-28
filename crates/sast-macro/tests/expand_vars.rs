use sast_macro::{ExpandOptions, MacroResolver, MacroTable, expand, expand_with_resolver};
use sast_source::{ExpansionKind, FileId, Severity, TextRange};

fn file() -> FileId {
    FileId(0)
}

fn range(start: u32, end: u32) -> TextRange {
    TextRange::new(start, end)
}

fn expand_src(source: &str) -> sast_macro::ExpandResult {
    expand(
        file(),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
    )
}

fn table_with(entries: &[(&str, &str)]) -> MacroTable {
    let mut table = MacroTable::new();
    for (name, value) in entries {
        table.set_global(name, *value, None);
    }
    table
}

fn expand_with_table(source: &str, table: &MacroTable) -> sast_macro::ExpandResult {
    expand(file(), source, table, &ExpandOptions::default())
}

fn has_code(result: &sast_macro::ExpandResult, code: &str) -> bool {
    result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == code)
}

#[test]
fn expands_single_variable_references_and_period_delimiters() {
    let table = table_with(&[
        ("x", "1"),
        ("lib", "work"),
        ("ds", "sales"),
        ("prefix", "pre_"),
    ]);

    assert_eq!(expand_with_table("&x", &table).expanded_text, "1");
    assert_eq!(expand_with_table("&x.", &table).expanded_text, "1");
    assert_eq!(
        expand_with_table("&lib..&ds", &table).expanded_text,
        "work.sales"
    );
    assert_eq!(
        expand_with_table("&prefix.col", &table).expanded_text,
        "pre_col"
    );
    assert_eq!(expand_with_table("a & b", &table).expanded_text, "a & b");
}

#[test]
fn percent_lets_are_case_insensitive_and_dynamic_names_resolve() {
    let result = expand_src("%let X = 1; &x.");
    assert_eq!(result.expanded_text, " 1");
    assert!(!result.has_errors());

    let result = expand_src("%let i=1;%let v&i = 10;&v1.");
    assert_eq!(result.expanded_text, "10");
    assert!(!result.has_errors());

    let result = expand_src("%let x=abc;%let y=&x;&y");
    assert_eq!(result.expanded_text, "abc");
    assert!(!result.has_errors());
}

#[test]
fn quotes_control_whether_variables_expand() {
    let table = table_with(&[("x", "1")]);

    let single = expand_with_table("'&x'", &table);
    assert_eq!(single.expanded_text, "'&x'");

    let double = expand_with_table("\"&x\"", &table);
    assert_eq!(double.expanded_text, "\"1\"");

    let escaped_single = expand_with_table("'don''t &x'", &table);
    assert_eq!(escaped_single.expanded_text, "'don''t &x'");

    let escaped_double = expand_with_table("\"a \"\"q\"\" &x\"", &table);
    assert_eq!(escaped_double.expanded_text, "\"a \"\"q\"\" 1\"");

    let multiline = expand_with_table("\"a\n&x\nz\"", &table);
    assert_eq!(multiline.expanded_text, "\"a\n1\nz\"");
}

#[test]
fn comments_are_preserved_or_removed_without_expansion() {
    let table = table_with(&[("x", "1")]);
    let result = expand_with_table("/* &x %let y=2; */\n&x", &table);
    assert_eq!(result.expanded_text, "/* &x %let y=2; */\n1");
    assert_eq!(result.macro_table.get_value("y"), None);

    let result = expand_with_table("%* comment &x ;before&x", &table);
    assert_eq!(result.expanded_text, "before1");

    let unterminated = expand_with_table("%* comment &x", &table);
    assert_eq!(unterminated.expanded_text, "");
}

#[test]
fn datalines_cards_and_cards4_payloads_are_not_expanded() {
    let source = "%let x=1;data a; datalines;\n&x %let y=2;\n;\nrun;";
    let result = expand_src(source);
    assert_eq!(
        result.expanded_text,
        "data a; datalines;\n&x %let y=2;\n;\nrun;"
    );
    assert_eq!(result.macro_table.get_value("y"), None);

    let source = "data a; cards;\n&x\n;\nrun;";
    let result = expand_with_table(source, &table_with(&[("x", "1")]));
    assert_eq!(result.expanded_text, source);

    let source = "data a; cards4;\n&x ;\n;;;;\nrun;";
    let result = expand_with_table(source, &table_with(&[("x", "1")]));
    assert_eq!(result.expanded_text, source);
}

#[test]
fn indirect_references_follow_sas_multipass_examples() {
    let table = table_with(&[
        ("i", "1"),
        ("var1", "hello"),
        ("x", "foo"),
        ("lib", "work"),
        ("ds", "sales"),
    ]);
    assert_eq!(expand_with_table("&&var&i.", &table).expanded_text, "hello");
    assert_eq!(
        expand_with_table("&&var&i..suffix", &table).expanded_text,
        "hellosuffix"
    );
    assert_eq!(
        expand_with_table("&&x..suffix", &table).expanded_text,
        "foo.suffix"
    );
    assert_eq!(
        expand_with_table("&&lib..&ds", &table).expanded_text,
        "work.sales"
    );

    let table = table_with(&[("x", "y"), ("y", "42")]);
    assert_eq!(expand_with_table("&&&x", &table).expanded_text, "42");
}

#[test]
fn cyclic_indirect_values_emit_sas_mac_006() {
    let result = expand_src("%let a=&b; %let b=&a; &a");
    assert!(has_code(&result, "SAS-MAC-006"));
    assert!(result.diagnostics.iter().any(
        |diagnostic| diagnostic.code == "SAS-MAC-006" && diagnostic.severity == Severity::Error
    ));
}

#[test]
fn let_trims_values_and_reports_syntax_errors() {
    let result = expand_src("%let x =  hello  ;%put &x;");
    assert_eq!(result.put_outputs[0].text, "hello");
    assert!(!result.has_errors());

    let missing_eq = expand_src("%let x;");
    assert!(has_code(&missing_eq, "SAS-MAC-007"));

    let missing_semicolon = expand_src("%let x=1");
    assert!(has_code(&missing_semicolon, "SAS-MAC-007"));

    let missing_put_semicolon = expand_src("%put x");
    assert!(has_code(&missing_put_semicolon, "SAS-MAC-007"));
}

#[test]
fn put_captures_expanded_output_without_emitting_source_text() {
    let table = table_with(&[("x", "1")]);
    let result = expand_with_table("a%put hello &x ;b", &table);
    assert_eq!(result.expanded_text, "ab");
    assert_eq!(result.put_outputs.len(), 1);
    assert_eq!(result.put_outputs[0].text, "hello 1");
}

#[test]
fn scope_statements_follow_macro_table_rules() {
    let result = expand_src("%local x;");
    assert!(has_code(&result, "SAS-MAC-008"));

    let mut table = MacroTable::new();
    table.set_global("x", "original", None);
    let result = expand_with_table("%global x;%put &x;", &table);
    assert!(!has_code(&result, "SAS-MAC-008"));
    assert_eq!(result.macro_table.get_value("x"), Some("original"));
    assert_eq!(result.put_outputs[0].text, "original");
}

#[test]
fn undefined_variable_policy_controls_severity_and_literal_output() {
    let literal = expand_src("&missing.");
    assert_eq!(literal.expanded_text, "&missing.");
    assert!(literal.diagnostics.is_empty());
    let warn = expand(
        file(),
        "&missing",
        &MacroTable::new(),
        &ExpandOptions {
            undefined_var_policy: sast_macro::UndefinedMacroPolicy::WarnAndKeepLiteral,
            ..Default::default()
        },
    );
    assert_eq!(warn.expanded_text, "&missing");
    let diagnostic = warn
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-003")
        .expect("undefined variable diagnostic");
    assert_eq!(diagnostic.severity, Severity::Warning);
    assert!(!warn.has_errors());

    let strict = expand(
        file(),
        "&missing",
        &MacroTable::new(),
        &ExpandOptions::strict(),
    );
    assert_eq!(strict.expanded_text, "&missing");
    let diagnostic = strict
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-003")
        .expect("undefined variable diagnostic");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(strict.has_errors());
}

#[test]
fn resolver_fallback_uses_normalized_names_for_external_variables() {
    struct Resolver;
    impl MacroResolver for Resolver {
        fn resolve_var(&self, name: &str) -> Option<String> {
            (name == "extvar").then(|| "external".to_string())
        }
    }
    let result = expand_with_resolver(
        file(),
        "&ExtVar.",
        &MacroTable::new(),
        &ExpandOptions::default(),
        Some(&Resolver),
    );
    assert_eq!(result.expanded_text, "external");
    assert!(!result.has_errors());
}

#[test]
fn output_and_step_limits_emit_sas_mac_005_without_panicking() {
    let mut options = ExpandOptions::default();
    options.limits.max_output_bytes = 3;
    let result = expand(file(), "abcdef", &MacroTable::new(), &options);
    assert_eq!(result.expanded_text, "abc");
    assert!(result.expanded_text.len() <= options.limits.max_output_bytes);
    assert!(has_code(&result, "SAS-MAC-005"));
    assert!(result.has_errors());

    let mut options = ExpandOptions::default();
    options.limits.max_steps = 0;
    let table = table_with(&[("x", "1")]);
    let result = expand(file(), "&x", &table, &options);
    assert!(has_code(&result, "SAS-MAC-005"));
    assert!(result.has_errors());
}

#[test]
fn source_map_maps_raw_and_variable_segments_to_original_spans() {
    let source = "%let x=abc;pre &x post";
    let result = expand_src(source);
    assert_eq!(result.expanded_text, "pre abc post");

    let raw = result
        .source_map
        .map_range(range(0, 4))
        .expect("raw prefix mapping");
    assert_eq!(raw.span.file_id, file());
    assert_eq!(raw.span.range, range(11, 15));
    assert_eq!(raw.span.expansion, None);
    assert!(!raw.touched_expansion);

    let var_start = u32::try_from(source.find("&x").expect("var ref")).unwrap();
    let record = result
        .source_map
        .records()
        .iter()
        .find(|record| record.kind == ExpansionKind::VarRef)
        .expect("variable expansion record");
    assert_eq!(record.call_site.range, range(var_start, var_start + 2));
    let rhs_start = u32::try_from(source.find("abc").expect("rhs")).unwrap();
    assert_eq!(
        record.def_site.expect("let def site").range,
        range(rhs_start, rhs_start + 3)
    );

    let expanded_var_start = u32::try_from("pre ".len()).unwrap();
    let mapped = result
        .source_map
        .map_range(range(expanded_var_start, expanded_var_start + 1))
        .expect("variable output mapping");
    assert_eq!(mapped.span.range, range(var_start, var_start + 2));
    assert_eq!(mapped.span.expansion, Some(record.id));
    assert!(mapped.touched_expansion);
}

#[test]
fn indirect_pass_limit_and_undefined_indirect_refs_stop_without_loops() {
    let table = table_with(&[("x0", "&x1"), ("x1", "&x2"), ("x2", "done")]);
    let mut options = ExpandOptions::default();
    options.limits.max_indirect_passes = 1;
    let result = expand(file(), "&x0", &table, &options);
    assert!(has_code(&result, "SAS-MAC-006"));

    for source in ["&&pre&missing", "&&missing."] {
        let result = expand_with_table(source, &MacroTable::new());
        assert_eq!(result.expanded_text, source);
        assert!(result.diagnostics.is_empty());
    }
}

#[test]
fn unterminated_constructs_and_multibyte_text_do_not_panic() {
    let table = table_with(&[("x", "1")]);
    for source in [
        "/* &x",
        "%* &x",
        "'&x",
        "\"&x",
        "data 日本語; x='é'; run;",
        "data a; datalines;\n&x\n",
    ] {
        let result = expand_with_table(source, &table);
        let _ = result.expanded_text;
        let _ = result.diagnostics;
    }
}

#[test]
fn uppercase_datalines_after_macro_statement_and_comment_is_detected() {
    let result = expand_src("%let x=1;data a; /* c */  DATALINES;\n&x\n;\nrun;");
    assert_eq!(
        result.expanded_text,
        "data a; /* c */  DATALINES;\n&x\n;\nrun;"
    );
}

#[test]
fn changes_track_writes_even_when_the_overlay_value_is_unchanged() {
    let mut initial = expand_src("%macro old;first%mend;").macro_table;
    initial.set_global("X", "200", None);
    let read = expand_with_table("%global x; y=&x.;", &initial);
    assert_eq!(read.changes, sast_macro::MacroChanges::default());
    let result = expand_with_table("%let X=200; %global New; %macro OLD;second%mend;", &initial);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(
        result.changes.updated_globals,
        ["new".into(), "x".into()].into()
    );
    assert_eq!(result.changes.updated_macros, ["old".into()].into());
    assert_eq!(result.macro_table.get_value("x"), Some("200"));
    assert_eq!(result.macro_table.get_macro("old").unwrap().body, "second");
    assert_eq!(initial.get_macro("old").unwrap().body, "first");
}

#[test]
fn changes_follow_scope_resolution_for_assignments_and_loop_counters() {
    let initial = table_with(&[("x", "original"), ("i", "0"), ("g", "0")]);
    let result = expand_with_table(
        "%macro M(p); %local x; %let x=local; %let p=arg; %let implicit=1; %let G=1; %do i=1 %to 2; %end; %mend; %m(a);",
        &initial,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(
        result.changes.updated_globals,
        ["g".into(), "i".into()].into()
    );
    assert_eq!(result.changes.updated_macros, ["m".into()].into());
    assert_eq!(result.macro_table.get_value("x"), Some("original"));
    assert_eq!(result.macro_table.get_value("i"), Some("3"));
}
