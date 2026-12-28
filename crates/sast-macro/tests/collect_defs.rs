use sast_macro::{MacroTable, collect_macro_definitions};
use sast_source::FileId;

#[test]
fn collect_macro_definitions_extracts_top_level_defs_with_exact_spans() {
    let source = concat!(
        "/* %macro hidden; %mend hidden; */\n",
        "%let x=1;\n",
        "%caller;\n",
        "data x; y='%macro quoted;'; z=\"%macro double_quoted;\"; run;\n",
        "* %macro statement_comment; %mend statement_comment;;\n",
        "%* %macro macro_comment; %mend macro_comment;;\n",
        "%macro alpha(x=1);\ndata a; y=&x; run;\n%mend alpha;\n",
        "%nrstr(%macro quoted_hidden; %mend quoted_hidden;)\n",
        "%macro beta / des='x';\n%alpha(1);\n%mend beta;\n"
    );
    let defs = collect_macro_definitions(FileId(42), source);
    assert_eq!(defs.len(), 2, "{defs:#?}");

    let alpha = &defs[0];
    assert_eq!(alpha.name, "alpha");
    assert_eq!(alpha.normalized_name, "alpha");
    assert_eq!(alpha.name_span.file_id, FileId(42));
    let alpha_name_start = source.find("alpha").unwrap() as u32;
    assert_eq!(alpha.name_span.range.start, alpha_name_start);
    assert_eq!(alpha.name_span.range.end, alpha_name_start + 5);
    assert_eq!(alpha.body_span.file_id, FileId(42));
    assert_eq!(
        &source[alpha.body_span.range.start as usize..alpha.body_span.range.end as usize],
        alpha.body
    );
    assert_eq!(alpha.body, "\ndata a; y=&x; run;\n");
    assert_eq!(alpha.params.len(), 1);
    assert_eq!(alpha.params[0].name, "x");

    let beta = &defs[1];
    assert_eq!(beta.name, "beta");
    assert_eq!(beta.name_span.file_id, FileId(42));
    assert_eq!(
        &source[beta.body_span.range.start as usize..beta.body_span.range.end as usize],
        beta.body
    );
    assert_eq!(beta.body, "\n%alpha(1);\n");
}

#[test]
fn collect_macro_definitions_treats_nested_macro_as_outer_body_only() {
    let source =
        "%macro outer;\n%macro inner;\n%mend inner;\n%mend outer;\n%macro after;\n%mend after;\n";
    let defs = collect_macro_definitions(FileId(7), source);
    assert_eq!(
        defs.iter().map(|def| def.name.as_str()).collect::<Vec<_>>(),
        vec!["outer", "after"]
    );
}

#[test]
fn macro_table_remove_macro_removes_normalized_name() {
    let source = "%macro MiXeD;\n%mend MiXeD;\n";
    let defs = collect_macro_definitions(FileId(0), source);
    assert_eq!(defs.len(), 1);
    let mut table = MacroTable::new();
    table.define_macro(defs[0].clone());
    assert!(table.get_macro("mixed").is_some());
    let removed = table.remove_macro("MIXED");
    assert_eq!(removed.map(|def| def.name), Some("MiXeD".to_string()));
    assert!(table.get_macro("mixed").is_none());
}
