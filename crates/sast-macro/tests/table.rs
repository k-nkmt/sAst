use sast_macro::{
    ExpandLimits, ExpandOptions, ExpandResult, MacroDef, MacroParam, MacroResolver, MacroTable,
    MacroVarEntry, ScopeError, UndefinedMacroPolicy, expand,
};
use sast_source::{Diagnostic, DiagnosticCategory, FileId, SourceMap, TextRange, TextSpan};

fn file(id: u32) -> FileId {
    FileId(id)
}

fn range(start: u32, end: u32) -> TextRange {
    TextRange::new(start, end)
}

fn span(start: u32, end: u32) -> TextSpan {
    TextSpan::raw(file(0), range(start, end))
}

fn macro_def(name: &str) -> MacroDef {
    MacroDef {
        name: name.to_string(),
        normalized_name: MacroTable::normalize_key(name),
        params: vec![MacroParam {
            name: "P".to_string(),
            normalized_name: "p".to_string(),
            default_value: Some("default".to_string()),
            is_keyword: true,
            span: span(10, 11),
        }],
        options: vec!["parmbuff".to_string()],
        body: "body".to_string(),
        body_span: span(20, 24),
        header_span: span(0, 10),
        name_span: span(2, 8),
    }
}

#[test]
fn options_defaults_strict_and_resolver_contract() {
    let options = ExpandOptions::default();
    assert_eq!(
        options.undefined_var_policy,
        UndefinedMacroPolicy::KeepLiteral
    );
    assert_eq!(
        options.undefined_macro_policy,
        UndefinedMacroPolicy::KeepLiteral
    );
    assert_eq!(options.max_expand_depth, None);
    assert_eq!(
        options.limits,
        ExpandLimits {
            max_recursion_depth: 64,
            max_steps: 10_000,
            max_output_bytes: 4 * 1024 * 1024,
            max_indirect_passes: 16,
        }
    );

    let strict = ExpandOptions::strict();
    assert_eq!(strict.undefined_var_policy, UndefinedMacroPolicy::Error);
    assert_eq!(strict.undefined_macro_policy, UndefinedMacroPolicy::Error);
    assert_eq!(strict.limits, ExpandLimits::default());
    assert_eq!(strict.max_expand_depth, None);

    struct EmptyResolver;
    impl MacroResolver for EmptyResolver {}
    assert_eq!(EmptyResolver.resolve_var("x"), None);
}

#[test]
fn macro_table_lookup_and_update_are_ascii_case_insensitive() {
    let mut table = MacroTable::new();
    let definition = span(1, 5);
    table.set_global("FooBar", "one", Some(definition));
    assert_eq!(table.get_value("foobar"), Some("one"));
    assert_eq!(table.get_value("FOOBAR"), Some("one"));
    assert_eq!(table.globals().len(), 1);
    assert!(table.globals().contains_key("foobar"));
    assert_eq!(
        table.get("FoObAr").and_then(|entry| entry.def_site),
        Some(definition)
    );

    table.set_let("fOObar", "two", None);
    assert_eq!(table.get_value("FooBar"), Some("two"));
    assert_eq!(table.globals().len(), 1);

    table.set_auto("SysVer", "9.4");
    assert_eq!(
        table
            .auto_vars()
            .get("sysver")
            .map(|entry| entry.value.as_str()),
        Some("9.4")
    );

    table.define_macro(macro_def("MyMacro"));
    assert!(table.get_macro("mymacro").is_some());
    assert!(table.get_macro("MYMACRO").is_some());
    assert!(table.macros().contains_key("mymacro"));
    assert_eq!(table.macros().len(), 1);
}

#[test]
fn nested_local_scopes_shadow_and_pop_restores_outer_bindings() {
    let mut table = MacroTable::new();
    table.set_global("x", "global", None);
    assert_eq!(table.local_depth(), 0);
    assert_eq!(
        table.set_local("x", "outside", None),
        Err(ScopeError::LocalOutsideMacro)
    );

    table.push_local_scope();
    table.set_local("X", "outer", None).unwrap();
    table.push_local_scope();
    table.set_local("x", "inner", None).unwrap();
    assert_eq!(table.local_depth(), 2);
    assert_eq!(table.get_value("x"), Some("inner"));

    table.pop_local_scope();
    assert_eq!(table.get_value("x"), Some("outer"));
    table.pop_local_scope();
    assert_eq!(table.local_depth(), 0);
    assert_eq!(table.get_value("x"), Some("global"));
}

#[test]
fn set_let_implements_sas_scope_update_rules() {
    let mut top_level = MacroTable::new();
    top_level.set_let("Top", "one", None);
    assert_eq!(top_level.get_value("top"), Some("one"));
    assert!(top_level.globals().contains_key("top"));
    top_level.set_let("TOP", "two", None);
    assert_eq!(top_level.get_value("top"), Some("two"));
    assert_eq!(top_level.globals().len(), 1);

    let mut updates_global = MacroTable::new();
    updates_global.set_global("g", "global-before", None);
    updates_global.push_local_scope();
    updates_global.set_let("G", "global-after", None);
    assert_eq!(updates_global.get_value("g"), Some("global-after"));
    assert_eq!(
        updates_global
            .globals()
            .get("g")
            .map(|entry| entry.value.as_str()),
        Some("global-after")
    );

    let mut creates_innermost = MacroTable::new();
    creates_innermost.push_local_scope();
    creates_innermost.push_local_scope();
    creates_innermost.set_let("newvar", "inner", None);
    assert_eq!(creates_innermost.get_value("newvar"), Some("inner"));
    creates_innermost.pop_local_scope();
    assert_eq!(creates_innermost.get_value("newvar"), None);

    let mut updates_nearest_local = MacroTable::new();
    updates_nearest_local.push_local_scope();
    updates_nearest_local
        .set_local("x", "outer-before", None)
        .unwrap();
    updates_nearest_local.push_local_scope();
    updates_nearest_local.set_let("X", "outer-after", None);
    updates_nearest_local.pop_local_scope();
    assert_eq!(updates_nearest_local.get_value("x"), Some("outer-after"));
}

#[test]
fn declare_local_requires_macro_scope_and_does_not_clobber_existing_value() {
    let mut table = MacroTable::new();
    let first = span(1, 3);
    let second = span(4, 6);
    assert_eq!(
        table.declare_local("x", Some(first)),
        Err(ScopeError::LocalOutsideMacro)
    );

    table.push_local_scope();
    table.declare_local("X", Some(first)).unwrap();
    assert_eq!(table.get_value("x"), Some(""));
    table.set_local("x", "value", None).unwrap();
    table.declare_local("x", Some(second)).unwrap();
    assert_eq!(table.get_value("x"), Some("value"));
}

#[test]
fn declare_global_preserves_value_and_rejects_active_local_conflicts() {
    let mut table = MacroTable::new();
    let original_site = span(1, 3);
    table.set_global("g", "existing", Some(original_site));
    table.declare_global("G", Some(span(4, 6))).unwrap();
    assert_eq!(table.get_value("g"), Some("existing"));
    assert_eq!(
        table.get("g").and_then(|entry| entry.def_site),
        Some(original_site)
    );

    table.push_local_scope();
    table.set_local("conflict", "local", None).unwrap();
    assert_eq!(
        table.declare_global("CONFLICT", None),
        Err(ScopeError::GlobalConflictsWithLocal)
    );
    assert!(!table.globals().contains_key("conflict"));
}

#[test]
fn lookup_priority_is_innermost_local_then_global_then_auto() {
    let mut table = MacroTable::new();
    table.set_auto("onlyauto", "auto");
    assert_eq!(table.get_value("ONLYAUTO"), Some("auto"));

    table.set_auto("x", "auto");
    table.set_global("x", "global", None);
    assert_eq!(table.get_value("x"), Some("global"));

    table.push_local_scope();
    table.set_local("X", "local", None).unwrap();
    assert_eq!(table.get_value("x"), Some("local"));
    table.pop_local_scope();
    assert_eq!(table.get_value("x"), Some("global"));
}

#[test]
fn expand_stub_preserves_input_table_and_maps_source_verbatim() {
    let file = file(7);
    let source = "data a; x = 1; run;\n";
    let mut initial = MacroTable::new();
    initial.set_global("x", "value", Some(span(0, 1)));
    initial.set_auto("sysver", "9.4");
    initial.define_macro(macro_def("Sample"));
    let before = initial.clone();

    let result = expand(file, source, &initial, &ExpandOptions::default());
    assert_eq!(initial, before);
    assert_eq!(result.macro_table, before);
    assert_eq!(result.expanded_text, source);
    assert!(result.put_outputs.is_empty());
    assert!(result.diagnostics.is_empty());
    assert!(!result.has_errors());
    assert_eq!(result.errors().count(), 0);

    assert_eq!(result.source_map.segments().len(), 1);
    let mapped = result
        .source_map
        .map_range(range(2, 8))
        .expect("verbatim source should map");
    assert_eq!(mapped.span, TextSpan::raw(file, range(2, 8)));
    assert!(!mapped.touched_expansion);
    assert!(result.into_ok_or_errors().is_ok());
}

#[test]
fn expand_result_error_gate_returns_only_error_diagnostics() {
    let warning = Diagnostic::warning("SAS-MAC-003", DiagnosticCategory::Macro, "warning");
    let error = Diagnostic::error("SAS-MAC-005", DiagnosticCategory::Macro, "error");
    let result = ExpandResult {
        expanded_text: String::new(),
        source_map: SourceMap::empty(),
        changes: Default::default(),
        macro_table: MacroTable::new(),
        put_outputs: Vec::new(),
        diagnostics: vec![warning, error],
    };

    assert!(result.has_errors());
    assert_eq!(result.errors().count(), 1);
    let errors = result.into_ok_or_errors().expect_err("error diagnostic");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "SAS-MAC-005");
}

#[test]
fn macro_var_entry_and_macro_definition_data_are_publicly_visible() {
    let definition = macro_def("Inspect");
    let entry = MacroVarEntry {
        value: "value".to_string(),
        quoted_value: None,
        def_site: Some(span(1, 2)),
    };
    assert_eq!(entry.value, "value");
    assert_eq!(definition.params[0].normalized_name, "p");
    assert!(definition.params[0].is_keyword);
    assert_eq!(definition.options, vec!["parmbuff".to_string()]);
}
