use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lsp_server::{Connection, Message, Notification, Request, RequestId};
use lsp_types::Uri;
use sast_lint::{LintConfig, Preset};
use sast_lsp::{ConfigLoader, LspOptions, run_server};
use sast_source::Severity;
use serde_json::{Value, json};

struct TestClient {
    connection: Connection,
    pending: VecDeque<Message>,
    next_id: i32,
}

struct TestServer {
    client: TestClient,
    thread: Option<JoinHandle<Result<(), String>>>,
}

impl TestClient {
    fn send_request(&mut self, method: &str, params: Value) -> RequestId {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.connection
            .sender
            .send(
                Request {
                    id: id.clone(),
                    method: method.to_string(),
                    params,
                }
                .into(),
            )
            .unwrap();
        id
    }

    fn send_notification(&mut self, method: &str, params: Value) {
        self.connection
            .sender
            .send(
                Notification {
                    method: method.to_string(),
                    params,
                }
                .into(),
            )
            .unwrap();
    }

    fn message(&mut self) -> Message {
        if let Some(message) = self.pending.pop_front() {
            return message;
        }
        self.connection
            .receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for LSP message")
    }

    fn response(&mut self, id: &RequestId) -> Value {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut skipped = Vec::new();
        let result = loop {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for response {id}"
            );
            match self.message() {
                Message::Response(response) if &response.id == id => {
                    break response
                        .response_result
                        .unwrap_or_else(|error| panic!("LSP error response: {error:?}"));
                }
                message => skipped.push(message),
            }
        };
        self.pending.extend(skipped);
        result
    }

    fn publish_diagnostics(&mut self, uri: &Uri) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut skipped = Vec::new();
        let result = loop {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for diagnostics"
            );
            match self.message() {
                Message::Notification(notification)
                    if notification.method == "textDocument/publishDiagnostics"
                        && notification.params["uri"] == uri.as_str() =>
                {
                    break notification.params["diagnostics"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                }
                message => skipped.push(message),
            }
        };
        self.pending.extend(skipped);
        result
    }

    fn open(&mut self, uri: &Uri, version: i32, text: &str) -> Vec<Value> {
        self.send_notification(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri.as_str(),
                    "languageId": "sas",
                    "version": version,
                    "text": text,
                }
            }),
        );
        self.publish_diagnostics(uri)
    }
}

impl TestServer {
    fn shutdown(mut self) {
        let id = self.client.send_request("shutdown", Value::Null);
        self.client.response(&id);
        self.client.send_notification("exit", Value::Null);
        let result = self
            .thread
            .take()
            .expect("server thread")
            .join()
            .expect("server thread panicked");
        assert_eq!(result, Ok(()));
    }
}

fn temp_root(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sast-lsp-test-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn uri_for(path: &Path) -> Uri {
    let text = path.to_string_lossy().replace('\\', "/");
    Uri::from_str(&format!("file://{text}")).unwrap()
}

fn start_server(root: &Path) -> TestServer {
    start_server_with_loader(root, None)
}

fn start_server_with_loader(root: &Path, loader: Option<ConfigLoader>) -> TestServer {
    let (server_connection, client_connection) = Connection::memory();
    let options = LspOptions {
        explicit_config: None,
        config_loader: loader,
    };
    let thread = std::thread::spawn(move || run_server(&server_connection, options));
    let mut client = TestClient {
        connection: client_connection,
        pending: VecDeque::new(),
        next_id: 0,
    };
    let root_uri = uri_for(root);
    let initialize_id = client.send_request(
        "initialize",
        json!({
            "processId": Value::Null,
            "rootUri": root_uri.as_str(),
            "capabilities": {},
            "workspaceFolders": [{"uri": root_uri.as_str(), "name": "root"}],
        }),
    );
    let initialize_result = client.response(&initialize_id);
    assert_eq!(
        initialize_result["capabilities"]["positionEncoding"],
        "utf-16"
    );
    assert_eq!(
        initialize_result["capabilities"]["textDocumentSync"]["change"],
        2
    );
    client.send_notification("initialized", json!({}));
    TestServer {
        client,
        thread: Some(thread),
    }
}

fn custom_info_loader() -> ConfigLoader {
    std::sync::Arc::new(|_, _| {
        let mut config = LintConfig {
            preset: Preset::Default,
            ..LintConfig::default()
        };
        config.min_severity = Severity::Info;
        Ok(config)
    })
}

#[test]
fn lifecycle_diagnostics_incremental_close_and_bad_input_are_safe() {
    let root = temp_root("lifecycle");
    let mut server = start_server(&root);
    let path = root.join("test.sas");
    let uri = uri_for(&path);

    let diagnostics = server.client.open(&uri, 1, "data x;\n日本🙂=1;\n");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic["code"] == "SAS-LEX-003"
                && diagnostic["range"]["start"]["line"] == 1
                && diagnostic["range"]["start"]["character"] == 0
                && diagnostic["range"]["end"]["character"] == 1
        }),
        "UTF-16 Japanese diagnostic missing: {diagnostics:?}"
    );
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic["code"] == "SAS-LEX-003"
                && diagnostic["range"]["start"]["line"] == 1
                && diagnostic["range"]["start"]["character"] == 2
                && diagnostic["range"]["end"]["character"] == 4
        }),
        "UTF-16 emoji diagnostic missing: {diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["source"] == "sast"),
        "{diagnostics:?}"
    );

    server.client.send_notification(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri.as_str(), "version": 2},
            "contentChanges": [{
                "range": {
                    "start": {"line": 1, "character": 0},
                    "end": {"line": 1, "character": 7}
                },
                "text": "x=1;"
            }]
        }),
    );
    let diagnostics = server.client.publish_diagnostics(&uri);
    assert!(
        !diagnostics.iter().any(|diagnostic| diagnostic["code"]
            .as_str()
            .is_some_and(|code| code.starts_with("SAS-LEX"))),
        "incremental edit diagnostics were not refreshed: {diagnostics:?}"
    );

    server.client.send_notification(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri.as_str(), "version": 3},
            "contentChanges": [
                {
                    "range": {
                        "start": {"line": 1, "character": 0},
                        "end": {"line": 1, "character": 0}
                    },
                    "text": "🙂"
                },
                {
                    "range": {
                        "start": {"line": 1, "character": 2},
                        "end": {"line": 1, "character": 2}
                    },
                    "text": "/*ok*/"
                }
            ]
        }),
    );
    let diagnostics = server.client.publish_diagnostics(&uri);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "SAS-LEX-003"),
        "multi-edit UTF-16 positions were not applied sequentially: {diagnostics:?}"
    );
    server.client.send_notification(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri.as_str(), "version": 4},
            "contentChanges": [{"text": "data x;\nx=1;\n"}]
        }),
    );
    let diagnostics = server.client.publish_diagnostics(&uri);
    assert!(
        !diagnostics.iter().any(|diagnostic| diagnostic["code"]
            .as_str()
            .is_some_and(|code| code.starts_with("SAS-LEX"))),
        "full-document replacement was not applied: {diagnostics:?}"
    );

    let hover_id = server.client.send_request(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri.as_str()},
            "position": {"line": 999, "character": 999}
        }),
    );
    assert_eq!(server.client.response(&hover_id), Value::Null);
    server.client.send_notification(
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": "untitled:bad",
                "languageId": "sas",
                "version": 1,
                "text": "data x;"
            }
        }),
    );

    server.client.send_notification(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri.as_str()}}),
    );
    let diagnostics = server.client.publish_diagnostics(&uri);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    server.shutdown();
}

#[test]
fn symbols_formatting_hover_and_cross_file_definition() {
    let root = temp_root("features");
    let defs_path = root.join("defs.sas");
    fs::write(
        &defs_path,
        "%macro helper(seed);\n  %local temp;\n  %let temp=1;\ndata work.inner;\nx=&seed;\nrun;\nproc print data=work.inner; run;\n%put &seed &temp;\n%mend helper;\n",
    )
    .unwrap();
    let mut server = start_server(&root);
    let caller_path = root.join("caller.sas");
    let caller_uri = uri_for(&caller_path);
    let text = "DATA work.out;\nx=1;\nRUN;\n%helper(1);\n";
    server.client.open(&caller_uri, 1, text);

    let symbols_id = server.client.send_request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": caller_uri.as_str()}}),
    );
    let symbols = server.client.response(&symbols_id);
    assert!(
        symbols
            .as_array()
            .is_some_and(|items| { items.iter().any(|item| item["name"] == "data work.out") }),
        "{symbols:?}"
    );

    let formatting_id = server.client.send_request(
        "textDocument/formatting",
        json!({
            "textDocument": {"uri": caller_uri.as_str()},
            "options": {"tabSize": 2, "insertSpaces": true}
        }),
    );
    let edits = server.client.response(&formatting_id);
    assert!(
        edits.as_array().is_some_and(|items| {
            !items.is_empty()
                && items[0]["newText"]
                    .as_str()
                    .is_some_and(|text| text.contains("data work.out;"))
        }),
        "{edits:?}"
    );

    let macro_line = 3;
    let macro_col = 2;
    let hover_id = server.client.send_request(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": caller_uri.as_str()},
            "position": {"line": macro_line, "character": macro_col}
        }),
    );
    let hover = server.client.response(&hover_id);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(value.contains("%macro helper(seed)"), "{hover:?}");
    assert!(value.contains("defs.sas"), "{hover:?}");

    let definition_id = server.client.send_request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": caller_uri.as_str()},
            "position": {"line": macro_line, "character": macro_col}
        }),
    );
    let definition = server.client.response(&definition_id);
    assert_eq!(
        definition["uri"],
        uri_for(&defs_path).as_str(),
        "{definition:?}"
    );

    let variable_hover_id = server.client.send_request(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": caller_uri.as_str()},
            "position": {"line": 1, "character": 0}
        }),
    );
    let hover = server.client.response(&variable_hover_id);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(value.contains("origin"), "{hover:?}");

    let dataset_hover_id = server.client.send_request(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": caller_uri.as_str()},
            "position": {"line": 0, "character": 5}
        }),
    );
    let hover = server.client.response(&dataset_hover_id);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(value.contains("Dataset lineage"), "{hover:?}");

    let clean_path = root.join("clean.sas");
    let clean_uri = uri_for(&clean_path);
    server
        .client
        .open(&clean_uri, 1, "data work.clean;\n  x = 1;\nrun;\n");
    let formatting_id = server.client.send_request(
        "textDocument/formatting",
        json!({
            "textDocument": {"uri": clean_uri.as_str()},
            "options": {"tabSize": 2, "insertSpaces": true}
        }),
    );
    assert_eq!(server.client.response(&formatting_id), json!([]));

    // Open the macro definition itself and test intra-macro &parameter / %local jumps.
    let defs_uri = uri_for(&defs_path);
    let defs_text = fs::read_to_string(&defs_path).unwrap();
    server.client.open(&defs_uri, 1, &defs_text);
    let put_line = defs_text
        .lines()
        .position(|line| line.contains("%put") && line.contains("&seed"))
        .unwrap() as u32;
    let seed_col = defs_text
        .lines()
        .nth(put_line as usize)
        .unwrap()
        .find("&seed")
        .unwrap() as u32
        + 1;
    let definition_id = server.client.send_request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": defs_uri.as_str()},
            "position": {"line": put_line, "character": seed_col}
        }),
    );
    let definition = server.client.response(&definition_id);
    assert_eq!(definition["uri"], defs_uri.as_str(), "{definition:?}");
    assert_eq!(definition["range"]["start"]["line"], 0, "{definition:?}");

    let temp_col = defs_text
        .lines()
        .nth(put_line as usize)
        .unwrap()
        .find("&temp")
        .unwrap() as u32
        + 1;
    let definition_id = server.client.send_request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": defs_uri.as_str()},
            "position": {"line": put_line, "character": temp_col}
        }),
    );
    let definition = server.client.response(&definition_id);
    assert_eq!(definition["range"]["start"]["line"], 1, "{definition:?}");

    let symbols_id = server.client.send_request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": defs_uri.as_str()}}),
    );
    let symbols = server.client.response(&symbols_id);
    let macro_symbol = symbols
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "%macro helper"))
        .cloned()
        .unwrap_or_else(|| panic!("macro symbol missing: {symbols:?}"));
    let children = macro_symbol["children"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        children
            .iter()
            .any(|item| item["name"] == "data work.inner"),
        "{macro_symbol:?}"
    );
    assert!(
        children.iter().any(|item| item["name"] == "proc print"),
        "{macro_symbol:?}"
    );

    server.shutdown();
}

#[test]
fn duplicate_macro_secondary_labels_and_code_actions() {
    let root = temp_root("actions");
    fs::write(root.join("first.sas"), "%macro dup; %put first; %mend;\n").unwrap();
    let mut server = start_server_with_loader(&root, Some(custom_info_loader()));
    let path = root.join("target.sas");
    let uri = uri_for(&path);
    let text = "data work.x;  \n\tx=1;\nrun;\n%macro dup; %put second; %mend;\n%dup;\n";
    let diagnostics = server.client.open(&uri, 1, text);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic["code"] == "MCR105"
                && diagnostic["relatedInformation"]
                    .as_array()
                    .is_some_and(|related| !related.is_empty())
        }),
        "cross-file secondary label missing: {diagnostics:?}"
    );

    let action_id = server.client.send_request(
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri.as_str()},
            "range": {
                "start": {"line": 0, "character": 12},
                "end": {"line": 0, "character": 14}
            },
            "context": {"diagnostics": [], "only": ["quickfix"]}
        }),
    );
    let actions = server.client.response(&action_id);
    let titles = actions
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|action| action["title"].as_str())
        .collect::<Vec<_>>();
    assert!(
        titles
            .iter()
            .any(|title| title.contains("trailing whitespace")),
        "{actions:?}"
    );
    assert!(
        titles.iter().any(|title| title.contains("Disable HYG501")),
        "{actions:?}"
    );
    assert!(
        !titles.iter().any(|title| title.contains("Fix all")),
        "{actions:?}"
    );

    let fix_all_id = server.client.send_request(
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri.as_str()},
            "range": {
                "start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 0}
            },
            "context": {"diagnostics": [], "only": ["source.fixAll"]}
        }),
    );
    let actions = server.client.response(&fix_all_id);
    assert!(
        actions.as_array().is_some_and(|items| {
            items.iter().any(|action| {
                action["kind"] == "source.fixAll"
                    && action["edit"]["changes"][uri.as_str()]
                        .as_array()
                        .is_some_and(|edits| !edits.is_empty())
            })
        }),
        "{actions:?}"
    );
    let organize_id = server.client.send_request(
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri.as_str()},
            "range": {
                "start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 0}
            },
            "context": {"diagnostics": [], "only": ["source.organizeImports"]}
        }),
    );
    assert_eq!(server.client.response(&organize_id), json!([]));

    let source_id = server.client.send_request(
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri.as_str()},
            "range": {
                "start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 0}
            },
            "context": {"diagnostics": [], "only": ["source"]}
        }),
    );
    let actions = server.client.response(&source_id);
    assert!(
        actions
            .as_array()
            .is_some_and(|items| { items.len() == 1 && items[0]["kind"] == "source.fixAll" }),
        "source prefix should include only source.fixAll: {actions:?}"
    );

    let nofix_uri = uri_for(&root.join("nofix.sas"));
    server.client.open(
        &nofix_uri,
        1,
        "%macro broken(x);\n  %put hi;\n%mend broken;\n",
    );
    let nofix_id = server.client.send_request(
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": nofix_uri.as_str()},
            "range": {
                "start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 0}
            },
            "context": {"diagnostics": [], "only": ["source.fixAll"]}
        }),
    );
    assert_eq!(
        server.client.response(&nofix_id),
        json!([]),
        "diagnostics without safe fixes must not produce source.fixAll"
    );

    let invocation_line = 4;
    let definition_id = server.client.send_request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": uri.as_str()},
            "position": {"line": invocation_line, "character": 2}
        }),
    );
    let definition = server.client.response(&definition_id);
    assert!(
        definition
            .as_array()
            .is_some_and(|locations| locations.len() == 2),
        "duplicate definitions should return an array: {definition:?}"
    );

    server.shutdown();
}

#[test]
fn closing_duplicate_macro_file_republishes_other_open_documents() {
    let root = temp_root("cross-file-refresh");
    let mut server = start_server(&root);
    let first_uri = uri_for(&root.join("first.sas"));
    let target_uri = uri_for(&root.join("target.sas"));

    server
        .client
        .open(&first_uri, 1, "%macro dup; %put first; %mend;\n");
    let target_diagnostics =
        server
            .client
            .open(&target_uri, 1, "%macro dup; %put second; %mend;\n%dup;\n");
    assert!(
        target_diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "MCR105"),
        "duplicate diagnostic missing before close: {target_diagnostics:?}"
    );

    server.client.send_notification(
        "textDocument/didClose",
        json!({"textDocument": {"uri": first_uri.as_str()}}),
    );
    let refreshed = server.client.publish_diagnostics(&target_uri);
    assert!(
        !refreshed
            .iter()
            .any(|diagnostic| diagnostic["code"] == "MCR105"),
        "stale cross-file duplicate diagnostic after close: {refreshed:?}"
    );

    server.shutdown();
}

#[test]
fn strict_macro_syntax_config_is_used_and_reloaded() {
    let root = temp_root("strict-macro-config");
    let strict = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let loader_strict = strict.clone();
    let loader: ConfigLoader = std::sync::Arc::new(move |_, _| {
        Ok(LintConfig {
            strict_macro_syntax: loader_strict.load(std::sync::atomic::Ordering::SeqCst),
            ..LintConfig::default()
        })
    });
    let mut server = start_server_with_loader(&root, Some(loader));
    let uri = uri_for(&root.join("fragment.sas"));
    let text = "%macro extra_cond;\n and status = 'OK'\n%mend;\n";

    let diagnostics = server.client.open(&uri, 1, text);
    assert!(
        !diagnostics.iter().any(|diagnostic| diagnostic["code"]
            .as_str()
            .is_some_and(|code| code.starts_with("SAS-SYN-"))),
        "lenient macro parsing reported strict syntax diagnostics: {diagnostics:?}"
    );

    strict.store(true, std::sync::atomic::Ordering::SeqCst);
    let config_uri = uri_for(&root.join("sast.toml"));
    server.client.send_notification(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": config_uri.as_str(), "type": 2}]}),
    );
    let diagnostics = server.client.publish_diagnostics(&uri);
    assert!(
        diagnostics.iter().any(|diagnostic| diagnostic["code"]
            .as_str()
            .is_some_and(|code| code.starts_with("SAS-SYN-"))),
        "strict macro syntax reload did not reparse the open document: {diagnostics:?}"
    );

    server.shutdown();
}

#[test]
fn macro_variable_definition_ignores_let_rhs_and_prefers_local() {
    let root = temp_root("macro-variable-definition");
    let mut server = start_server(&root);

    let rhs_text = "%macro m;\n%let other = &x;\n%let x = 1;\n%put &x;\n%mend m;\n";
    let rhs_uri = uri_for(&root.join("rhs.sas"));
    server.client.open(&rhs_uri, 1, rhs_text);
    let put_line = rhs_text
        .lines()
        .position(|line| line.contains("%put"))
        .unwrap() as u32;
    let put_col = rhs_text
        .lines()
        .nth(put_line as usize)
        .unwrap()
        .find("&x")
        .unwrap() as u32
        + 1;
    let definition_id = server.client.send_request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": rhs_uri.as_str()},
            "position": {"line": put_line, "character": put_col}
        }),
    );
    let definition = server.client.response(&definition_id);
    assert_eq!(definition["uri"], rhs_uri.as_str(), "{definition:?}");
    assert_eq!(
        definition["range"]["start"]["line"], 2,
        "&x in the RHS of `%let other` must not count as its declaration: {definition:?}"
    );

    let priority_text = "%macro m;\n%let x = 1;\n%local x;\n%put &x;\n%mend m;\n";
    let priority_uri = uri_for(&root.join("priority.sas"));
    server.client.open(&priority_uri, 1, priority_text);
    let put_line = priority_text
        .lines()
        .position(|line| line.contains("%put"))
        .unwrap() as u32;
    let put_col = priority_text
        .lines()
        .nth(put_line as usize)
        .unwrap()
        .find("&x")
        .unwrap() as u32
        + 1;
    let definition_id = server.client.send_request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": priority_uri.as_str()},
            "position": {"line": put_line, "character": put_col}
        }),
    );
    let definition = server.client.response(&definition_id);
    assert_eq!(definition["uri"], priority_uri.as_str(), "{definition:?}");
    assert_eq!(
        definition["range"]["start"]["line"], 2,
        "%local must have priority over an earlier %let: {definition:?}"
    );

    server.shutdown();
}
