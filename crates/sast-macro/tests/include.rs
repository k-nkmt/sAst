use std::cell::RefCell;
use std::collections::HashMap;

use sast_macro::{
    ExpandOptions, MacroResolver, MacroTable, ResolvedInclude, expand, expand_with_resolver,
};
use sast_source::{
    Diagnostic, DiagnosticCategory, FileId, LabelStyle, Severity, TextRange, TextSpan,
};

#[derive(Default)]
struct IncludeResolver {
    files: HashMap<String, (FileId, String)>,
    root_key: Option<String>,
    calls: RefCell<Vec<String>>,
}

impl IncludeResolver {
    fn new(files: &[(&str, u32, &str)]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(name, id, source)| (name.to_string(), (FileId(*id), (*source).to_string())))
                .collect(),
            root_key: Some(canonical("main.sas")),
            calls: RefCell::new(Vec::new()),
        }
    }
}

fn canonical(spec: &str) -> String {
    format!("canonical:{spec}")
}

impl MacroResolver for IncludeResolver {
    fn resolve_include(
        &self,
        spec: &str,
        _from_file: FileId,
    ) -> Option<Result<ResolvedInclude, String>> {
        self.calls.borrow_mut().push(spec.to_string());
        Some(
            self.files
                .get(spec)
                .map(|(file_id, source)| ResolvedInclude {
                    file_id: *file_id,
                    source: source.clone(),
                    canonical_key: canonical(spec),
                })
                .ok_or_else(|| format!("failed to read included file `{spec}`")),
        )
    }

    fn root_canonical_key(&self, _file_id: FileId) -> Option<String> {
        self.root_key.clone()
    }
}

fn expand_inc(
    source: &str,
    resolver: &IncludeResolver,
    options: &ExpandOptions,
) -> sast_macro::ExpandResult {
    expand_with_resolver(
        FileId(0),
        source,
        &MacroTable::new(),
        options,
        Some(resolver),
    )
}

fn expand_inc_default(source: &str, resolver: &IncludeResolver) -> sast_macro::ExpandResult {
    expand_inc(source, resolver, &ExpandOptions::default())
}

fn has_code(result: &sast_macro::ExpandResult, code: &str) -> bool {
    result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == code)
}

#[test]
fn include_expands_single_multiple_and_nested_files_in_place() {
    let resolver = IncludeResolver::new(&[
        ("a.sas", 1, "A"),
        ("b.sas", 2, "B"),
        ("nested.sas", 3, "%include 'b.sas';N"),
    ]);
    let result = expand_inc_default("%inc 'a.sas' \"b.sas\" / source2;", &resolver);
    assert_eq!(result.expanded_text, "AB");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(
        resolver.calls.borrow().as_slice(),
        &["a.sas".to_string(), "b.sas".to_string()]
    );

    let result = expand_inc_default("x%include 'nested.sas';y", &resolver);
    assert_eq!(result.expanded_text, "xBNy");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}

#[test]
fn include_expands_double_quoted_and_unquoted_paths_but_not_single_quotes() {
    let resolver = IncludeResolver::new(&[("helper.sas", 1, "OK")]);
    let result = expand_inc_default("%let f=helper.sas;%include \"&f\";", &resolver);
    assert_eq!(result.expanded_text, "OK");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);

    let result = expand_inc_default("%let f=helper.sas;%include '&f';", &resolver);
    assert!(has_code(&result, "SAS-MAC-012"));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("`&f`"))
    );
    assert_eq!(resolver.calls.borrow().last(), Some(&"&f".to_string()));

    let result = expand_inc_default("%let f=helper.sas;%include &f;", &resolver);
    assert_eq!(result.expanded_text, "OK");

    let resolver = IncludeResolver::new(&[("sub/helper.sas", 2, "QUOTED")]);
    let result = expand_inc_default("%let f=%str(sub/helper.sas);%include \"&f\";", &resolver);
    assert_eq!(result.expanded_text, "QUOTED");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}

#[test]
fn included_macros_and_variables_are_available_to_the_caller() {
    let resolver = IncludeResolver::new(&[(
        "macros.sas",
        1,
        "%let x=42;%macro inner(v);inner&x%mend;%macro outer;%inner(!)%mend;",
    )]);
    let result = expand_inc_default("%include 'macros.sas';%outer", &resolver);
    assert_eq!(result.expanded_text, "inner42");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert!(result.macro_table.get_macro("inner").is_some());
    assert!(result.macro_table.get_macro("outer").is_some());
    assert_eq!(result.macro_table.get_value("x"), Some("42"));
}

#[test]
fn direct_and_indirect_include_cycles_emit_sas_mac_012_and_terminate() {
    for (source, files) in [
        ("%include 'main.sas';after", vec![("main.sas", 1, "ROOT")]),
        (
            "%include 'a.sas';after",
            vec![("a.sas", 1, "%include 'main.sas';A")],
        ),
        (
            "%include 'a.sas';after",
            vec![
                ("a.sas", 1, "%include 'b.sas';A"),
                ("b.sas", 2, "%include 'a.sas';B"),
            ],
        ),
    ] {
        let resolver = IncludeResolver::new(&files);
        let result = expand_inc_default(source, &resolver);
        assert!(
            has_code(&result, "SAS-MAC-012"),
            "expected cycle diagnostic: {:?}",
            result.diagnostics
        );
        assert!(result.has_errors());
        assert!(result.expanded_text.len() < 100);
    }
}

#[test]
fn include_host_errors_missing_resolver_and_empty_specs_are_diagnosed() {
    let resolver = IncludeResolver::new(&[]);
    let result = expand_inc_default("%include 'missing.sas';", &resolver);
    assert!(has_code(&result, "SAS-MAC-012"));
    assert!(result.has_errors());

    let result = expand(
        FileId(0),
        "%include 'missing.sas';",
        &MacroTable::new(),
        &ExpandOptions::default(),
    );
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-009")
        .expect("missing resolver diagnostic");
    assert_eq!(diagnostic.severity, Severity::Warning);
    assert!(!result.has_errors());

    let result = expand(
        FileId(0),
        "%include 'missing.sas';",
        &MacroTable::new(),
        &ExpandOptions::strict(),
    );
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-009")
        .expect("missing resolver diagnostic");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(result.has_errors());

    let result = expand_inc_default("%include / source2;", &resolver);
    assert!(has_code(&result, "SAS-MAC-012"));

    let result = expand_inc_default("%include 'missing.sas'", &resolver);
    assert!(has_code(&result, "SAS-MAC-007"));
}

#[test]
fn include_depth_limit_emits_sas_mac_005() {
    let resolver = IncludeResolver::new(&[("a.sas", 1, "%include 'b.sas';A"), ("b.sas", 2, "B")]);
    let mut options = ExpandOptions::default();
    options.limits.max_recursion_depth = 1;
    let result = expand_inc("%include 'a.sas';", &resolver, &options);
    assert!(has_code(&result, "SAS-MAC-005"));
    assert!(result.has_errors());
}

#[test]
fn include_source_map_remaps_expanded_errors_to_included_file_and_call_site() {
    let resolver = IncludeResolver::new(&[("a.sas", 1, "abc")]);
    let result = expand_inc_default("%include 'a.sas';", &resolver);
    assert_eq!(result.expanded_text, "abc");
    let include_record = result
        .source_map
        .records()
        .iter()
        .find(|record| record.kind == sast_source::ExpansionKind::Include)
        .expect("include expansion record");
    assert_eq!(include_record.macro_name.as_deref(), Some("a.sas"));

    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "syntax")
        .with_primary_label(TextSpan::raw(FileId(0), TextRange::new(1, 2)), "bad token");
    let remapped = result.source_map.remap_diagnostic(&diagnostic);
    assert_eq!(remapped.labels[0].span.file_id, FileId(1));
    assert_eq!(remapped.labels[0].span.range, TextRange::new(1, 2));
    assert_eq!(remapped.labels[0].span.expansion, Some(include_record.id));
    let secondary = remapped
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Secondary)
        .expect("include secondary label");
    assert_eq!(secondary.span.file_id, FileId(0));
    assert_eq!(secondary.message, "included `a.sas` from here");
}

#[test]
fn include_does_not_consume_max_expand_depth() {
    let resolver = IncludeResolver::new(&[(
        "depth.sas",
        1,
        "%macro inner(v);I[&v];%mend;%macro mid(v);M[&v];%inner(&v.);%mend;%macro outer;O;%mid(x);%mend;%outer();",
    )]);
    let options = ExpandOptions {
        max_expand_depth: Some(1),
        ..ExpandOptions::default()
    };
    let result = expand_inc("%include 'depth.sas';", &resolver, &options);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert!(result.expanded_text.contains("O;"));
    assert!(result.expanded_text.contains("%mid(x)"));
    assert!(!result.expanded_text.contains("M[x]"));
}
