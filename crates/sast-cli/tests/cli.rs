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
            "sast-cli-test-{}-{test_name}-{id}",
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

    fn write_bytes(&self, name: &str, contents: &[u8]) -> PathBuf {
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

fn write_utf8_error_file(temp: &TempDir) -> PathBuf {
    temp.write(
        "日本語.sas",
        "/* 日本語コメント */\ndata x;\nx = \"未閉じ文字列\nrun;\n",
    )
}

#[test]
fn non_utf8_sas_files_are_read_with_lossy_fallback() {
    let temp = TempDir::new("non_utf8_fallback");
    let file = temp.write_bytes(
        "cp932.sas",
        b"/* row\x81\x66s key */\ndata out;\n  x = 1;\nrun;\n",
    );
    let include = temp.write_bytes(
        "cp932_include.sas",
        b"/* include\x81\x66 */\n%macro noop; %mend noop;\n",
    );

    let check = sast(&["check", file.to_str().unwrap()]);
    assert_eq!(exit_code(&check), 0, "{}", stderr(&check));
    assert_eq!(stdout(&check), "");
    assert_eq!(stderr(&check), "");

    let parse = sast(&[
        "parse",
        file.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
    ]);
    assert_eq!(exit_code(&parse), 0, "{}", stderr(&parse));
    let parse_json: serde_json::Value =
        serde_json::from_str(&stdout(&parse)).expect("parse output must be valid JSON");
    assert_eq!(parse_json["diagnostics"], serde_json::json!([]));
    assert_eq!(stderr(&parse), "");

    let with_include = sast(&[
        "parse",
        file.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
        "--include",
        include.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&with_include), 0, "{}", stderr(&with_include));
    let include_json: serde_json::Value =
        serde_json::from_str(&stdout(&with_include)).expect("parse output must be valid JSON");
    assert_eq!(include_json["diagnostics"], serde_json::json!([]));
    assert_eq!(stderr(&with_include), "");
}

#[test]
fn check_clean_file_exits_zero() {
    let temp = TempDir::new("clean");
    let file = temp.write("clean.sas", "data x; x = 1; run;\n");
    let output = sast(&["check", file.to_str().unwrap()]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(stdout(&output).is_empty());
}

#[test]
fn check_utf8_multibyte_multispan_renderers() {
    let temp = TempDir::new("utf8");
    let file = write_utf8_error_file(&temp);
    let file_arg = file.to_str().unwrap();

    let auto = sast(&["check", file_arg, "--format", "full", "--color", "auto"]);
    assert_eq!(exit_code(&auto), 1);
    let auto_out = stdout(&auto);
    assert!(
        !auto_out.contains("\x1b["),
        "auto output was not plain: {auto_out:?}"
    );
    assert!(auto_out.contains("SAS-LEX-001"));
    assert!(auto_out.contains("string literal starts here"));
    assert!(auto_out.contains("end of file reached"));

    let always = sast(&["check", file_arg, "--format", "full", "--color", "always"]);
    assert_eq!(exit_code(&always), 1);
    assert!(stdout(&always).contains("\x1b["));

    let never = sast(&["check", file_arg, "--format", "full", "--color", "never"]);
    assert_eq!(exit_code(&never), 1);
    assert!(!stdout(&never).contains("\x1b["));
}

#[test]
fn check_plain_output_is_deterministic() {
    let temp = TempDir::new("plain");
    let file = write_utf8_error_file(&temp);
    let file_arg = file.to_str().unwrap();

    let first = sast(&["check", file_arg, "--format", "plain"]);
    let second = sast(&["check", file_arg, "--format", "plain"]);
    assert_eq!(exit_code(&first), 1);
    assert_eq!(stdout(&first), stdout(&second));
    let out = stdout(&first);
    assert!(out.contains("error[SAS-LEX-001]: unclosed string literal"));
    assert!(out.contains("= secondary label"));
    assert!(!out.contains("\x1b["));
}

#[test]
fn check_json_output_is_parseable() {
    let temp = TempDir::new("json");
    let file = write_utf8_error_file(&temp);
    let output = sast(&["check", file.to_str().unwrap(), "--format", "json"]);
    assert_eq!(exit_code(&output), 1);
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("valid JSON diagnostic output");
    assert_eq!(json["schema_version"], 1);
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics array");
    assert!(!diagnostics.is_empty());
    let unclosed = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "SAS-LEX-001")
        .expect("unclosed string diagnostic");
    assert_eq!(unclosed["file"], file.display().to_string());
    let labels = unclosed["labels"].as_array().expect("labels array");
    assert!(labels.iter().any(|label| label["style"] == "primary"));
    assert!(labels.iter().any(|label| label["style"] == "secondary"));
    assert!(
        labels
            .iter()
            .all(|label| label["range"]["start"].is_number()
                && label["line"].is_number()
                && label["col_bytes"].is_number()
                && label["col_chars"].is_number()
                && label["utf16_line"].is_number()
                && label["col_utf16"].is_number())
    );
}

#[test]
fn check_directory_recursively_collects_sas_files_in_sorted_order() {
    let temp = TempDir::new("recursive");
    let nested_a = temp.write("nested/a.sas", "data a;\nx = \"unclosed\nrun;\n");
    let root_b = temp.write("z.sas", "data b;\nx = \"unclosed\nrun;\n");
    temp.write("ignored.txt", "data ignored\nrun;\n");

    let output = sast(&["check", temp.path.to_str().unwrap(), "--format", "plain"]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    let a_pos = out
        .find(&nested_a.display().to_string())
        .expect("nested a diagnostic");
    let b_pos = out
        .find(&root_b.display().to_string())
        .expect("root z diagnostic");
    assert!(a_pos < b_pos, "paths were not sorted: {out}");
    assert!(!out.contains("ignored.txt"));
}

#[test]
fn missing_file_exits_two() {
    let temp = TempDir::new("missing");
    let missing = temp.path.join("missing.sas");
    let output = sast(&["check", missing.to_str().unwrap()]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("failed to access"));
}

#[test]
fn parse_dumps_cst_ast_and_expression_ast() {
    let temp = TempDir::new("parse");
    let program = temp.write("program.sas", "data x; x = 1; run;\n");
    let expression = temp.write("expr.sas", "1 + x");
    let program_arg = program.to_str().unwrap();

    let cst = sast(&["parse", program_arg, "--emit", "cst"]);
    assert_eq!(exit_code(&cst), 0, "{}", stderr(&cst));
    assert!(stdout(&cst).contains("ProgramCst"));
    assert!(stdout(&cst).contains("DataStepCst"));

    let ast = sast(&["parse", program_arg, "--emit", "ast"]);
    assert_eq!(exit_code(&ast), 0, "{}", stderr(&ast));
    assert!(stdout(&ast).contains("Program"));
    assert!(stdout(&ast).contains("DataStep"));

    let expr = sast(&[
        "parse",
        expression.to_str().unwrap(),
        "--emit",
        "ast",
        "--expr",
    ]);
    assert_eq!(exit_code(&expr), 0, "{}", stderr(&expr));
    assert!(stdout(&expr).contains("Binary"));
    assert!(stdout(&expr).contains("Add"));
}

#[test]
fn parse_with_diagnostics_still_dumps_and_exits_one() {
    let temp = TempDir::new("parse_errors");
    let file = write_utf8_error_file(&temp);
    let output = sast(&["parse", file.to_str().unwrap(), "--emit", "ast"]);
    assert_eq!(exit_code(&output), 1);
    assert!(stdout(&output).contains("Program"));
    assert!(stderr(&output).contains("error[SAS-LEX-001]"));
}

#[test]
fn expand_basic_outputs_only_expanded_sas_to_stdout() {
    let temp = TempDir::new("expand_basic");
    let file = temp.write(
        "basic.sas",
        "%let ds=sales;%macro out;data &lib..&ds;x=&val.;run;%mend;%out",
    );
    let output = sast(&[
        "expand",
        file.to_str().unwrap(),
        "-D",
        "lib=work",
        "-D",
        "val=42",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "data work.sales;x=42;run;");
    assert!(stderr(&output).is_empty());
}

#[test]
fn expand_show_source_map_keeps_stdout_clean_and_writes_structure_to_stderr() {
    let temp = TempDir::new("expand_source_map");
    let file = temp.write("map.sas", "%macro out;data x;run;%mend;%out");
    let output = sast(&["expand", file.to_str().unwrap(), "--show-source-map"]);
    assert_eq!(exit_code(&output), 0);
    assert_eq!(stdout(&output), "data x;run;");
    let err = stderr(&output);
    assert!(err.contains("SourceMap expansion records:"));
    assert!(err.contains("ExpansionId(0)"));
    assert!(err.contains("kind=MacroCall"));
    assert!(err.contains("macro_name=out"));
    assert!(err.contains("call_site="));
    assert!(err.contains("def_site="));
    assert!(err.contains("parent="));
    assert!(err.contains("SourceMap segments:"));
    assert!(err.contains("expanded 0.."));
    assert!(err.contains("linear=true"));
}

#[test]
fn expand_strict_macros_controls_undefined_variable_severity_and_exit() {
    let temp = TempDir::new("expand_strict");
    let file = temp.write("undefined.sas", "data x; x=&missing.; run;");
    let file_arg = file.to_str().unwrap();

    let literal = sast(&["expand", file_arg]);
    assert_eq!(exit_code(&literal), 0);
    assert!(stderr(&literal).is_empty());
    assert!(stdout(&literal).contains("&missing."));

    let error = sast(&["expand", file_arg, "--strict-macros"]);
    assert_eq!(exit_code(&error), 1);
    assert!(stderr(&error).contains("error[SAS-MAC-003]"));
}

#[test]
fn expand_rejects_invalid_define() {
    let temp = TempDir::new("expand_invalid_define");
    let file = temp.write("input.sas", "data x;run;");
    let output = sast(&["expand", file.to_str().unwrap(), "-D", "INVALID"]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("invalid --define"));
}

#[test]
fn expand_tier2_control_macros_with_define_outputs_expected_sas() {
    let temp = TempDir::new("expand_tier2");
    let raw = "%macro gen;data out;%do i = 1 %to &n;x&i=%eval(&i*2);n&i=\"%upcase(item&i)\";%end;run;%mend;%gen";
    let file = temp.write("tier2.sas", raw);
    let output = sast(&["expand", file.to_str().unwrap(), "-D", "N=3"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "data out;x1=2;n1=\"ITEM1\";x2=4;n2=\"ITEM2\";x3=6;n3=\"ITEM3\";run;"
    );
    assert!(stderr(&output).is_empty());
}

#[test]
fn check_expand_tier2_clean_file_exits_zero() {
    let temp = TempDir::new("check_expand_tier2_clean");
    let file = temp.write(
        "clean.sas",
        "%macro gen;data out;%do i = 1 %to &n;x&i=%eval(&i*2);%end;run;%mend;%gen",
    );
    let output = sast(&[
        "check",
        file.to_str().unwrap(),
        "--expand",
        "-D",
        "N=3",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(stdout(&output).is_empty());
}

#[test]
fn check_expand_tier2_plain_and_json_remap_branch_errors() {
    let temp = TempDir::new("check_expand_tier2_errors");
    let raw = "%macro broken;\ndata out;\n%if 1 %then %do i = 1 %to 1;\nx = ;\n%end;\nrun;\n%mend;\n%broken;";
    let file = temp.write("broken.sas", raw);
    let file_arg = file.to_str().unwrap();

    let plain = sast(&["check", file_arg, "--expand", "--format", "plain"]);
    assert_eq!(exit_code(&plain), 1, "{}", stderr(&plain));
    let plain_out = stdout(&plain);
    assert!(plain_out.contains("error[SAS-SYN-002]"), "{plain_out}");
    assert!(plain_out.contains("macro"), "{plain_out}");

    let json_output = sast(&["check", file_arg, "--expand", "--format", "json"]);
    assert_eq!(exit_code(&json_output), 1, "{}", stderr(&json_output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&json_output)).expect("valid JSON diagnostics");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics array");
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["severity"] == "error")
        .expect("expanded syntax error");
    assert_eq!(diagnostic["origin"], "expanded");
    let labels = diagnostic["labels"].as_array().expect("labels array");
    let primary = labels
        .iter()
        .find(|label| label["style"] == "primary")
        .expect("primary label");
    let semicolon_offset = raw.find("x = ;").unwrap() + "x = ".len();
    assert_eq!(primary["range"]["start"], semicolon_offset as u32);
    assert_eq!(primary["range"]["end"], semicolon_offset as u32 + 1);
    let call_offset = raw.rfind("%broken").unwrap() as u32;
    assert!(labels.iter().any(|label| {
        label["style"] == "secondary"
            && label["range"]["start"] == call_offset
            && label["range"]["end"] == call_offset + "%broken".len() as u32
    }));
}

#[test]
fn check_expand_json_traces_macro_body_error_to_original_spans() {
    let temp = TempDir::new("check_expand_json");
    let raw = "%macro broken;\n  data out;\n    x = ;\n  run;\n%mend;\n%broken;";
    let file = temp.write("broken.sas", raw);
    let output = sast(&[
        "check",
        file.to_str().unwrap(),
        "--expand",
        "--format",
        "json",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("valid JSON diagnostics");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics array");
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["severity"] == "error")
        .expect("expanded syntax error");
    assert_eq!(diagnostic["origin"], "expanded");

    let labels = diagnostic["labels"].as_array().expect("labels array");
    let primary = labels
        .iter()
        .find(|label| label["style"] == "primary")
        .expect("primary label");
    let semicolon_offset = raw.find("x = ;").unwrap() + "x = ".len();
    assert_eq!(primary["range"]["start"], semicolon_offset as u32);
    assert_eq!(primary["range"]["end"], semicolon_offset as u32 + 1);

    let call_offset = raw.rfind("%broken").unwrap() as u32;
    assert!(labels.iter().any(|label| {
        label["style"] == "secondary"
            && label["range"]["start"] == call_offset
            && label["range"]["end"] == call_offset + "%broken".len() as u32
    }));
}

#[test]
fn check_expand_full_and_plain_render_original_macro_provenance() {
    let temp = TempDir::new("check_expand_render");
    let file = temp.write(
        "bad.sas",
        "%let bad = + +;\ndata out;\n  x = &bad.;\nrun;\n",
    );
    let file_arg = file.to_str().unwrap();

    for args in [
        vec![
            "check", file_arg, "--expand", "--format", "full", "--color", "never",
        ],
        vec!["check", file_arg, "--expand", "--format", "plain"],
    ] {
        let output = sast(&args);
        assert_eq!(
            exit_code(&output),
            1,
            "args={args:?} stderr={}",
            stderr(&output)
        );
        let out = stdout(&output);
        assert!(!out.contains("\x1b["), "unexpected ANSI: {out:?}");
        assert!(out.contains("SAS-SYN-002"), "missing syntax code: {out}");
        assert!(
            out.contains("macro variable `bad` defined here"),
            "missing definition secondary label: {out}"
        );
    }
}

#[test]
fn check_expand_define_supports_clean_macro_input() {
    let temp = TempDir::new("check_expand_define");
    let file = temp.write("clean.sas", "data out; x = &val.; run;");
    let output = sast(&["check", file.to_str().unwrap(), "--expand", "-D", "val=42"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(stdout(&output).is_empty());
    assert!(stderr(&output).is_empty());
}

#[test]
fn check_expand_strict_macros_rejects_undefined_variable() {
    let temp = TempDir::new("check_expand_strict");
    let file = temp.write("undefined.sas", "data out; x = &missing.; run;");
    let output = sast(&[
        "check",
        file.to_str().unwrap(),
        "--expand",
        "--strict-macros",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&output), 1);
    assert!(stdout(&output).contains("error[SAS-MAC-003]"));
}

#[test]
fn expand_resolves_relative_include_files() {
    let temp = TempDir::new("expand_include");
    temp.write("sub/macros.sas", "%macro hello;data included;run;%mend;");
    let main = temp.write("main.sas", "%include 'sub/macros.sas';%hello");

    let output = sast(&["expand", main.to_str().unwrap()]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "data included;run;");
    assert!(stderr(&output).is_empty());
}

#[test]
fn check_expand_multifile_plain_output_uses_included_primary_and_include_secondary() {
    let temp = TempDir::new("include_plain");
    let included = temp.write("sub/bad.sas", "data broken; x = ; run;\n");
    let main = temp.write("main.sas", "%include 'sub/bad.sas';\n");

    let output = sast(&[
        "check",
        main.to_str().unwrap(),
        "--expand",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains(&format!(
        "{}:1:18: error[SAS-SYN-002]: expected expression",
        included.display()
    )));
    assert!(out.contains(&format!(
        "secondary label at {}:1:1: included `sub/bad.sas` from here",
        main.display()
    )));
}

#[test]
fn check_expand_multifile_json_output_uses_per_label_files() {
    let temp = TempDir::new("include_json");
    let included = temp.write("sub/bad.sas", "data broken; x = ; run;\n");
    let main = temp.write("main.sas", "%include 'sub/bad.sas';\n");

    let output = sast(&[
        "check",
        main.to_str().unwrap(),
        "--expand",
        "--format",
        "json",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("valid JSON diagnostic output");
    let diagnostic = json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .find(|diagnostic| diagnostic["code"] == "SAS-SYN-002")
        .expect("syntax diagnostic");
    assert_eq!(diagnostic["file"], included.display().to_string());
    let labels = diagnostic["labels"].as_array().expect("labels array");
    let primary = labels
        .iter()
        .find(|label| label["style"] == "primary")
        .expect("primary label");
    assert_eq!(primary["file"], included.display().to_string());
    assert_eq!(primary["line"], 1);
    assert_eq!(primary["col_bytes"], 18);
    let secondary = labels
        .iter()
        .find(|label| label["style"] == "secondary")
        .expect("secondary label");
    assert_eq!(secondary["file"], main.display().to_string());
    assert_eq!(secondary["line"], 1);
    assert_eq!(secondary["col_bytes"], 1);
    assert_eq!(secondary["message"], "included `sub/bad.sas` from here");
}

#[test]
fn check_expand_multifile_full_output_renders_both_files() {
    let temp = TempDir::new("include_full");
    let included = temp.write("sub/bad.sas", "data broken; x = ; run;\n");
    let main = temp.write("main.sas", "%include 'sub/bad.sas';\n");

    let output = sast(&[
        "check",
        main.to_str().unwrap(),
        "--expand",
        "--format",
        "full",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("SAS-SYN-002"));
    assert!(out.contains(&included.display().to_string()));
    assert!(out.contains(&main.display().to_string()));
    assert!(out.contains("data broken; x = ; run;"));
    assert!(out.contains("%include 'sub/bad.sas';"));
    assert!(out.contains("included `sub/bad.sas` from here"));
}

#[test]
fn cyclic_include_exits_one_with_sas_mac_012() {
    let temp = TempDir::new("include_cycle");
    let main = temp.write("main.sas", "%include 'main.sas';\n");

    let output = sast(&["expand", main.to_str().unwrap()]);
    assert_eq!(exit_code(&output), 1);
    assert!(stderr(&output).contains("error[SAS-MAC-012]"));
    assert!(stderr(&output).contains("cyclic `%include` detected"));
}

#[test]
fn analyze_summary_reports_lineage_and_row_independence() {
    let temp = TempDir::new("analyze_summary");
    let file = temp.write(
        "pipeline.sas",
        "data a;\nx = 1;\nrun;\nproc sort data=a out=b;\nrun;\ndata c;\nset b;\nif x > 0 then x = 2;\nrun;\n",
    );
    let output = sast(&["analyze", file.to_str().unwrap(), "--emit", "summary"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("step 0 -> step 1 (a)"), "{out}");
    assert!(out.contains("step 1 -> step 2 (b)"), "{out}");
    assert!(out.contains("row_independent: true"), "{out}");
    assert!(out.contains("condition_mutations: 1"), "{out}");
    assert!(out.contains("symbols:"), "{out}");
}

#[test]
fn analyze_json_outputs_structured_report() {
    let temp = TempDir::new("analyze_json");
    let file = temp.write(
        "pipeline.sas",
        "data a;\nx = 1;\nrun;\nproc sort data=a out=b;\nrun;\ndata c;\nset b;\ny = x * 2;\nrun;\n",
    );
    let output = sast(&["analyze", file.to_str().unwrap(), "--emit", "json"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("valid analyze JSON");
    assert_eq!(json["schema_version"], 1);
    let file_report = &json["files"][0];
    assert_eq!(file_report["file"], file.display().to_string());
    assert_eq!(file_report["steps"].as_array().unwrap().len(), 2);
    assert_eq!(file_report["edges"].as_array().unwrap().len(), 2);
    assert_eq!(file_report["edges"][0]["dataset"], "a");
    assert_eq!(file_report["steps"][1]["is_row_independent"], true);
    assert!(file_report["diagnostics"].as_array().unwrap().is_empty());
}

#[test]
fn analyze_strict_subset_diagnostics_detect_file_statement() {
    let temp = TempDir::new("analyze_strict");
    let file = temp.write("file_io.sas", "data out;\nfile log;\nrun;\n");
    let output = sast(&[
        "analyze",
        file.to_str().unwrap(),
        "--profile",
        "strict-subset",
        "--format",
        "plain",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("SAS-CAP-001"), "{out}");
    assert!(out.contains("capability"), "{out}");
}

#[test]
fn analyze_expand_json_remaps_include_macro_errors() {
    let temp = TempDir::new("analyze_expand_include");
    temp.write(
        "lib.sas",
        "%macro bad;\ndata out;\nfile log;\nleave;\nrun;\n%mend;\n",
    );
    let root = temp.write("main.sas", "%include \"lib.sas\";\n%bad;\n");
    let output = sast(&[
        "analyze",
        root.to_str().unwrap(),
        "--expand",
        "--profile",
        "strict-subset",
        "--format",
        "json",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("valid analyze JSON");
    let diagnostics = json["diagnostics"].as_array().unwrap();
    let included_path = temp.path.join("lib.sas").display().to_string();
    let root_path = root.display().to_string();
    for code in ["SAS-SEM-001", "SAS-CAP-001"] {
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic["code"] == code)
            .unwrap_or_else(|| panic!("missing {code}: {diagnostics:?}"));
        assert_eq!(diagnostic["origin"], "expanded");
        assert_eq!(diagnostic["file"], included_path);
        let labels = diagnostic["labels"].as_array().unwrap();
        assert!(
            labels
                .iter()
                .any(|label| label["style"] == "primary" && label["file"] == included_path)
        );
        assert!(
            labels
                .iter()
                .any(|label| label["style"] == "secondary" && label["file"] == root_path)
        );
    }
}

#[test]
fn compact_ast_json_preserves_putlog_keyword_text() {
    let temp = TempDir::new("putlog_keyword");
    let file = temp.write("putlog.sas", "data a;\nputlog x;\nrun;\n");
    let output = sast(&[
        "parse",
        file.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("parse output must be valid JSON");
    assert_eq!(json["diagnostics"], serde_json::json!([]));
    assert_eq!(json["items"][0]["body"][0]["kind"], "Put");
    assert_eq!(json["items"][0]["body"][0]["keyword"], "putlog");
    assert_eq!(json["items"][0]["body"][0]["text"], "putlog x;");
}

#[test]
fn multi_file_check_lint_and_fix_results_are_deterministically_ordered() {
    let temp = TempDir::new("parallel_order");
    let mut paths = Vec::new();
    for index in 0..8 {
        paths.push(temp.write(
            &format!("f{index:02}.sas"),
            &format!("data x;\nvalue{index}=;\nrun;\n"),
        ));
    }

    let dir = temp.path.to_str().unwrap();
    for command in ["check", "lint"] {
        let first = sast(&[command, dir, "--color", "never"]);
        let second = sast(&[command, dir, "--color", "never"]);
        assert_eq!(exit_code(&first), 1, "{}", stderr(&first));
        assert_eq!(stdout(&first), stdout(&second));
        let output = stdout(&first);
        let positions = paths
            .iter()
            .map(|path| {
                output
                    .find(&path.display().to_string())
                    .unwrap_or_else(|| panic!("missing {} in {output}", path.display()))
            })
            .collect::<Vec<_>>();
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{command} output is not ordered: {positions:?}\n{output}"
        );
    }

    for (index, path) in paths.iter().enumerate() {
        std::fs::write(path, format!("data x;\nvalue{index}=1;\nrun;\n"))
            .expect("rewrite formatting fixture");
    }

    let first = sast(&["lint", dir, "--fix", "--diff"]);
    let second = sast(&["lint", dir, "--fix", "--diff"]);
    assert_eq!(exit_code(&first), 0, "{}", stderr(&first));
    assert_eq!(stdout(&first), stdout(&second));
    let output = stdout(&first);
    let positions = paths
        .iter()
        .map(|path| {
            output
                .find(&format!("--- {}", path.display()))
                .unwrap_or_else(|| panic!("missing {} in {output}", path.display()))
        })
        .collect::<Vec<_>>();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "fix output is not ordered: {positions:?}\n{output}"
    );
}

#[test]
fn compact_ast_json_includes_modify_and_control_statements() {
    let temp = TempDir::new("modify_control_json");
    let file = temp.write(
        "modify.sas",
        "data x;\nmodify master trans end=eof;\ngoto done;\ngo to other;\nlink calc;\nabort;\nreturn;\nreplace;\nremove;\nerror 'x';\nlist;\nlostcard;\nrun;\n",
    );
    let output = sast(&[
        "parse",
        file.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("parse output must be valid JSON");
    assert_eq!(json["diagnostics"], serde_json::json!([]));
    let body = json["items"][0]["body"].as_array().unwrap();
    assert_eq!(body[0]["kind"], "Modify");
    assert_eq!(body[0]["datasets"], serde_json::json!(["master", "trans"]));
    assert_eq!(body[1]["kind"], "Goto");
    assert_eq!(body[1]["target"], "done");
    assert_eq!(body[2]["kind"], "Goto");
    assert_eq!(body[2]["target"], "other");
    assert_eq!(body[3]["kind"], "Link");
    assert_eq!(body[3]["target"], "calc");
    for (index, kind) in [
        (4, "Abort"),
        (5, "Return"),
        (6, "Replace"),
        (7, "Remove"),
        (8, "ErrorStmt"),
        (9, "List"),
        (10, "Lostcard"),
    ] {
        assert_eq!(body[index]["kind"], kind);
    }
}

#[test]
fn check_full_is_default_and_context_option_controls_snippet_lines() {
    let temp = TempDir::new("full_context");
    let file = temp.write(
        "context.sas",
        "data x;\na=1;\nb=2;\nx=;\nrun;\ndata y;\nz=1;\nrun;\n",
    );
    let file_arg = file.to_str().unwrap();

    let default = sast(&["check", file_arg, "--color", "never"]);
    assert_eq!(exit_code(&default), 1, "{}", stderr(&default));
    let default_out = stdout(&default);
    assert!(default_out.contains("error[SAS-SYN-002]"), "{default_out}");
    assert!(default_out.contains("-->"), "{default_out}");
    assert!(default_out.contains("3 | b=2;"), "{default_out}");
    assert!(default_out.contains("5 | run;"), "{default_out}");
    assert!(!default_out.contains("2 | a=1;"), "{default_out}");
    assert!(
        default_out.contains("Found 1 diagnostic (1 error)."),
        "{default_out}"
    );

    let zero = sast(&["check", file_arg, "--color", "never", "--context", "0"]);
    let zero_out = stdout(&zero);
    assert!(zero_out.contains("4 | x=;"), "{zero_out}");
    assert!(!zero_out.contains("3 | b=2;"), "{zero_out}");
    assert!(!zero_out.contains("5 | run;"), "{zero_out}");

    let two = sast(&["check", file_arg, "--color", "never", "--context", "2"]);
    let two_out = stdout(&two);
    assert!(two_out.contains("2 | a=1;"), "{two_out}");
    assert!(two_out.contains("6 | data y;"), "{two_out}");
    assert!(!two_out.contains("8 | run;"), "{two_out}");
}

#[test]
fn check_expand_full_shows_scope_breadcrumb_and_expansion_label() {
    let temp = TempDir::new("full_scope_expand");
    let file = temp.write(
        "macro.sas",
        "%macro m;\ndata x;\nx=1+;\nrun;\n%mend;\n%m;\n",
    );
    let output = sast(&[
        "check",
        file.to_str().unwrap(),
        "--expand",
        "--format",
        "full",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("(in %macro m > data x)"), "{out}");
    assert!(out.contains("in this expansion of macro `%m`"), "{out}");
    assert!(out.contains("^ expected expression"), "{out}");
}

#[cfg(feature = "self-update")]
fn sast_without_update_env(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sast"))
        .args(args)
        .env_remove("SAST_UPDATE_REPO")
        .env_remove("GITHUB_TOKEN")
        .output()
        .expect("run sast binary")
}

#[cfg(feature = "self-update")]
#[test]
fn self_update_help_lists_options() {
    let output = sast_without_update_env(&["self-update", "--help"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let out = stdout(&output);
    for flag in ["--check", "--version", "--repo", "--force"] {
        assert!(out.contains(flag), "missing {flag}: {out}");
    }
}

#[cfg(feature = "self-update")]
#[test]
fn self_update_invalid_repo_fails_cleanly() {
    let output = sast_without_update_env(&["self-update", "--check", "--repo", "bad/repo/extra"]);
    assert_eq!(exit_code(&output), 2);
    let err = stderr(&output);
    assert!(err.contains("invalid GitHub repository"), "{err}");
    assert!(err.contains("bad/repo/extra"), "{err}");
}
