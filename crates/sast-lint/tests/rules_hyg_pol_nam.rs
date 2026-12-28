use sast_lint::*;
use sast_source::{FileId, Severity};
use sast_syntax::{lower_program, parse_program};

fn config() -> LintConfig {
    let mut config = LintConfig::default();
    config
        .select
        .extend(["HYG".to_string(), "POL".to_string(), "NAM".to_string()]);
    config.min_severity = Severity::Info;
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
    let r = run(src, &config());
    assert!(
        has(&r, code),
        "{code} did not fire for {src:?}: {:?}",
        r.diagnostics.iter().map(|d| &d.code).collect::<Vec<_>>()
    );
}
fn clean(code: &str, src: &str) {
    let r = run(src, &config());
    assert!(!has(&r, code), "{code} unexpectedly fired for {src:?}");
}
fn option(id: &str, key: &str, value: RuleOptionValue) -> LintConfig {
    let mut c = config();
    c.rule_options
        .entry(id.into())
        .or_default()
        .insert(key.into(), value);
    c
}

#[test]
fn hyg101_invisible_unicode() {
    fires("HYG101", "data\u{3000}x; run;");
    clean("HYG101", "/* 日本\u{3000}語 */ data x; run;");
    clean("HYG101", "data x; y='日本\u{3000}語'; run;");
    clean("HYG101", "\u{feff}data x; run;");
    let c = option(
        "HYG101",
        "ignore_strings_and_comments",
        RuleOptionValue::Bool(false),
    );
    assert!(has(&run("/* 日本\u{3000}語 */ data x; run;", &c), "HYG101"));
}

#[test]
fn hyg501_trailing_whitespace() {
    let r = run("data x;  \nrun;", &config());
    assert!(has(&r, "HYG501"));
    let d = r.diagnostics.iter().find(|d| d.code == "HYG501").unwrap();
    assert_eq!(d.fixes[0].edits[0].replacement, "");
    clean("HYG501", "data x; datalines; abc  \n;;;;");
    clean("HYG501", "data x; y='abc  \ndef'; run;");
}

#[test]
fn hyg502_leading_tabs() {
    let r = run("data x;\n\ty=1;\nrun;", &config());
    assert!(has(&r, "HYG502"));
    let d = r.diagnostics.iter().find(|d| d.code == "HYG502").unwrap();
    assert_eq!(d.fixes[0].edits[0].replacement, "  ");
    clean("HYG502", "data x; datalines;\n\tabc\n;;;;");
    clean("HYG502", "data x; y='\n\tabc'; run;");
}

#[test]
fn hyg503_mixed_line_endings() {
    let r = run("data x;\r\nrun;\n", &config());
    assert!(has(&r, "HYG503"));
    assert!(
        !r.diagnostics
            .iter()
            .find(|d| d.code == "HYG503")
            .unwrap()
            .fixes
            .is_empty()
    );
    clean("HYG503", "data x;\nrun;\n");
    clean("HYG503", "data x;\r\nrun;\r\n");
}

#[test]
fn hyg504_star_comment() {
    fires("HYG504", "* comment;\ndata x; run;");
    clean("HYG504", "data x; x=a*b; run;");
    clean("HYG504", "data x; x='* not comment;'; run;");
}

#[test]
fn pol101_os_command_execution() {
    fires("POL101", "x 'ls';");
    fires("POL101", "%sysexec ls;");
    fires("POL101", "data x; call system('ls'); run;");
    fires("POL101", "filename f pipe 'ls';");
    clean("POL101", "data x; y=systematic; run;");
}

#[test]
fn pol301_missing_literal() {
    fires("POL301", "data x; x=.; run;");
    clean("POL301", "data x; x=3.14; run;");
    clean("POL301", "data x; set work.a; run;");
    clean("POL301", "data x; format x 8.; run;");
    clean("POL301", "/* x=. */ data x; x='.'; run;");
}

#[test]
fn pol302_non_iso_datetime_formats() {
    fires("POL302", "data x; format dt date9.; run;");
    fires("POL302", "data x; x=put(dt,mmddyy10.); run;");
    fires("POL302", "data x; format dt yymmdd10.; run;");
    clean("POL302", "data x; format dt e8601da.; run;");
    clean("POL302", "data x; format dt is8601dt.; run;");
    clean("POL302", "data x; format x best12.; run;");
    let c = option("POL302", "allow_yymmdd10", RuleOptionValue::Bool(true));
    assert!(has(&run("data x; format dt yymmdd10.; run;", &c), "POL302"));
    assert!(has(&run("data x; format dt date9.; run;", &c), "POL302"));
}

#[test]
fn pol303_proc_sql_policy() {
    fires("POL303", "proc sql; select * from work.a; quit;");
    clean("POL303", "proc print data=x; run;");
}

#[test]
fn pol304_hash_objects() {
    fires("POL304", "data x; declare hash h(); run;");
    fires("POL304", "data x; declare hiter h('x'); run;");
    clean("POL304", "data x; set y; run;");
}

#[test]
fn pol305_prx_calls() {
    fires("POL305", "data x; x=prxparse('s/x/y/',z); run;");
    clean("POL305", "data x; x=parse(z); run;");
}

#[test]
fn pol306_macro_definition_policy() {
    fires("POL306", "%macro x(); %put hi; %mend x;");
    clean("POL306", "%put hi;");
}

#[test]
fn nam301_macro_naming_options() {
    let mut c = option("NAM301", "prefix", RuleOptionValue::String("m_".into()));
    c.rule_options
        .entry("NAM301".into())
        .or_default()
        .insert("suffix".into(), RuleOptionValue::String("_util".into()));
    assert!(has(&run("%macro bad_util(); %mend;", &c), "NAM301"));
    assert!(has(&run("%macro m_bad(); %mend;", &c), "NAM301"));
    assert!(!has(&run("%macro M_GOOD_UTIL(); %mend;", &c), "NAM301"));
    clean("NAM301", "%macro anything(); %mend anything;");
}

#[test]
fn naming_checks_only_literal_declarations_in_the_selected_scope() {
    let src = "%global status_G bad; %macro m(arg); %local _ok tmp&i &name bad; %let other=1; %mend; data x; drop temp; run;";
    for (id, key, value) in [("NAM302", "prefix", "_"), ("NAM303", "suffix", "_g")] {
        clean(id, src);
        let c = option(id, key, RuleOptionValue::String(value.into()));
        let result = run(src, &c);
        let names: Vec<_> = result
            .diagnostics
            .iter()
            .filter(|d| d.code == id)
            .map(|d| d.labels[0].span.range.slice(src))
            .collect();
        assert_eq!(names, ["bad"], "{id}");
    }
}

#[test]
fn readonly_declaration_checks_only_the_name() {
    let c = option("NAM303", "prefix", RuleOptionValue::String("g_".into()));
    assert!(!has(
        &run("%global / readonly g_status=ready;", &c),
        "NAM303"
    ));
    assert!(has(&run("%global / readonly status=ready;", &c), "NAM303"));
}

#[test]
fn pol102_external_network_access() {
    fires("POL102", "proc http url=\"https://example.com\"; run;");
    fires("POL102", "filename f url \"https://example.com\";");
    fires(
        "POL102",
        "filename f ftp \"a.txt\" host=\"ftp.example.com\";",
    );
    fires("POL102", "filename f socket \"example.com:80\";");
    fires("POL102", "filename f email \"a@b.com\";");
    fires("POL102", "filename f sftp \"a.txt\" host=\"example.com\";");
    fires("POL102", "filename f webdav \"x\" host=\"example.com\";");
    fires("POL102", "filename f s3 \"bucket/key\";");
    fires("POL102", "filename f azure \"container/file\";");
    fires("POL102", "filename f gcs \"bucket/key\";");
    clean("POL102", "filename f \"/tmp/a.csv\";");
    clean("POL102", "filename f temp;");
    clean("POL102", "filename f dummy;");
    clean("POL102", "filename f pipe 'ls';");
}

#[test]
fn pol102_allow_localhost_strict_loopback_only() {
    let allow = option("POL102", "allow_localhost", RuleOptionValue::Bool(true));
    assert!(has(
        &run(
            "proc http url=\"http://localhost:8080/api\"; run;",
            &config()
        ),
        "POL102"
    ));
    for source in [
        "proc http url=\"http://localhost:8080/api\"; run;",
        "proc http url=\"http://127.0.0.1/x\"; run;",
        "proc http url=\"http://[::1]:8000/\"; run;",
        "filename f url \"http://localhost:8080/api\";",
        "filename f socket \"localhost:8080\";",
        "filename f socket \"127.0.0.1:8080\";",
        "filename f socket \"[::1]:8080\";",
        "filename f ftp \"a.txt\" host=\"127.0.0.1\";",
        "filename f ftp \"a.txt\" host=\"localhost\";",
        "filename f sftp \"a.txt\" host=\"::1\";",
    ] {
        assert!(
            !has(&run(source, &allow), "POL102"),
            "POL102 unexpectedly fired for {source}"
        );
    }
    for source in [
        "proc http url=\"http://localhost.evil.com/\"; run;",
        "proc http url=\"http://evil.com/localhost\"; run;",
        "proc http url=\"http://127.0.0.1.evil.com/\"; run;",
        "proc http url=\"&endpoint\"; run;",
        "filename f url \"&endpoint\";",
        "filename f socket \"localhost.evil.com:8080\";",
        "filename f ftp \"a.txt\" host=\"localhost.evil.com\";",
    ] {
        assert!(
            has(&run(source, &allow), "POL102"),
            "POL102 did not fire for {source}"
        );
    }
}

#[test]
fn pol102_recursive_filename_and_proc_http_positions() {
    fires(
        "POL102",
        "%macro m(); filename f url \"https://example.com\"; %mend m;",
    );
    fires(
        "POL102",
        "%macro m(); proc http url=\"https://example.com\"; run; %mend m;",
    );
    fires(
        "POL102",
        "data x; filename f url \"https://example.com\"; run;",
    );
}

#[test]
fn pol307_concat_operator_policy() {
    fires("POL307", "data x; y = a || b; run;");
    fires("POL307", "proc sql; select a || b from t; quit;");
    fires("POL307", "%macro m(); data x; y = a || b; run; %mend m;");
    fires(
        "POL307",
        "proc sql; select * from t where a || b = 'x'; quit;",
    );
    fires("POL307", "data x; set t(where=(a || b = 'x')); run;");
    clean("POL307", "data x; y = cats(a, b); run;");
    clean("POL307", "data x; y = \"a || b\"; run;");
    clean("POL307", "/* a || b */ data x; run;");
}

#[test]
fn pol307_sql_concatenation_in_nested_expression_positions() {
    for source in [
        "proc sql; select case when a || b = 'x' then 1 else 0 end from t; quit;",
        "proc sql; select * from a inner join b on a.x || a.y = b.z; quit;",
        "proc sql; select x from (select a || b as x from t); quit;",
        "proc sql; select a || b as x from t order by a || b; quit;",
        "proc sql; update t set x = a || b where c || d = 'x'; quit;",
        "proc sql; insert into t values (a || b); quit;",
    ] {
        assert!(
            has(&run(source, &config()), "POL307"),
            "POL307 did not fire for {source}"
        );
    }
}

#[test]
fn every_builtin_rule_has_default_help() {
    for meta in sast_lint::rules::BUILTIN_METAS {
        assert!(
            sast_lint::rules::default_help(meta.id).is_some(),
            "missing help for {}",
            meta.id
        );
    }
}
