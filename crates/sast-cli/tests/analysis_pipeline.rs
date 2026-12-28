use std::collections::HashMap;

use sast_analysis::{
    AnalysisOptions, CapabilityPolicy, DynamicMacroTarget, ProgramAnalysis, analyze_program,
};
use sast_macro::{ExpandOptions, MacroResolver, MacroTable, ResolvedInclude, expand_with_resolver};
use sast_source::{Diagnostic, DiagnosticOrigin, FileId, LabelStyle};
use sast_syntax::{lower_program, parse_program};

struct IncludeResolver {
    files: HashMap<String, (FileId, String)>,
}

impl IncludeResolver {
    fn new(files: &[(&str, u32, &str)]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(name, file_id, source)| {
                    (name.to_string(), (FileId(*file_id), (*source).to_string()))
                })
                .collect(),
        }
    }
}

impl MacroResolver for IncludeResolver {
    fn resolve_include(
        &self,
        spec: &str,
        _from_file: FileId,
    ) -> Option<Result<ResolvedInclude, String>> {
        Some(
            self.files
                .get(spec)
                .map(|(file_id, source)| ResolvedInclude {
                    file_id: *file_id,
                    source: source.clone(),
                    canonical_key: format!("canonical:{spec}"),
                })
                .ok_or_else(|| format!("failed to read included file `{spec}`")),
        )
    }

    fn root_canonical_key(&self, _file_id: FileId) -> Option<String> {
        Some("canonical:main.sas".to_string())
    }
}

fn expand_parse_analyze(
    source: &str,
    resolver: &IncludeResolver,
    capability: Option<CapabilityPolicy>,
) -> (sast_macro::ExpandResult, ProgramAnalysis) {
    let expanded = expand_with_resolver(
        FileId(0),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
        Some(resolver),
    );
    assert_eq!(expanded.diagnostics, Vec::new());
    let parsed = parse_program(FileId(0), expanded.expanded_text.clone());
    assert_eq!(parsed.diagnostics, Vec::new());
    let ast = lower_program(&parsed.cst);
    let options = AnalysisOptions {
        schemas: None,
        capability,
    };
    let analysis = analyze_program(&ast, &options);
    (expanded, analysis)
}

fn remap_analysis(
    expanded: &sast_macro::ExpandResult,
    analysis: &ProgramAnalysis,
) -> Vec<Diagnostic> {
    analysis
        .diagnostics
        .iter()
        .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic))
        .collect()
}

fn primary_file(diagnostic: &Diagnostic) -> FileId {
    diagnostic
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Primary)
        .expect("primary label")
        .span
        .file_id
}

fn secondary_files(diagnostic: &Diagnostic) -> Vec<FileId> {
    diagnostic
        .labels
        .iter()
        .filter(|label| label.style == LabelStyle::Secondary)
        .map(|label| label.span.file_id)
        .collect()
}

#[test]
fn mode_b_include_macro_pipeline_analyzes_lineage_and_conditional_output() {
    let resolver = IncludeResolver::new(&[(
        "lib.sas",
        1,
        "%macro make_step;\ndata work.step1;\nset raw;\nx = 1;\nrun;\n%mend;\n",
    )]);
    let root = "%include \"lib.sas\";\n%make_step;\nproc sort data=step1 out=sorted;\nby x;\nrun;\ndata final1 final2;\nset sorted;\nif x > 0 then do;\nx = 2;\noutput final1;\nend;\nelse output final2;\nrun;\n";
    let (_expanded, analysis) = expand_parse_analyze(root, &resolver, None);

    assert_eq!(analysis.lineage.steps.len(), 3);
    let edges = analysis
        .lineage
        .edges
        .iter()
        .map(|edge| (edge.from_step, edge.to_step, edge.dataset.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(edges, vec![(0, 1, "step1"), (1, 2, "sorted")]);
    assert_eq!(analysis.steps.len(), 2);
    let final_step = &analysis.steps[1];
    assert_eq!(final_step.step_index, 2);
    assert_eq!(final_step.condition_mutations.len(), 1);
    assert_eq!(final_step.condition_mutations[0].var, "x");
    assert!(final_step.row_dependence.is_row_independent());
    assert_eq!(final_step.lineage.output_paths.explicit_outputs.len(), 2);
    assert!(!analysis.has_errors());
}

#[test]
fn mode_b_semantic_and_capability_errors_remap_into_included_macro_definition() {
    let resolver = IncludeResolver::new(&[(
        "lib.sas",
        1,
        "%macro bad;\ndata out;\nfile log;\nleave;\nrun;\n%mend;\n",
    )]);
    let root = "%include \"lib.sas\";\n%bad;\n";
    let (expanded, analysis) =
        expand_parse_analyze(root, &resolver, Some(CapabilityPolicy::strict_subset()));
    let remapped = remap_analysis(&expanded, &analysis);

    let semantic = remapped
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-SEM-001")
        .expect("SAS-SEM-001");
    assert_eq!(semantic.origin, DiagnosticOrigin::Expanded);
    assert_eq!(primary_file(semantic), FileId(1));
    assert!(secondary_files(semantic).contains(&FileId(0)));
    assert!(semantic.labels.iter().any(|label| {
        label.style == LabelStyle::Secondary && label.message.contains("included `lib.sas`")
    }));
    assert!(
        semantic
            .labels
            .iter()
            .any(|label| { label.style == LabelStyle::Secondary && label.message.contains("bad") })
    );

    let capability = remapped
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-CAP-001")
        .expect("SAS-CAP-001");
    assert_eq!(capability.origin, DiagnosticOrigin::Expanded);
    assert_eq!(primary_file(capability), FileId(1));
    assert!(secondary_files(capability).contains(&FileId(0)));
    assert!(analysis.has_errors());
}

#[test]
fn mode_b_detects_call_symputx_dynamic_macro_write() {
    let resolver = IncludeResolver::new(&[]);
    let root = "data out;\nset raw;\ncall symputx('total', amount);\nrun;\n";
    let (_expanded, analysis) = expand_parse_analyze(root, &resolver, None);
    let step = &analysis.steps[0];
    assert_eq!(step.dynamic_macro_writes.len(), 1);
    assert_eq!(step.dynamic_macro_writes[0].routine, "symputx");
    assert_eq!(
        step.dynamic_macro_writes[0].target,
        DynamicMacroTarget::Static("total".to_string())
    );
    assert!(
        analysis
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-SEM-005")
    );
}
