use crate::formatter::{IfThenNewline, SqlClauseLayout, StyleConfig};
use sast_source::Severity;
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Preset {
    Default,
    Clarity,
    Efficiency,
    None,
}
#[derive(Clone, Debug)]
pub struct PresetProfile {
    pub enabled_prefixes: &'static [&'static str],
    pub disabled_rules: &'static [&'static str],
    pub severity_overrides: &'static [(&'static str, Severity)],
    pub style: StyleConfig,
}
pub fn profile(preset: Preset) -> PresetProfile {
    match preset {
        Preset::Default => PresetProfile {
            enabled_prefixes: &["DAT", "SQL", "MCR", "CMP", "HYG", "FMT"],
            disabled_rules: &[
                "DAT115", "DAT116", "DAT304", "DAT305", "DAT307", "DAT308", "SQL301", "SQL302",
                "MCR302", "MCR303", "MCR305", "HYG503", "HYG504", "FMT503", "FMT504", "FMT505",
                "FMT506", "FMT510", "FMT511",
            ],
            severity_overrides: &[],
            style: StyleConfig::default(),
        },
        Preset::Clarity => {
            let style = StyleConfig {
                if_then_newline: IfThenNewline::Always,
                sql_clause_layout: SqlClauseLayout::OneColPerLine,
                ..StyleConfig::default()
            };
            PresetProfile {
                enabled_prefixes: &["DAT", "SQL", "MCR", "CMP", "HYG", "FMT"],
                disabled_rules: &[
                    "FMT503", "FMT504", "FMT505", "FMT506", "FMT510", "FMT511", "HYG503", "HYG504",
                ],
                severity_overrides: &[],
                style,
            }
        }
        Preset::Efficiency => {
            let style = StyleConfig {
                line_length: 100,
                sql_clause_layout: SqlClauseLayout::Compact,
                ..StyleConfig::default()
            };
            PresetProfile {
                enabled_prefixes: &["DAT", "SQL", "MCR", "CMP", "HYG", "FMT"],
                disabled_rules: &[
                    "DAT115", "DAT116", "DAT304", "DAT305", "DAT307", "DAT308", "SQL301", "SQL302",
                    "MCR302", "MCR303", "MCR305", "FMT503", "FMT504", "FMT505", "FMT506", "FMT509",
                    "FMT510", "FMT511", "HYG503", "HYG504",
                ],
                severity_overrides: &[],
                style,
            }
        }
        Preset::None => PresetProfile {
            enabled_prefixes: &[],
            disabled_rules: &[],
            severity_overrides: &[],
            style: StyleConfig::default(),
        },
    }
}
