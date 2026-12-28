pub mod config;
pub mod engine;
pub mod fixer;
pub mod formatter;
pub mod presets;
pub mod registry;
pub mod rules;
pub mod suppress;
pub mod workspace;

pub use config::{FailOn, LintConfig, RuleOptionValue, RuleOptions, RuleSeverity};
pub use engine::{LintInput, LintResult, lint};
pub use fixer::{FixMode, FixOutcome, apply_fixes};
pub use presets::{Preset, PresetProfile};
pub use registry::{FixKind, RegistryError, Rule, RuleMeta, RuleRegistry};
pub use suppress::SuppressionMap;
pub use workspace::{
    FileRole, MacroDefSummary, MacroParamInfo, TransitiveReadResult, WorkspaceMacroIndex,
    analyze_macro_def,
};

pub use sast_analysis as analysis;

/// Retain these diagnostics from the original file when linting expanded code.
/// Expansion can create step boundaries that do not exist in the editable source.
pub const RAW_SOURCE_RULES: &[&str] = &[
    "MCR101", "MCR102", "MCR105", "MCR301", "MCR302", "MCR304", "MCR305", "FMT507",
];
