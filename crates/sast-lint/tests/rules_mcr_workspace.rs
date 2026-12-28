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

fn run_workspace(
    target: &str,
    prior_files: &[(FileRole, &str)],
    config: &LintConfig,
) -> LintResult {
    let mut workspace = WorkspaceMacroIndex::new();
    let mut next_id = 0u32;
    for (role, source) in prior_files {
        let file_id = FileId(next_id);
        next_id += 1;
        let parsed = parse_program(file_id, *source);
        workspace.index_file(file_id, *role, source, &parsed.cst);
    }
    let target_id = FileId(next_id);
    let parsed = parse_program(target_id, target);
    workspace.index_file(target_id, FileRole::Target, target, &parsed.cst);
    let ast = lower_program(&parsed.cst);
    lint(
        LintInput {
            file_id: target_id,
            source: target,
            cst: &parsed.cst,
            ast: &ast,
            parse_diagnostics: &parsed.diagnostics,
            analysis: &[],
            workspace: Some(&workspace),
            lexed: None,
        },
        config,
        &RuleRegistry::with_builtin(),
    )
}

fn count(result: &LintResult, code: &str) -> usize {
    result
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == code)
        .count()
}

fn assert_mcr304(src: &str, expected: usize) {
    let result = run(src, &all_config());
    assert_eq!(
        count(&result, "MCR304"),
        expected,
        "source: {src:?}\ndiagnostics: {:?}",
        result
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.code, diagnostic.message.clone()))
            .collect::<Vec<_>>()
    );
}

fn assert_mcr304_workspace(target: &str, prior_files: &[(FileRole, &str)], expected: usize) {
    let result = run_workspace(target, prior_files, &all_config());
    assert_eq!(
        count(&result, "MCR304"),
        expected,
        "target: {target:?}\ndiagnostics: {:?}",
        result
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.code, diagnostic.message.clone()))
            .collect::<Vec<_>>()
    );
}

#[test]
fn mcr304_flags_unused_positional_keyword_and_multiple_params() {
    assert_mcr304("%macro m(x); data a; y=1; run; %mend m;", 1);
    assert_mcr304("%macro m(a, b=default_val); data x; y=&a; run; %mend m;", 1);
    assert_mcr304("%macro m(a, b, c); data x; y=1; run; %mend m;", 3);
}

#[test]
fn mcr304_accepts_direct_macro_variable_usage_forms() {
    for (body, expected) in [
        ("%let z=&p;", 0),
        ("%let z=&p.;", 0),
        ("%let z=&&p;", 0),
        ("%let z=&&p.;", 0),
        ("%let z=\"prefix_&p._suffix\";", 0),
        ("%let z=%superq(p);", 0),
        ("%let z=%symexist(p);", 0),
        ("%let z=%symglobl(p);", 0),
        ("%let z=%symlocal(p);", 0),
        ("%symdel p;", 0),
        ("data x; y=symget('p'); run;", 0),
        ("data x; y=symgetn(\"p\"); run;", 0),
        ("%let z=%sysfunc(symget(p));", 0),
        ("data x; y=resolve('&p'); run;", 0),
        ("data x; y=dosubl('data x; y=&p; run;'); run;", 0),
    ] {
        let src = format!("%macro m(p); {body} %mend m;");
        assert_mcr304(&src, expected);
    }
}

#[test]
fn mcr304_parameter_default_references_count_as_usage() {
    assert_mcr304("%macro m(a, b=&a); %let z=&b; %mend m;", 0);
    assert_mcr304("%macro m(a, b=default_val); %let z=&a; %mend m;", 1);
}

#[test]
fn mcr304_comments_and_single_quoted_strings_do_not_count_as_usage() {
    for body in ["/* &p */", "* &p;", "%* &p;", "data x; y='&p'; run;"] {
        let src = format!("%macro m(p); {body} %mend m;");
        assert_mcr304(&src, 1);
    }
}

#[test]
fn mcr304_skips_dynamic_escape_hatches() {
    for body in [
        "%include 'x.sas';",
        "%let z=&&var&i;",
        "%let z=&&&x;",
        "data x; y=symget(dyn_var); run;",
        "data x; y=resolve(dyn_expr); run;",
        "%let z=%superq(&var);",
        "%put _local_;",
        "%put _all_;",
        "proc sql; select * from sashelp.vmacro; quit;",
        "proc sql; select * from dictionary.macros; quit;",
    ] {
        let src = format!("%macro m(p); {body} %mend m;");
        assert_mcr304(&src, 0);
    }
    assert_mcr304("%macro m(p) / parmbuff; %let z=1; %mend m;", 0);
    assert_mcr304("%macro m(p) / store parmbuff; %put &syspbuff; %mend m;", 0);
}

#[test]
fn mcr304_single_quoted_symget_does_not_count_as_macro_reference() {
    assert_mcr304("%macro m(p); data x; y = symget('&p'); run; %mend m;", 1);
}

#[test]
fn mcr304_same_file_call_graph_tracks_implicit_reads() {
    let src = "%macro inner(); %let z=&x; %mend inner; %macro outer(x); %inner() %mend outer;";
    assert_mcr304(src, 0);
}

#[test]
fn mcr304_transitive_two_level_call_graph_tracks_reads() {
    let src = "%macro leaf(); %let z=&x; %mend leaf; %macro middle(); %leaf() %mend middle; %macro outer(x); %middle() %mend outer;";
    assert_mcr304(src, 0);
}

#[test]
fn mcr304_shadowed_callee_param_does_not_count_as_caller_read() {
    let src = "%macro inner(x); %let z=&x; %mend inner; %macro outer(x); %inner() %mend outer;";
    assert_mcr304(src, 1);
}

#[test]
fn mcr304_shadowed_callee_local_does_not_count_as_caller_read() {
    let src =
        "%macro inner(); %local x; %let z=&x; %mend inner; %macro outer(x); %inner() %mend outer;";
    assert_mcr304(src, 1);
}

#[test]
fn mcr304_multi_file_call_graph_tracks_context_helper() {
    let inner = "%macro inner(); %let z=&x; %mend inner;";
    let target = "%macro outer(x); %inner() %mend outer;";
    assert_mcr304_workspace(target, &[(FileRole::Context, inner)], 0);
}

#[test]
fn mcr304_dynamic_callee_is_opaque_to_caller() {
    let src =
        "%macro inner(); %include 'x.sas'; %mend inner; %macro outer(x); %inner() %mend outer;";
    assert_mcr304(src, 0);
    let mut config = all_config();
    config
        .rule_options
        .entry("MCR304".into())
        .or_default()
        .insert("skip_on_macro_calls".into(), RuleOptionValue::Bool(false));
    let result = run(src, &config);
    assert_eq!(count(&result, "MCR304"), 1);
}

#[test]
fn mcr304_mutual_recursion_terminates() {
    let src = "%macro aa(); %bb() %mend aa; %macro bb(); %aa() %mend bb; %macro outer(x); %aa() %mend outer;";
    assert_mcr304(src, 1);
}

#[test]
fn mcr304_unresolved_call_skip_option() {
    let src = "%macro outer(x); %unknown_macro() %mend outer;";
    assert_mcr304(src, 0);
    let mut config = all_config();
    config
        .rule_options
        .entry("MCR304".into())
        .or_default()
        .insert("skip_on_macro_calls".into(), RuleOptionValue::Bool(false));
    let result = run(src, &config);
    assert_eq!(count(&result, "MCR304"), 1);
}

#[test]
fn mcr304_ambiguous_callee_is_opaque() {
    let src = "%macro inner(); %let z=&x; %mend inner; %macro inner(); %let z=&x; %mend inner; %macro outer(x); %inner() %mend outer;";
    assert_mcr304(src, 0);
    let mut config = all_config();
    config
        .rule_options
        .entry("MCR304".into())
        .or_default()
        .insert("skip_on_macro_calls".into(), RuleOptionValue::Bool(false));
    let result = run(src, &config);
    assert_eq!(count(&result, "MCR304"), 1);
}

#[test]
fn mcr105_same_file_duplicate_reports_second_with_secondary_first() {
    let result = run(
        "%macro foo; %mend foo; %macro foo; %mend foo;",
        &all_config(),
    );
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "MCR105")
        .expect("MCR105 should fire");
    assert_eq!(count(&result, "MCR105"), 1);
    assert_eq!(diagnostic.labels.len(), 2);
    assert!(diagnostic.labels[0].span.range.start > diagnostic.labels[1].span.range.start);
}

#[test]
fn mcr105_multi_file_target_duplicate_reports_later_target_only() {
    let a = "%macro foo; %mend foo;";
    let b = "%macro foo; %mend foo;";
    let result = run_workspace(b, &[(FileRole::Target, a)], &all_config());
    assert_eq!(count(&result, "MCR105"), 1);
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "MCR105")
        .unwrap();
    assert_eq!(diagnostic.labels[0].span.file_id, FileId(1));
    assert_eq!(diagnostic.labels[1].span.file_id, FileId(0));
}

#[test]
fn mcr105_target_context_duplicate_reports_target_with_context_secondary() {
    let lib = "%macro foo; %mend foo;";
    let main = "%macro foo; %mend foo;";
    let result = run_workspace(main, &[(FileRole::Context, lib)], &all_config());
    assert_eq!(count(&result, "MCR105"), 1);
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "MCR105")
        .unwrap();
    assert_eq!(diagnostic.labels[0].span.file_id, FileId(1));
    assert_eq!(diagnostic.labels[1].span.file_id, FileId(0));
}

#[test]
fn mcr105_context_context_duplicate_is_ambiguous_but_not_reported_on_target() {
    let lib1 = "%macro foo; %mend foo;";
    let lib2 = "%macro foo; %mend foo;";
    let target = "%macro bar(x); %foo() %mend bar;";
    let result = run_workspace(
        target,
        &[(FileRole::Context, lib1), (FileRole::Context, lib2)],
        &all_config(),
    );
    assert_eq!(count(&result, "MCR105"), 0);
    assert_eq!(count(&result, "MCR304"), 0);

    let mut workspace = WorkspaceMacroIndex::new();
    for (id, source) in [lib1, lib2].iter().enumerate() {
        let file_id = FileId(id as u32);
        let parsed = parse_program(file_id, *source);
        workspace.index_file(file_id, FileRole::Context, source, &parsed.cst);
    }
    assert!(workspace.is_ambiguous("foo"));
    assert!(workspace.unique_def("foo").is_none());
}

fn analyze_one(src: &str) -> MacroDefSummary {
    let parsed = parse_program(FileId(0), src);
    let def = parsed
        .cst
        .items
        .iter()
        .find_map(|item| match item {
            sast_syntax::ProgramItemCst::MacroDef(def) => Some(def),
            _ => None,
        })
        .expect("top-level macro definition");
    let lexed = sast_syntax::lex(FileId(0), src, sast_syntax::LexerMode::Program);
    analyze_macro_def(FileId(0), FileRole::Target, src, def, &lexed)
}

#[test]
fn workspace_analyzer_extracts_params_locals_uses_free_vars_and_calls() {
    let summary = analyze_one(
        "%macro outer(Alphas, beta=&alphas, unused=1);\n%local hidden;\n%let z=&beta;\n%let h=&hidden;\n%let g=&globalvar;\n%helper()\n%mend outer;",
    );
    assert_eq!(
        summary
            .params
            .iter()
            .map(|param| param.name.as_str())
            .collect::<Vec<_>>(),
        ["alphas", "beta", "unused"]
    );
    assert!(summary.local_vars.contains("hidden"));
    assert!(summary.local_vars.contains("alphas"));
    assert!(summary.used_vars.contains("alphas"));
    assert!(summary.used_vars.contains("beta"));
    assert!(summary.used_vars.contains("hidden"));
    assert!(summary.used_vars.contains("globalvar"));
    assert!(summary.free_vars.contains("globalvar"));
    assert!(!summary.free_vars.contains("hidden"));
    assert!(summary.called_macros.contains("helper"));
    assert!(!summary.has_dynamic_escape);
}

#[test]
fn workspace_analyzer_marks_dynamic_escape_shapes() {
    for (body, dynamic) in [
        ("%let z=&&var.&i;", true),
        ("%let z=&&var.;", false),
        ("%let z=\"&&var&i\";", true),
        ("%let z=\"&&var.\";", false),
        ("data x; y=symget(\"&name\"); run;", true),
        ("data x; y=symget('&name'); run;", false),
        ("%put _user_;", true),
        ("%symdel &victim;", true),
    ] {
        let src = format!("%macro m(p); {body} %mend m;");
        let summary = analyze_one(&src);
        assert_eq!(
            summary.has_dynamic_escape, dynamic,
            "body {body:?}: {summary:?}"
        );
    }
    let single_quoted = analyze_one("%macro m(p); data x; y=symget('&p'); run; %mend m;");
    assert!(!single_quoted.used_vars.contains("p"));
    let direct_name = analyze_one("%macro m(p); data x; y=symget('p'); run; %mend m;");
    assert!(direct_name.used_vars.contains("p"));
}

#[test]
fn workspace_token_indexing_matches_legacy_indexing_and_supports_remove_file() {
    let source = "%macro alpha(x); %let y=&x; %mend alpha; %macro beta; %alpha(1) %mend beta;";
    let file_id = FileId(42);
    let lexed = sast_syntax::lex(file_id, source, sast_syntax::LexerMode::Program);
    let parsed = sast_syntax::parse_program_with_lexed(
        file_id,
        source,
        &lexed,
        sast_syntax::ParseOptions::default(),
    );

    let mut legacy = WorkspaceMacroIndex::new();
    legacy.index_file(file_id, FileRole::Target, source, &parsed.cst);
    let mut reused = WorkspaceMacroIndex::new();
    reused.index_file_with_tokens(file_id, FileRole::Target, source, &parsed.cst, &lexed);

    let legacy_names = legacy
        .all_defs()
        .map(|def| (def.name.clone(), def.params.len(), def.free_vars.len()))
        .collect::<Vec<_>>();
    let reused_names = reused
        .all_defs()
        .map(|def| (def.name.clone(), def.params.len(), def.free_vars.len()))
        .collect::<Vec<_>>();
    assert_eq!(reused_names, legacy_names);
    assert_eq!(reused.defs_for_file(file_id).len(), 2);

    reused.remove_file(file_id);
    assert_eq!(reused.defs_for_file(file_id).len(), 0);
    assert_eq!(reused.all_defs().count(), 0);
}
