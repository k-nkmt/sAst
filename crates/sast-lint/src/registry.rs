use crate::engine::LintContext;
use sast_source::Severity;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum FixKind {
    None,
    Safe,
    SafeConditional,
    FormatterShared,
}
#[derive(Clone, Debug)]
pub struct RuleMeta {
    pub id: &'static str,
    pub prefix: &'static str,
    pub default_severity: Severity,
    pub summary: &'static str,
    pub explanation: &'static str,
    pub fix_kind: FixKind,
    pub opt_in: bool,
}
pub trait Rule: Send + Sync {
    fn meta(&self) -> &'static RuleMeta;
    fn check(&self, ctx: &mut LintContext<'_>);
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RegistryError {
    InvalidId(String),
    Duplicate(String),
}
pub struct RuleRegistry {
    rules: BTreeMap<&'static str, Box<dyn Rule>>,
}
impl RuleRegistry {
    pub fn new() -> Self {
        Self {
            rules: BTreeMap::new(),
        }
    }
    pub fn with_builtin() -> Self {
        let mut r = Self::new();
        crate::rules::register_builtin(&mut r);
        r
    }
    pub fn register(&mut self, rule: Box<dyn Rule>) -> Result<(), RegistryError> {
        let id = rule.meta().id;
        let valid = id.len() == 6
            && id[..3].bytes().all(|b| b.is_ascii_uppercase())
            && id[3..].bytes().all(|b| b.is_ascii_digit());
        if !valid {
            return Err(RegistryError::InvalidId(id.into()));
        }
        if self.rules.contains_key(id) {
            return Err(RegistryError::Duplicate(id.into()));
        }
        self.rules.insert(id, rule);
        Ok(())
    }
    pub fn get(&self, id: &str) -> Option<&dyn Rule> {
        self.rules.get(id).map(|r| &**r)
    }
    pub fn all_metas(&self) -> Vec<&'static RuleMeta> {
        self.rules.values().map(|r| r.meta()).collect()
    }
    pub fn metas_by_prefix(&self, prefix: &str) -> Vec<&'static RuleMeta> {
        self.all_metas()
            .into_iter()
            .filter(|m| m.prefix == prefix)
            .collect()
    }
    pub fn prefixes(&self) -> Vec<&'static str> {
        self.rules
            .values()
            .map(|r| r.meta().prefix)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
    pub(crate) fn rules(&self) -> impl Iterator<Item = &dyn Rule> {
        self.rules.values().map(|r| &**r)
    }
}
impl Default for RuleRegistry {
    fn default() -> Self {
        Self::new()
    }
}
