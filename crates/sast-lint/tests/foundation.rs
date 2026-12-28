use sast_lint::*;
use sast_source::{Diagnostic, DiagnosticCategory, FileId, Severity};
use sast_syntax::{lower_program, parse_program};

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
#[test]
fn registry_contains_builtins_and_validates_custom_ids() {
    let mut registry = RuleRegistry::with_builtin();
    assert!(registry.get("DAT001").is_some());
    assert!(registry.prefixes().contains(&"DAT"));
    assert!(
        registry
            .register(Box::new(sast_lint::rules::BuiltinRule(
                registry.get("DAT001").unwrap().meta()
            )))
            .is_err()
    );
}
#[test]
fn representative_domain_rules_fire_and_negative_input_is_clean() {
    let cfg = LintConfig::default();
    let result = run("data x; y = 1 / 0; if x then; run;", &cfg);
    assert!(has(&result, "DAT001"));
    assert!(has(&result, "DAT002"));
    let clean = run("data x; y = 1 / 2; run;", &cfg);
    assert!(!has(&clean, "DAT001"));
}
#[test]
fn suppression_next_line_and_disable_file_work() {
    let cfg = LintConfig::default();
    let result = run(
        "/* sast-disable-next-line DAT001 */\ndata x; y = 1 / 0; run;",
        &cfg,
    );
    assert!(!has(&result, "DAT001"));
    let result = run("/* sast-disable-file */\ndata x; y = 1 / 0; run;", &cfg);
    assert!(!has(&result, "DAT001"));
}
#[test]
fn external_semantic_diagnostics_integrate_with_overrides() {
    let src = "data x; run;";
    let parsed = parse_program(FileId(0), src);
    let ast = lower_program(&parsed.cst);
    let sem = Diagnostic::warning("SAS-SEM-001", DiagnosticCategory::Semantic, "sem")
        .with_primary_label(
            sast_source::TextSpan::raw(FileId(0), sast_source::TextRange::new(0, 1)),
            "x",
        );
    let cfg = LintConfig {
        min_severity: Severity::Warning,
        ..LintConfig::default()
    };
    let input = LintInput {
        file_id: FileId(0),
        source: src,
        cst: &parsed.cst,
        ast: &ast,
        parse_diagnostics: &parsed.diagnostics,
        analysis: &[sem],
        workspace: None,
        lexed: None,
    };
    let result = lint(input, &cfg, &RuleRegistry::with_builtin());
    assert!(result.diagnostics.iter().any(|d| d.code == "SAS-SEM-001"));
}
#[test]
fn min_severity_and_fail_on_are_applied() {
    let cfg = LintConfig {
        min_severity: Severity::Error,
        fail_on: FailOn::Level(Severity::Error),
        ..LintConfig::default()
    };
    let result = run("data x; y = 1 / 0; run;", &cfg);
    assert!(result.should_fail);
    assert!(
        result
            .diagnostics
            .iter()
            .all(|d| d.severity == Severity::Error)
    );
}

struct Custom;
static CUSTOM_META: RuleMeta = RuleMeta {
    id: "ABC901",
    prefix: "ABC",
    default_severity: Severity::Warning,
    summary: "custom",
    explanation: "custom",
    fix_kind: FixKind::None,
    opt_in: false,
};
impl Rule for Custom {
    fn meta(&self) -> &'static RuleMeta {
        &CUSTOM_META
    }
    fn check(&self, ctx: &mut sast_lint::engine::LintContext<'_>) {
        ctx.report(
            self.meta(),
            sast_source::TextSpan::raw(ctx.input.file_id, sast_source::TextRange::new(0, 1)),
            "custom",
        )
    }
}
#[test]
fn custom_9xx_rule_registers_and_executes_when_selected() {
    let mut registry = RuleRegistry::with_builtin();
    registry.register(Box::new(Custom)).unwrap();
    let src = "data x; run;";
    let parsed = parse_program(FileId(0), src);
    let ast = lower_program(&parsed.cst);
    let mut cfg = LintConfig::default();
    cfg.select.push("ABC901".into());
    let result = lint(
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
        &cfg,
        &registry,
    );
    assert!(result.diagnostics.iter().any(|d| d.code == "ABC901"));
}
#[test]
fn presets_and_ignore_control_rule_activation() {
    let cfg = LintConfig {
        preset: Preset::None,
        ..LintConfig::default()
    };
    let result = run("data x; y=1/0; run;", &cfg);
    assert!(!has(&result, "DAT001"));
    let mut cfg = LintConfig::default();
    cfg.ignore.push("DAT".into());
    let result = run("data x; y=1/0; run;", &cfg);
    assert!(!has(&result, "DAT001"));
}
#[test]
fn dat101_ignores_valid_suffixes_and_reports_plain_adjacency() {
    let cfg = LintConfig::default();
    assert!(!has(&run("data x; y='0A'x; run;", &cfg), "DAT101"));
    assert!(has(&run("data x; y='abc'def; run;", &cfg), "DAT101"));
}

#[test]
fn disable_file_targets_only_listed_rule() {
    let cfg = LintConfig::default();
    let result = run(
        "/* sast-disable-file DAT001 */\ndata x; y=1/0; if x then; run;",
        &cfg,
    );
    assert!(!has(&result, "DAT001"));
    assert!(has(&result, "DAT002"));
}

#[test]
fn severity_resolution_precedence_is_exact() {
    use std::collections::BTreeMap;
    let registry = RuleRegistry::with_builtin();
    let dat = registry.get("DAT001").unwrap().meta();
    let pol = registry.get("POL101").unwrap().meta();
    let mut overrides = BTreeMap::new();
    overrides.insert("dat".to_string(), RuleSeverity::Level(Severity::Info));
    overrides.insert("DAT001".to_string(), RuleSeverity::Level(Severity::Warning));
    let cfg = LintConfig {
        ignore: vec!["DAT".into()],
        severity_overrides: overrides,
        ..LintConfig::default()
    };
    assert_eq!(
        cfg.resolve_rule_severity(dat),
        RuleSeverity::Level(Severity::Warning)
    );

    let cfg = LintConfig {
        select: vec!["ALL".into()],
        ..LintConfig::default()
    };
    assert!(matches!(
        cfg.resolve_rule_severity(dat),
        RuleSeverity::Level(_)
    ));
    assert_eq!(cfg.resolve_rule_severity(pol), RuleSeverity::Off);
    let cfg = LintConfig {
        select: vec!["pol".into()],
        ..LintConfig::default()
    };
    assert!(matches!(
        cfg.resolve_rule_severity(pol),
        RuleSeverity::Level(_)
    ));

    let mut overrides = BTreeMap::new();
    overrides.insert("sem".to_string(), RuleSeverity::Off);
    overrides.insert(
        "SAS-SEM-001".to_string(),
        RuleSeverity::Level(Severity::Note),
    );
    let cfg = LintConfig {
        ignore: vec!["SEM".into()],
        severity_overrides: overrides,
        ..LintConfig::default()
    };
    assert_eq!(
        cfg.resolve_external_code_severity("SAS-SEM-001", Severity::Warning),
        RuleSeverity::Level(Severity::Note)
    );
}
