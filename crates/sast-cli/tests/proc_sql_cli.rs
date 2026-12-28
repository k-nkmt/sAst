use std::fs;
use std::path::{Path, PathBuf};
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
            "sast-cli-proc-sql-test-{}-{test_name}-{id}",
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

fn write_proc_sql_macro_fixture(temp: &TempDir) -> (PathBuf, PathBuf, PathBuf) {
    let macros = temp.write(
        "macros/sql_macros.sas",
        "%macro outer_sql;\nProc SQL;\n%inner_sql\nQUIT;\n%mend outer_sql;\n%macro inner_sql;\nCreate Table out(drop=tmp keep=id total) As Select a.id, sum(a.amt) format=dollar12.2 As total From lib.raw(where=(amt > &min_amt.) keep=id amt) As a Left Join ref(rename=(k=id)) As b On a.id = b.id Where a.id In (Select id From allowlist(keep=id)) Group By a.id;\nSelect count(*) Into :row_cnt Trimmed From out;\n%mend inner_sql;\n",
    );
    let table = temp.write(
        "macro-table.json",
        r#"{
  "variables": [
    {"scope": "inner_sql", "key": "min_amt", "value": "100"}
  ],
  "includes": ["macros/sql_macros.sas"]
}
"#,
    );
    let main = temp.write("main.sas", "%outer_sql\n");
    (main, macros, table)
}

fn parse_proc_sql_json(main: &Path, table: &Path, detail: &str, extra_args: &[&str]) -> Value {
    let mut args = vec![
        "parse",
        main.to_str().unwrap(),
        "--emit",
        "ast",
        "--format",
        "json",
        "--detail",
        detail,
        "--macro-table",
        table.to_str().unwrap(),
    ];
    args.extend_from_slice(extra_args);
    let output = sast(&args);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    json_stdout(&output)
}

#[test]
fn proc_sql_three_detail_levels_with_nested_macros_and_dataset_options() {
    let temp = TempDir::new("three_detail_levels");
    let (main, _, table) = write_proc_sql_macro_fixture(&temp);

    let compact = parse_proc_sql_json(&main, &table, "compact", &[]);
    let item = &compact["items"][0];
    assert_eq!(item["kind"], "ProcStep");
    assert_eq!(item["keyword"], "Proc");
    assert_eq!(item["header"], "Proc SQL;");
    assert_eq!(item["terminator"], "QUIT;");

    let create = &item["body"][0];
    assert_eq!(create["kind"], "CreateTable");
    assert_eq!(create["keyword"], "Create");
    assert_eq!(create["target"], "out");
    assert_eq!(
        create["tables"],
        serde_json::json!(["lib.raw", "ref", "allowlist"])
    );
    assert_eq!(create["macro"], "%inner_sql < %outer_sql");

    let select = &item["body"][1];
    assert_eq!(select["kind"], "Select");
    assert_eq!(select["keyword"], "Select");
    assert_eq!(select["tables"], serde_json::json!(["out"]));
    assert_eq!(select["into_vars"], serde_json::json!(["row_cnt"]));

    let body_text = item["body"]
        .as_array()
        .unwrap()
        .iter()
        .map(|stmt| stmt["text"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let reconstructed = format!(
        "{}\n{}\n{}",
        item["header"].as_str().unwrap(),
        body_text,
        item["terminator"].as_str().unwrap()
    );
    assert!(reconstructed.contains("Proc SQL;"));
    assert!(reconstructed.contains("Create Table"));
    assert!(reconstructed.contains("Select count(*)"));
    assert!(reconstructed.ends_with("QUIT;"));
    let reconstructed_file = temp.write("reconstructed.sas", &reconstructed);
    let check = sast(&["check", reconstructed_file.to_str().unwrap()]);
    assert_eq!(exit_code(&check), 0, "{}", stderr(&check));
    assert_eq!(stdout(&check), "");
    assert_eq!(stderr(&check), "");

    let standard = parse_proc_sql_json(&main, &table, "standard", &[]);
    assert!(standard.get("files").is_none());
    assert!(standard.get("source_map").is_none());
    let standard_text = serde_json::to_string(&standard).unwrap();
    assert!(!standard_text.contains("\"span\""));
    let sql_create = &standard["items"][0]["body"]["Sql"][0];
    assert_eq!(sql_create["kind"], "CreateTable");
    assert_eq!(sql_create["keyword"], "Create");
    let target_text = serde_json::to_string(&sql_create["target"]).unwrap();
    assert!(target_text.contains("\"Drop\""), "{target_text}");
    assert!(target_text.contains("\"Keep\""), "{target_text}");
    let create_kind_text = serde_json::to_string(&sql_create["create_kind"]).unwrap();
    assert!(
        create_kind_text.contains("\"AsQuery\""),
        "{create_kind_text}"
    );
    assert!(create_kind_text.contains("\"Join\""), "{create_kind_text}");
    assert!(
        create_kind_text.contains("\"Subquery\""),
        "{create_kind_text}"
    );
    assert!(create_kind_text.contains("allowlist"), "{create_kind_text}");
    let origin = &sql_create["origin"];
    assert_eq!(
        origin["macro_stack"],
        serde_json::json!(["outer_sql", "inner_sql"])
    );
    assert!(
        origin["root_call_site"]["file"]
            .as_str()
            .unwrap()
            .ends_with("main.sas"),
        "{origin}"
    );
    assert_eq!(
        origin["touched_vars"],
        serde_json::json!(["min_amt"]),
        "{origin}"
    );

    let full = parse_proc_sql_json(&main, &table, "full", &[]);
    assert!(full["files"].as_array().unwrap().len() >= 2);
    assert!(full.get("source_map").is_some());
    let full_create = &full["items"][0]["body"]["Sql"][0];
    assert!(full_create["target"].get("span").is_some());
    assert!(full_create.get("span").is_some());
    let full_create_text = serde_json::to_string(full_create).unwrap();
    assert!(full_create_text.contains("\"span\""));
}

#[test]
fn proc_sql_depth_limited_expansion_keeps_inner_macro_stmt() {
    let temp = TempDir::new("depth_limited");
    let (main, _, table) = write_proc_sql_macro_fixture(&temp);
    let json = parse_proc_sql_json(&main, &table, "compact", &["--expand-depth", "1"]);
    let item = &json["items"][0];
    assert_eq!(item["kind"], "ProcStep");
    assert_eq!(item["header"], "Proc SQL;");
    assert_eq!(item["terminator"], "QUIT;");
    let body = item["body"].as_array().unwrap();
    assert_eq!(body.len(), 1);
    assert_eq!(body[0]["kind"], "Macro");
    assert_eq!(body[0]["text"], "%inner_sql");
    assert_eq!(body[0]["macro"], "%outer_sql");
}

#[test]
fn sast_analyze_reports_proc_sql_lineage_and_select_into_dynamic_macro_writes() {
    let temp = TempDir::new("analyze_proc_sql");
    let file = temp.write(
        "pipeline.sas",
        "data raw;\nx = 1;\nrun;\nproc sql;\ncreate table joined(drop=tmp) as select x from raw(where=(x > 0));\nselect count(*) into :n trimmed from joined;\nquit;\ndata final;\nset joined;\nrun;\n",
    );

    let json_output = sast(&["analyze", file.to_str().unwrap(), "--emit", "json"]);
    assert_eq!(exit_code(&json_output), 0, "{}", stderr(&json_output));
    let json = json_stdout(&json_output);
    let report = &json["files"][0];
    let edges = report["edges"].as_array().unwrap();
    assert!(
        edges
            .iter()
            .any(|edge| edge["from_step"] == 0 && edge["to_step"] == 1 && edge["dataset"] == "raw"),
        "{edges:?}"
    );
    assert!(
        edges.iter().any(|edge| edge["from_step"] == 1
            && edge["to_step"] == 2
            && edge["dataset"] == "joined"),
        "{edges:?}"
    );
    let writes = report["proc_dynamic_macro_writes"].as_array().unwrap();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0]["routine"], "proc sql into");
    assert_eq!(writes[0]["target"], "n");
    assert!(
        report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"] == "SAS-SEM-005"
                && diagnostic["severity"] == "warning"),
        "{}",
        serde_json::to_string_pretty(&report["diagnostics"]).unwrap()
    );

    let summary_output = sast(&["analyze", file.to_str().unwrap(), "--emit", "summary"]);
    assert_eq!(exit_code(&summary_output), 0, "{}", stderr(&summary_output));
    let summary = stdout(&summary_output);
    assert!(summary.contains("step 0 -> step 1 (raw)"), "{summary}");
    assert!(summary.contains("step 1 -> step 2 (joined)"), "{summary}");
    assert!(
        summary.contains("proc_dynamic_macro_writes: n"),
        "{summary}"
    );
    assert!(summary.contains("SAS-SEM-005"), "{summary}");
}
