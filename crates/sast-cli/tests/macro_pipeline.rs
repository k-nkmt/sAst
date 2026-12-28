use std::collections::HashMap;

use sast_macro::{
    ExpandOptions, MacroResolver, MacroTable, ResolvedInclude, expand, expand_with_resolver,
};
use sast_source::{Diagnostic, DiagnosticOrigin, FileId, LabelStyle};
use sast_syntax::ast::{AssignTarget, Expr, LiteralKind, ProgramItem, Stmt};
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

fn expand_with_includes(source: &str, resolver: &IncludeResolver) -> sast_macro::ExpandResult {
    expand_with_resolver(
        file(),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
        Some(resolver),
    )
}

fn has_pua(text: &str) -> bool {
    text.chars().any(|c| ('\u{E000}'..='\u{E07F}').contains(&c))
}

fn file() -> FileId {
    FileId(0)
}

fn expand_src(source: &str) -> sast_macro::ExpandResult {
    expand(
        file(),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
    )
}

fn expand_parse_and_remap(
    source: &str,
) -> (
    sast_macro::ExpandResult,
    sast_syntax::ParseResult<sast_syntax::ProgramCst>,
    Vec<Diagnostic>,
) {
    let expanded = expand_src(source);
    assert!(
        !expanded.has_errors(),
        "macro expansion errors: {:?}",
        expanded.diagnostics
    );
    let parsed = parse_program(file(), expanded.expanded_text.clone());
    let remapped = parsed
        .diagnostics
        .iter()
        .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic))
        .collect();
    (expanded, parsed, remapped)
}

fn primary_label(diagnostic: &Diagnostic) -> &sast_source::Label {
    diagnostic
        .labels
        .iter()
        .find(|label| label.style == LabelStyle::Primary)
        .expect("primary label")
}

fn secondary_labels(diagnostic: &Diagnostic) -> Vec<&sast_source::Label> {
    diagnostic
        .labels
        .iter()
        .filter(|label| label.style == LabelStyle::Secondary)
        .collect()
}

#[test]
fn valid_mode_b_pipeline_expands_parses_and_lowers_typed_ast() {
    let raw = r#"%let lib=work;
%let ds=sales;
%let title=Monthly;
%let i=1;
%let var1=42;
%macro calc(x,scale=1);
y = &x * &scale;
%mend;
%* macro comment;
data &lib..&ds;
  total = &&var&i.;
  label = "&title";
  kept = '&title';
  %calc(5, scale=2)
run;
"#;
    let expanded = expand_src(raw);
    assert_eq!(expanded.diagnostics, Vec::new());
    let parsed = parse_program(file(), expanded.expanded_text.clone());
    assert_eq!(parsed.diagnostics, Vec::new());
    assert_eq!(parsed.cst.text(), expanded.expanded_text);
    let ast = lower_program(&parsed.cst);

    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected data step")
    };
    assert_eq!(step.outputs[0].name.parts.len(), 2);
    assert_eq!(step.outputs[0].name.parts[0].normalized, "work");
    assert_eq!(step.outputs[0].name.parts[1].normalized, "sales");

    let mut assignments = step.body.iter().filter_map(|stmt| match stmt {
        Stmt::Assign { target, value, .. } => Some((target, value)),
        _ => None,
    });
    let (_, total) = assignments.next().expect("total assignment");
    assert!(matches!(
        total,
        Expr::Literal {
            kind: LiteralKind::Number(value),
            ..
        } if value == "42"
    ));
    let (_, label) = assignments.next().expect("label assignment");
    assert!(matches!(
        label,
        Expr::Literal {
            kind: LiteralKind::String(value),
            ..
        } if value == "\"Monthly\""
    ));
    let (_, kept) = assignments.next().expect("kept assignment");
    assert!(matches!(
        kept,
        Expr::Literal {
            kind: LiteralKind::String(value),
            ..
        } if value == "'&title'"
    ));
    let (target, calculated) = assignments.next().expect("macro assignment");
    assert!(matches!(
        target,
        sast_syntax::ast::AssignTarget::Var(name) if name.parts[0].normalized == "y"
    ));
    assert!(matches!(calculated, Expr::Binary { .. }));
    assert!(assignments.next().is_none());
}

#[test]
fn one_level_macro_body_syntax_error_traces_to_body_and_call_site() {
    let raw = "%macro broken;\n  data out;\n    x = ;\n  run;\n%mend;\n%broken;";
    let (_expanded, parsed, remapped) = expand_parse_and_remap(raw);
    assert!(parsed.has_errors());
    let diagnostic = remapped
        .iter()
        .find(|diagnostic| diagnostic.is_error())
        .expect("syntax error");
    assert_eq!(diagnostic.origin, DiagnosticOrigin::Expanded);
    assert!(diagnostic.fixes.is_empty());

    let primary = primary_label(diagnostic);
    assert!(primary.span.range.end <= raw.len() as u32);
    assert_eq!(primary.span.range.slice(raw), ";");
    assert!(raw[..primary.span.range.start as usize].contains("%macro broken;"));

    let secondaries = secondary_labels(diagnostic);
    assert!(
        secondaries
            .iter()
            .any(|label| label.span.range.slice(raw) == "%broken"),
        "secondary labels: {:?}",
        diagnostic.labels
    );
}

#[test]
fn two_level_macro_error_traces_inner_then_outer_call_sites() {
    let raw = "%macro inner;\n  data out;\n    x = ;\n  run;\n%mend;\n%macro outer;\n  %inner\n%mend;\n%outer;";
    let (_expanded, parsed, remapped) = expand_parse_and_remap(raw);
    assert!(parsed.has_errors());
    let diagnostic = remapped
        .iter()
        .find(|diagnostic| diagnostic.is_error())
        .expect("syntax error");
    assert_eq!(diagnostic.origin, DiagnosticOrigin::Expanded);

    let primary = primary_label(diagnostic);
    assert_eq!(primary.span.range.slice(raw), ";");
    let inner_body = raw.find("%macro inner;").unwrap()..raw.find("%mend;").unwrap();
    assert!(inner_body.contains(&(primary.span.range.start as usize)));

    let secondary_texts: Vec<&str> = secondary_labels(diagnostic)
        .iter()
        .map(|label| label.span.range.slice(raw))
        .collect();
    let inner_index = secondary_texts
        .iter()
        .position(|text| *text == "%inner")
        .expect("inner call site secondary");
    let outer_index = secondary_texts
        .iter()
        .position(|text| *text == "%outer")
        .expect("outer call site secondary");
    assert!(
        inner_index < outer_index,
        "expected inner-to-outer order: {secondary_texts:?}"
    );
}

#[test]
fn let_variable_syntax_error_traces_to_reference_and_definition_rhs() {
    let raw = "%let bad = + +;\ndata out;\n  x = &bad.;\nrun;\n";
    let (_expanded, parsed, remapped) = expand_parse_and_remap(raw);
    assert!(parsed.has_errors());
    let diagnostic = remapped
        .iter()
        .find(|diagnostic| diagnostic.is_error())
        .expect("syntax error");
    assert_eq!(diagnostic.origin, DiagnosticOrigin::Expanded);

    let primary = primary_label(diagnostic);
    assert_eq!(primary.span.range.slice(raw), "&bad.");
    let secondaries = secondary_labels(diagnostic);
    assert!(
        secondaries
            .iter()
            .any(|label| label.span.range.slice(raw) == "+ +"),
        "secondary labels: {:?}",
        diagnostic.labels
    );
}

#[test]
fn initial_table_variable_syntax_error_adds_initial_table_note() {
    let raw = "data out;\n  x = &bad.;\nrun;\n";
    let mut table = MacroTable::new();
    table.set_global("bad", "+ +", None);
    let expanded = expand(file(), raw, &table, &ExpandOptions::default());
    assert!(!expanded.has_errors());
    let parsed = parse_program(file(), expanded.expanded_text.clone());
    assert!(parsed.has_errors());
    let remapped: Vec<_> = parsed
        .diagnostics
        .iter()
        .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic))
        .collect();
    let diagnostic = remapped
        .iter()
        .find(|diagnostic| diagnostic.is_error())
        .expect("syntax error");
    assert_eq!(diagnostic.origin, DiagnosticOrigin::Expanded);
    let primary = primary_label(diagnostic);
    assert_eq!(primary.span.range.slice(raw), "&bad.");
    assert!(
        diagnostic
            .notes
            .iter()
            .any(|note| note.contains("initial MacroTable")),
        "notes: {:?}",
        diagnostic.notes
    );
}

#[test]
fn tier2_dynamic_data_step_generation_expands_parses_and_lowers() {
    let raw = r#"%let label1=10;
%let label2=20;
%let label3=30;
%macro generate(vars=,scale=);
data out;
%do i = 1 %to 3;
%let col = %scan(&vars, &i);
%let upper = %upcase(&col);
%let scaled = %sysevalf(&scale * &i);
&upper = &&label&i. + &scaled;
%end;
run;
%mend;
%generate(vars=a b c, scale=1.5)
"#;
    let expanded = expand_src(raw);
    assert_eq!(
        expanded.diagnostics,
        Vec::new(),
        "expanded text: {}",
        expanded.expanded_text
    );
    let parsed = parse_program(file(), expanded.expanded_text.clone());
    assert_eq!(
        parsed.diagnostics,
        Vec::new(),
        "expanded text: {}",
        expanded.expanded_text
    );
    let ast = lower_program(&parsed.cst);
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected data step: {:?}", ast.items)
    };
    let assignments: Vec<_> = step
        .body
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assign { target, value, .. } => Some((target, value)),
            _ => None,
        })
        .collect();
    assert_eq!(assignments.len(), 3, "data step: {:?}", step.body);
    for (index, (target, value)) in assignments.iter().enumerate() {
        let expected = ["A", "B", "C"][index];
        let AssignTarget::Var(name) = target else {
            panic!("expected variable target: {target:?}")
        };
        assert_eq!(name.raw, expected);
        assert!(
            matches!(value, Expr::Binary { .. }),
            "expected binary assignment value for {expected}: {value:?}"
        );
    }
}

#[test]
fn tier2_nested_macros_can_use_a_prepopulated_macro_table() {
    let definition_source = "%macro inner(x);y = &x + 1;%mend;";
    let definitions = expand(
        file(),
        definition_source,
        &MacroTable::new(),
        &ExpandOptions::default(),
    );
    assert_eq!(definitions.diagnostics, Vec::new());
    assert!(definitions.macro_table.get_macro("inner").is_some());

    let raw = r#"%macro outer(vars=);
data out;
%do i = 1 %to 3;
%let col = %scan(&vars, &i);
%if &i = 2 %then %inner(&col * 2);%else %inner(&col);
%end;
run;
%mend;
%outer(vars=a b c)
"#;
    let expanded = expand(
        file(),
        raw,
        &definitions.macro_table,
        &ExpandOptions::default(),
    );
    assert_eq!(
        expanded.diagnostics,
        Vec::new(),
        "expanded text: {}",
        expanded.expanded_text
    );
    let parsed = parse_program(file(), expanded.expanded_text.clone());
    assert_eq!(
        parsed.diagnostics,
        Vec::new(),
        "expanded text: {}",
        expanded.expanded_text
    );
    let ast = lower_program(&parsed.cst);
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected data step: {:?}", ast.items)
    };
    let assignment_count = step
        .body
        .iter()
        .filter(|stmt| matches!(stmt, Stmt::Assign { .. }))
        .count();
    assert_eq!(assignment_count, 3, "data step: {:?}", step.body);
}

#[test]
fn tier2_syntax_error_inside_if_do_remaps_to_body_and_macro_call_site() {
    let raw = "%macro broken;\ndata out;\n%if 1 %then %do i = 1 %to 1;\n  x = ;\n%end;\nrun;\n%mend;\n%broken;";
    let (_expanded, parsed, remapped) = expand_parse_and_remap(raw);
    assert!(parsed.has_errors());
    let diagnostic = remapped
        .iter()
        .find(|diagnostic| diagnostic.is_error())
        .expect("syntax error");
    assert_eq!(diagnostic.origin, DiagnosticOrigin::Expanded);
    assert!(diagnostic.fixes.is_empty());

    let primary = primary_label(diagnostic);
    let semicolon_offset = raw.find("x = ;").unwrap() + "x = ".len();
    assert_eq!(
        primary.span.range,
        sast_source::TextRange::new(semicolon_offset as u32, semicolon_offset as u32 + 1)
    );
    assert_eq!(primary.span.range.slice(raw), ";");

    let call_offset = raw.rfind("%broken").unwrap() as u32;
    assert!(
        secondary_labels(diagnostic).iter().any(|label| {
            label.span.range.start == call_offset
                && label.span.range.end == call_offset + "%broken".len() as u32
        }),
        "secondary labels: {:?}",
        diagnostic.labels
    );
}

#[test]
fn raw_syntax_error_alongside_macros_remains_raw_origin() {
    let raw = "%let x = 1;\ndata out;\n  y = ;\n  z = &x.;\nrun;\n";
    let (_expanded, parsed, remapped) = expand_parse_and_remap(raw);
    assert!(parsed.has_errors());
    let diagnostic = remapped
        .iter()
        .find(|diagnostic| diagnostic.is_error())
        .expect("syntax error");
    assert_eq!(diagnostic.origin, DiagnosticOrigin::Raw);
    let primary = primary_label(diagnostic);
    assert_eq!(primary.span.range.slice(raw), ";");
    assert!(primary.span.expansion.is_none());
}

#[test]
fn strict_execution_gates_block_macro_and_expanded_syntax_errors() {
    for source in ["&missing", "%missing", "%if x;"] {
        let result = expand(file(), source, &MacroTable::new(), &ExpandOptions::strict());
        assert!(
            result.into_ok_or_errors().is_err(),
            "strict macro expansion unexpectedly succeeded: {source}"
        );
    }

    let result = expand(
        file(),
        "data out; x = ; run;",
        &MacroTable::new(),
        &ExpandOptions::strict(),
    );
    let parsed = parse_program(file(), result.expanded_text.clone());
    assert!(parsed.into_ok_or_errors().is_err());
}

#[test]
fn tier3_include_quoting_sysfunc_nested_macros_expand_parse_and_lower() {
    let inner = r#"%macro inner(col=, expr=);
%let ucol = %sysfunc(upcase(&col));
&ucol = &expr;
%mend;
"#;
    let outer = r#"%include "lib/inner.sas";
%macro outer(vars=, expr=);
%do i = 1 %to %sysfunc(countw(&vars));
%let c = %scan(&vars, &i);
%inner(col=&c, expr=%unquote(&expr))
%end;
%mend;
"#;
    let resolver =
        IncludeResolver::new(&[("lib/inner.sas", 1, inner), ("lib/outer.sas", 2, outer)]);
    let raw = r#"data out;
%include "lib/outer.sas";
%outer(vars=a b c, expr=%nrstr(&c * 2 + 1))
run;
"#;

    let expanded = expand_with_includes(raw, &resolver);
    assert_eq!(
        expanded.diagnostics,
        Vec::new(),
        "expanded text: {}",
        expanded.expanded_text
    );
    assert!(
        !has_pua(&expanded.expanded_text),
        "PUA leaked into expanded text: {:?}",
        expanded.expanded_text
    );
    let parsed = parse_program(file(), expanded.expanded_text.clone());
    assert_eq!(
        parsed.diagnostics,
        Vec::new(),
        "expanded text: {}",
        expanded.expanded_text
    );
    let ast = lower_program(&parsed.cst);
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected data step: {:?}", ast.items)
    };
    let assignments: Vec<_> = step
        .body
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assign { target, value, .. } => Some((target, value)),
            _ => None,
        })
        .collect();
    assert_eq!(
        assignments.len(),
        3,
        "expanded text: {}\ndata step: {:?}",
        expanded.expanded_text,
        step.body
    );
    for (index, (target, value)) in assignments.iter().enumerate() {
        let expected = ["A", "B", "C"][index];
        let AssignTarget::Var(name) = target else {
            panic!("expected variable target: {target:?}")
        };
        assert_eq!(name.raw, expected);
        assert!(
            matches!(value, Expr::Binary { .. }),
            "expected binary assignment value for {expected}: {value:?}"
        );
    }
}

#[test]
fn tier3_multi_file_include_macro_error_remaps_through_include_and_macro_chain() {
    let lib = "%macro broken_inc;\ndata out;\n%if 1 %then x = ;\nrun;\n%mend;\n";
    let resolver = IncludeResolver::new(&[("lib.sas", 1, lib)]);
    let raw = "%include \"lib.sas\";\n%broken_inc;";

    let expanded = expand_with_includes(raw, &resolver);
    assert_eq!(expanded.diagnostics, Vec::new());
    let parsed = parse_program(file(), expanded.expanded_text.clone());
    assert!(parsed.has_errors());
    let remapped: Vec<_> = parsed
        .diagnostics
        .iter()
        .map(|diagnostic| expanded.source_map.remap_diagnostic(diagnostic))
        .collect();
    let diagnostic = remapped
        .iter()
        .find(|diagnostic| diagnostic.is_error())
        .expect("syntax error");

    assert_eq!(diagnostic.origin, DiagnosticOrigin::Expanded);
    assert!(diagnostic.fixes.is_empty());

    let primary = primary_label(diagnostic);
    assert_eq!(primary.span.file_id, FileId(1));
    let semicolon_offset = lib.find("x = ;").unwrap() + "x = ".len();
    assert_eq!(
        primary.span.range,
        sast_source::TextRange::new(semicolon_offset as u32, semicolon_offset as u32 + 1)
    );
    assert_eq!(primary.span.range.slice(lib), ";");

    let secondaries = secondary_labels(diagnostic);
    let call_offset = raw.find("%broken_inc").unwrap() as u32;
    assert!(
        secondaries.iter().any(|label| {
            label.span.file_id == FileId(0)
                && label.span.range.start == call_offset
                && label.span.range.end == call_offset + "%broken_inc".len() as u32
                && label.message == "in this expansion of macro `%broken_inc`"
        }),
        "secondary labels: {:?}",
        diagnostic.labels
    );
    let include_end = "%include \"lib.sas\";".len() as u32;
    assert!(
        secondaries.iter().any(|label| {
            label.span.file_id == FileId(0)
                && label.span.range.start == 0
                && label.span.range.end == include_end
                && label.message == "included `lib.sas` from here"
        }),
        "secondary labels: {:?}",
        diagnostic.labels
    );

    let include_record = expanded
        .source_map
        .records()
        .iter()
        .find(|record| record.kind == sast_source::ExpansionKind::Include)
        .expect("include expansion record");
    let macro_record = expanded
        .source_map
        .records()
        .iter()
        .find(|record| record.macro_name.as_deref() == Some("broken_inc"))
        .expect("broken_inc macro expansion record");
    let def_site = macro_record.def_site.expect("macro definition site");
    assert_eq!(def_site.file_id, FileId(1));
    assert_eq!(def_site.expansion, Some(include_record.id));
}

#[test]
fn tier3_multi_submission_macro_table_preserves_included_macros_and_quoted_vars() {
    let macros = "%macro emit_col(v=);&v = 1;%mend;";
    let resolver = IncludeResolver::new(&[("macros.sas", 1, macros)]);
    let submission1 = "%include \"macros.sas\"; %let expr = %nrstr(&v + 10);";
    let result1 = expand_with_includes(submission1, &resolver);
    assert_eq!(result1.diagnostics, Vec::new());
    let expr = result1
        .macro_table
        .get_value("expr")
        .expect("expr macro variable");
    assert_eq!(expr, "&v + 10");
    assert!(!has_pua(expr), "PUA leaked into table value: {expr:?}");
    assert!(result1.macro_table.get_macro("emit_col").is_some());

    let submission2 = "data out;\n%emit_col(v=score)\nrun;\n";
    let result2 = expand(
        file(),
        submission2,
        &result1.macro_table,
        &ExpandOptions::default(),
    );
    assert_eq!(
        result2.diagnostics,
        Vec::new(),
        "expanded text: {}",
        result2.expanded_text
    );
    assert!(!has_pua(&result2.expanded_text));
    let parsed = parse_program(file(), result2.expanded_text.clone());
    assert_eq!(
        parsed.diagnostics,
        Vec::new(),
        "expanded text: {}",
        result2.expanded_text
    );
    let ast = lower_program(&parsed.cst);
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected data step: {:?}", ast.items)
    };
    let assignment = step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Stmt::Assign { target, value, .. } => Some((target, value)),
            _ => None,
        })
        .expect("score assignment");
    let AssignTarget::Var(name) = assignment.0 else {
        panic!("expected variable target: {:?}", assignment.0)
    };
    assert_eq!(name.raw, "score");
    assert!(matches!(
        assignment.1,
        Expr::Literal {
            kind: LiteralKind::Number(value),
            ..
        } if value == "1"
    ));
}

#[test]
fn cross_submission_diagnostic_keeps_definition_call_and_expanded_positions() {
    let definition = "%macro broken; data out; x = ; run; %mend;";
    let call = "%broken;";
    let mut db = sast_source::SourceDb::default();
    let first = db.add_file("first.sas", definition);
    let second = db.add_file("second.sas", call);
    let options = ExpandOptions::default();
    let saved = expand(first, definition, &MacroTable::new(), &options);
    let result = expand(second, call, &saved.macro_table, &options);
    let generated = db.add_file("expanded.sas", result.expanded_text.clone());
    let parsed = parse_program(generated, result.expanded_text.clone());
    let error = parsed.diagnostics.iter().find(|d| d.is_error()).unwrap();
    let mapped = result
        .source_map
        .remap_diagnostic_with_expanded_labels(error);
    let primary = primary_label(&mapped).span;
    assert_eq!(primary.file_id, first);
    assert_eq!(primary.range.slice(definition), ";");
    let labels = secondary_labels(&mapped);
    assert!(
        labels
            .iter()
            .any(|l| l.span.file_id == second && l.span.range.slice(call) == "%broken")
    );
    assert!(labels.iter().any(|l| l.span == primary_label(error).span));
    assert!(mapped.fixes.is_empty());
}
