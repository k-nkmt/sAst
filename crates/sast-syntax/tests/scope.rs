use sast_source::FileId;
use sast_syntax::{collect_scope_spans, lower_program, parse_program};

fn scopes(source: &str) -> Vec<(String, u32, u32)> {
    let parsed = parse_program(FileId(0), source);
    let ast = lower_program(&parsed.cst);
    collect_scope_spans(&ast)
        .into_iter()
        .map(|span| (span.label, span.range.start, span.range.end))
        .collect()
}

#[test]
fn collects_data_proc_macro_and_nested_macro_scopes() {
    let source = "%macro calc;\ndata work.tmp;\nx = 1;\nrun;\nproc sql;\nselect * from work.tmp;\nquit;\n%mend calc;\n%calc\ndata final; run;\n";
    let scopes = scopes(source);
    let labels = scopes
        .iter()
        .map(|scope| scope.0.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        labels,
        vec!["%macro calc", "data work.tmp", "proc sql", "data final"],
        "{scopes:?}"
    );
    assert!(scopes[0].1 == 0, "{scopes:?}");
    assert!(scopes[0].2 > scopes[1].2, "{scopes:?}");
    assert!(scopes[1].1 >= source.find("data work.tmp").unwrap() as u32);
    assert!(scopes[2].1 >= source.find("proc sql").unwrap() as u32);
}

#[test]
fn data_scope_labels_multiple_outputs_and_empty_output() {
    let multiple = scopes("data one two three; run;\n");
    assert_eq!(multiple[0].0, "data one (+2)");

    let empty = scopes("data; x=1; run;\n");
    assert_eq!(empty[0].0, "data");
}

#[test]
fn unnamed_or_missing_names_have_generic_labels() {
    let source = "%macro; %mend;\nproc; run;\n";
    let labels = scopes(source)
        .into_iter()
        .map(|scope| scope.0)
        .collect::<Vec<_>>();
    assert!(labels.contains(&"%macro".to_string()), "{labels:?}");
    assert!(
        labels.iter().any(|label| label.starts_with("proc")),
        "{labels:?}"
    );
}

#[test]
fn top_level_global_statements_do_not_create_scopes() {
    let source = "options nosource;\nlibname x 'tmp';\n";
    assert!(scopes(source).is_empty());
}
