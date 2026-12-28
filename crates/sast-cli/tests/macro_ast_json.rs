use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

static NEXT_TEMP_DIR: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(test_name: &str) -> Self {
        let id = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sast-cli-macro-json-test-{}-{test_name}-{id}",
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

fn json_stdout(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).expect("stdout must be valid JSON")
}

fn write_nested_macro_fixture(temp: &TempDir) -> (PathBuf, PathBuf) {
    let macros = temp.write(
        "macros/common.sas",
        "%macro build_step(threshold=10);\nData clean;\nSET raw;\n%add_flag(limit=&threshold.)\nRUN;\n%mend build_step;\n%macro add_flag(limit=);\nflag = &limit.;\n%mend add_flag;\n",
    );
    let main = temp.write(
        "main.sas",
        "%build_step(threshold=&threshold.)\ndata out;\nx = &threshold.;\nrun;\n",
    );
    (main, macros)
}

fn parse_nested_json(temp: &TempDir, detail: &str) -> (Value, PathBuf, PathBuf) {
    let (main, macros) = write_nested_macro_fixture(temp);
    let output = sast(&[
        "parse",
        main.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        detail,
        "--include",
        macros.to_str().unwrap(),
        "-D",
        "threshold=42",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    (json_stdout(&output), main, macros)
}

#[test]
fn expand_macro_table_preload_depth_and_export() {
    let temp = TempDir::new("macro_table");
    temp.write(
        "inc/defs.sas",
        "%macro from_include;\ninc = \"&g.\";\n%mend;\n",
    );
    let table = temp.write(
        "table.json",
        r#"{
  "variables": [
    {"key": "g", "value": "json"},
    {"scope": "useit", "key": "x", "value": "scoped"}
  ],
  "includes": ["inc/defs.sas"],
  "macro_sources": ["%macro useit; y = &x.; %mend;"]
}
"#,
    );
    let cli_include = temp.write("cliinc.sas", "%macro cli_macro;\nz = 1;\n%mend;\n");
    let main = temp.write(
        "main.sas",
        "data out;\n%from_include\n%useit\ng=\"&g.\";\nrun;\n",
    );
    let export = temp.path.join("export.json");

    let output = sast(&[
        "expand",
        main.to_str().unwrap(),
        "--macro-table",
        table.to_str().unwrap(),
        "--include",
        cli_include.to_str().unwrap(),
        "-D",
        "g=cli",
        "--emit-macro-table",
        export.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let expanded = stdout(&output);
    assert!(expanded.contains("inc = \"cli\";"), "{expanded}");
    assert!(expanded.contains("y = scoped;"), "{expanded}");
    assert!(expanded.contains("g=\"cli\";"), "{expanded}");

    let exported: Value = serde_json::from_str(
        &fs::read_to_string(&export).expect("exported macro table should exist"),
    )
    .expect("exported macro table must be JSON");
    assert!(
        exported["variables"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!({
                "scope": "global",
                "key": "g",
                "value": "cli"
            }))
    );
    assert!(
        exported["variables"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!({
                "scope": "useit",
                "key": "x",
                "value": "scoped"
            }))
    );
    for name in ["cli_macro", "from_include", "useit"] {
        assert!(
            exported["defined_macros"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value == name),
            "missing macro {name}: {exported}"
        );
    }

    // The export uses the input macro-table schema and can be loaded again.
    let roundtrip = sast(&[
        "expand",
        main.to_str().unwrap(),
        "--macro-table",
        export.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&roundtrip), 0, "{}", stderr(&roundtrip));

    temp.write(
        "nested_inc.sas",
        "%macro inner(x); inner=&x.; %mend;\n%macro outer(x); %inner(&x.) %mend;\n",
    );
    let nested_inc = temp.path.join("nested_inc.sas");
    let nested_main = temp.write("nested.sas", "data out;\n%outer(1)\nrun;\n");
    let depth0 = sast(&[
        "expand",
        nested_main.to_str().unwrap(),
        "--include",
        nested_inc.to_str().unwrap(),
        "--expand-depth",
        "0",
    ]);
    assert_eq!(exit_code(&depth0), 0, "{}", stderr(&depth0));
    assert!(stdout(&depth0).contains("%outer(1)"));
    let depth1 = sast(&[
        "expand",
        nested_main.to_str().unwrap(),
        "--include",
        nested_inc.to_str().unwrap(),
        "--expand-depth",
        "1",
    ]);
    assert_eq!(exit_code(&depth1), 0, "{}", stderr(&depth1));
    assert!(stdout(&depth1).contains("%inner(1)"));
}

#[test]
fn compact_ast_json_preserves_surface_and_macro_attribution() {
    let temp = TempDir::new("compact_ast");
    let (json, _, _) = parse_nested_json(&temp, "compact");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["detail"], "compact");
    assert!(json.get("expanded_text").is_some());

    let data_step = &json["items"][0];
    assert_eq!(data_step["kind"], "DataStep");
    assert_eq!(data_step["keyword"], "Data");
    assert_eq!(data_step["header"], "Data clean;");
    assert_eq!(data_step["macro"], "%build_step");
    assert_eq!(data_step["terminator"], "RUN;");
    assert_eq!(data_step["outputs"], serde_json::json!(["clean"]));

    let set = &data_step["body"][0];
    assert_eq!(set["kind"], "Set");
    assert_eq!(set["keyword"], "SET");
    assert_eq!(set["text"], "SET raw;");
    assert_eq!(set["macro"], "%build_step");
    assert_eq!(set["datasets"], serde_json::json!(["raw"]));

    let nested_assign = &data_step["body"][1];
    assert_eq!(nested_assign["kind"], "Assign");
    assert_eq!(nested_assign["target"], "flag");
    assert_eq!(nested_assign["macro"], "%add_flag < %build_step");

    let body_text = data_step["body"]
        .as_array()
        .unwrap()
        .iter()
        .map(|stmt| stmt["text"].as_str().unwrap())
        .collect::<String>();
    let reconstructed = format!(
        "{}{}{}",
        data_step["header"].as_str().unwrap(),
        body_text,
        data_step["terminator"].as_str().unwrap()
    );
    assert!(reconstructed.contains("Data clean;"));
    assert!(reconstructed.contains("SET raw;"));
    assert!(reconstructed.ends_with("RUN;"));

    let open_assign = &json["items"][1]["body"][0];
    assert_eq!(open_assign["kind"], "Assign");
    assert!(open_assign.get("macro").is_none());
    assert_eq!(
        open_assign["touched_vars"],
        serde_json::json!(["threshold"])
    );
}

#[test]
fn standard_ast_json_has_full_typed_ast_and_structured_origins() {
    let temp = TempDir::new("standard_ast");
    let (json, main, macros) = parse_nested_json(&temp, "standard");
    assert_eq!(json["detail"], "standard");
    assert!(json.get("files").is_none());
    assert!(json.get("source_map").is_none());
    assert!(!stdout_text(&json).contains("\"span\""));

    let nested_assign = &json["items"][0]["body"][1];
    assert_eq!(nested_assign["kind"], "Assign");
    assert_eq!(nested_assign["text"], "flag = 42;");
    assert_eq!(
        nested_assign["value"]["Literal"]["kind"]["Number"],
        serde_json::json!("42")
    );
    let origin = &nested_assign["origin"];
    assert!(
        origin["file"]
            .as_str()
            .unwrap()
            .ends_with("macros/common.sas"),
        "origin file did not point to {}: {origin}",
        macros.display()
    );
    assert_eq!(origin["line"], 8);
    assert_eq!(
        origin["macro_stack"],
        serde_json::json!(["build_step", "add_flag"])
    );
    assert!(
        origin["root_call_site"]["file"]
            .as_str()
            .unwrap()
            .ends_with("main.sas"),
        "root call site did not point to {}: {origin}",
        main.display()
    );
    assert_eq!(origin["root_call_site"]["line"], 1);
}

#[test]
fn full_ast_json_preserves_spans_files_and_source_map() {
    let temp = TempDir::new("full_ast");
    let (json, _, _) = parse_nested_json(&temp, "full");
    assert_eq!(json["detail"], "full");
    assert!(json["files"].as_array().unwrap().len() >= 2);
    assert!(json.get("source_map").is_some());
    let nested_assign = &json["items"][0]["body"][1];
    assert!(nested_assign.get("span").is_some());
    assert!(nested_assign.get("origin").is_some());
    assert!(
        serde_json::to_string(&nested_assign["target"])
            .unwrap()
            .contains("\"span\"")
    );
}

#[test]
fn cst_json_and_expr_ast_json_are_available() {
    let temp = TempDir::new("cst_expr_json");
    let include = temp.write("inc.sas", "%macro m; data x; x=1; run; %mend;\n");
    let main = temp.write("main.sas", "%m\n");
    let cst = sast(&[
        "parse",
        main.to_str().unwrap(),
        "--emit",
        "cst",
        "--format",
        "json",
        "--expand",
        "--include",
        include.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&cst), 0, "{}", stderr(&cst));
    let cst_json = json_stdout(&cst);
    assert!(cst_json.get("cst").is_some());
    assert!(cst_json.get("expanded_text").is_some());
    assert!(cst_json.get("files").is_some());
    assert!(cst_json.get("source_map").is_some());
    assert!(cst_json.get("diagnostics").is_some());

    let expr_file = temp.write("expr.sas", "1 + x");
    let expr = sast(&[
        "parse",
        expr_file.to_str().unwrap(),
        "--expr",
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "standard",
    ]);
    assert_eq!(exit_code(&expr), 0, "{}", stderr(&expr));
    let expr_json = json_stdout(&expr);
    assert_eq!(expr_json["detail"], "standard");
    assert!(expr_json["ast"].get("Binary").is_some());

    let expanded_expr_file = temp.write("expanded_expr.sas", "&x. + 1");
    let compact_expr = sast(&[
        "parse",
        expanded_expr_file.to_str().unwrap(),
        "--expr",
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
        "--expand",
        "-D",
        "x=2",
    ]);
    assert_eq!(exit_code(&compact_expr), 0, "{}", stderr(&compact_expr));
    let compact_expr_json = json_stdout(&compact_expr);
    assert_eq!(compact_expr_json["expr"]["text"], "2 + 1");
    assert_eq!(
        compact_expr_json["expr"]["touched_vars"],
        serde_json::json!(["x"])
    );
    assert!(compact_expr_json.get("ast").is_none());

    let standard_expr = sast(&[
        "parse",
        expanded_expr_file.to_str().unwrap(),
        "--expr",
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "standard",
        "--expand",
        "-D",
        "x=2",
    ]);
    assert_eq!(exit_code(&standard_expr), 0, "{}", stderr(&standard_expr));
    let standard_expr_json = json_stdout(&standard_expr);
    assert!(standard_expr_json.get("origin").is_some());
    assert!(standard_expr_json["ast"].get("Binary").is_some());
    assert_eq!(
        standard_expr_json["origin"]["touched_vars"],
        serde_json::json!(["x"])
    );
}

#[test]
fn nested_macro_depth_limited_and_full_ast_attribution() {
    let temp = TempDir::new("nested_depth_ast");
    let include = temp.write(
        "nested.sas",
        "%macro inner(v);\ninner = &v.;\n%mend;\n%macro mid(v);\n%inner(&v.)\n%mend;\n%macro outer(v);\ndata deep;\nset raw;\n%mid(&v.)\nrun;\n%mend;\n",
    );
    let main = temp.write("main.sas", "%outer(1)\n");

    let depth1 = sast(&[
        "parse",
        main.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
        "--include",
        include.to_str().unwrap(),
        "--expand-depth",
        "1",
    ]);
    assert_eq!(exit_code(&depth1), 0, "{}", stderr(&depth1));
    let depth1_json = json_stdout(&depth1);
    assert_eq!(depth1_json["diagnostics"], serde_json::json!([]));
    let data_step = &depth1_json["items"][0];
    assert_eq!(data_step["kind"], "DataStep");
    assert_eq!(data_step["macro"], "%outer");
    let set = &data_step["body"][0];
    assert_eq!(set["kind"], "Set");
    assert_eq!(set["macro"], "%outer");
    let unexpanded_mid = &data_step["body"][1];
    assert_eq!(unexpanded_mid["kind"], "Macro");
    assert_eq!(unexpanded_mid["text"], "%mid(1)");
    assert_eq!(unexpanded_mid["macro"], "%outer");

    let full = sast(&[
        "parse",
        main.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
        "--include",
        include.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&full), 0, "{}", stderr(&full));
    let full_json = json_stdout(&full);
    assert_eq!(full_json["diagnostics"], serde_json::json!([]));
    let innermost = &full_json["items"][0]["body"][1];
    assert_eq!(innermost["kind"], "Assign");
    assert_eq!(innermost["target"], "inner");
    assert_eq!(innermost["macro"], "%inner < %mid < %outer");
}

fn reconstruct_compact_program(items: &[Value]) -> String {
    let mut reconstructed = String::new();
    for item in items {
        if let Some(header) = item["header"].as_str() {
            reconstructed.push_str(header);
        }
        if let Some(body) = item["body"].as_array() {
            for stmt in body {
                reconstructed.push_str(stmt["text"].as_str().expect("compact stmt text"));
            }
        }
        if let Some(terminator) = item["terminator"].as_str() {
            reconstructed.push_str(terminator);
        }
    }
    reconstructed
}

#[test]
fn compact_ast_reconstruction_round_trips_through_check_with_original_casing() {
    let temp = TempDir::new("compact_reconstruction");
    temp.write(
        "macros.sas",
        "%macro build;\nData clean;\nSET raw;\nIF x > 0 THEN DO;\nflag = &limit.;\nEND;\nRUN;\n%mend;\n",
    );
    let table = temp.write(
        "table.json",
        r#"{"includes":["macros.sas"],"variables":[{"scope":"build","key":"limit","value":"100"}]}"#,
    );
    let main = temp.write("main.sas", "%build\nPROC SORT data=clean;\nBY id;\nQUIT;\n");

    let output = sast(&[
        "parse",
        main.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
        "--macro-table",
        table.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let json = json_stdout(&output);
    assert_eq!(json["diagnostics"], serde_json::json!([]));

    let reconstructed =
        reconstruct_compact_program(json["items"].as_array().expect("compact items array"));
    for expected in [
        "Data clean;",
        "SET raw;",
        "IF x > 0 THEN DO;",
        "DO;",
        "END;",
        "RUN;",
        "PROC SORT data=clean;",
        "QUIT;",
    ] {
        assert!(
            reconstructed.contains(expected),
            "reconstructed text lost {expected}: {reconstructed:?}"
        );
    }

    let reconstructed_file = temp.write("reconstructed.sas", &format!("{reconstructed}\n"));
    let check = sast(&["check", reconstructed_file.to_str().unwrap()]);
    assert_eq!(exit_code(&check), 0, "{}", stderr(&check));
    assert_eq!(stdout(&check), "");
    assert_eq!(stderr(&check), "");
}

#[test]
fn expanded_syntax_error_in_ast_json_points_to_macro_definition_and_call_site() {
    let temp = TempDir::new("expanded_error_json");
    let broken = temp.write(
        "broken.sas",
        "%macro broken;\ndata out;\nx = 1 + ;\nrun;\n%mend;\n",
    );
    let main = temp.write("main.sas", "%broken\n");

    let output = sast(&[
        "parse",
        main.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        "compact",
        "--include",
        broken.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 1);
    assert_eq!(stderr(&output), "");
    let json = json_stdout(&output);
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics array");
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["origin"] == "expanded" && diagnostic["severity"] == "error")
        .expect("expanded syntax error diagnostic");
    let labels = diagnostic["labels"].as_array().expect("diagnostic labels");
    assert!(
        labels.iter().any(|label| {
            label["style"] == "primary"
                && label["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with("broken.sas"))
        }),
        "missing primary broken.sas label: {diagnostic}"
    );
    assert!(
        labels.iter().any(|label| {
            label["style"] == "secondary"
                && label["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with("main.sas"))
        }),
        "missing secondary main.sas label: {diagnostic}"
    );
}

#[test]
fn check_and_analyze_accept_shared_macro_options() {
    let temp = TempDir::new("shared_options");
    temp.write("inc/defs.sas", "%macro shared; x = &g.; %mend;\n");
    let table = temp.write(
        "table.json",
        r#"{"variables":[{"key":"g","value":"1"}],"includes":["inc/defs.sas"]}"#,
    );
    let main = temp.write("main.sas", "data out;\n%shared\nrun;\n");

    let check = sast(&[
        "check",
        main.to_str().unwrap(),
        "--macro-table",
        table.to_str().unwrap(),
        "--expand-depth",
        "1",
    ]);
    assert_eq!(exit_code(&check), 0, "{}", stderr(&check));

    let analyze = sast(&[
        "analyze",
        main.to_str().unwrap(),
        "--macro-table",
        table.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&analyze), 0, "{}", stderr(&analyze));
}

fn stdout_text(value: &Value) -> String {
    serde_json::to_string(value).expect("serialize JSON value")
}
