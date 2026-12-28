#![allow(clippy::mutable_key_type)]

mod convert;
mod features;
mod state;

use std::path::PathBuf;
use std::sync::Arc;

use lsp_server::{Connection, ErrorCode, Message, Response};
use lsp_types::{
    CodeActionOptions, CodeActionParams, CodeActionProviderCapability, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DidSaveTextDocumentParams, DocumentFormattingParams, DocumentSymbolParams,
    DocumentSymbolResponse, GotoDefinitionParams, HoverParams, InitializeParams, OneOf,
    PositionEncodingKind, PublishDiagnosticsParams, SaveOptions, ServerCapabilities,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncOptions,
    TextDocumentSyncSaveOptions,
};
use sast_lint::LintConfig;
use serde::de::DeserializeOwned;

use crate::convert::diagnostic_to_lsp;
use crate::state::ServerState;

pub type ConfigLoader = Arc<
    dyn Fn(Option<&std::path::Path>, &std::path::Path) -> Result<LintConfig, String> + Send + Sync,
>;

#[derive(Clone, Default)]
pub struct LspOptions {
    pub explicit_config: Option<PathBuf>,
    pub config_loader: Option<ConfigLoader>,
}

pub fn run_stdio_server(options: LspOptions) -> Result<(), String> {
    let (connection, io_threads) = Connection::stdio();
    let result = run_server(&connection, options);
    drop(connection);
    if let Err(error) = io_threads.join()
        && result.is_ok()
    {
        return Err(format!("failed to join stdio threads: {error}"));
    }
    result
}

pub fn run_server(connection: &Connection, options: LspOptions) -> Result<(), String> {
    let capabilities = server_capabilities();
    let capabilities_json = serde_json::to_value(capabilities)
        .map_err(|error| format!("failed to serialize server capabilities: {error}"))?;
    let initialize_params_json = connection
        .initialize(capabilities_json)
        .map_err(|error| format!("LSP initialization failed: {error}"))?;
    let initialize_params: InitializeParams = serde_json::from_value(initialize_params_json)
        .map_err(|error| format!("invalid initialize params: {error}"))?;
    let roots = workspace_roots(&initialize_params);
    let mut state = ServerState::new(options, roots);
    let mut shutdown_received = false;

    while let Ok(message) = connection.receiver.recv() {
        match message {
            Message::Request(request) => {
                if request.method == "shutdown" {
                    let response = Response::new_ok(request.id, serde_json::Value::Null);
                    let _ = connection.sender.send(response.into());
                    shutdown_received = true;
                    continue;
                }
                let response = handle_request(&state, &request.method, request.id, request.params);
                let _ = connection.sender.send(response.into());
            }
            Message::Notification(notification) => {
                if notification.method == "exit" {
                    return if shutdown_received {
                        Ok(())
                    } else {
                        // LSP permits exit after disconnect-like client shutdown; keep this non-fatal.
                        Ok(())
                    };
                }
                handle_notification(
                    connection,
                    &mut state,
                    &notification.method,
                    notification.params,
                );
            }
            Message::Response(_) => {}
        }
    }
    Ok(())
}

fn server_capabilities() -> ServerCapabilities {
    ServerCapabilities {
        position_encoding: Some(PositionEncodingKind::UTF16),
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::INCREMENTAL),
                will_save: Some(false),
                will_save_wait_until: Some(false),
                save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                    include_text: Some(true),
                })),
            },
        )),
        hover_provider: Some(lsp_types::HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![
                lsp_types::CodeActionKind::QUICKFIX,
                lsp_types::CodeActionKind::SOURCE_FIX_ALL,
            ]),
            work_done_progress_options: Default::default(),
            resolve_provider: Some(false),
        })),
        ..ServerCapabilities::default()
    }
}

#[allow(deprecated)]
fn workspace_roots(params: &InitializeParams) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(folders) = &params.workspace_folders {
        for folder in folders {
            if let Some(path) = convert::uri_to_path(&folder.uri) {
                roots.push(path);
            }
        }
    }
    if roots.is_empty() {
        if let Some(uri) = &params.root_uri {
            if let Some(path) = convert::uri_to_path(uri) {
                roots.push(path);
            }
        } else if let Some(root_path) = &params.root_path {
            roots.push(PathBuf::from(root_path));
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

fn handle_request(
    state: &ServerState,
    method: &str,
    id: lsp_server::RequestId,
    params: serde_json::Value,
) -> Response {
    match method {
        "textDocument/codeAction" => with_params(id, params, |params: CodeActionParams| {
            state
                .document(&params.text_document.uri)
                .map(|document| features::code_actions(state, document, &params))
                .unwrap_or_default()
        }),
        "textDocument/formatting" => with_params(id, params, |params: DocumentFormattingParams| {
            state
                .document(&params.text_document.uri)
                .and_then(features::formatting_edits)
                .unwrap_or_default()
        }),
        "textDocument/documentSymbol" => with_params(id, params, |params: DocumentSymbolParams| {
            state.document(&params.text_document.uri).map(|document| {
                DocumentSymbolResponse::Nested(features::document_symbols(document))
            })
        }),
        "textDocument/hover" => with_params(id, params, |params: HoverParams| {
            state
                .document(&params.text_document_position_params.text_document.uri)
                .and_then(|document| {
                    features::hover(
                        state,
                        document,
                        params.text_document_position_params.position,
                    )
                })
        }),
        "textDocument/definition" => with_params(id, params, |params: GotoDefinitionParams| {
            state
                .document(&params.text_document_position_params.text_document.uri)
                .and_then(|document| {
                    features::definition(
                        state,
                        document,
                        params.text_document_position_params.position,
                    )
                })
        }),
        _ => Response::new_err(
            id,
            ErrorCode::MethodNotFound as i32,
            format!("unsupported method: {method}"),
        ),
    }
}

fn with_params<T, R>(
    id: lsp_server::RequestId,
    params: serde_json::Value,
    handler: impl FnOnce(T) -> R,
) -> Response
where
    T: DeserializeOwned,
    R: serde::Serialize,
{
    match serde_json::from_value::<T>(params) {
        Ok(params) => match serde_json::to_value(handler(params)) {
            Ok(result) => Response::new_ok(id, result),
            Err(error) => Response::new_err(
                id,
                ErrorCode::InternalError as i32,
                format!("failed to serialize response: {error}"),
            ),
        },
        Err(error) => Response::new_err(
            id,
            ErrorCode::InvalidParams as i32,
            format!("invalid params: {error}"),
        ),
    }
}

fn handle_notification(
    connection: &Connection,
    state: &mut ServerState,
    method: &str,
    params: serde_json::Value,
) {
    match method {
        "textDocument/didOpen" => {
            let Ok(params) = serde_json::from_value::<DidOpenTextDocumentParams>(params) else {
                return;
            };
            let uri = params.text_document.uri;
            if state.open_document(uri, params.text_document.version, params.text_document.text) {
                publish_all(connection, state);
            }
        }
        "textDocument/didChange" => {
            let Ok(params) = serde_json::from_value::<DidChangeTextDocumentParams>(params) else {
                return;
            };
            let uri = params.text_document.uri;
            if state.change_document(&uri, params.text_document.version, params.content_changes) {
                publish_all(connection, state);
            }
        }
        "textDocument/didSave" => {
            let Ok(params) = serde_json::from_value::<DidSaveTextDocumentParams>(params) else {
                return;
            };
            let saved = state.save_document(&params.text_document.uri, params.text);
            let config_changed = state.watched_file_changed(&params.text_document.uri);
            if saved || config_changed {
                publish_all(connection, state);
            }
        }
        "textDocument/didClose" => {
            let Ok(params) = serde_json::from_value::<DidCloseTextDocumentParams>(params) else {
                return;
            };
            let uri = params.text_document.uri;
            if state.close_document(&uri) {
                let empty = lsp_server::Notification {
                    method: "textDocument/publishDiagnostics".to_string(),
                    params: serde_json::to_value(PublishDiagnosticsParams {
                        uri,
                        diagnostics: Vec::new(),
                        version: None,
                    })
                    .unwrap_or(serde_json::Value::Null),
                };
                let _ = connection.sender.send(empty.into());
                publish_all(connection, state);
            }
        }
        "workspace/didChangeWatchedFiles" => {
            let Ok(params) = serde_json::from_value::<DidChangeWatchedFilesParams>(params) else {
                return;
            };
            let mut changed = false;
            for event in params.changes {
                changed |= state.watched_file_changed(&event.uri);
            }
            if changed {
                publish_all(connection, state);
            }
        }
        _ => {}
    }
}

fn publish_all(connection: &Connection, state: &ServerState) {
    let uris = state
        .open_docs
        .values()
        .map(|document| document.uri.clone())
        .collect::<Vec<_>>();
    for uri in uris {
        publish_document(connection, state, &uri);
    }
}

fn publish_document(connection: &Connection, state: &ServerState, uri: &lsp_types::Uri) {
    let Some(document) = state.document(uri) else {
        return;
    };
    let diagnostics = document
        .lint_diagnostics
        .iter()
        .map(|diagnostic| {
            diagnostic_to_lsp(diagnostic, &document.source_file, |file_id| {
                state.file_lookup(file_id)
            })
        })
        .collect::<Vec<_>>();
    let params = PublishDiagnosticsParams {
        uri: uri.clone(),
        diagnostics,
        version: Some(document.version),
    };
    let Ok(params) = serde_json::to_value(params) else {
        return;
    };
    let notification = lsp_server::Notification {
        method: "textDocument/publishDiagnostics".to_string(),
        params,
    };
    let _ = connection.sender.send(notification.into());
}
