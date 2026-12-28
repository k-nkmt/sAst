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
            "sast-sarif-cli-test-{}-{test_name}-{id}",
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

fn sarif(output: &Output) -> serde_json::Value {
    serde_json::from_str(&stdout(output)).expect("valid SARIF JSON")
}

#[test]
fn lint_sarif_has_document_tool_rules_results_and_severity_mapping() {
    let temp = TempDir::new("severity_mapping");
    let file = temp.write(
        "severities.sas",
        concat!(
            "%macro m; %put hi; %mend;\n",
            "data x;  \n",
            "x = 1 / 0;\n",
            "x = \"a\"eq\"b\";\n",
            "run;\n",
        ),
    );
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--preset",
        "none",
        "--select",
        "DAT001,DAT101,MCR301,HYG501",
        "--min-severity",
        "info",
        "--fail-on",
        "never",
        "--format",
        "sarif",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let sarif = sarif(&output);
    assert_eq!(
        sarif["$schema"],
        "https://json.schemastore.org/sarif-2.1.0.json"
    );
    assert_eq!(sarif["version"], "2.1.0");
    assert_eq!(sarif["runs"].as_array().unwrap().len(), 1);
    let run = &sarif["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "sast");
    assert!(run["tool"]["driver"]["version"].is_string());
    assert!(run["tool"]["driver"]["rules"].is_array());
    assert!(run["results"].is_array());

    let results = run["results"].as_array().unwrap();
    let by_code = |code: &str| {
        results
            .iter()
            .find(|result| result["ruleId"] == code)
            .unwrap_or_else(|| panic!("missing result for {code}: {results:?}"))
    };
    assert_eq!(by_code("DAT001")["level"], "error");
    assert_eq!(by_code("DAT001")["properties"]["sastSeverity"], "error");
    assert_eq!(by_code("DAT101")["level"], "warning");
    assert_eq!(by_code("DAT101")["properties"]["sastSeverity"], "warning");
    assert_eq!(by_code("MCR301")["level"], "note");
    assert_eq!(by_code("MCR301")["properties"]["sastSeverity"], "note");
    assert_eq!(by_code("HYG501")["level"], "note");
    assert_eq!(by_code("HYG501")["properties"]["sastSeverity"], "info");
    assert!(
        results
            .iter()
            .all(|result| result["properties"]["origin"] == "raw")
    );

    let rules = run["tool"]["driver"]["rules"].as_array().unwrap();
    let rule_ids = rules
        .iter()
        .map(|rule| rule["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rule_ids, ["DAT001", "DAT101", "HYG501", "MCR301"]);
    let dat001 = rules.iter().find(|rule| rule["id"] == "DAT001").unwrap();
    assert_eq!(
        dat001["shortDescription"]["text"],
        "division by literal zero"
    );
    assert_eq!(dat001["defaultConfiguration"]["level"], "error");
}

#[test]
fn lint_sarif_regions_use_one_based_utf8_character_columns() {
    let temp = TempDir::new("utf8_columns");
    let file = temp.write("utf8.sas", "data work.x;\nx = \"é\"eq\"b\";\nrun;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--preset",
        "none",
        "--select",
        "DAT101",
        "--format",
        "sarif",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let sarif = sarif(&output);
    let result = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|result| result["ruleId"] == "DAT101")
        .expect("DAT101 result");
    let region = &result["locations"][0]["physicalLocation"]["region"];
    assert_eq!(region["startLine"], 2);
    assert_eq!(region["startColumn"], 5);
    assert_eq!(region["endLine"], 2);
    // `é` is one Unicode scalar value but two UTF-8 bytes; 10 is the
    // character-column end, whereas a byte-column implementation would be 11.
    assert_eq!(region["endColumn"], 10);
}

#[test]
fn lint_sarif_combines_multiple_files_into_one_run() {
    let temp = TempDir::new("multi_file");
    let first = temp.write("project/first.sas", "data work.x;  \nrun;\n");
    let second = temp.write(
        "project/nested/second.sas",
        "data work.x;\nx = 1 / 0;\nrun;\n",
    );
    let target = temp.path.join("project");
    let output = sast(&[
        "lint",
        target.to_str().unwrap(),
        "--preset",
        "none",
        "--select",
        "DAT001,HYG501",
        "--min-severity",
        "info",
        "--fail-on",
        "never",
        "--format",
        "sarif",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let sarif = sarif(&output);
    assert_eq!(sarif["runs"].as_array().unwrap().len(), 1);
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    assert!(results.iter().any(|result| result["ruleId"] == "HYG501"));
    assert!(results.iter().any(|result| result["ruleId"] == "DAT001"));
    let uris = results
        .iter()
        .map(|result| {
            result["locations"][0]["physicalLocation"]["artifactLocation"]["uri"]
                .as_str()
                .unwrap()
        })
        .collect::<Vec<_>>();
    let first_uri = first.to_string_lossy().replace('\\', "/");
    let second_uri = second.to_string_lossy().replace('\\', "/");
    assert!(uris.iter().any(|uri| *uri == first_uri), "{uris:?}");
    assert!(uris.iter().any(|uri| *uri == second_uri), "{uris:?}");
}

#[test]
fn check_sarif_reports_syntax_diagnostics_and_external_rule_descriptor() {
    let temp = TempDir::new("check_syntax");
    let file = temp.write("bad.sas", "data broken; x = ; run;\n");
    let output = sast(&["check", file.to_str().unwrap(), "--format", "sarif"]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let sarif = sarif(&output);
    assert_eq!(sarif["version"], "2.1.0");
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    let syntax = results
        .iter()
        .find(|result| result["ruleId"] == "SAS-SYN-002")
        .expect("syntax result");
    assert_eq!(syntax["level"], "error");
    assert_eq!(syntax["properties"]["sastSeverity"], "error");
    assert!(syntax["locations"][0]["physicalLocation"]["region"]["startLine"].is_number());
    let rules = sarif["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .unwrap();
    let descriptor = rules
        .iter()
        .find(|rule| rule["id"] == "SAS-SYN-002")
        .expect("external rule descriptor");
    assert_eq!(descriptor["defaultConfiguration"]["level"], "error");
}

#[test]
fn check_sarif_expansion_has_related_locations_and_expanded_origin() {
    let temp = TempDir::new("check_related_locations");
    temp.write("sub/bad.sas", "data broken; x = ; run;\n");
    let main = temp.write("main.sas", "%include 'sub/bad.sas';\n");
    let output = sast(&[
        "check",
        main.to_str().unwrap(),
        "--expand",
        "--format",
        "sarif",
    ]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let sarif = sarif(&output);
    let result = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|result| result["ruleId"] == "SAS-SYN-002")
        .expect("syntax result");
    assert_eq!(result["properties"]["origin"], "expanded");
    let related = result["relatedLocations"].as_array().unwrap();
    assert_eq!(related.len(), 1, "{related:?}");
    assert_eq!(related[0]["id"], 1);
    assert!(
        related[0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("included `sub/bad.sas` from here")
    );
    let main_uri = main.to_string_lossy().replace('\\', "/");
    assert_eq!(
        related[0]["physicalLocation"]["artifactLocation"]["uri"],
        main_uri
    );
    assert_eq!(related[0]["physicalLocation"]["region"]["startLine"], 1);
}

#[test]
fn check_sarif_clean_file_has_empty_results_and_exit_zero() {
    let temp = TempDir::new("check_clean");
    let file = temp.write("clean.sas", "data work.x;\nx = 1;\nrun;\n");
    let output = sast(&["check", file.to_str().unwrap(), "--format", "sarif"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let sarif = sarif(&output);
    assert_eq!(sarif["version"], "2.1.0");
    assert_eq!(sarif["runs"][0]["results"], serde_json::json!([]));
}
