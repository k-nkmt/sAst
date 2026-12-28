use sast_lint::*;
use sast_source::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, FileId, Fix, FixApplicability, Label,
    Severity, TextEdit, TextRange, TextSpan,
};
use sast_syntax::{lower_program, parse_program};

fn config() -> LintConfig {
    let mut config = LintConfig {
        preset: Preset::None,
        min_severity: Severity::Info,
        ..LintConfig::default()
    };
    config.select.push("FMT".into());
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
    let result = run(src, &config());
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
    let result = run(src, &config());
    assert!(!has(&result, code), "{code} unexpectedly fired for {src:?}");
}
fn style(mut update: impl FnMut(&mut sast_lint::formatter::StyleConfig)) -> LintConfig {
    let mut config = config();
    update(&mut config.style);
    config
}

#[test]
fn fmt501_indentation() {
    fires("FMT501", "data x;\nset y;\nrun;");
    clean("FMT501", "data x;\n  set y;\nrun;");
    clean("FMT501", "data x; datalines;\nabc\n;;;;");
}

#[test]
fn fmt502_line_length() {
    let mut c = config();
    c.style.line_length = 20;
    assert!(has(
        &run("data x; x = 'aaaaaaaaaaaaaaaaaaaaaaaa'; run;", &c),
        "FMT502"
    ));
    assert!(!has(&run("data x; run;", &c), "FMT502"));
    assert!(!has(
        &run("data x; datalines; aaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n;;;;", &c),
        "FMT502"
    ));
}

#[test]
fn fmt503_keyword_case_role_confirmed_only() {
    let result = run("DATA x;\nSET y;\nRUN;", &config());
    let count = result
        .diagnostics
        .iter()
        .filter(|d| d.code == "FMT503")
        .count();
    assert_eq!(count, 3);
    clean("FMT503", "data x;\nset y;\nrun;");
    let sql = run("proc sql; SELECT USUBJID FROM WORK.ADSL; quit;", &config());
    let labels = sql
        .diagnostics
        .iter()
        .filter(|d| d.code == "FMT503")
        .map(|d| d.labels[0].span.range)
        .collect::<Vec<_>>();
    let src = "proc sql; SELECT USUBJID FROM WORK.ADSL; quit;";
    let fixed_words = labels.iter().map(|r| r.slice(src)).collect::<Vec<_>>();
    assert!(fixed_words.contains(&"SELECT"));
    assert!(fixed_words.contains(&"FROM"));
    assert!(!fixed_words.contains(&"USUBJID"));
    assert!(!fixed_words.contains(&"WORK"));
    assert!(!fixed_words.contains(&"ADSL"));
    clean("FMT503", "proc sgplot data=x; series x=a y=b; run;");
}

#[test]
fn fmt504_binary_operator_spacing_both_settings() {
    let one = style(|s| s.binary_op_spaces = 1);
    assert!(has(&run("data x; x=1+2; run;", &one), "FMT504"));
    assert!(!has(&run("data x; x = 1 + 2; run;", &one), "FMT504"));
    let zero = style(|s| s.binary_op_spaces = 0);
    assert!(has(&run("data x; x = 1 + 2; run;", &zero), "FMT504"));
    assert!(!has(&run("data x; x=1+2; run;", &zero), "FMT504"));
    assert!(!has(&run("data x; x = -1; run;", &one), "FMT504"));
}

#[test]
fn fmt505_option_equals_spacing_both_settings() {
    let one = style(|s| s.option_eq_spaces = 1);
    assert!(has(&run("data x; set a(keep=x); run;", &one), "FMT505"));
    assert!(!has(&run("data x; set a(keep = x); run;", &one), "FMT505"));
    let zero = config();
    assert!(has(&run("data x; set a(keep = x); run;", &zero), "FMT505"));
    assert!(!has(&run("data x; set a(keep=x); run;", &zero), "FMT505"));
}

#[test]
fn fmt506_comma_and_parenthesis_spacing() {
    let one = config();
    assert!(has(&run("data x; x=sum(a,b); run;", &one), "FMT506"));
    assert!(!has(&run("data x; x=sum(a, b); run;", &one), "FMT506"));
    let zero = style(|s| {
        s.comma_after_spaces = 0;
        s.paren_inner_spaces = 1;
    });
    assert!(has(&run("data x; x=sum(a, b); run;", &zero), "FMT506"));
    assert!(!has(&run("data x; x=sum( a,b ); run;", &zero), "FMT506"));
}

#[test]
fn fmt507_blank_line_between_steps() {
    fires("FMT507", "data x; run;\ndata y; run;");
    fires("FMT507", "data x; run;\n\n\ndata y; run;");
    clean("FMT507", "data x; run;\n\ndata y; run;");
}

#[test]
fn fmt507_separates_completed_steps_from_global_statements_only() {
    let mut c = config();
    c.select = vec!["FMT507".into()];
    let source = concat!(
        "data work.a;\nrun;\ntitle1 'Report';\ntitle2 'Details';\nfootnote 'Draft';\n",
        "proc print data=work.a;\nrun;\n%let a=1;\n%let b=2;\n",
        "proc sql;\nquit;\n\n\noptions nodate;\nproc means data=work.a;\nrun;\n",
    );
    let expected = source
        .replace("run;\ntitle1", "run;\n\ntitle1")
        .replace("quit;\n\n\noptions", "quit;\n\noptions");
    let result = apply_fixes(source, FileId(0), FixMode::SafeOnly, 10, |s| {
        run(s, &c).diagnostics
    });
    assert_eq!(result.output, expected);
    assert!(!has(&run(&result.output, &c), "FMT507"));
    clean("FMT507", "%macro m;\n%mend m;\ntitle 'Report';");
}

#[test]
fn fmt507_preserves_comments_and_macro_indentation() {
    let mut c = config();
    c.select = vec!["FMT507".into()];
    for (gap, expected) in [
        ("\n  ", "\n\n  "),
        ("\n  /* next */\n  ", "\n\n  /* next */\n  "),
        (" /* previous */\n  ", " /* previous */\n\n  "),
        (
            " /* previous */\n  * next;\n  ",
            " /* previous */\n\n  * next;\n  ",
        ),
        ("\r\n\r\n\r\n  %* next;\r\n  ", "\r\n\r\n  %* next;\r\n  "),
        ("\n  /* previous */\n\n  ", "\n  /* previous */\n\n  "),
        ("\n  %let x=1;\n  ", "\n  %let x=1;\n  "),
        ("\n  /* sast-fmt-off */\n  ", "\n  /* sast-fmt-off */\n  "),
    ] {
        let program = |gap: &str| {
            format!(
                "%macro m;\n  data work.a;\n  run;{gap}proc print data=work.a;\n  run;\n%mend m;"
            )
        };
        let result = apply_fixes(&program(gap), FileId(0), FixMode::SafeOnly, 10, |s| {
            run(s, &c).diagnostics
        });
        assert_eq!(result.output, program(expected), "gap: {gap:?}");
        assert!(!has(&run(&result.output, &c), "FMT507"));
    }
}

#[test]
fn fmt508_operator_notation_and_macro_independence() {
    let symbol = style(|s| {
        s.comparison_style = sast_lint::formatter::OperatorStyle::Symbol;
        s.macro_comparison_style = sast_lint::formatter::OperatorStyle::Mnemonic;
    });
    assert!(has(
        &run("data x; if a eq 1 then y=1; run;", &symbol),
        "FMT508"
    ));
    assert!(!has(
        &run("%macro m; %if &a ne 1 %then %do; %end; %mend m;", &symbol),
        "FMT508"
    ));
    let mnemonic = style(|s| s.comparison_style = sast_lint::formatter::OperatorStyle::Mnemonic);
    assert!(has(
        &run("data x; if a = 1 then y=1; run;", &mnemonic),
        "FMT508"
    ));
    let preserve = style(|s| s.comparison_style = sast_lint::formatter::OperatorStyle::Preserve);
    assert!(!has(
        &run("data x; if a eq 1 then y=1; run;", &preserve),
        "FMT508"
    ));
}

#[test]
fn fmt509_multiple_statements_one_line() {
    fires("FMT509", "data x; x=1; y=2;\nrun;");
    clean("FMT509", "data x;\nx=1;\ny=2;\nrun;");
    clean("FMT509", "data x;\nif x then y=1;\nrun;");
    clean("FMT509", "data x;\nx='a;b';\nrun;");
}

#[test]
fn fmt510_if_then_layout() {
    let always = style(|s| s.if_then_newline = sast_lint::formatter::IfThenNewline::Always);
    assert!(has(&run("data x; if a then b=1; run;", &always), "FMT510"));
    assert!(!has(
        &run("data x; if a then\n  b=1; run;", &always),
        "FMT510"
    ));
    let auto = config();
    assert!(!has(&run("data x; if a then b=1; run;", &auto), "FMT510"));
    let preserve = style(|s| s.if_then_newline = sast_lint::formatter::IfThenNewline::Preserve);
    assert!(!has(
        &run("data x; if a then b=1; run;", &preserve),
        "FMT510"
    ));
}

#[test]
fn fmt511_sql_select_layout() {
    let one = style(|s| s.sql_clause_layout = sast_lint::formatter::SqlClauseLayout::OneColPerLine);
    assert!(has(
        &run("proc sql; select a, b from work.x; quit;", &one),
        "FMT511"
    ));
    assert!(!has(
        &run("proc sql; select a,\n b from work.x; quit;", &one),
        "FMT511"
    ));
    let compact = style(|s| s.sql_clause_layout = sast_lint::formatter::SqlClauseLayout::Compact);
    assert!(!has(
        &run("proc sql; select a, b from work.x; quit;", &compact),
        "FMT511"
    ));
    assert!(has(
        &run("proc sql; select a, b, c, d from work.x; quit;", &compact),
        "FMT511"
    ));
    let preserve = style(|s| s.sql_clause_layout = sast_lint::formatter::SqlClauseLayout::Preserve);
    assert!(!has(
        &run("proc sql; select a, b from work.x; quit;", &preserve),
        "FMT511"
    ));
}

#[test]
fn fmt_shared_guards_fmt_off_and_aligned_blocks() {
    clean(
        "FMT503",
        "/* sast-fmt-off */\nDATA x;\nSET y;\n/* sast-fmt-on */\nrun;",
    );
    let aligned = "data x;\n     if a = 0  then b = 1 ;\nelse if a = 10 then b = 2 ;\nrun;";
    for code in ["FMT501", "FMT504", "FMT510"] {
        clean(code, aligned);
    }
    let mut off = config();
    off.style.preserve_aligned_blocks = false;
    let _ = run(aligned, &off);
}

fn lint_text(source: &str) -> Vec<Diagnostic> {
    let parsed = parse_program(FileId(0), source);
    let ast = lower_program(&parsed.cst);
    let mut config = LintConfig {
        preset: Preset::None,
        min_severity: Severity::Info,
        fail_on: FailOn::Never,
        ..LintConfig::default()
    };
    config.select.extend([
        "DAT101".into(),
        "SQL102".into(),
        "MCR301".into(),
        "HYG501".into(),
        "HYG502".into(),
        "FMT503".into(),
        "FMT504".into(),
    ]);
    lint(
        LintInput {
            file_id: FileId(0),
            source,
            cst: &parsed.cst,
            ast: &ast,
            parse_diagnostics: &parsed.diagnostics,
            analysis: &[],
            workspace: None,
            lexed: None,
        },
        &config,
        &RuleRegistry::with_builtin(),
    )
    .diagnostics
}

#[test]
fn fixer_converges_real_safe_fixes() {
    let source = "%macro m; %put hi; %mend;\nproc sql; select a from work.x; run;\nDATA x;  \n\tx = \"a\"eq\"b\";\nRUN;";
    let outcome = apply_fixes(source, FileId(0), FixMode::SafeOnly, 10, lint_text);
    assert!(outcome.applied_fixes >= 4, "{outcome:?}");
    assert!(!outcome.output.contains("\"a\"eq\""));
    assert!(outcome.output.contains("%mend m"));
    assert!(outcome.output.contains("quit;"));
    assert!(!outcome.output.contains("DATA"));
    assert!(!outcome.output.lines().next().unwrap().ends_with(' '));
    assert!(!outcome.output.contains('\t'));
    assert!(
        !outcome.remaining_diagnostics.iter().any(|d| matches!(
            d.code,
            "DAT101" | "SQL102" | "MCR301" | "HYG501" | "HYG502" | "FMT503"
        )),
        "{:?}",
        outcome
            .remaining_diagnostics
            .iter()
            .map(|d| d.code)
            .collect::<Vec<_>>()
    );
}

fn synthetic_diag(
    origin: DiagnosticOrigin,
    applicability: FixApplicability,
    range: TextRange,
    replacement: &str,
) -> Diagnostic {
    let mut diagnostic =
        Diagnostic::with_severity("TST001", DiagnosticCategory::Lint, Severity::Note, "test");
    diagnostic.origin = origin;
    diagnostic
        .labels
        .push(Label::primary(TextSpan::raw(FileId(0), range), ""));
    diagnostic.fixes.push(Fix {
        message: "fix".into(),
        applicability,
        edits: vec![TextEdit {
            file_id: FileId(0),
            range,
            replacement: replacement.into(),
        }],
    });
    diagnostic
}

#[test]
fn fixer_origin_and_applicability_safety() {
    let expanded = synthetic_diag(
        DiagnosticOrigin::Expanded,
        FixApplicability::Safe,
        TextRange::new(0, 1),
        "z",
    );
    let outcome = apply_fixes("abc", FileId(0), FixMode::SafeOnly, 3, |_| {
        vec![expanded.clone()]
    });
    assert_eq!(outcome.output, "abc");
    assert_eq!(outcome.applied_fixes, 0);

    let unsafe_fix = synthetic_diag(
        DiagnosticOrigin::Raw,
        FixApplicability::Unsafe,
        TextRange::new(0, 1),
        "z",
    );
    let safe_only = apply_fixes("abc", FileId(0), FixMode::SafeOnly, 3, |_| {
        vec![unsafe_fix.clone()]
    });
    assert_eq!(safe_only.output, "abc");
    let emitted = std::sync::atomic::AtomicBool::new(true);
    let unsafe_too = apply_fixes("abc", FileId(0), FixMode::SafeAndUnsafe, 1, |_| {
        if emitted.swap(false, std::sync::atomic::Ordering::Relaxed) {
            vec![unsafe_fix.clone()]
        } else {
            Vec::new()
        }
    });
    assert_eq!(unsafe_too.output, "zbc");
}

#[test]
fn fixer_conflicting_edits_do_not_corrupt_utf8() {
    let first = synthetic_diag(
        DiagnosticOrigin::Raw,
        FixApplicability::Safe,
        TextRange::new(0, 1),
        "z",
    );
    let second = synthetic_diag(
        DiagnosticOrigin::Raw,
        FixApplicability::Safe,
        TextRange::new(0, 2),
        "zz",
    );
    let outcome = apply_fixes("ab日本", FileId(0), FixMode::SafeOnly, 1, move |_| {
        vec![first.clone(), second.clone()]
    });
    assert!(outcome.output.is_char_boundary(0));
    assert!(outcome.output.contains("日本"));
    assert_eq!(outcome.applied_fixes, 1);

    let bad = synthetic_diag(
        DiagnosticOrigin::Raw,
        FixApplicability::Safe,
        TextRange::new(1, 2),
        "x",
    );
    let outcome = apply_fixes("日本", FileId(0), FixMode::SafeOnly, 1, move |_| {
        vec![bad.clone()]
    });
    assert_eq!(outcome.output, "日本");
    assert_eq!(outcome.applied_fixes, 0);
}

#[test]
fn fixer_overlapping_edits_can_resolve_across_passes() {
    let overlapping_a = synthetic_diag(
        DiagnosticOrigin::Raw,
        FixApplicability::Safe,
        TextRange::new(0, 1),
        "z",
    );
    let overlapping_b = synthetic_diag(
        DiagnosticOrigin::Raw,
        FixApplicability::Safe,
        TextRange::new(0, 2),
        "zz",
    );
    let outcome = apply_fixes("ab", FileId(0), FixMode::SafeOnly, 3, |text| {
        if text == "ab" {
            vec![overlapping_a.clone(), overlapping_b.clone()]
        } else if text == "zb" {
            vec![overlapping_b.clone()]
        } else {
            Vec::new()
        }
    });
    assert_eq!(outcome.output, "zz");
    assert_eq!(outcome.applied_fixes, 2);
    assert_eq!(outcome.passes, 2);
}

#[test]
fn fmt508_macro_indirect_reference_ampersands_are_not_logical_operators() {
    clean(
        "FMT508",
        "%macro m; %if &&var ne 1 %then %put x; %mend m;\n",
    );
}

#[test]
fn fmt510_offers_safe_fix_for_then_branch() {
    let config = style(|s| s.if_then_newline = sast_lint::formatter::IfThenNewline::Always);
    let result = run("data x;\n  if a then b=1;\nrun;", &config);
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|d| d.code == "FMT510")
        .unwrap();
    let fix = diagnostic
        .fixes
        .iter()
        .find(|fix| fix.applicability == FixApplicability::Safe)
        .unwrap();
    let edit = &fix.edits[0];
    let mut output = "data x;\n  if a then b=1;\nrun;".to_string();
    output.replace_range(
        edit.range.start as usize..edit.range.end as usize,
        &edit.replacement,
    );
    assert_eq!(output, "data x;\n  if a then\n    b=1;\nrun;");
    assert!(!has(&run(&output, &config), "FMT510"));
    let comment = run("data x;\n  if a then /* keep */ b=1;\nrun;", &config);
    assert!(
        comment
            .diagnostics
            .iter()
            .filter(|d| d.code == "FMT510")
            .all(|d| d.fixes.is_empty())
    );
}

#[test]
fn fmt508_detects_all_not_equal_spellings() {
    for op in ["~=", "¬="] {
        assert!(
            has(
                &run(&format!("data x; if a {op} 1 then b=1; run;"), &config()),
                "FMT508"
            ),
            "{op}"
        );
    }
}

#[test]
fn fmt_preset_rule_matrix() {
    let registry = RuleRegistry::with_builtin();
    for (preset, enabled) in [
        (
            Preset::Default,
            vec!["FMT501", "FMT502", "FMT507", "FMT508", "FMT509"],
        ),
        (
            Preset::Clarity,
            vec!["FMT501", "FMT502", "FMT507", "FMT508", "FMT509"],
        ),
        (
            Preset::Efficiency,
            vec!["FMT501", "FMT502", "FMT507", "FMT508"],
        ),
    ] {
        let config = LintConfig {
            preset,
            ..LintConfig::default()
        };
        for id in 501..=511 {
            let code = format!("FMT{id}");
            let meta = registry.get(&code).unwrap().meta();
            assert_eq!(
                config.resolve_rule_severity(meta) != RuleSeverity::Off,
                enabled.contains(&code.as_str()),
                "{preset:?} {code}"
            );
        }
    }
}

#[test]
fn fmt501_accepts_sql_continuation_indentation() {
    let sql = "proc sql;\n  create table work.summary as\n  select\n    a.region,\n    count(*) as n\n  from work.source as a\n  group by a.region;\nquit;\n";
    clean("FMT501", sql);
    fires("FMT501", "proc sql;\nselect * from work.source;\nquit;\n");
    fires(
        "FMT501",
        "proc sql;\n  select a,\nb from work.source;\nquit;\n",
    );
}

#[test]
fn shared_formatter_keeps_word_operators_separate_and_respects_disabled_rules() {
    let mut c = config();
    c.select = vec!["FMT504".into()];
    c.style.binary_op_spaces = 0;
    let src = "DATA work.x;\n  if x eq 1 and y > 0 then z = 1;\nRUN;\n";
    let result = apply_fixes(src, FileId(0), FixMode::SafeOnly, 10, |s| {
        run(s, &c).diagnostics
    });
    assert_eq!(
        result.output,
        "DATA work.x;\n  if x eq 1 and y>0 then z=1;\nRUN;\n"
    );
    assert!(!has(&run(&result.output, &c), "FMT504"));
}

#[test]
fn shared_layout_fixes_sql_and_long_lines_in_one_run() {
    let c = style(|s| s.sql_clause_layout = sast_lint::formatter::SqlClauseLayout::OneColPerLine);
    let src = format!(
        "data work.x; {}run;\r\nproc sql; select a, b from work.x; quit;\r\n",
        "x=1; ".repeat(15)
    );
    let fix = |src: &str| {
        apply_fixes(src, FileId(0), FixMode::SafeOnly, 10, |s| {
            run(s, &c).diagnostics
        })
    };
    let out = fix(&src).output;
    assert!(out.contains("select a,\r\n"), "{out:?}");
    assert_eq!(out.matches("x = 1;\r\n").count(), 15);
    assert!(!out.replace("\r\n", "").contains('\n'));
    assert_eq!(fix(&out).output, out);
}

#[test]
fn safe_fix_rejects_new_syntax_errors() {
    let result = apply_fixes("ok", FileId(0), FixMode::SafeOnly, 10, |s| {
        if s == "ok" {
            vec![synthetic_diag(
                DiagnosticOrigin::Raw,
                FixApplicability::Safe,
                TextRange::new(0, 2),
                "(",
            )]
        } else {
            vec![Diagnostic::with_severity(
                "SAS-SYN-001",
                DiagnosticCategory::Syntax,
                Severity::Error,
                "missing delimiter",
            )]
        }
    });
    assert_eq!(result.output, "ok");
    assert_eq!(result.applied_fixes, 0);
}
