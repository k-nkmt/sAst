use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

fn temp_root() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sast-lsp-cli-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn uri_for(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        format!("file://{text}")
    } else {
        format!("file:///{text}")
    }
}

fn write_message(stdin: &mut impl Write, value: &Value) {
    let body = serde_json::to_vec(value).unwrap();
    write!(stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
    stdin.write_all(&body).unwrap();
    stdin.flush().unwrap();
}

fn read_message(stdout: &mut impl Read) -> Value {
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        stdout.read_exact(&mut byte).unwrap();
        header.push(byte[0]);
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
        assert!(header.len() < 4096, "unbounded LSP header");
    }
    let header = String::from_utf8(header).unwrap();
    let length = header
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .expect("missing Content-Length");
    let mut body = vec![0; length];
    stdout.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn read_until(stdout: &mut impl Read, predicate: impl Fn(&Value) -> bool) -> Value {
    let start = std::time::Instant::now();
    loop {
        let message = read_message(stdout);
        if predicate(&message) {
            return message;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for expected LSP message; last={message:?}"
        );
    }
}

#[test]
fn lsp_stdio_end_to_end_uses_workspace_sast_toml() {
    let root = temp_root();
    fs::write(root.join("sast.toml"), "[lint]\nignore = [\"DAT306\"]\n").unwrap();
    let sas_path = root.join("open.sas");
    let sas_uri = uri_for(&sas_path);
    let root_uri = uri_for(&root);

    let mut child = Command::new(env!("CARGO_BIN_EXE_sast"))
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();

    write_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": Value::Null,
                "rootUri": root_uri,
                "capabilities": {},
                "workspaceFolders": [{"uri": root_uri, "name": "root"}]
            }
        }),
    );
    let initialize = read_until(&mut stdout, |message| message["id"] == 1);
    assert!(initialize.get("result").is_some(), "{initialize:?}");
    write_message(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
    );

    write_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": sas_uri,
                    "languageId": "sas",
                    "version": 1,
                    "text": "data x;\nx=1;\n"
                }
            }
        }),
    );
    let publish = read_until(&mut stdout, |message| {
        message["method"] == "textDocument/publishDiagnostics"
    });
    let diagnostics = publish["params"]["diagnostics"].as_array().unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "DAT103"),
        "expected normal lint diagnostics: {publish:?}"
    );
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "DAT306"),
        "workspace sast.toml ignore did not take effect: {publish:?}"
    );

    write_message(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": Value::Null}),
    );
    let shutdown = read_until(&mut stdout, |message| message["id"] == 2);
    assert!(shutdown.get("result").is_some(), "{shutdown:?}");
    write_message(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "exit", "params": Value::Null}),
    );
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "sast lsp exited with {status}");
}

#[test]
fn uri_for_adds_windows_drive_prefix() {
    assert_eq!(
        uri_for(Path::new("C:/Users/test/example.sas")),
        "file:///C:/Users/test/example.sas"
    );
}
