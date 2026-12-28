use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_TEMP_DIR: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(test_name: &str) -> Self {
        let id = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sast-lint-cli-test-{}-{test_name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.path.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create temporary parent directory");
        }
        fs::write(&path, contents).expect("write temporary test file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn sast(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sast"))
        .args(args)
        .output()
        .expect("run sast binary")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn exit_code(output: &Output) -> i32 {
    output.status.code().expect("sast exit code")
}

#[test]
fn lint_list_rules_all_and_filtered_by_prefix() {
    let all = sast(&["lint", "--list-rules"]);
    assert_eq!(exit_code(&all), 0, "{}", stderr(&all));
    let all_out = stdout(&all);
    assert!(all_out.contains("ID"));
    assert!(all_out.contains("DAT001"));
    assert!(all_out.contains("SQL001"));
    assert!(all_out.contains("POL302"));

    let sql = sast(&["lint", "--list-rules", "SQL"]);
    assert_eq!(exit_code(&sql), 0, "{}", stderr(&sql));
    let sql_out = stdout(&sql);
    assert!(sql_out.contains("SQL001"));
    assert!(sql_out.contains("SQL302"));
    assert!(!sql_out.lines().any(|line| line.starts_with("DAT")));
}

#[test]
fn lint_explain_rule_and_unknown_rule() {
    let explain = sast(&["lint", "--explain", "dat001"]);
    assert_eq!(exit_code(&explain), 0, "{}", stderr(&explain));
    let out = stdout(&explain);
    assert!(out.contains("id: DAT001"));
    assert!(out.contains("prefix: DAT"));
    assert!(out.contains("default_severity: error"));
    assert!(out.contains("summary:"));
    assert!(out.contains("explanation:"));

    let unknown = sast(&["lint", "--explain", "ZZZ001"]);
    assert_eq!(exit_code(&unknown), 2);
    assert!(stderr(&unknown).contains("unknown rule ID"));
}

#[test]
fn lint_discovers_parent_config_and_applies_lint_settings() {
    let temp = TempDir::new("discovered_config");
    temp.write(
        "project/sast.toml",
        r#"
preset = "none"
exclude = ["**/excluded.sas"]

[lint]
select = ["DAT"]
min_severity = "warning"
fail_on = "error"

[lint.severity]
DAT306 = "off"
POL302 = "warning"

"#,
    );
    temp.write(
        "project/nested/main.sas",
        "data work.x;\nformat good yymmdd10.;\nformat bad date9.;\nrun;\n",
    );
    temp.write(
        "project/nested/excluded.sas",
        "data work.x;\nx = 1 / 0;\nrun;\n",
    );

    let target = temp.path.join("project/nested");
    let output = sast(&[
        "lint",
        target.to_str().unwrap(),
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert_eq!(out.matches("warning[POL302]").count(), 2, "{out}");
    assert!(
        out.contains(":2:1"),
        "expected yymmdd10 line 2 diagnostic: {out}"
    );
    assert!(
        out.contains(":3:1"),
        "expected date9 line 3 diagnostic: {out}"
    );
    assert!(!out.contains("DAT001"), "excluded file was linted: {out}");
    assert!(!out.contains("DAT306"), "severity override failed: {out}");
}

#[test]
fn lint_warning_fail_thresholds_control_exit_code() {
    let temp = TempDir::new("warning_thresholds");
    let file = temp.write("warning.sas", "data work.x;\nx = \"a\"eq\"b\";\nrun;\n");
    let file = file.to_str().unwrap();

    let fail_warning = sast(&[
        "lint",
        file,
        "--min-severity",
        "warning",
        "--fail-on",
        "warning",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&fail_warning), 1, "{}", stderr(&fail_warning));
    assert!(stdout(&fail_warning).contains("DAT101"));

    let fail_error = sast(&[
        "lint",
        file,
        "--min-severity",
        "warning",
        "--fail-on",
        "error",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&fail_error), 0, "{}", stderr(&fail_error));
    assert!(stdout(&fail_error).contains("DAT101"));

    let hidden_warning = sast(&[
        "lint",
        file,
        "--min-severity",
        "error",
        "--fail-on",
        "warning",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&hidden_warning), 0, "{}", stderr(&hidden_warning));
    assert!(!stdout(&hidden_warning).contains("DAT101"));
}

#[test]
fn lint_select_pol302_json_detects_non_iso_and_allows_iso() {
    let temp = TempDir::new("pol302_json");
    let file = temp.write(
        "formats.sas",
        "data work.x;\nformat a date9.;\nformat b e8601da.;\nrun;\n",
    );
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--preset",
        "none",
        "--select",
        "POL302",
        "--format",
        "json",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("valid JSON lint output");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics array");
    let pol302 = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "POL302")
        .count();
    assert_eq!(pol302, 1, "{}", stdout(&output));
    let pol302_labels = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "POL302")
        .flat_map(|diagnostic| diagnostic["labels"].as_array().unwrap().iter())
        .collect::<Vec<_>>();
    assert!(pol302_labels.iter().any(|label| label["line"] == 2));
    assert!(!pol302_labels.iter().any(|label| label["line"] == 3));
}

#[test]
fn invalid_config_exits_two_with_clear_error() {
    let temp = TempDir::new("invalid_config_spaces");
    let config = temp.write("sast.toml", "[style]\nbinary_op_spaces = 3\n");
    let file = temp.write("a.sas", "data work.x; x = 1; run;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("binary_op_spaces must be 0 or 1"));

    let temp = TempDir::new("invalid_config_rule");
    let config = temp.write("sast.toml", "[lint]\nselect = [\"ZZZ001\"]\n");
    let file = temp.write("a.sas", "data work.x; x = 1; run;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("unknown rule ID or prefix"));
}

#[test]
fn explicit_missing_config_exits_two() {
    let temp = TempDir::new("missing_config");
    let file = temp.write("a.sas", "data work.x; x = 1; run;\n");
    let missing = temp.path.join("missing.toml");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--config",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("config file does not exist"));
}

#[test]
fn lint_rule_options_from_config_control_pol102_and_pol307_checks_sql() {
    let temp = TempDir::new("network_concat_rule_options");
    let config = temp.write(
        "sast.toml",
        r#"
preset = "none"

[lint]
select = ["POL102", "POL307"]
min_severity = "info"

[lint.options.POL102]
allow_localhost = true

"#,
    );
    let file = temp.write(
        "main.sas",
        concat!(
            "proc http url=\"http://localhost:8080/api\"; run;\n",
            "filename f socket \"localhost:8080\";\n",
            "proc http url=\"https://example.com\"; run;\n",
            "proc sql; select a || b from t; quit;\n",
            "data x; y = a || b; run;\n",
        ),
    );
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("valid JSON lint output");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics array");
    let pol102 = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "POL102")
        .collect::<Vec<_>>();
    assert_eq!(pol102.len(), 1, "{}", stdout(&output));
    assert!(
        pol102[0]["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|label| label["line"] == 3),
        "expected only the external PROC HTTP on line 3: {}",
        stdout(&output)
    );
    let pol307 = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "POL307")
        .collect::<Vec<_>>();
    assert_eq!(pol307.len(), 2, "{}", stdout(&output));
    assert!(
        pol307.iter().any(|diagnostic| diagnostic["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|label| label["line"] == 4))
            && pol307.iter().any(|diagnostic| diagnostic["labels"]
                .as_array()
                .unwrap()
                .iter()
                .any(|label| label["line"] == 5)),
        "expected SQL and DATA-step concatenations: {}",
        stdout(&output)
    );
}

#[test]
fn lint_full_renders_note_info_breadcrumbs_help_and_summary() {
    let temp = TempDir::new("lint_full_render");
    let file = temp.write("lint.sas", "data x;\nset y;\nrun;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--preset",
        "none",
        "--select",
        "DAT306,FMT501",
        "--min-severity",
        "info",
        "--format",
        "full",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("note[DAT306]"), "{out}");
    assert!(out.contains("info[FMT501]"), "{out}");
    assert!(out.contains("(in data x)"), "{out}");
    assert!(out.contains("= help:"), "{out}");
    assert!(
        out.contains("Found 3 diagnostics (2 notes, 1 info). 1 fixable with `--fix`."),
        "{out}"
    );
}

#[test]
fn lint_plain_suppresses_empty_primary_label_lines() {
    let temp = TempDir::new("lint_plain_clean");
    let file = temp.write("lint.sas", "data;\nx=1;\nrun;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--select",
        "DAT102",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("warning[DAT102]"), "{out}");
    assert!(!out.contains("= primary label"), "{out}");
    assert!(out.contains("= help:"), "{out}");
}

#[test]
fn lint_multifile_mcr105_renders_cross_file_labels() {
    let temp = TempDir::new("workspace_mcr105_multifile");
    let a = temp.write("a.sas", "%macro dup;\n%mend dup;\n");
    let b = temp.write("b.sas", "%macro dup;\n%mend dup;\n");
    let output = sast(&[
        "lint",
        a.to_str().unwrap(),
        b.to_str().unwrap(),
        "--select",
        "MCR105",
        "--format",
        "full",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("warning[MCR105]"), "{out}");
    assert!(out.contains(&format!("--> {}:1:8", b.display())), "{out}");
    assert!(out.contains(&format!("::: {}:1:8", a.display())), "{out}");
    assert!(out.contains("first defined here"), "{out}");
}

#[test]
fn lint_multifile_mcr304_uses_workspace_call_graph() {
    let temp = TempDir::new("workspace_mcr304_multifile");
    let implicit = temp.write(
        "implicit.sas",
        "%macro helper();\n%let z=&x;\n%mend helper;\n",
    );
    let caller_clean = temp.write(
        "caller_clean.sas",
        "%macro outer(x);\n%helper()\n%mend outer;\n",
    );
    let output = sast(&[
        "lint",
        implicit.to_str().unwrap(),
        caller_clean.to_str().unwrap(),
        "--select",
        "MCR304",
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        !stdout(&output).contains("MCR304"),
        "helper implicit read was not resolved: {}",
        stdout(&output)
    );

    let shadowing = temp.write(
        "shadowing.sas",
        "%macro shadow_helper(x);\n%let z=&x;\n%mend shadow_helper;\n",
    );
    let caller_shadowed = temp.write(
        "caller_shadowed.sas",
        "%macro outer_shadow(x);\n%shadow_helper()\n%mend outer_shadow;\n",
    );
    let output = sast(&[
        "lint",
        shadowing.to_str().unwrap(),
        caller_shadowed.to_str().unwrap(),
        "--select",
        "MCR304",
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("note[MCR304]"), "{out}");
    assert!(out.contains("caller_shadowed.sas"), "{out}");
}

#[test]
fn lint_include_is_context_for_mcr105_and_mcr304_but_not_linted() {
    let temp = TempDir::new("workspace_include_context");
    let lib = temp.write(
        "lib.sas",
        concat!(
            "%macro helper();\n%let z=&x;\n%mend helper;\n",
            "%macro dup;\n%mend dup;\n",
            "%macro context_unused(z);\n%mend context_unused;\n",
            "data;\nx=1;\nrun;\n"
        ),
    );
    let main = temp.write(
        "main.sas",
        concat!(
            "%macro dup;\n%mend dup;\n",
            "%macro outer(x);\n%helper()\n%mend outer;\n",
            "%outer(1)\n"
        ),
    );
    let output = sast(&[
        "lint",
        main.to_str().unwrap(),
        "--include",
        lib.to_str().unwrap(),
        "--select",
        "MCR105,MCR304,DAT102",
        "--format",
        "full",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("warning[MCR105]"), "{out}");
    assert!(
        out.contains(&format!("--> {}:1:8", main.display())),
        "{out}"
    );
    assert!(out.contains(&format!("::: {}:4:8", lib.display())), "{out}");
    assert!(
        !out.contains("MCR304"),
        "helper in context should count as an implicit read: {out}"
    );
    assert!(
        !out.contains("DAT102"),
        "context file must not be linted directly: {out}"
    );
}

#[test]
fn lint_mcr304_skip_on_macro_calls_false_end_to_end() {
    let temp = TempDir::new("workspace_skip_false_config");
    temp.write(
        "project/sast.toml",
        r#"
preset = "none"

[lint]
select = ["MCR304"]

[lint.options.MCR304]
skip_on_macro_calls = false
"#,
    );
    let file = temp.write(
        "project/main.sas",
        "%macro outer(x);\n%unknown_macro()\n%mend outer;\n",
    );
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("note[MCR304]"), "{out}");
    assert!(out.contains("unused macro parameter `x`"), "{out}");
}

#[test]
fn lint_macro_table_includes_are_workspace_context() {
    let temp = TempDir::new("workspace_macro_table_context");
    let lib = temp.write(
        "includes/lib.sas",
        "%macro helper();
%let z=&x;
%mend helper;
%macro dup;
%mend dup;
",
    );
    let table = temp.write(
        "macro-table.json",
        r#"{"includes":["includes/lib.sas"],"variables":[],"macro_sources":[]}"#,
    );
    let main = temp.write(
        "main.sas",
        "%macro dup;
%mend dup;
%macro outer(x);
%helper()
%mend outer;
%outer(1)
",
    );
    let output = sast(&[
        "lint",
        main.to_str().unwrap(),
        "--macro-table",
        table.to_str().unwrap(),
        "--select",
        "MCR105,MCR304",
        "--format",
        "full",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("warning[MCR105]"), "{out}");
    assert!(out.contains(&format!("::: {}:4:8", lib.display())), "{out}");
    assert!(!out.contains("MCR304"), "{out}");
}

#[test]
fn lint_expand_auto_registers_unique_target_macros_across_files() {
    let temp = TempDir::new("workspace_shared_expansion");
    let macro_a = temp.write("macro_a.sas", "%macro a(x);\n%b(y=&x);\n%mend a;\n");
    let macro_b = temp.write(
        "macro_b.sas",
        "%macro b(y);\ndata work.out;\nset work.in;\nz = &y;\nrun;\n%mend b;\n",
    );
    let caller = temp.write("caller.sas", "%a(1 / 0);\n");
    let output = sast(&[
        "lint",
        macro_a.to_str().unwrap(),
        macro_b.to_str().unwrap(),
        caller.to_str().unwrap(),
        "--expand",
        "--format",
        "full",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("error[DAT001]"), "{out}");
    assert!(
        out.contains(&format!("--> {}:4:5", macro_b.display())),
        "{out}"
    );
    assert!(
        out.contains(&format!("::: {}:2:6", macro_a.display())),
        "{out}"
    );
    assert!(
        out.contains(&format!("::: {}:1:1", caller.display())),
        "{out}"
    );
    assert!(out.contains("in this expansion of macro `%b`"), "{out}");
    assert!(out.contains("in this expansion of macro `%a`"), "{out}");
}

#[test]
fn lint_expand_deduplicates_phase1_and_expansion_diagnostics() {
    let temp = TempDir::new("workspace_expansion_dedup");
    let macro_a = temp.write("macro_a.sas", "%macro a(x);\n%b(y=&x);\n%mend a;\n");
    let macro_b = temp.write(
        "macro_b.sas",
        concat!(
            "%macro b(y);\n",
            "data x; call symput('z', '1'); run;\n",
            "data work.out;\nset work.in;\nz = &y;\nrun;\n",
            "%mend b;\n"
        ),
    );
    let caller = temp.write("caller.sas", "%a(1);\n%a(1 / 0);\n");
    let output = sast(&[
        "lint",
        macro_a.to_str().unwrap(),
        macro_b.to_str().unwrap(),
        caller.to_str().unwrap(),
        "--expand",
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert_eq!(out.matches("warning[MCR103]").count(), 1, "{out}");
    assert_eq!(out.matches("error[DAT001]").count(), 1, "{out}");
}

#[test]
fn lint_expand_skips_ambiguous_duplicate_target_macros() {
    let temp = TempDir::new("workspace_expansion_ambiguous");
    let dup1 = temp.write(
        "dup1.sas",
        "%macro collide;\ndata a; x=1; run;\n%mend collide;\n",
    );
    let dup2 = temp.write(
        "dup2.sas",
        "%macro collide;\ndata b; x=2; run;\n%mend collide;\n",
    );
    let caller = temp.write("caller.sas", "%collide;\n");
    let output = sast(&[
        "lint",
        dup1.to_str().unwrap(),
        dup2.to_str().unwrap(),
        caller.to_str().unwrap(),
        "--expand",
        "--strict-macros",
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert_eq!(out.matches("warning[MCR105]").count(), 1, "{out}");
    assert_eq!(out.matches("SAS-MAC-004").count(), 1, "{out}");
    assert!(out.contains("undefined macro `%collide`"), "{out}");
}

#[test]
fn lint_expand_preload_diagnostics_are_emitted_once() {
    let temp = TempDir::new("workspace_preload_once");
    let include = temp.write("badinc.sas", "%macro broken(x);\n");
    let one = temp.write("one.sas", "%put one;\n");
    let two = temp.write("two.sas", "%put two;\n");
    let output = sast(&[
        "lint",
        one.to_str().unwrap(),
        two.to_str().unwrap(),
        "--include",
        include.to_str().unwrap(),
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert_eq!(out.matches("SAS-MAC-001").count(), 1, "{out}");
}

#[test]
fn lint_expand_preload_diagnostics_are_attached_when_no_target_expands() {
    let temp = TempDir::new("workspace_preload_no_expansion");
    let include = temp.write("badinc.sas", "%macro broken(x);\n");
    let one = temp.write("one.sas", "data work.a; x=1; run;\n");
    let two = temp.write("two.sas", "data work.b; x=2; run;\n");
    let output = sast(&[
        "lint",
        one.to_str().unwrap(),
        two.to_str().unwrap(),
        "--include",
        include.to_str().unwrap(),
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert_eq!(out.matches("SAS-MAC-001").count(), 1, "{out}");
}

#[test]
fn lint_expand_pure_macro_library_skips_expansion_but_keeps_phase1() {
    let temp = TempDir::new("workspace_pure_macro_library");
    let macro_only = temp.write(
        "macro_only.sas",
        "%macro helper(unused);\n%put hi;\n%mend helper;\n",
    );
    let caller = temp.write("caller.sas", "%helper(1);\n");
    let output = sast(&[
        "lint",
        macro_only.to_str().unwrap(),
        caller.to_str().unwrap(),
        "--expand",
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert_eq!(out.matches("note[MCR304]").count(), 1, "{out}");
    assert!(out.contains("macro_only.sas"), "{out}");
    assert!(!out.contains("SAS-MAC-004"), "{out}");
}

#[test]
fn lint_list_rules_matches_rules_md_catalog() {
    let output = sast(&["lint", "--list-rules"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let list_output = stdout(&output);
    let cli_ids = list_output
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|token| {
            token.len() == 6
                && token[..3].bytes().all(|byte| byte.is_ascii_uppercase())
                && token[3..].bytes().all(|byte| byte.is_ascii_digit())
        })
        .collect::<std::collections::BTreeSet<_>>();

    let rules_md =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/rules.md"))
            .expect("read docs/rules.md");
    let doc_ids = rules_md
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|rest| rest.split('`').next())
        .filter(|token| {
            token.len() == 6
                && token[..3].bytes().all(|byte| byte.is_ascii_uppercase())
                && token[3..].bytes().all(|byte| byte.is_ascii_digit())
        })
        .collect::<std::collections::BTreeSet<_>>();

    assert_eq!(cli_ids.len(), 78, "CLI IDs: {cli_ids:?}");
    assert_eq!(cli_ids, doc_ids);
}

#[test]
fn strict_macro_syntax_controls_raw_check_and_lint_diagnostics() {
    let temp = TempDir::new("strict_macro_syntax");
    let file = temp.write(
        "fragment.sas",
        "%macro extra_cond;\n and status = 'OK'\n%mend;\n",
    );
    let file = file.to_string_lossy().into_owned();

    let check = sast(&["check", &file, "--format", "plain"]);
    assert_eq!(exit_code(&check), 0, "{}", stdout(&check));
    assert!(!stdout(&check).contains("SAS-SYN-"));

    let strict_check = sast(&["check", &file, "--strict-macro-syntax", "--format", "plain"]);
    assert_eq!(exit_code(&strict_check), 1);
    assert!(stdout(&strict_check).contains("SAS-SYN-"));

    let lint = sast(&["lint", &file, "--format", "plain"]);
    assert_eq!(exit_code(&lint), 0, "{}", stdout(&lint));
    assert!(!stdout(&lint).contains("SAS-SYN-"));

    let strict_lint = sast(&["lint", &file, "--strict-macro-syntax", "--format", "plain"]);
    assert_eq!(exit_code(&strict_lint), 1);
    assert!(stdout(&strict_lint).contains("SAS-SYN-"));
}

#[test]
fn lint_config_strict_macro_syntax_is_used_and_cli_can_enable_it() {
    let temp = TempDir::new("strict_macro_syntax_config");
    temp.write(
        "sast.toml",
        "preset = \"none\"\n\n[lint]\nstrict_macro_syntax = true\n",
    );
    let file = temp.write(
        "fragment.sas",
        "%macro extra_cond;\n and status = 'OK'\n%mend;\n",
    );
    let file = file.to_string_lossy().into_owned();

    let configured = sast(&["lint", &file, "--format", "plain"]);
    assert_eq!(exit_code(&configured), 1);
    assert!(stdout(&configured).contains("SAS-SYN-"));

    temp.write(
        "sast.toml",
        "preset = \"none\"\n\n[lint]\nstrict_macro_syntax = false\n",
    );
    let cli_enabled = sast(&["lint", &file, "--strict-macro-syntax", "--format", "plain"]);
    assert_eq!(exit_code(&cli_enabled), 1);
    assert!(stdout(&cli_enabled).contains("SAS-SYN-"));
}

#[test]
fn expand_reports_syntax_from_called_fragment_macro_while_uncalled_macro_stays_silent() {
    let temp = TempDir::new("strict_macro_expand");
    let uncalled = temp.write("uncalled.sas", "%macro frag;\nset a;\n%mend;\n");
    let called = temp.write("called.sas", "%macro frag;\nset a;\n%mend;\n%frag;\n");
    let uncalled = uncalled.to_string_lossy().into_owned();
    let called = called.to_string_lossy().into_owned();

    let raw = sast(&["check", &called, "--format", "plain"]);
    assert_eq!(exit_code(&raw), 0, "{}", stdout(&raw));

    let expanded_uncalled = sast(&["check", &uncalled, "--expand", "--format", "plain"]);
    assert_eq!(
        exit_code(&expanded_uncalled),
        0,
        "{}",
        stdout(&expanded_uncalled)
    );
    assert!(!stdout(&expanded_uncalled).contains("SAS-SYN-"));

    let expanded_called = sast(&["check", &called, "--expand", "--format", "plain"]);
    assert_eq!(exit_code(&expanded_called), 1);
    assert!(stdout(&expanded_called).contains("SAS-SYN-"));
}

#[test]
fn removed_pol307_check_sql_option_reports_error() {
    let temp = TempDir::new("removed_pol307_option");
    let config = temp.write("sast.toml", "[lint.options.POL307]\ncheck_sql = false\n");
    let file = temp.write("main.sas", "proc sql; select a || b from t; quit;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("POL307.check_sql is no longer supported"));
}

#[test]
fn removed_pol302_allow_yymmdd10_option_reports_error() {
    let temp = TempDir::new("removed_pol302_option");
    let config = temp.write(
        "sast.toml",
        "[lint.options.POL302]\nallow_yymmdd10 = true\n",
    );
    let file = temp.write("main.sas", "data x; format dt yymmdd10.; run;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("POL302.allow_yymmdd10 is no longer supported"));
}

#[test]
fn removed_naming_case_option_reports_error() {
    let temp = TempDir::new("removed_naming_case");
    let config = temp.write("sast.toml", "[lint.options.NAM301]\ncase = \"lower\"\n");
    let file = temp.write("main.sas", "%macro example; %mend;");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("NAM301.case"));
}

#[test]
fn fmt507_expand_checks_only_source_step_boundaries() {
    let temp = TempDir::new("fmt507_expand");
    let source =
        "%macro m;\n  data work.a;\n  run;\n  proc print data=work.a;\n  run;\n%mend m;\n%m\n%m\n";
    let file = temp.write("macro.sas", source);
    let mut args = vec![
        "lint",
        file.to_str().unwrap(),
        "--expand",
        "--min-severity",
        "info",
        "--format",
        "plain",
        "--preset",
        "none",
        "--select",
        "FMT507",
    ];
    let before = sast(&args);
    assert_eq!(
        stdout(&before).matches("FMT507").count(),
        1,
        "{}",
        stdout(&before)
    );
    args.push("--fix");
    let after = sast(&args);
    assert_eq!(exit_code(&after), 0, "{}", stderr(&after));
    assert!(!stdout(&after).contains("FMT507"), "{}", stdout(&after));
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        source.replace("run;\n  proc", "run;\n\n  proc")
    );
}
