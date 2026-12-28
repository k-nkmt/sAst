mod builtins;
mod eval;
mod expander;
mod options;
mod quoting;
mod sysfunc;
mod table;

pub use expander::collect_macro_definitions;
pub use options::{
    ExpandLimits, ExpandOptions, MacroResolver, ResolvedInclude, UndefinedMacroPolicy,
};
pub use table::{MacroDef, MacroParam, MacroTable, MacroVarEntry, ScopeError};

use std::collections::BTreeSet;

use sast_source::{Diagnostic, FileId, SourceMap, TextSpan};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacroPutOutput {
    pub text: String,
    pub span: TextSpan,
}

/// Normalized keys written during this expansion, including same-value assignments.
/// Values are in the final table. Failed expansions may contain partial writes.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MacroChanges {
    /// Global assignments (including loop counters) and newly created globals.
    pub updated_globals: BTreeSet<String>,
    /// Macro definitions and redefinitions.
    pub updated_macros: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub struct ExpandResult {
    pub expanded_text: String,
    pub source_map: SourceMap,
    pub changes: MacroChanges,
    pub macro_table: MacroTable,
    pub put_outputs: Vec<MacroPutOutput>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ExpandResult {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is_error())
    }

    pub fn into_ok_or_errors(self) -> Result<Self, Vec<Diagnostic>> {
        if self.has_errors() {
            Err(self
                .diagnostics
                .into_iter()
                .filter(Diagnostic::is_error)
                .collect())
        } else {
            Ok(self)
        }
    }
}

pub fn expand(
    file_id: FileId,
    source: &str,
    initial_table: &MacroTable,
    options: &ExpandOptions,
) -> ExpandResult {
    expand_with_resolver(file_id, source, initial_table, options, None)
}

pub fn expand_with_resolver(
    file_id: FileId,
    source: &str,
    initial_table: &MacroTable,
    options: &ExpandOptions,
    resolver: Option<&dyn MacroResolver>,
) -> ExpandResult {
    let mut expander = expander::Expander::new(initial_table.clone(), options, resolver, file_id);
    expander.expand_slice(source, file_id, 0, None);
    ExpandResult {
        expanded_text: expander.output,
        source_map: expander.source_map,
        changes: expander.changes,
        macro_table: expander.table,
        put_outputs: expander.put_outputs,
        diagnostics: expander.diagnostics,
    }
}
