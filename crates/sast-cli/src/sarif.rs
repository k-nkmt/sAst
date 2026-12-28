use std::collections::BTreeMap;

use sast_lint::RuleRegistry;
use sast_source::{Diagnostic, DiagnosticOrigin, Label, LabelStyle, Severity, SourceFile};
use serde::Serialize;

use crate::render::FileReport;

pub(crate) fn render(reports: &[FileReport]) -> String {
    let registry = RuleRegistry::with_builtin();
    let results = reports
        .iter()
        .flat_map(|report| {
            report
                .diagnostics
                .iter()
                .map(|diagnostic| SarifResult::new(report, diagnostic))
        })
        .collect::<Vec<_>>();

    let mut severity_by_rule = BTreeMap::new();
    for report in reports {
        for diagnostic in &report.diagnostics {
            severity_by_rule
                .entry(diagnostic.code)
                .or_insert(diagnostic.severity);
        }
    }
    let rules = severity_by_rule
        .iter()
        .map(|(code, severity)| SarifRule::new(code, *severity, &registry))
        .collect::<Vec<_>>();

    let log = SarifLog {
        schema: "https://json.schemastore.org/sarif-2.1.0.json",
        version: "2.1.0",
        runs: vec![SarifRun {
            tool: SarifTool {
                driver: SarifDriver {
                    name: "sast",
                    version: env!("CARGO_PKG_VERSION"),
                    rules,
                },
            },
            column_kind: "unicodeCodePoints",
            results,
        }],
    };
    let mut output = serde_json::to_string_pretty(&log).unwrap_or_else(|_| "{}".to_string());
    output.push('\n');
    output
}

#[derive(Serialize)]
struct SarifLog {
    #[serde(rename = "$schema")]
    schema: &'static str,
    version: &'static str,
    runs: Vec<SarifRun>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRun {
    tool: SarifTool,
    column_kind: &'static str,
    results: Vec<SarifResult>,
}

#[derive(Serialize)]
struct SarifTool {
    driver: SarifDriver,
}

#[derive(Serialize)]
struct SarifDriver {
    name: &'static str,
    version: &'static str,
    rules: Vec<SarifRule>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRule {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    short_description: Option<SarifText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    full_description: Option<SarifText>,
    default_configuration: SarifDefaultConfiguration,
}

impl SarifRule {
    fn new(code: &str, fallback_severity: Severity, registry: &RuleRegistry) -> Self {
        let upper = code.to_ascii_uppercase();
        let (meta, id) = registry
            .get(code)
            .or_else(|| registry.get(&upper))
            .map_or((None, code.to_string()), |rule| {
                (Some(rule.meta()), rule.meta().id.to_string())
            });
        let severity = meta.map_or(fallback_severity, |meta| meta.default_severity);
        Self {
            id,
            short_description: meta.map(|meta| SarifText {
                text: meta.summary.to_string(),
            }),
            full_description: meta.map(|meta| SarifText {
                text: meta.explanation.to_string(),
            }),
            default_configuration: SarifDefaultConfiguration {
                level: sarif_level(severity),
            },
        }
    }
}

#[derive(Serialize)]
struct SarifText {
    text: String,
}

#[derive(Serialize)]
struct SarifDefaultConfiguration {
    level: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifResult {
    rule_id: String,
    level: &'static str,
    message: SarifText,
    locations: Vec<SarifLocation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    related_locations: Vec<SarifRelatedLocation>,
    properties: serde_json::Value,
}

impl SarifResult {
    fn new(report: &FileReport, diagnostic: &Diagnostic) -> Self {
        let primary = diagnostic
            .labels
            .iter()
            .find(|label| label.style == LabelStyle::Primary)
            .or(diagnostic.labels.first());
        let locations = primary
            .map(|label| {
                vec![SarifLocation {
                    physical_location: physical_location(report, label),
                }]
            })
            .unwrap_or_default();
        let related_locations = diagnostic
            .labels
            .iter()
            .filter(|label| label.style == LabelStyle::Secondary)
            .enumerate()
            .map(|(index, label)| SarifRelatedLocation {
                id: index as u32 + 1,
                physical_location: physical_location(report, label),
                message: SarifText {
                    text: label.message.clone(),
                },
            })
            .collect();
        Self {
            rule_id: diagnostic.code.to_string(),
            level: sarif_level(diagnostic.severity),
            message: SarifText {
                text: diagnostic.message.clone(),
            },
            locations,
            related_locations,
            properties: serde_json::json!({
                "sastSeverity": severity_name(diagnostic.severity),
                "origin": origin_name(diagnostic.origin),
            }),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifLocation {
    physical_location: SarifPhysicalLocation,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRelatedLocation {
    id: u32,
    physical_location: SarifPhysicalLocation,
    message: SarifText,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifPhysicalLocation {
    artifact_location: SarifArtifactLocation,
    region: SarifRegion,
}

#[derive(Serialize)]
struct SarifArtifactLocation {
    uri: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRegion {
    start_line: u32,
    start_column: u32,
    end_line: u32,
    end_column: u32,
}

fn physical_location(report: &FileReport, label: &Label) -> SarifPhysicalLocation {
    let file = report.file(label.span.file_id);
    SarifPhysicalLocation {
        artifact_location: SarifArtifactLocation {
            uri: normalized_uri(file),
        },
        region: region(file, label.span.range.start, label.span.range.end),
    }
}

fn region(file: &SourceFile, start_offset: u32, end_offset: u32) -> SarifRegion {
    let start = file.line_col(start_offset);
    let end = file.line_col(end_offset.max(start_offset));
    SarifRegion {
        start_line: start.line,
        start_column: start.col_chars,
        end_line: end.line,
        end_column: end.col_chars,
    }
}

fn normalized_uri(file: &SourceFile) -> String {
    file.name().replace('\\', "/")
}

fn sarif_level(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note | Severity::Info => "note",
    }
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Note => "note",
    }
}

fn origin_name(origin: DiagnosticOrigin) -> &'static str {
    match origin {
        DiagnosticOrigin::Raw => "raw",
        DiagnosticOrigin::Expanded => "expanded",
    }
}
