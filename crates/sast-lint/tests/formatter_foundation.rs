use sast_lint::formatter::{
    CaseStyle, StyleConfig, collect_fmt_off_ranges, collect_role_confirmed_keywords,
    detect_aligned_blocks,
};
use sast_syntax::parse_program;

#[test]
fn style_defaults_match_design() {
    let style = StyleConfig::default();
    assert_eq!(style.indent_width, 2);
    assert_eq!(style.line_length, 88);
    assert_eq!(style.keyword_case, CaseStyle::Lower);
    assert!(style.preserve_aligned_blocks);
}
#[test]
fn fmt_off_ranges_use_comments_not_strings_or_datalines() {
    let src = "/* sast-fmt-off */\ndata x; x='/* sast-fmt-on */'; run;\n/* sast-fmt-on */\n";
    let cst = parse_program(sast_source::FileId(0), src).cst;
    let ranges = collect_fmt_off_ranges(src, &cst);
    assert_eq!(ranges.len(), 1);
    assert!(ranges[0].start < 20);
    assert!(ranges[0].end as usize > src.find("run;").unwrap());
}
#[test]
fn aligned_assignment_blocks_are_detected_conservatively() {
    let src = "data x;\n  a   = 1;\n  b   = 2;\nrun;\n";
    let cst = parse_program(sast_source::FileId(0), src).cst;
    let blocks = detect_aligned_blocks(src, &cst);
    assert!(
        blocks.iter().any(|b| b.start_line <= 2 && b.end_line >= 3),
        "{blocks:?}"
    );
}
#[test]
fn role_confirmed_keywords_include_structure_not_names() {
    let src = "data workout; set input; run;";
    let cst = parse_program(sast_source::FileId(0), src).cst;
    let keys = collect_role_confirmed_keywords(src, &cst);
    let texts: Vec<_> = keys.iter().map(|k| k.text.to_ascii_lowercase()).collect();
    assert!(texts.contains(&"data".into()));
    assert!(texts.contains(&"run".into()));
    assert!(!texts.contains(&"workout".into()));
}

#[test]
fn ordinary_indented_assignments_are_not_aligned_blocks() {
    let src = "data x;\n  a = 1;\n  b = 2;\nrun;\n";
    let cst = parse_program(sast_source::FileId(0), src).cst;
    assert!(detect_aligned_blocks(src, &cst).is_empty());
}
#[test]
fn aligned_branch_chain_is_detected() {
    let src = "     if a = 0  then b = 1 ;\nelse if a = 10 then b = 2 ;\n";
    let cst = parse_program(sast_source::FileId(0), src).cst;
    assert!(!detect_aligned_blocks(src, &cst).is_empty());
}

#[test]
fn sql_keywords_are_role_confirmed_but_names_are_not() {
    let src = "proc sql; SELECT USUBJID FROM WORK.ADSL WHERE SAFFL = 'Y'; quit;";
    let cst = parse_program(sast_source::FileId(0), src).cst;
    let keys = collect_role_confirmed_keywords(src, &cst);
    let texts: Vec<_> = keys.iter().map(|k| k.text.to_ascii_uppercase()).collect();
    for expected in ["SELECT", "FROM", "WHERE"] {
        assert!(texts.contains(&expected.to_string()), "{texts:?}");
    }
    for forbidden in ["USUBJID", "WORK", "ADSL", "SAFFL"] {
        assert!(!texts.contains(&forbidden.to_string()), "{texts:?}");
    }
}
#[test]
fn generic_proc_body_identifiers_are_not_keywords() {
    let src = "proc sgplot data=work.adsl; series x=visit y=aval; run;";
    let cst = parse_program(sast_source::FileId(0), src).cst;
    let texts: Vec<_> = collect_role_confirmed_keywords(src, &cst)
        .iter()
        .map(|k| k.text.to_ascii_lowercase())
        .collect();
    assert!(texts.contains(&"proc".into()));
    assert!(texts.contains(&"run".into()));
    assert!(!texts.contains(&"series".into()));
    assert!(!texts.contains(&"visit".into()));
}
