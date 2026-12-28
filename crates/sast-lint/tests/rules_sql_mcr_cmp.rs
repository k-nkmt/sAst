use sast_lint::*;
use sast_source::{FileId, Severity};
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
fn mcr305_macro_definition_missing_description() {
    for src in [
        "%macro m(a); %put &a; %mend m;",
        "%macro m; %put hi; %mend m;",
        "%macro m(des='not an option'); %put &des; %mend m;",
        "%macro m(a) / store; %put &a; %mend m;",
        "%macro m(a) / des=''; %put &a; %mend m;",
        "%macro m(a) / des=\"   \"; %put &a; %mend m;",
    ] {
        fires("MCR305", src);
    }
    for src in [
        "%macro m(a) / des='calculate score'; %put &a; %mend m;",
        "%macro m(a) / store des=\"calculate score\"; %put &a; %mend m;",
        "%macro m / description='no-arg macro'; %put hi; %mend m;",
    ] {
        clean("MCR305", src);
    }
}

#[test]
fn mcr305_matches_mcr303_preset_availability() {
    let registry = RuleRegistry::with_builtin();
    let meta = registry.get("MCR305").unwrap().meta();
    for (preset, expected) in [
        (Preset::Default, RuleSeverity::Off),
        (Preset::Efficiency, RuleSeverity::Off),
        (Preset::Clarity, RuleSeverity::Level(Severity::Note)),
    ] {
        let config = LintConfig {
            preset,
            ..LintConfig::default()
        };
        assert_eq!(config.resolve_rule_severity(meta), expected, "{preset:?}");
    }
}

#[test]
fn sql001_update_delete_without_where() {
    fires("SQL001", "proc sql; update work.a set x=1; quit;");
    fires("SQL001", "proc sql; delete from work.a; quit;");
    clean(
        "SQL001",
        "proc sql; update work.a set x=1 where x=2; delete from work.a where x=2; quit;",
    );
    clean("SQL001", "/* delete from work.a */ data x; run;");
}

#[test]
fn sql101_noexec() {
    fires("SQL101", "proc sql noexec; select * from work.a; quit;");
    clean("SQL101", "proc sql; select * from work.a; quit;");
}

#[test]
fn sql102_sql_run_terminator_fix() {
    let result = run("proc sql; select * from work.a; run;", &all_config());
    assert!(has(&result, "SQL102"));
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|d| d.code == "SQL102")
        .unwrap();
    assert_eq!(diagnostic.fixes[0].edits[0].replacement, "quit");
    clean("SQL102", "proc sql; select * from work.a; quit;");
}

#[test]
fn sql103_case_without_else() {
    fires(
        "SQL103",
        "proc sql; select case when x=1 then 2 end from work.a; quit;",
    );
    clean(
        "SQL103",
        "proc sql; select case when x=1 then 2 else 3 end from work.a; quit;",
    );
}

#[test]
fn sql104_create_table_overwrites_input() {
    fires(
        "SQL104",
        "proc sql; create table a as select * from work.a; quit;",
    );
    clean(
        "SQL104",
        "proc sql; create table a as select * from work.b; quit;",
    );
}

#[test]
fn sql105_join_without_on_or_comma_join() {
    fires(
        "SQL105",
        "proc sql; select * from work.a inner join work.b; quit;",
    );
    fires("SQL105", "proc sql; select * from work.a, work.b; quit;");
    clean(
        "SQL105",
        "proc sql; select * from work.a cross join work.b; quit;",
    );
    clean(
        "SQL105",
        "proc sql; select * from work.a inner join work.b on a.x=b.x; quit;",
    );
    clean(
        "SQL105",
        "proc sql; select * from work.a, work.b where a.x=b.x; quit;",
    );
}

#[test]
fn sql106_group_by_without_summary() {
    fires("SQL106", "proc sql; select x from work.a group by x; quit;");
    clean(
        "SQL106",
        "proc sql; select x, count(*) as n from work.a group by x; quit;",
    );
    clean(
        "SQL106",
        "proc sql; select x from work.a group by x having count(*) > 1; quit;",
    );
}

#[test]
fn sql301_select_star() {
    fires("SQL301", "proc sql; select * from work.a; quit;");
    fires("SQL301", "proc sql; select a.* from work.a; quit;");
    clean("SQL301", "proc sql; select count(*) from work.a; quit;");
    clean(
        "SQL301",
        "proc sql; select x from work.a where exists (select * from work.b); quit;",
    );
}

#[test]
fn sql302_integer_group_or_order() {
    fires("SQL302", "proc sql; select x from work.a group by 1; quit;");
    fires("SQL302", "proc sql; select x from work.a order by 1; quit;");
    clean(
        "SQL302",
        "proc sql; select x from work.a group by x order by x; quit;",
    );
}

#[test]
fn mcr101_nested_macro_definition() {
    fires(
        "MCR101",
        "%macro outer(); %macro inner(); %mend inner; %mend outer;",
    );
    clean(
        "MCR101",
        "%macro outer(); %put x; %mend outer; %macro inner(); %mend inner;",
    );
}

#[test]
fn mcr102_undeclared_macro_variable() {
    fires("MCR102", "%macro test(); %let x = 1; %mend test;");
    clean("MCR102", "%macro test(x); %let x = 1; %mend test;");
    clean("MCR102", "%macro test(); %local x; %let x = 1; %mend test;");
    clean(
        "MCR102",
        "%macro test(); %global x; %let x = 1; %mend test;",
    );
    clean("MCR102", "%macro test(); %let sysdate = 1; %mend test;");
    clean("MCR102", "%macro test(); %let &x = 1; %mend test;");
}

#[test]
fn mcr102_keyword_parameter_defaults_do_not_hide_later_parameters() {
    clean(
        "MCR102",
        "%macro m(a, path=%sysfunc(pathname(packages)), b=0); %let b=1; %mend m;",
    );
    clean(
        "MCR102",
        "%macro loadPackage(cherryPick=, loadAddCnt=0, suppressExec=0, DS2force=0, force=0); %let force=1; %mend loadPackage;",
    );
}

#[test]
fn mcr104_accepts_concat_operator_and_format_alignment_in_symputx_argument() {
    clean(
        "MCR104",
        "%macro m(); data x; call symputX(\"k\", \"P\" !! put(x, hex7. -L), \"L\"); run; %mend m;",
    );
}

#[test]
fn mcr301_mend_name_fix() {
    let result = run("%macro test(); %put x; %mend;", &all_config());
    assert!(has(&result, "MCR301"));
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|d| d.code == "MCR301")
        .unwrap();
    assert_eq!(diagnostic.fixes[0].edits[0].replacement, " test");
    clean("MCR301", "%macro test(); %put x; %mend test;");
}

#[test]
fn mcr302_macro_without_parentheses() {
    fires("MCR302", "%macro test; %put x; %mend test;");
    clean("MCR302", "%macro test(); %put x; %mend test;");
}

#[test]
fn mcr303_unterminated_macro_reference() {
    fires("MCR303", "data x; y=&abc z; run;");
    clean("MCR303", "data x; y=&abc.; run;");
    clean("MCR303", "data x; y=&prefix.01; run;");
    clean("MCR303", "data x; y=&&abc z; run;");
    for function in [
        "%str",
        "%nrstr",
        "%bquote",
        "%nrbquote",
        "%superq",
        "%quote",
        "%nrquote",
        "%unquote",
    ] {
        clean("MCR303", &format!("data x; y={function}(&abc) z; run;"));
    }
    clean("MCR303", "/* &abc */ data x; run;");
}

#[test]
fn mcr303_reports_safe_insert_dot_fix() {
    let src = "data x; y=&abc z; run;";
    let result = run(src, &all_config());
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|d| d.code == "MCR303")
        .expect("MCR303 diagnostic");
    let fix = diagnostic.fixes.first().expect("MCR303 safe fix");
    assert_eq!(fix.applicability, sast_source::FixApplicability::Safe);
    assert_eq!(fix.message, "terminate macro variable reference with '.'");
    assert_eq!(fix.edits.len(), 1);
    let edit = &fix.edits[0];
    assert_eq!(edit.replacement, ".");
    assert_eq!(edit.range.start, edit.range.end);
    let mut fixed = src.to_string();
    fixed.insert(edit.range.start as usize, '.');
    assert!(fixed.contains("y=&abc. z"), "{fixed}");
}

#[test]
fn mcr303_respects_macro_var_trailing_dot_style() {
    let mut config = all_config();
    config.style.macro_var_trailing_dot = false;
    assert!(!has(&run("data x; y=&abc z; run;", &config), "MCR303"));
}

#[test]
fn cmp301_call_depth() {
    fires("CMP301", "data x; y=sum(log(sqrt(abs(round(x))))); run;");
    clean("CMP301", "data x; y=sum(log(sqrt(x))); run;");
    let mut config = all_config();
    config
        .rule_options
        .entry("CMP301".into())
        .or_default()
        .insert("max_depth".into(), RuleOptionValue::Int(1));
    assert!(has(&run("data x; y=sum(abs(x)); run;", &config), "CMP301"));
    config
        .rule_options
        .entry("CMP301".into())
        .or_default()
        .insert("max_depth".into(), RuleOptionValue::Int(9));
    assert!(!has(
        &run("data x; y=sum(log(sqrt(abs(round(x))))); run;", &config),
        "CMP301"
    ));
}

#[test]
fn cmp302_statement_nesting() {
    let flat = "data x; if a then y=1; else if b then y=2; else if c then y=3; else if d then y=4; else if e then y=5; else y=6; run;";
    clean("CMP302", flat);
    fires(
        "CMP302",
        "data x; if a then do; if b then do; if c then do; if d then do; if e then y=1; end; end; end; end; run;",
    );
    clean("CMP302", "data x; if a then do; if b then y=1; end; run;");
}

#[test]
fn cmp303_macro_nesting() {
    fires(
        "CMP303",
        "%macro x(); %if 1 %then %do; %if 1 %then %do; %if 1 %then %do; %if 1 %then %do; %end; %end; %end; %end; %mend x;",
    );
    clean(
        "CMP303",
        "%macro x(); %if 1 %then %put a; %else %if 2 %then %put b; %else %if 3 %then %put c; %else %put d; %mend x;",
    );
}

#[test]
fn cmp304_subquery_depth() {
    fires(
        "CMP304",
        "proc sql; select * from (select * from (select * from (select * from (select * from work.e)))); quit;",
    );
    clean(
        "CMP304",
        "proc sql; select * from (select * from work.d); quit;",
    );
}

#[test]
fn mcr103_symput_and_symputn_are_flagged_in_open_code_and_macros() {
    fires("MCR103", "data x; call symput('a', 1); run;");
    fires("MCR103", "data x; call symputn('a', 1); run;");
    fires(
        "MCR103",
        "%macro m(); data x; call symput('a', 1); run; %mend m;",
    );
    clean("MCR103", "data x; call symputx('a', 1, 'L'); run;");
}

#[test]
fn mcr104_symputx_scope_required_only_inside_macros() {
    fires(
        "MCR104",
        "%macro m(); data x; call symputx('a', 1); run; %mend m;",
    );
    fires(
        "MCR104",
        "%macro m(); data x; call symputx('a', 1, 'X'); run; %mend m;",
    );
    fires(
        "MCR104",
        "%macro m(); data x; call symputx('a', 1, scope); run; %mend m;",
    );
    clean(
        "MCR104",
        "%macro m(); data x; call symputx('a', 1, 'L'); run; %mend m;",
    );
    clean(
        "MCR104",
        "%macro m(); data x; call symputx('a', 1, 'g'); run; %mend m;",
    );
    clean(
        "MCR104",
        "%macro m(); data x; call symputx('a', 1, 'F'); run; %mend m;",
    );
    clean("MCR104", "data x; call symputx('a', 1); run;");
}

#[test]
fn mcr104_nested_macro_and_nested_statement_contexts() {
    fires(
        "MCR104",
        "%macro outer(); %macro inner(); data x; call symputx('a', 1); run; %mend inner; %mend outer;",
    );
    fires(
        "MCR104",
        "%macro m(); data x; if a then call symputx('a', 1); run; %mend m;",
    );
    clean(
        "MCR104",
        "%macro outer(); %macro inner(); data x; call symputx('a', 1, 'L'); run; %mend inner; %mend outer;",
    );
}
