use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use lsp_types::Uri;
use sast_analysis::{AnalysisOptions, ProgramAnalysis, analyze_program};
use sast_lint::{
    FileRole, LintConfig, LintInput, LintResult, RuleRegistry, WorkspaceMacroIndex, lint,
};
use sast_source::{Diagnostic, FileId, SourceFile, TextRange};
use sast_syntax::ast::Program;
use sast_syntax::{
    LexResult, LexerMode, ParseOptions, ParseResult, ProgramCst, lex, lower_program,
    parse_program_with_lexed,
};

use crate::convert::{lsp_range_to_text, path_to_uri, uri_to_path};
use crate::{ConfigLoader, LspOptions};

const MAX_WORKSPACE_FILES: usize = 2_000;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

pub struct OpenDocument {
    pub uri: Uri,
    pub path: PathBuf,
    pub file_id: FileId,
    pub version: i32,
    pub source_file: SourceFile,
    pub lexed: LexResult,
    pub parsed: ParseResult<ProgramCst>,
    pub ast: Program,
    pub analysis: ProgramAnalysis,
    pub lint_diagnostics: Vec<Diagnostic>,
    pub config: LintConfig,
}

pub struct ServerState {
    pub options: LspOptions,
    pub workspace_roots: Vec<PathBuf>,
    pub workspace_index: WorkspaceMacroIndex,
    pub open_docs: HashMap<String, OpenDocument>,
    file_ids: HashMap<String, FileId>,
    file_paths: HashMap<FileId, PathBuf>,
    file_sources: HashMap<FileId, SourceFile>,
    next_file_id: u32,
    registry: RuleRegistry,
}

impl ServerState {
    pub fn new(options: LspOptions, workspace_roots: Vec<PathBuf>) -> Self {
        let mut state = Self {
            options,
            workspace_roots,
            workspace_index: WorkspaceMacroIndex::new(),
            open_docs: HashMap::new(),
            file_ids: HashMap::new(),
            file_paths: HashMap::new(),
            file_sources: HashMap::new(),
            next_file_id: 0,
            registry: RuleRegistry::with_builtin(),
        };
        state.scan_workspace();
        state
    }

    fn loader(&self) -> ConfigLoader {
        self.options
            .config_loader
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(|_, _| Ok(LintConfig::default())))
    }

    pub fn load_config(&self, path: &Path) -> LintConfig {
        let loader = self.loader();
        loader(self.options.explicit_config.as_deref(), path).unwrap_or_default()
    }

    fn scan_workspace(&mut self) {
        let roots = self.workspace_roots.clone();
        for root in roots {
            let config = self.load_config(&root);
            let mut files = Vec::new();
            collect_sas_files(&root, &root, &config, &mut files, MAX_WORKSPACE_FILES);
            for path in files {
                let Ok(metadata) = fs::metadata(&path) else {
                    continue;
                };
                if metadata.len() > MAX_FILE_BYTES {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                let file_id = self.file_id_for_path(&path);
                self.index_file_text(file_id, FileRole::Context, &path, &text);
            }
        }
    }

    fn index_file_text(&mut self, file_id: FileId, role: FileRole, path: &Path, text: &str) {
        let name = path.to_string_lossy().to_string();
        let source_file = SourceFile::new(file_id, name, text);
        let lexed = lex(file_id, text, LexerMode::Program);
        let parsed = parse_program_with_lexed(file_id, text, &lexed, ParseOptions::default());
        self.workspace_index.remove_file(file_id);
        self.workspace_index
            .index_file_with_tokens(file_id, role, text, &parsed.cst, &lexed);
        self.file_sources.insert(file_id, source_file);
    }

    fn file_id_for_path(&mut self, path: &Path) -> FileId {
        let keys = file_keys(path);
        if let Some(file_id) = keys.iter().find_map(|key| self.file_ids.get(key).copied()) {
            for key in keys {
                self.file_ids.entry(key).or_insert(file_id);
            }
            return file_id;
        }
        let file_id = FileId(self.next_file_id);
        self.next_file_id = self.next_file_id.saturating_add(1);
        for key in keys {
            self.file_ids.insert(key, file_id);
        }
        self.file_paths.insert(file_id, path.to_path_buf());
        file_id
    }

    fn refresh_diagnostics(&self, document: &mut OpenDocument) {
        let input = LintInput {
            file_id: document.file_id,
            source: document.source_file.text(),
            cst: &document.parsed.cst,
            ast: &document.ast,
            parse_diagnostics: &document.parsed.diagnostics,
            analysis: &document.analysis.diagnostics,
            workspace: Some(&self.workspace_index),
            lexed: Some(&document.lexed),
        };
        let LintResult { diagnostics, .. } = lint(input, &document.config, &self.registry);
        document.lint_diagnostics = diagnostics;
    }

    fn refresh_open_documents(&mut self) {
        let keys: Vec<String> = self.open_docs.keys().cloned().collect();
        for key in keys {
            if let Some(mut document) = self.open_docs.remove(&key) {
                self.refresh_diagnostics(&mut document);
                self.open_docs.insert(key, document);
            }
        }
    }

    pub fn open_document(&mut self, uri: Uri, version: i32, text: String) -> bool {
        let Some(path) = uri_to_path(&uri) else {
            return false;
        };
        let file_id = self.file_id_for_path(&path);
        let config = self.load_config(&path);
        let document = self.build_document(uri.clone(), path, file_id, version, text, config);
        self.workspace_index.remove_file(file_id);
        self.workspace_index.index_file_with_tokens(
            file_id,
            FileRole::Target,
            document.source_file.text(),
            &document.parsed.cst,
            &document.lexed,
        );
        self.file_sources
            .insert(file_id, document.source_file.clone());
        self.open_docs.insert(uri.as_str().to_string(), document);
        self.refresh_open_documents();
        true
    }

    fn build_document(
        &self,
        uri: Uri,
        path: PathBuf,
        file_id: FileId,
        version: i32,
        text: String,
        config: LintConfig,
    ) -> OpenDocument {
        let name = path.to_string_lossy().to_string();
        let source_file = SourceFile::new(file_id, name, text.clone());
        let lexed = lex(file_id, &text, LexerMode::Program);
        let parsed = parse_program_with_lexed(
            file_id,
            &text,
            &lexed,
            ParseOptions {
                strict_macro_syntax: config.strict_macro_syntax,
            },
        );
        let ast = lower_program(&parsed.cst);
        let analysis = analyze_program(&ast, &AnalysisOptions::default());
        OpenDocument {
            uri,
            path,
            file_id,
            version,
            source_file,
            lexed,
            parsed,
            ast,
            analysis,
            lint_diagnostics: Vec::new(),
            config,
        }
    }

    pub fn change_document(
        &mut self,
        uri: &Uri,
        version: i32,
        changes: Vec<lsp_types::TextDocumentContentChangeEvent>,
    ) -> bool {
        let key = uri.as_str().to_string();
        let Some(existing) = self.open_docs.get(&key) else {
            return false;
        };
        let mut text = existing.source_file.text().to_string();
        let Some((path, file_id)) = self
            .open_docs
            .get(&key)
            .map(|document| (document.path.clone(), document.file_id))
        else {
            return false;
        };
        for change in changes {
            if let Some(range) = change.range {
                let current_file = SourceFile::new(file_id, "current", text.clone());
                let byte_range = lsp_range_to_text(&current_file, range);
                let start = byte_range.start as usize;
                let end = byte_range.end as usize;
                if start > end
                    || end > text.len()
                    || !text.is_char_boundary(start)
                    || !text.is_char_boundary(end)
                {
                    continue;
                }
                text.replace_range(start..end, &change.text);
            } else {
                text = change.text;
            }
        }

        let config = self.load_config(&path);
        let document = self.build_document(uri.clone(), path, file_id, version, text, config);
        self.workspace_index.remove_file(file_id);
        self.workspace_index.index_file_with_tokens(
            file_id,
            FileRole::Target,
            document.source_file.text(),
            &document.parsed.cst,
            &document.lexed,
        );
        self.file_sources
            .insert(file_id, document.source_file.clone());
        self.open_docs.insert(key, document);
        self.refresh_open_documents();
        true
    }

    pub fn save_document(&mut self, uri: &Uri, text: Option<String>) -> bool {
        let key = uri.as_str().to_string();
        if text.is_none() {
            return self.open_docs.contains_key(&key);
        }
        let Some((version, current)) = self
            .open_docs
            .get(&key)
            .map(|doc| (doc.version, doc.source_file.text().to_string()))
        else {
            return false;
        };
        // Text supplied by didSave is authoritative. If absent the already open buffer remains.
        let new_text = text.unwrap_or(current);
        let Some(document) = self.open_docs.get(&key) else {
            return false;
        };
        let rebuilt = self.build_document(
            document.uri.clone(),
            document.path.clone(),
            document.file_id,
            version,
            new_text,
            document.config.clone(),
        );
        let file_id = rebuilt.file_id;
        self.workspace_index.remove_file(file_id);
        self.workspace_index.index_file_with_tokens(
            file_id,
            FileRole::Target,
            rebuilt.source_file.text(),
            &rebuilt.parsed.cst,
            &rebuilt.lexed,
        );
        self.file_sources
            .insert(file_id, rebuilt.source_file.clone());
        self.open_docs.insert(key, rebuilt);
        self.refresh_open_documents();
        true
    }

    pub fn close_document(&mut self, uri: &Uri) -> bool {
        let key = uri.as_str().to_string();
        let Some(document) = self.open_docs.remove(&key) else {
            return false;
        };
        if let Ok(text) = fs::read_to_string(&document.path) {
            self.index_file_text(document.file_id, FileRole::Context, &document.path, &text);
        } else {
            self.workspace_index.remove_file(document.file_id);
            self.file_sources.remove(&document.file_id);
        }
        self.refresh_open_documents();
        true
    }

    pub fn watched_file_changed(&mut self, uri: &Uri) -> bool {
        let Some(path) = uri_to_path(uri) else {
            return false;
        };
        if path.file_name().is_some_and(|name| name == "sast.toml") {
            // Config is loaded lazily per refresh. A strict-macro-syntax change requires reparsing.
            let keys: Vec<String> = self.open_docs.keys().cloned().collect();
            for key in keys {
                if let Some(mut document) = self.open_docs.remove(&key) {
                    let new_config = self.load_config(&document.path);
                    if new_config.strict_macro_syntax != document.config.strict_macro_syntax {
                        let rebuilt = self.build_document(
                            document.uri.clone(),
                            document.path.clone(),
                            document.file_id,
                            document.version,
                            document.source_file.text().to_string(),
                            new_config,
                        );
                        let file_id = rebuilt.file_id;
                        self.workspace_index.remove_file(file_id);
                        self.workspace_index.index_file_with_tokens(
                            file_id,
                            FileRole::Target,
                            rebuilt.source_file.text(),
                            &rebuilt.parsed.cst,
                            &rebuilt.lexed,
                        );
                        self.file_sources
                            .insert(file_id, rebuilt.source_file.clone());
                        self.open_docs.insert(key, rebuilt);
                    } else {
                        document.config = new_config;
                        self.open_docs.insert(key, document);
                    }
                }
            }
            self.refresh_open_documents();
            return true;
        }
        if self.open_docs.contains_key(uri.as_str()) {
            return false;
        }
        if path.extension().is_some_and(|ext| ext == "sas") {
            if let Ok(text) = fs::read_to_string(&path) {
                let file_id = self.file_id_for_path(&path);
                self.index_file_text(file_id, FileRole::Context, &path, &text);
            } else {
                if let Some(file_id) = file_keys(&path)
                    .iter()
                    .find_map(|key| self.file_ids.get(key).copied())
                {
                    self.workspace_index.remove_file(file_id);
                    self.file_sources.remove(&file_id);
                }
            }
            self.refresh_open_documents();
            return true;
        }
        false
    }

    pub fn document(&self, uri: &Uri) -> Option<&OpenDocument> {
        self.open_docs.get(uri.as_str())
    }

    pub fn file_path(&self, file_id: FileId) -> Option<&PathBuf> {
        self.file_paths.get(&file_id)
    }

    pub fn file_lookup(&self, file_id: FileId) -> Option<(SourceFile, Uri)> {
        let source = self.file_sources.get(&file_id)?.clone();
        let path = self.file_paths.get(&file_id)?;
        let uri = path_to_uri(path)?;
        Some((source, uri))
    }
}

fn file_keys(path: &Path) -> Vec<String> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut keys = vec![absolute.to_string_lossy().replace('\\', "/")];
    if let Ok(canonical) = absolute.canonicalize() {
        keys.push(canonical.to_string_lossy().replace('\\', "/"));
    }
    keys.sort();
    keys.dedup();
    keys
}

fn collect_sas_files(
    root: &Path,
    directory: &Path,
    config: &LintConfig,
    output: &mut Vec<PathBuf>,
    limit: usize,
) {
    if output.len() >= limit {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut entries = entries.filter_map(Result::ok).collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if output.len() >= limit {
            return;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), ".git" | "target" | "node_modules" | ".sdd") {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_sas_files(root, &path, config, output, limit);
        } else if file_type.is_file()
            && path.extension().is_some_and(|extension| extension == "sas")
            && path_is_included(&path, root, config)
        {
            output.push(path);
        }
    }
}

fn path_is_included(path: &Path, base: &Path, config: &LintConfig) -> bool {
    let candidates = path_glob_candidates(path, base);
    let included = config.include.is_empty()
        || config.include.iter().any(|pattern| {
            candidates
                .iter()
                .any(|candidate| glob_match(pattern, candidate))
        });
    included
        && !config.exclude.iter().any(|pattern| {
            candidates
                .iter()
                .any(|candidate| glob_match(pattern, candidate))
        })
}

fn path_glob_candidates(path: &Path, base: &Path) -> Vec<String> {
    let mut candidates = vec![path.to_string_lossy().replace('\\', "/")];
    let absolute = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let base = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    candidates.push(absolute.to_string_lossy().replace('\\', "/"));
    if let Ok(relative) = absolute.strip_prefix(&base) {
        candidates.push(relative.to_string_lossy().replace('\\', "/"));
    }
    candidates.sort();
    candidates.dedup();
    candidates
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let normalize = |value: &str| value.replace('\\', "/").trim_start_matches('/').to_string();
    let pattern = normalize(pattern);
    let text = normalize(text);
    match_segments(
        &pattern.split('/').collect::<Vec<_>>(),
        &text.split('/').collect::<Vec<_>>(),
    )
}

fn match_segments(pattern: &[&str], text: &[&str]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    if pattern[0] == "**" {
        return (0..=text.len()).any(|count| match_segments(&pattern[1..], &text[count..]));
    }
    !text.is_empty()
        && match_component(pattern[0], text[0])
        && match_segments(&pattern[1..], &text[1..])
}

fn match_component(pattern: &str, text: &str) -> bool {
    fn inner(pattern: &[u8], text: &[u8]) -> bool {
        if pattern.is_empty() {
            return text.is_empty();
        }
        match pattern[0] {
            b'*' => (0..=text.len()).any(|count| inner(&pattern[1..], &text[count..])),
            b'?' => !text.is_empty() && inner(&pattern[1..], &text[1..]),
            byte => !text.is_empty() && byte == text[0] && inner(&pattern[1..], &text[1..]),
        }
    }
    inner(pattern.as_bytes(), text.as_bytes())
}

pub fn text_range_intersects(a: TextRange, b: TextRange) -> bool {
    a.start < b.end && b.start < a.end
        || a.is_empty() && b.contains(a.start)
        || b.is_empty() && a.contains(b.start)
}
