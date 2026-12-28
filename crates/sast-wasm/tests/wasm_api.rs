use serde_json::Value;

fn json(text: String) -> Value {
    serde_json::from_str(&text).expect("valid JSON response")
}

#[test]
fn version_and_list_rules_are_available() {
    assert_eq!(sast_wasm::run_version(), env!("CARGO_PKG_VERSION"));
    assert_eq!(sast_wasm::version(), env!("CARGO_PKG_VERSION"));

    let rules = json(sast_wasm::list_rules());
    let rules = rules.as_array().expect("rules array");
    assert_eq!(rules.len(), 78);
    assert!(rules.iter().all(|rule| {
        rule["id"].is_string()
            && rule["prefix"].is_string()
            && rule["default_severity"].is_string()
            && rule["summary"].is_string()
            && rule["explanation"].is_string()
            && rule["fix_kind"].is_string()
            && rule["opt_in"].is_boolean()
    }));
    assert!(rules.iter().any(|rule| rule["id"] == "DAT001"));
}

#[test]
fn lint_default_clarity_strict_and_rendered_text() {
    let source = "DATA x;\nx=1;\nRUN;\n";
    let default = json(sast_wasm::lint(source, None));
    assert_eq!(default["error"], Value::Null);
    assert!(!default["diagnostics"].as_array().unwrap().is_empty());
    assert!(!default["rendered_text"].as_str().unwrap().is_empty());
    assert_eq!(default["applied_fixes"], 0);

    let clarity = json(sast_wasm::lint(
        source,
        Some(r#"{"preset":"clarity"}"#.to_string()),
    ));
    assert_eq!(clarity["error"], Value::Null);
    assert!(!clarity["diagnostics"].as_array().unwrap().is_empty());

    let fragment = "%macro extra_cond;\n and status = 'OK'\n%mend;\n";
    let lenient = json(sast_wasm::lint(fragment, None));
    assert!(
        !lenient["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"].as_str().unwrap().starts_with("SAS-SYN-"))
    );
    let strict = json(sast_wasm::lint(
        fragment,
        Some(r#"{"strict_macro_syntax":true}"#.to_string()),
    ));
    assert!(
        strict["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"].as_str().unwrap().starts_with("SAS-SYN-")),
        "{strict}"
    );
}

#[test]
fn lint_info_visibility_does_not_change_safe_fixes() {
    let source = "DATA work.class;\nset sashelp.class;\nRUN;\n";
    let hidden = json(sast_wasm::lint(
        source,
        Some(r#"{"preset":"clarity","apply_safe_fixes":true}"#.to_string()),
    ));
    let visible = json(sast_wasm::lint(
        source,
        Some(r#"{"preset":"clarity","apply_safe_fixes":true,"include_info":true}"#.to_string()),
    ));
    assert!(
        !hidden["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["severity"] == "info")
    );
    assert!(
        visible["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["severity"] == "info")
    );
    assert!(visible["applied_fixes"].as_u64().unwrap() > 0);
    assert_eq!(hidden["fixed_source"], visible["fixed_source"]);
}

#[test]
fn lint_apply_safe_fixes_returns_fixed_source() {
    let response = json(sast_wasm::lint(
        "%macro foo();\n%mend;\n",
        Some(r#"{"apply_safe_fixes":true}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    assert!(response["applied_fixes"].as_u64().unwrap() > 0);
    let fixed = response["fixed_source"].as_str().expect("fixed source");
    assert!(fixed.contains("%mend foo;"), "{fixed}");
    let diagnostic = response["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["code"] == "MCR301")
        .unwrap_or_else(|| panic!("MCR301 diagnostic missing: {response}"));
    assert_eq!(diagnostic["has_safe_fix"], true);
    assert!(
        diagnostic["fix_description"]
            .as_str()
            .unwrap()
            .contains("macro name")
    );
}

#[test]
fn lint_expand_and_invalid_options_are_safe() {
    let response = json(sast_wasm::lint(
        "%let x=1;  \ndata work.a;\nx=&x;\nrun;\n",
        Some(r#"{"expand":true,"apply_safe_fixes":true}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    assert!(response["applied_fixes"].as_u64().unwrap() > 0);
    assert!(
        response["fixed_source"]
            .as_str()
            .expect("raw fixed source")
            .contains("%let x=1;\n")
    );
    assert!(response["diagnostics"].is_array());

    let invalid = json(sast_wasm::lint(
        "data x; run;",
        Some("{not json".to_string()),
    ));
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("invalid options JSON")
    );
    assert!(invalid["diagnostics"].as_array().unwrap().is_empty());
}

#[test]
fn lint_reports_utf16_positions_for_japanese_and_emoji() {
    let response = json(sast_wasm::lint(
        "data x;\n日本🙂=1;\n",
        Some(r#"{"preset":"none"}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    let emoji = response["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["start_offset"] == 14)
        .unwrap_or_else(|| panic!("emoji diagnostic missing: {response}"));
    assert_eq!(emoji["utf16_line"], 1);
    assert_eq!(emoji["utf16_col"], 2);
    assert_eq!(emoji["utf16_end_line"], 1);
    assert_eq!(emoji["utf16_end_col"], 4);
    assert!(emoji["labels"].as_array().unwrap()[0]["utf16_col"] == 2);
}

#[test]
fn format_default_custom_and_invalid_options() {
    let source = "DATA x;\nx=1;\nRUN;\n";
    let default = json(sast_wasm::format(source, None));
    assert_eq!(default["error"], Value::Null);
    assert_eq!(default["changed"], true);
    assert_eq!(default["formatted"], "data x;\n  x = 1;\nrun;\n");

    let custom = json(sast_wasm::format(
        source,
        Some(r#"{"indent_width":4,"line_length":100,"preset":"efficiency"}"#.to_string()),
    ));
    assert_eq!(custom["error"], Value::Null);
    assert!(
        custom["formatted"]
            .as_str()
            .unwrap()
            .contains("\n    x = 1;")
    );

    let invalid = json(sast_wasm::format(
        source,
        Some(r#"{"preset":"bogus"}"#.to_string()),
    ));
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("invalid preset")
    );
}

#[test]
fn expand_returns_text_puts_diagnostics_and_rendered_text() {
    let response = json(sast_wasm::expand(
        "%let x=42;\n%put value=&x;\ndata work.a;\ny=&x;\nrun;\n",
        None,
    ));
    assert_eq!(response["error"], Value::Null);
    assert!(
        response["expanded_text"]
            .as_str()
            .unwrap()
            .contains("y=42;")
    );
    assert!(
        response["put_outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|output| output.as_str().unwrap().contains("value=42")),
        "{response}"
    );
    assert!(response["diagnostics"].is_array());
    assert!(response["rendered_text"].is_string());
}

#[test]
fn analyze_reports_symbols_and_dataset_lineage() {
    let response = json(sast_wasm::analyze(
        "data work.one;\nx=1;\nrun;\ndata work.two;\nset work.one;\ny=x;\nrun;\n",
        None,
    ));
    assert_eq!(response["error"], Value::Null);
    let steps = response["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert!(
        steps[0]["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|symbol| { symbol["name"] == "x" && symbol["write_count"] == 1 })
    );
    assert!(
        steps[1]["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|input| input == "work.one")
    );
    assert!(
        steps[1]["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|symbol| {
                symbol["name"] == "y" && symbol["read_count"] == 0 && symbol["write_count"] == 1
            })
    );
    assert!(
        response["lineage"]["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|input| input == "work.one")
    );
    assert!(
        response["lineage"]["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|output| output == "work.two")
    );
    let edges = response["lineage"]["edges"].as_array().unwrap();
    assert!(
        edges
            .iter()
            .any(|edge| { edge["from"] == 0 && edge["to"] == 1 && edge["step_kind"] == "data" }),
        "{response}"
    );
    assert!(response["diagnostics"].is_array());
}

#[test]
fn parse_ast_returns_ast_and_diagnostics_without_panicking() {
    let response = json(sast_wasm::parse_ast("data x;\nselect ;\n", None));
    assert_eq!(response["error"], Value::Null);
    assert!(response["ast"].is_object());
    assert!(
        response["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"].as_str().unwrap().starts_with("SAS-SYN-")),
        "{response}"
    );

    let expanded = json(sast_wasm::parse_ast(
        "%let x=1;\ndata a;\nx=&x;\nrun;\n",
        Some(r#"{"expand":true}"#.to_string()),
    ));
    assert_eq!(expanded["error"], Value::Null);
    assert!(expanded["ast"].is_object());

    let invalid = json(sast_wasm::parse_ast(
        "data x; run;",
        Some("{bad".to_string()),
    ));
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("invalid options JSON")
    );
    assert_eq!(invalid["ast"], Value::Null);
}

#[test]
fn lint_expand_preserves_raw_macro_rule_diagnostics() {
    let response = json(sast_wasm::lint(
        "%macro outer;\n%macro inner;\n%mend inner;\n%mend outer;\n%outer;\n",
        Some(r#"{"expand":true}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    assert!(
        response["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"] == "MCR101"
                && diagnostic["origin"] == "raw"
                && diagnostic["line"] == 2),
        "{response}"
    );
}

#[test]
fn lint_expand_remaps_diagnostics_to_original_source() {
    let response = json(sast_wasm::lint(
        "%macro bad;\nselect ;\n%mend;\n%bad;\n",
        Some(r#"{"expand":true}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    let diagnostic = response["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["code"] == "SAS-SYN-002")
        .unwrap_or_else(|| panic!("expanded syntax diagnostic missing: {response}"));
    assert_eq!(diagnostic["origin"], "expanded");
    assert_eq!(diagnostic["line"], 2);
    assert_eq!(diagnostic["utf16_line"], 1);
    assert!(
        diagnostic["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|label| {
                label["style"] == "secondary"
                    && label["message"]
                        .as_str()
                        .unwrap()
                        .contains("in this expansion of macro `%bad`")
            }),
        "{response}"
    );
    assert!(
        response["rendered_text"]
            .as_str()
            .unwrap()
            .contains("(in %macro bad)")
    );
}

#[test]
fn invalid_options_are_structured_errors_for_all_json_apis() {
    for response in [
        json(sast_wasm::expand("data x; run;", Some("{bad".to_string()))),
        json(sast_wasm::analyze("data x; run;", Some("{bad".to_string()))),
        json(sast_wasm::format("data x; run;", Some("{bad".to_string()))),
    ] {
        assert!(
            response["error"]
                .as_str()
                .unwrap()
                .contains("invalid options JSON"),
            "{response}"
        );
    }
}

#[test]
fn macro_table_variables_scopes_and_macro_sources_are_preloaded() {
    let options = r#"{"expand":true,"macro_table":{"globals":{"env":"prod"},"variables":[{"scope":"global","key":"g","value":"gv"},{"scope":"show","key":"x","value":"scoped"}],"macro_sources":["%macro show;\n%put scoped=&x global=&g env=&env;\nselect ;\ndata work.from_macro;\ny=\"&env\";\nrun;\n%mend;\n"]}}"#.to_string();

    let expanded = json(sast_wasm::expand("%show;\n", Some(options.clone())));
    assert_eq!(expanded["error"], Value::Null);
    assert!(
        expanded["expanded_text"]
            .as_str()
            .unwrap()
            .contains("data work.from_macro;")
    );
    assert!(
        expanded["put_outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|output| output.as_str().unwrap() == "scoped=scoped global=gv env=prod"),
        "{expanded}"
    );

    let linted = json(sast_wasm::lint("%show;\n", Some(options.clone())));
    assert_eq!(linted["error"], Value::Null);
    let diagnostic = linted["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["code"] == "SAS-SYN-002")
        .unwrap_or_else(|| panic!("macro-source syntax diagnostic missing: {linted}"));
    assert_eq!(diagnostic["origin"], "expanded");
    assert_eq!(diagnostic["labels"][0]["file"], "macro_table[0].sas");
    assert_eq!(diagnostic["labels"][0]["line"], 3);
    assert!(
        linted["rendered_text"]
            .as_str()
            .unwrap()
            .contains("macro_table[0].sas:3:1")
    );

    let analyzed = json(sast_wasm::analyze("%show;\n", Some(options)));
    assert_eq!(analyzed["error"], Value::Null);
    assert!(
        analyzed["lineage"]["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|output| output == "work.from_macro"),
        "{analyzed}"
    );
    assert!(
        analyzed["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["labels"][0]["file"] == "macro_table[0].sas")
    );

    let parsed = json(sast_wasm::parse_ast(
        "%show;\n",
        Some(r#"{"expand":true,"macro_table":{"macro_sources":["%macro show;\ndata work.ast;\nrun;\n%mend;\n"]}}"#.to_string()),
    ));
    assert_eq!(parsed["error"], Value::Null);
    assert!(parsed["ast"].is_object());
}

#[test]
fn macro_table_globals_shorthand_expands_variables() {
    let response = json(sast_wasm::expand(
        "%put env=&env;\n",
        Some(r#"{"macro_table":{"globals":{"env":"prod"}}}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    assert!(
        response["put_outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|output| output == "env=prod"),
        "{response}"
    );
}

#[test]
fn macro_table_empty_variable_key_is_structured_error() {
    let response = json(sast_wasm::expand(
        "data x; run;",
        Some(
            r#"{"macro_table":{"variables":[{"scope":"global","key":"","value":"x"}]}}"#
                .to_string(),
        ),
    ));
    assert!(
        response["error"]
            .as_str()
            .unwrap()
            .contains("macro_table.variables[0] has an empty key"),
        "{response}"
    );
    assert_eq!(response["expanded_text"], "");
}

#[test]
fn analyze_returns_ast_item_summaries_and_edge_dataset_names() {
    let source = concat!(
        "data work.one;\n",
        "set sashelp.class;\n",
        "keep name age;\n",
        "run;\n",
        "proc sql;\n",
        "create table work.two as select * from work.one;\n",
        "quit;\n",
        "%macro demo(a, b);\n",
        "data work.in_macro;\n",
        "run;\n",
        "%mend demo;\n"
    );
    let response = json(sast_wasm::analyze(source, None));
    assert_eq!(response["error"], Value::Null);

    let items = response["ast_items"].as_array().expect("ast items");
    let data = items
        .iter()
        .find(|item| item["kind"] == "data_step")
        .unwrap_or_else(|| panic!("DATA item missing: {response}"));
    assert_eq!(data["title"], "DATA work.one");
    assert_eq!(data["start_line"], 1);
    assert_eq!(data["end_line"], 4);
    assert!(
        data["details"]
            .as_array()
            .unwrap()
            .iter()
            .any(|detail| detail == "SET sashelp.class"),
        "{data}"
    );
    assert!(
        data["details"]
            .as_array()
            .unwrap()
            .iter()
            .any(|detail| detail.as_str().unwrap().starts_with("KEEP ")),
        "{data}"
    );

    let proc_sql = items
        .iter()
        .find(|item| item["kind"] == "proc_sql")
        .unwrap_or_else(|| panic!("PROC SQL item missing: {response}"));
    assert_eq!(proc_sql["title"], "PROC SQL");
    assert!(
        proc_sql["details"]
            .as_array()
            .unwrap()
            .iter()
            .any(|detail| detail == "CREATE TABLE work.two AS SELECT ..."),
        "{proc_sql}"
    );

    let macro_def = items
        .iter()
        .find(|item| item["kind"] == "macro_def")
        .unwrap_or_else(|| panic!("macro item missing: {response}"));
    assert_eq!(macro_def["title"], "%macro demo(a, b)");
    assert!(
        macro_def["details"]
            .as_array()
            .unwrap()
            .iter()
            .any(|detail| detail == "parameters: a, b"),
        "{macro_def}"
    );
    assert!(
        macro_def["children"]
            .as_array()
            .unwrap()
            .iter()
            .any(|child| child["kind"] == "data_step" && child["title"] == "DATA work.in_macro"),
        "{macro_def}"
    );

    assert!(
        response["lineage"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["dataset"] == "one"),
        "{response}"
    );
}

#[test]
fn analyze_expanded_ast_item_lines_use_expanded_text() {
    let response = json(sast_wasm::analyze(
        "%macro make;\ndata work.expanded;\nrun;\n%mend make;\n%make;\n",
        Some(r#"{"expand":true}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    let data = response["ast_items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "data_step" && item["title"] == "DATA work.expanded")
        .unwrap_or_else(|| panic!("expanded DATA item missing: {response}"));
    assert!(data["start_line"].as_u64().unwrap() >= 1, "{data}");
    assert!(data["end_line"].as_u64().unwrap() >= data["start_line"].as_u64().unwrap());
}

#[test]
fn parse_compact_matches_cli_compact_surface_shape() {
    let source = concat!(
        "data work.one;\n",
        "set sashelp.class;\n",
        "keep name age;\n",
        "run;\n",
        "proc sql;\n",
        "create table work.two as select name, age from work.one where age > 12;\n",
        "quit;\n"
    );
    let response = json(sast_wasm::parse_compact(source, None));
    assert_eq!(response["error"], Value::Null);
    assert_eq!(response["schema_version"], 1);
    assert_eq!(response["detail"], "compact");
    assert_eq!(response["file"], "playground.sas");

    let items = response["items"].as_array().expect("compact items");
    let data = items
        .iter()
        .find(|item| item["kind"] == "DataStep")
        .unwrap_or_else(|| panic!("DataStep missing: {response}"));
    assert_eq!(
        data["keyword"].as_str().unwrap().to_ascii_lowercase(),
        "data"
    );
    assert!(data["header"].is_string(), "{data}");
    assert!(
        data["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|output| output == "work.one"),
        "{data}"
    );
    let body = data["body"].as_array().expect("DATA body");
    assert!(
        body.iter()
            .any(|stmt| stmt["kind"] == "Set" && stmt["datasets"][0] == "sashelp.class"),
        "{data}"
    );
    assert!(
        body.iter()
            .any(|stmt| stmt["kind"] == "Keep" && stmt["vars"][0] == "name"),
        "{data}"
    );
    assert_eq!(
        data["terminator"]
            .as_str()
            .unwrap()
            .trim_end_matches(';')
            .to_ascii_lowercase(),
        "run"
    );

    let proc_sql = items
        .iter()
        .find(|item| item["kind"] == "ProcStep")
        .unwrap_or_else(|| panic!("ProcStep missing: {response}"));
    assert_eq!(
        proc_sql["keyword"].as_str().unwrap().to_ascii_lowercase(),
        "proc"
    );
    assert!(proc_sql["header"].is_string(), "{proc_sql}");
    let sql_body = proc_sql["body"].as_array().expect("SQL body");
    let create = sql_body
        .iter()
        .find(|stmt| stmt["kind"] == "CreateTable")
        .unwrap_or_else(|| panic!("CreateTable missing: {proc_sql}"));
    assert_eq!(create["target"], "work.two");
    assert!(
        create["tables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|table| table == "work.one"),
        "{create}"
    );
    assert_eq!(
        proc_sql["terminator"]
            .as_str()
            .unwrap()
            .trim_end_matches(';')
            .to_ascii_lowercase(),
        "quit"
    );
    assert!(response["diagnostics"].is_array());
}

#[test]
fn parse_compact_expand_includes_expanded_text_and_macro_attribution() {
    let response = json(sast_wasm::parse_compact(
        "%make;\n",
        Some(r#"{"expand":true,"macro_table":{"globals":{"env":"prod"},"macro_sources":["%macro make;\ndata work.&env._generated;\nx=1;\nrun;\n%mend make;\n"]}}"#.to_string()),
    ));
    assert_eq!(response["error"], Value::Null);
    assert!(
        response["expanded_text"]
            .as_str()
            .expect("expanded_text")
            .contains("data work.prod_generated;"),
        "{response}"
    );

    fn has_macro_key(value: &Value) -> bool {
        match value {
            Value::Object(object) => {
                object.contains_key("macro") || object.values().any(has_macro_key)
            }
            Value::Array(values) => values.iter().any(has_macro_key),
            _ => false,
        }
    }
    assert!(
        has_macro_key(&response["items"]),
        "macro attribution missing: {response}"
    );
}

#[test]
fn parse_compact_invalid_options_are_structured_errors() {
    let invalid_json = json(sast_wasm::parse_compact(
        "data x; run;",
        Some("{bad".to_string()),
    ));
    assert!(
        invalid_json["error"]
            .as_str()
            .unwrap()
            .contains("invalid options JSON"),
        "{invalid_json}"
    );

    let invalid_table = json(sast_wasm::parse_compact(
        "data x; run;",
        Some(
            r#"{"macro_table":{"variables":[{"scope":"global","key":"","value":"x"}]}}"#
                .to_string(),
        ),
    ));
    assert!(
        invalid_table["error"]
            .as_str()
            .unwrap()
            .contains("empty key"),
        "{invalid_table}"
    );
}

#[test]
fn lint_rule_settings_and_line_length_apply() {
    let source = "data x;\n  x = 123456789;\nrun;\n";
    let response = json(sast_wasm::lint(source, Some(r#"{"preset":"none","include_info":true,"line_length":10,"severity":{"FMT502":"warning"}}"#.to_string())));
    assert_eq!(response["error"], Value::Null);
    assert!(
        response["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "FMT502" && d["severity"] == "warning")
    );
    let disabled = json(sast_wasm::lint(source, Some(r#"{"preset":"default","include_info":true,"line_length":10,"severity":{"FMT502":"off"}}"#.to_string())));
    assert!(
        !disabled["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "FMT502")
    );
    let invalid = json(sast_wasm::lint(
        source,
        Some(r#"{"severity":{"FMT502":"wrong"}}"#.to_string()),
    ));
    assert!(invalid["error"].is_string());
    let rules = json(sast_wasm::list_rules());
    let rule = rules
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "FMT502")
        .unwrap();
    assert_eq!(rule["presets"]["default"], "info");
    assert_eq!(rule["presets"]["none"], "off");
}

#[test]
fn standard_json_exposes_detailed_surface_without_spans() {
    let value = json(sast_wasm::parse_standard(
        "data work.x;\n  x=1;\nrun;\n",
        None,
    ));
    assert_eq!(value["detail"], "standard");
    assert_eq!(value["items"][0]["header"], "data work.x;");
    assert_eq!(value["items"][0]["body"][0]["kind"], "Assign");
    assert!(value["items"][0].get("span").is_none());
    assert!(value["items"][0]["origin"]["line"].is_number());
}

#[test]
fn lint_style_options_change_diagnostics_and_are_validated() {
    let source = "data x;\n    x=1;\nrun;\n";
    let opts = |width| {
        format!(
            r#"{{"preset":"none","include_info":true,"severity":{{"FMT501":"info","FMT504":"info"}},"style":{{"indent_width":{width},"binary_op_spaces":0}}}}"#
        )
    };
    let four = json(sast_wasm::lint(source, Some(opts(4))));
    assert!(
        four["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["code"] != "FMT501" && d["code"] != "FMT504")
    );
    let two = json(sast_wasm::lint(source, Some(opts(2))));
    assert!(
        two["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "FMT501")
    );
    assert!(json(sast_wasm::lint(source, Some(opts(5))))["error"].is_string());
    assert!(
        json(sast_wasm::lint(
            source,
            Some(r#"{"style":{"binary_op_spaces":2}}"#.into())
        ))["error"]
            .is_string()
    );
    assert!(
        json(sast_wasm::lint(
            source,
            Some(r#"{"style":{"data_step_ne":"?"}}"#.into())
        ))["error"]
            .is_string()
    );
}

#[test]
fn lint_rule_options_control_rules_and_reject_invalid_values() {
    let source = "%macro UPPER; %mend UPPER;";
    let settings = r#"{"preset":"none","include_info":true,"severity":{"NAM301":"note"},"rule_options":{"NAM301":{"suffix":"_util"}}}"#;
    let response = json(sast_wasm::lint(source, Some(settings.into())));
    assert!(
        response["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "NAM301")
    );
    let invalid = json(sast_wasm::lint(
        source,
        Some(r#"{"rule_options":{"CMP301":{"max_depth":0}}}"#.into()),
    ));
    assert!(invalid["error"].is_string());
}

#[test]
fn pol307_always_checks_sql_and_rejects_removed_option() {
    let source = "proc sql; select a || b from t; quit;";
    let enabled = json(sast_wasm::lint(
        source,
        Some(r#"{"preset":"none","severity":{"POL307":"note"}}"#.into()),
    ));
    assert!(
        enabled["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "POL307")
    );
    let removed = json(sast_wasm::lint(
        source,
        Some(r#"{"rule_options":{"POL307":{"check_sql":false}}}"#.into()),
    ));
    assert!(
        removed["error"]
            .as_str()
            .unwrap()
            .contains("POL307.check_sql")
    );
}

#[test]
fn pol302_requires_iso_specific_formats() {
    let source = "data x; format dt yymmdd10.; run;";
    let enabled = json(sast_wasm::lint(
        source,
        Some(r#"{"preset":"none","severity":{"POL302":"note"}}"#.into()),
    ));
    assert!(
        enabled["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "POL302")
    );
    let removed = json(sast_wasm::lint(
        source,
        Some(r#"{"rule_options":{"POL302":{"allow_yymmdd10":true}}}"#.into()),
    ));
    assert!(
        removed["error"]
            .as_str()
            .unwrap()
            .contains("POL302.allow_yymmdd10")
    );
}

#[test]
fn fmt507_preview_uses_original_macro_body_even_when_expanding() {
    let source =
        "%macro m;\n  data work.a;\n  run;\n  proc print data=work.a;\n  run;\n%mend m;\n%m\n%m\n";
    let options = r#"{"preset":"none","severity":{"FMT507":"info"},"expand":true,"include_info":true,"apply_safe_fixes":true}"#;
    let lint = |s: &str| json(sast_wasm::lint(s, Some(options.into())));
    let result = lint(source);
    let fixed = source.replace("run;\n  proc", "run;\n\n  proc");
    assert_eq!(result["fixed_source"], fixed);
    let diagnostics = result["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{result}");
    assert_eq!(diagnostics[0]["code"], "FMT507");
    assert_eq!(diagnostics[0]["has_safe_fix"], true);
    let again = lint(&fixed);
    assert!(
        again["diagnostics"].as_array().unwrap().is_empty(),
        "{again}"
    );
    assert_eq!(again["fixed_source"], Value::Null);
}
