use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sast_lint::WorkspaceMacroIndex;
use sast_macro::{MacroResolver, MacroTable, ResolvedInclude};
use sast_source::{Diagnostic, FileId, SourceDb};
use serde::{Deserialize, Serialize};

use crate::cli::{MacroExpandArgs, expand_options, read_sas_file};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct MacroTableJson {
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub macro_sources: Vec<String>,
    #[serde(default)]
    pub variables: Vec<MacroVarJson>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct MacroVarJson {
    #[serde(default = "default_scope")]
    pub scope: String,
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MacroTableExportJson {
    pub variables: Vec<MacroVarJson>,
    pub defined_macros: Vec<String>,
}

fn default_scope() -> String {
    "global".to_string()
}

pub(crate) struct PreloadedMacroEnv {
    pub table: MacroTable,
    pub resolver: FsMacroResolver,
    pub diagnostics: Vec<Diagnostic>,
}

pub(crate) struct FsMacroResolver {
    sources: RefCell<SourceDb>,
    file_paths: RefCell<HashMap<FileId, PathBuf>>,
    canonical_file_ids: RefCell<HashMap<String, FileId>>,
}

impl FsMacroResolver {
    pub(crate) fn new(path: &Path, text: Arc<str>) -> Self {
        let mut sources = SourceDb::new();
        let root_file_id = sources.add_file(path.display().to_string(), text);
        debug_assert_eq!(root_file_id, FileId(0));
        let canonical_key = canonical_key(path);
        Self {
            sources: RefCell::new(sources),
            file_paths: RefCell::new(HashMap::from([(root_file_id, path.to_path_buf())])),
            canonical_file_ids: RefCell::new(HashMap::from([(canonical_key, root_file_id)])),
        }
    }

    pub(crate) fn from_workspace(sources: SourceDb, file_paths: HashMap<FileId, PathBuf>) -> Self {
        let canonical_file_ids = file_paths
            .iter()
            .map(|(file_id, path)| (canonical_key(path), *file_id))
            .collect();
        Self {
            sources: RefCell::new(sources),
            file_paths: RefCell::new(file_paths),
            canonical_file_ids: RefCell::new(canonical_file_ids),
        }
    }

    pub(crate) fn snapshot_sources(&self) -> SourceDb {
        self.sources.borrow().clone()
    }

    pub(crate) fn register_file(&self, path: &Path, source: String) -> FileId {
        let canonical_key = canonical_key(path);
        if let Some(file_id) = self
            .canonical_file_ids
            .borrow()
            .get(&canonical_key)
            .copied()
        {
            return file_id;
        }
        let file_id = self
            .sources
            .borrow_mut()
            .add_file(path.display().to_string(), source);
        self.file_paths
            .borrow_mut()
            .insert(file_id, path.to_path_buf());
        self.canonical_file_ids
            .borrow_mut()
            .insert(canonical_key, file_id);
        file_id
    }

    pub(crate) fn register_inline(&self, name: String, source: String) -> FileId {
        self.sources.borrow_mut().add_file(name, source)
    }

    pub(crate) fn into_sources(self) -> SourceDb {
        self.sources.into_inner()
    }
}

impl MacroResolver for FsMacroResolver {
    fn resolve_include(
        &self,
        spec: &str,
        from_file: FileId,
    ) -> Option<Result<ResolvedInclude, String>> {
        let spec_path = Path::new(spec);
        let target = if spec_path.is_absolute() {
            spec_path.to_path_buf()
        } else {
            let base = self
                .file_paths
                .borrow()
                .get(&from_file)
                .and_then(|path| path.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."));
            base.join(spec_path)
        };
        let canonical_key = canonical_key(&target);
        if let Some(file_id) = self
            .canonical_file_ids
            .borrow()
            .get(&canonical_key)
            .copied()
        {
            let sources = self.sources.borrow();
            let Some(file) = sources.get(file_id) else {
                return Some(Err(format!(
                    "failed to read included file `{spec}`: source is not registered"
                )));
            };
            let source = file.text().to_string();
            return Some(Ok(ResolvedInclude {
                file_id,
                source,
                canonical_key,
            }));
        }

        let source = match read_sas_file(&target) {
            Ok(source) => source,
            Err(error) => return Some(Err(error)),
        };
        let file_id = self.register_file(&target, source.clone());
        Some(Ok(ResolvedInclude {
            file_id,
            source,
            canonical_key,
        }))
    }

    fn root_canonical_key(&self, file_id: FileId) -> Option<String> {
        self.file_paths
            .borrow()
            .get(&file_id)
            .map(|path| canonical_key(path))
    }
}

pub(crate) fn canonical_key(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn read_macro_table_json(table_path: &Path) -> Result<MacroTableJson, String> {
    let json_text = fs::read_to_string(table_path).map_err(|error| {
        format!(
            "failed to read macro table {}: {error}",
            table_path.display()
        )
    })?;
    serde_json::from_str(&json_text).map_err(|error| {
        format!(
            "failed to parse macro table {}: {error}",
            table_path.display()
        )
    })
}

fn resolve_table_include_path(table_path: &Path, include: &str) -> PathBuf {
    let include_path = Path::new(include);
    if include_path.is_absolute() {
        include_path.to_path_buf()
    } else if let Some(parent) = table_path.parent() {
        let candidate = parent.join(include_path);
        if candidate.exists() || !include_path.exists() {
            candidate
        } else {
            include_path.to_path_buf()
        }
    } else {
        include_path.to_path_buf()
    }
}

pub(crate) fn macro_table_include_paths(table_path: &Path) -> Result<Vec<PathBuf>, String> {
    Ok(read_macro_table_json(table_path)?
        .includes
        .iter()
        .map(|include| resolve_table_include_path(table_path, include))
        .collect())
}

pub(crate) struct WorkspaceExpandEnv {
    pub table: MacroTable,
    pub resolver: FsMacroResolver,
    pub preload_diagnostics: Vec<Diagnostic>,
}

pub(crate) fn build_workspace_expand_env(
    shared_sources: SourceDb,
    file_paths: HashMap<FileId, PathBuf>,
    targets: &[(FileId, &str)],
    workspace_index: &WorkspaceMacroIndex,
    args: &MacroExpandArgs,
) -> Result<WorkspaceExpandEnv, String> {
    let resolver = FsMacroResolver::from_workspace(shared_sources, file_paths);
    let mut table = MacroTable::new();
    let mut preload_diagnostics = Vec::new();
    let preload_options = sast_macro::ExpandOptions {
        max_expand_depth: None,
        ..expand_options(args.strict_macros, None)
    };

    if let Some(table_path) = &args.macro_table {
        let json = read_macro_table_json(table_path)?;
        for var in &json.variables {
            if var.key.is_empty() {
                return Err(format!(
                    "invalid variable in macro table {}: expected non-empty key",
                    table_path.display()
                ));
            }
            if var.scope.eq_ignore_ascii_case("global") {
                table.set_global(&var.key, &var.value, None);
            } else {
                table.set_scoped_var(&var.scope, &var.key, &var.value, None);
            }
        }
        for include in &json.includes {
            let resolved_path = resolve_table_include_path(table_path, include);
            let source = read_sas_file(&resolved_path)?;
            let file_id = resolver.register_file(&resolved_path, source.clone());
            let result = sast_macro::expand_with_resolver(
                file_id,
                &source,
                &table,
                &preload_options,
                Some(&resolver),
            );
            table = result.macro_table;
            preload_diagnostics.extend(result.diagnostics);
        }
        for (index, source) in json.macro_sources.iter().enumerate() {
            let file_id = resolver.register_inline(
                format!("<macro-table:source#{}>", index + 1),
                source.clone(),
            );
            let result = sast_macro::expand_with_resolver(
                file_id,
                source,
                &table,
                &preload_options,
                Some(&resolver),
            );
            table = result.macro_table;
            preload_diagnostics.extend(result.diagnostics);
        }
    }

    for include_path in &args.includes {
        let source = read_sas_file(include_path)?;
        let file_id = resolver.register_file(include_path, source.clone());
        let result = sast_macro::expand_with_resolver(
            file_id,
            &source,
            &table,
            &preload_options,
            Some(&resolver),
        );
        table = result.macro_table;
        preload_diagnostics.extend(result.diagnostics);
    }

    for define in &args.defines {
        let Some((key, value)) = define.split_once('=') else {
            return Err(format!("invalid --define `{define}`; expected KEY=VALUE"));
        };
        if key.is_empty() {
            return Err(format!(
                "invalid --define `{define}`; expected non-empty KEY"
            ));
        }
        table.set_global(key, value, None);
    }

    for (file_id, source) in targets {
        for def in sast_macro::collect_macro_definitions(*file_id, source) {
            if !workspace_index.is_ambiguous(&def.normalized_name) {
                table.define_macro(def);
            }
        }
    }
    for name in table.macros().keys().cloned().collect::<Vec<_>>() {
        if workspace_index.is_ambiguous(&name) {
            table.remove_macro(&name);
        }
    }

    Ok(WorkspaceExpandEnv {
        table,
        resolver,
        preload_diagnostics,
    })
}

pub(crate) fn preload_macro_environment(
    root_path: &Path,
    root_text: Arc<str>,
    args: &MacroExpandArgs,
) -> Result<PreloadedMacroEnv, String> {
    let resolver = FsMacroResolver::new(root_path, root_text);
    let mut table = MacroTable::new();
    let mut diagnostics = Vec::new();
    let preload_options = sast_macro::ExpandOptions {
        max_expand_depth: None,
        ..expand_options(args.strict_macros, None)
    };

    if let Some(table_path) = &args.macro_table {
        let json = read_macro_table_json(table_path)?;
        for var in &json.variables {
            if var.key.is_empty() {
                return Err(format!(
                    "invalid variable in macro table {}: expected non-empty key",
                    table_path.display()
                ));
            }
            if var.scope.eq_ignore_ascii_case("global") {
                table.set_global(&var.key, &var.value, None);
            } else {
                table.set_scoped_var(&var.scope, &var.key, &var.value, None);
            }
        }
        for include in &json.includes {
            let resolved_path = resolve_table_include_path(table_path, include);
            let source = read_sas_file(&resolved_path)?;
            let file_id = resolver.register_file(&resolved_path, source.clone());
            let result = sast_macro::expand_with_resolver(
                file_id,
                &source,
                &table,
                &preload_options,
                Some(&resolver),
            );
            table = result.macro_table;
            diagnostics.extend(result.diagnostics);
        }
        for (index, source) in json.macro_sources.iter().enumerate() {
            let file_id = resolver.register_inline(
                format!("<macro-table:source#{}>", index + 1),
                source.clone(),
            );
            let result = sast_macro::expand_with_resolver(
                file_id,
                source,
                &table,
                &preload_options,
                Some(&resolver),
            );
            table = result.macro_table;
            diagnostics.extend(result.diagnostics);
        }
    }

    for include_path in &args.includes {
        let source = read_sas_file(include_path)?;
        let file_id = resolver.register_file(include_path, source.clone());
        let result = sast_macro::expand_with_resolver(
            file_id,
            &source,
            &table,
            &preload_options,
            Some(&resolver),
        );
        table = result.macro_table;
        diagnostics.extend(result.diagnostics);
    }

    for define in &args.defines {
        let Some((key, value)) = define.split_once('=') else {
            return Err(format!("invalid --define `{define}`; expected KEY=VALUE"));
        };
        if key.is_empty() {
            return Err(format!(
                "invalid --define `{define}`; expected non-empty KEY"
            ));
        }
        table.set_global(key, value, None);
    }

    Ok(PreloadedMacroEnv {
        table,
        resolver,
        diagnostics,
    })
}

pub(crate) fn write_macro_table_export(path: &Path, table: &MacroTable) -> Result<(), String> {
    let mut variables = Vec::new();
    for (key, entry) in table.globals() {
        variables.push(MacroVarJson {
            scope: "global".to_string(),
            key: key.clone(),
            value: entry.value.clone(),
        });
    }
    for (macro_name, entries) in table.scoped_vars() {
        for (key, entry) in entries {
            variables.push(MacroVarJson {
                scope: macro_name.clone(),
                key: key.clone(),
                value: entry.value.clone(),
            });
        }
    }
    let export = MacroTableExportJson {
        variables,
        defined_macros: table.macros().keys().cloned().collect(),
    };
    let mut json = serde_json::to_string_pretty(&export)
        .map_err(|error| format!("failed to serialize macro table export: {error}"))?;
    json.push('\n');
    fs::write(path, json)
        .map_err(|error| format!("failed to write macro table {}: {error}", path.display()))
}
