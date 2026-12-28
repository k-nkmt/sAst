use crate::formatter::StyleConfig;
use crate::presets::Preset;
use crate::registry::RuleMeta;
use sast_source::Severity;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleOptionValue {
    Bool(bool),
    Int(i64),
    String(String),
    StringList(Vec<String>),
}
pub type RuleOptions = BTreeMap<String, RuleOptionValue>;
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum RuleSeverity {
    Off,
    Level(Severity),
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FailOn {
    Level(Severity),
    Never,
}

#[derive(Clone, Debug)]
pub struct LintConfig {
    pub preset: Preset,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub select: Vec<String>,
    pub ignore: Vec<String>,
    pub min_severity: Severity,
    pub fail_on: FailOn,
    pub severity_overrides: BTreeMap<String, RuleSeverity>,
    pub rule_options: BTreeMap<String, RuleOptions>,
    pub strict_macro_syntax: bool,
    pub style: StyleConfig,
}
impl Default for LintConfig {
    fn default() -> Self {
        Self {
            preset: Preset::Default,
            include: vec![],
            exclude: vec![],
            select: vec![],
            ignore: vec![],
            min_severity: Severity::Note,
            fail_on: FailOn::Level(Severity::Error),
            severity_overrides: BTreeMap::new(),
            rule_options: BTreeMap::new(),
            strict_macro_syntax: false,
            style: StyleConfig::default(),
        }
    }
}
impl LintConfig {
    pub fn resolve_rule_severity(&self, meta: &RuleMeta) -> RuleSeverity {
        let profile = crate::presets::profile(self.preset);
        let preset_level = profile
            .severity_overrides
            .iter()
            .find(|(id, _)| *id == meta.id)
            .map_or(meta.default_severity, |(_, severity)| *severity);
        let preset_enabled = !meta.opt_in
            && self.preset != crate::presets::Preset::None
            && profile.enabled_prefixes.contains(&meta.prefix)
            && !profile.disabled_rules.contains(&meta.id);
        let mut effective = if preset_enabled {
            RuleSeverity::Level(preset_level)
        } else {
            RuleSeverity::Off
        };

        let explicitly_selected = self.select.iter().any(|selected| {
            selected.eq_ignore_ascii_case(meta.id) || selected.eq_ignore_ascii_case(meta.prefix)
        });
        let all_selected = self
            .select
            .iter()
            .any(|selected| selected.eq_ignore_ascii_case("ALL"));
        if explicitly_selected || (all_selected && !meta.opt_in) {
            effective = RuleSeverity::Level(preset_level);
        }

        if self.ignore.iter().any(|ignored| {
            ignored.eq_ignore_ascii_case(meta.id) || ignored.eq_ignore_ascii_case(meta.prefix)
        }) {
            effective = RuleSeverity::Off;
        }
        if let Some((_, severity)) = self
            .severity_overrides
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(meta.prefix))
        {
            effective = *severity;
        }
        if let Some((_, severity)) = self
            .severity_overrides
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(meta.id))
        {
            effective = *severity;
        }
        effective
    }
    pub fn resolve_external_code_severity(
        &self,
        code: &str,
        default_severity: Severity,
    ) -> RuleSeverity {
        let prefix = code
            .strip_prefix("SAS-")
            .and_then(|rest| rest.split('-').next())
            .unwrap_or(code);
        let mut effective = RuleSeverity::Level(default_severity);
        if self.ignore.iter().any(|ignored| {
            ignored.eq_ignore_ascii_case(code) || ignored.eq_ignore_ascii_case(prefix)
        }) {
            effective = RuleSeverity::Off;
        }
        if let Some((_, severity)) = self
            .severity_overrides
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(prefix))
        {
            effective = *severity;
        }
        if let Some((_, severity)) = self
            .severity_overrides
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(code))
        {
            effective = *severity;
        }
        effective
    }
    pub fn option_int(&self, id: &str, key: &str, default: i64) -> i64 {
        match self.rule_options.get(id).and_then(|m| m.get(key)) {
            Some(RuleOptionValue::Int(v)) => *v,
            _ => default,
        }
    }
    pub fn option_bool(&self, id: &str, key: &str, default: bool) -> bool {
        match self.rule_options.get(id).and_then(|m| m.get(key)) {
            Some(RuleOptionValue::Bool(v)) => *v,
            _ => default,
        }
    }
    pub fn option_string(&self, id: &str, key: &str) -> Option<&str> {
        match self.rule_options.get(id).and_then(|m| m.get(key)) {
            Some(RuleOptionValue::String(v)) => Some(v),
            _ => None,
        }
    }
    pub fn option_string_list(&self, id: &str, key: &str) -> Option<&[String]> {
        match self.rule_options.get(id).and_then(|m| m.get(key)) {
            Some(RuleOptionValue::StringList(v)) => Some(v),
            _ => None,
        }
    }
}
