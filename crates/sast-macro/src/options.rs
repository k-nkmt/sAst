use sast_source::FileId;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedInclude {
    pub file_id: FileId,
    pub source: String,
    pub canonical_key: String,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Default)]
pub enum UndefinedMacroPolicy {
    #[default]
    KeepLiteral,
    WarnAndKeepLiteral,
    Error,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExpandLimits {
    pub max_recursion_depth: usize,
    pub max_steps: usize,
    pub max_output_bytes: usize,
    pub max_indirect_passes: usize,
}

impl Default for ExpandLimits {
    fn default() -> Self {
        Self {
            max_recursion_depth: 64,
            max_steps: 10_000,
            max_output_bytes: 4 * 1024 * 1024,
            max_indirect_passes: 16,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Default)]
pub struct ExpandOptions {
    pub undefined_var_policy: UndefinedMacroPolicy,
    pub undefined_macro_policy: UndefinedMacroPolicy,
    pub limits: ExpandLimits,
    pub max_expand_depth: Option<usize>,
}

impl ExpandOptions {
    pub fn strict() -> Self {
        Self {
            undefined_var_policy: UndefinedMacroPolicy::Error,
            undefined_macro_policy: UndefinedMacroPolicy::Error,
            limits: ExpandLimits::default(),
            max_expand_depth: None,
        }
    }
}

pub trait MacroResolver {
    fn resolve_var(&self, _name: &str) -> Option<String> {
        None
    }

    fn resolve_sysfunc(&self, _name: &str, _args: &[String]) -> Option<Result<String, String>> {
        None
    }

    fn resolve_include(
        &self,
        _spec: &str,
        _from_file: FileId,
    ) -> Option<Result<ResolvedInclude, String>> {
        None
    }

    fn root_canonical_key(&self, _file_id: FileId) -> Option<String> {
        None
    }
}
