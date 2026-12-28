use sast_source::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, ExpansionId, ExpansionKind, FileId, Fix,
    FixApplicability, LabelStyle, LineIndex, Severity, SourceDb, SourceMap, TextEdit, TextRange,
    TextSpan,
};

#[cfg(feature = "serde")]
use sast_source::SpanOrigin;

fn file(id: u32) -> FileId {
    FileId(id)
}

fn range(start: u32, end: u32) -> TextRange {
    TextRange::new(start, end)
}

#[test]
fn text_range_basics() {
    let text_range = range(2, 5);
    assert_eq!(text_range.len(), 3);
    assert!(!text_range.is_empty());
    assert!(text_range.contains(2));
    assert!(text_range.contains(4));
    assert!(!text_range.contains(5));
    assert_eq!(text_range.to_usize_range(), 2..5);
    assert_eq!(text_range.slice("abcdef"), "cde");

    assert!(TextRange::empty(3).is_empty());
    assert_eq!(text_range.cover(range(0, 3)), range(0, 5));
    assert_eq!(text_range.cover(range(4, 8)), range(2, 8));
}

#[test]
fn text_span_constructors_and_cover() {
    let file = file(0);
    let expansion = ExpansionId(7);
    let first = TextSpan::raw(file, range(0, 3));
    let second = TextSpan::raw(file, range(2, 8));
    let covered = first.cover(second);

    assert_eq!(first.expansion, None);
    assert_eq!(covered.file_id, file);
    assert_eq!(covered.range, range(0, 8));
    assert_eq!(covered.expansion, None);

    let expanded_first = TextSpan::expanded(file, range(1, 2), expansion);
    let expanded_second = TextSpan::expanded(file, range(3, 4), expansion);
    let expanded_cover = expanded_first.cover(expanded_second);
    assert_eq!(expanded_cover.expansion, Some(expansion));

    let mixed_cover = expanded_first.cover(first);
    assert_eq!(mixed_cover.expansion, None);
}

#[test]
fn line_index_empty_file() {
    let text = "";
    let index = LineIndex::new(text);
    assert_eq!(index.line_count(), 1);

    let line_col = index.line_col(text, 0);
    assert_eq!(line_col.line, 1);
    assert_eq!(line_col.col_bytes, 1);
    assert_eq!(line_col.col_chars, 1);
    assert_eq!(index.utf16_position(text, 0).line, 0);
    assert_eq!(index.utf16_position(text, 0).col_utf16, 0);
    assert_eq!(index.line_range(text, 0), Some(range(0, 0)));
    assert_eq!(index.line_range(text, 1), None);
}

#[test]
fn line_index_single_line_and_eof() {
    let text = "abc";
    let index = LineIndex::new(text);

    assert_eq!(index.line_count(), 1);
    assert_eq!(index.line_col(text, 0).col_bytes, 1);
    assert_eq!(index.line_col(text, 2).col_bytes, 3);
    assert_eq!(index.line_col(text, 3).col_bytes, 4);
    assert_eq!(index.line_col(text, 3).col_chars, 4);
    assert_eq!(index.utf16_position(text, 3).col_utf16, 3);
    assert_eq!(index.line_range(text, 0), Some(range(0, 3)));
}

#[test]
fn line_index_lf_lines_and_trailing_newline() {
    let text = "a\nbb\n";
    let index = LineIndex::new(text);

    assert_eq!(index.line_count(), 3);
    assert_eq!(index.line_range(text, 0), Some(range(0, 2)));
    assert_eq!(index.line_range(text, 1), Some(range(2, 5)));
    assert_eq!(index.line_range(text, 2), Some(range(5, 5)));

    assert_eq!(index.line_col(text, 1).line, 1);
    assert_eq!(index.line_col(text, 1).col_bytes, 2);
    assert_eq!(index.line_col(text, 2).line, 2);
    assert_eq!(index.line_col(text, 2).col_bytes, 1);
    assert_eq!(index.line_col(text, 4).line, 2);
    assert_eq!(index.line_col(text, 4).col_bytes, 3);
    assert_eq!(index.line_col(text, 5).line, 3);
    assert_eq!(index.line_col(text, 5).col_bytes, 1);
}

#[test]
fn line_index_crlf_excludes_cr_from_columns() {
    let text = "ab\r\ncd\r\n";
    let index = LineIndex::new(text);

    assert_eq!(index.line_count(), 3);
    assert_eq!(index.line_range(text, 0), Some(range(0, 4)));
    assert_eq!(index.line_range(text, 1), Some(range(4, 8)));

    for offset in [2, 3] {
        let line_col = index.line_col(text, offset);
        assert_eq!(line_col.line, 1);
        assert_eq!(line_col.col_bytes, 3);
        assert_eq!(line_col.col_chars, 3);
        assert_eq!(index.utf16_position(text, offset).col_utf16, 2);
    }

    assert_eq!(index.line_col(text, 4).line, 2);
    assert_eq!(index.line_col(text, 4).col_bytes, 1);
    assert_eq!(index.line_col(text, 8).line, 3);
    assert_eq!(index.line_col(text, 8).col_bytes, 1);
}

#[test]
fn line_index_lone_cr_is_a_line_boundary() {
    let text = "a\rbc";
    let index = LineIndex::new(text);

    assert_eq!(index.line_count(), 2);
    assert_eq!(index.line_range(text, 0), Some(range(0, 2)));
    assert_eq!(index.line_range(text, 1), Some(range(2, 4)));
    assert_eq!(index.line_col(text, 2).line, 2);
    assert_eq!(index.line_col(text, 2).col_bytes, 1);
    assert_eq!(index.line_col(text, 1).line, 1);
    assert_eq!(index.line_col(text, 1).col_bytes, 2);
}

#[test]
fn line_index_japanese_multibyte_and_boundary_rounding() {
    let text = "あいう\nx";
    let index = LineIndex::new(text);

    let after_first_char = index.line_col(text, 3);
    assert_eq!(after_first_char.line, 1);
    assert_eq!(after_first_char.col_bytes, 4);
    assert_eq!(after_first_char.col_chars, 2);

    let inside_second_char = index.line_col(text, 4);
    assert_eq!(inside_second_char, after_first_char);
    assert_eq!(index.utf16_position(text, 4).col_utf16, 1);

    let second_line = index.line_col(text, 10);
    assert_eq!(second_line.line, 2);
    assert_eq!(second_line.col_bytes, 1);
}

#[test]
fn line_index_emoji_utf16_surrogate_pair() {
    let text = "😀x";
    let index = LineIndex::new(text);

    let after_emoji = index.utf16_position(text, 4);
    assert_eq!(after_emoji.line, 0);
    assert_eq!(after_emoji.col_utf16, 2);

    let eof = index.utf16_position(text, 5);
    assert_eq!(eof.col_utf16, 3);
    let eof_line_col = index.line_col(text, 5);
    assert_eq!(eof_line_col.col_bytes, 6);
    assert_eq!(eof_line_col.col_chars, 3);

    let inside_emoji = index.utf16_position(text, 2);
    assert_eq!(inside_emoji.col_utf16, 0);
}

#[test]
fn line_index_out_of_range_offset_is_clamped_without_panic() {
    let text = "ab\nc";
    let index = LineIndex::new(text);
    let eof = index.line_col(text, u32::MAX);
    assert_eq!(eof.line, 2);
    assert_eq!(eof.col_bytes, 2);
    assert_eq!(index.utf16_position(text, u32::MAX).col_utf16, 1);
}

#[test]
fn source_file_and_source_db_accessors() {
    let mut db = SourceDb::new();
    let first = db.add_file("first.sas", "data a;\nrun;");
    let second = db.add_file(String::from("second.sas"), String::from("data b;"));

    assert_eq!(first, file(0));
    assert_eq!(second, file(1));
    assert_eq!(db.iter().count(), 2);

    let source = db.get(first).expect("first source file");
    assert_eq!(source.id(), first);
    assert_eq!(source.name(), "first.sas");
    assert_eq!(source.text(), "data a;\nrun;");
    assert!(std::sync::Arc::ptr_eq(
        &source.arc_text(),
        &source.arc_text()
    ));
    assert_eq!(source.slice(range(0, 4)), "data");
    assert_eq!(source.line_col(9).line, 2);
    assert_eq!(source.utf16_position(9).line, 1);
    assert!(db.get(file(99)).is_none());
}

#[test]
fn source_map_empty_single_and_nested_traces() {
    let file = file(0);
    let call_one = TextSpan::raw(file, range(1, 4));
    let call_two = TextSpan::raw(file, range(10, 15));
    let definition = TextSpan::raw(file, range(20, 30));

    let empty = SourceMap::empty();
    assert!(empty.is_empty());
    assert!(
        empty
            .trace_origin(TextSpan::raw(file, range(0, 1)))
            .is_empty()
    );

    let mut map = SourceMap::empty();
    let outer = map.push(call_one, Some(definition), Some("outer".to_string()), None);
    let inner = map.push(
        call_two,
        Some(definition),
        Some("inner".to_string()),
        Some(outer),
    );

    assert_eq!(map.len(), 2);
    assert_eq!(map.records().len(), 2);
    assert_eq!(map.get(outer).map(|record| record.id), Some(outer));
    assert_eq!(
        map.get(outer).map(|record| record.kind),
        Some(ExpansionKind::MacroCall)
    );
    assert!(map.get(ExpansionId(99)).is_none());

    let trace = map.trace_origin(TextSpan::expanded(file, range(2, 3), inner));
    assert_eq!(trace.len(), 2);
    assert_eq!(trace[0].id, inner);
    assert_eq!(trace[0].macro_name.as_deref(), Some("inner"));
    assert_eq!(trace[1].id, outer);
    assert_eq!(trace[1].macro_name.as_deref(), Some("outer"));
}

#[test]
fn source_map_trace_is_finite_for_invalid_and_cyclic_ids() {
    let file = file(0);
    let call = TextSpan::raw(file, range(0, 1));
    let mut map = SourceMap::empty();
    let id = map.push(call, None, None, Some(ExpansionId(0)));
    assert_eq!(id, ExpansionId(0));

    let trace = map.trace_origin(TextSpan::expanded(file, range(0, 1), id));
    assert_eq!(trace.len(), 1);

    let missing = map.trace_origin(TextSpan::expanded(file, range(0, 1), ExpansionId(42)));
    assert!(missing.is_empty());
}

#[test]
fn diagnostic_builder_preserves_labels_notes_help_origin_and_fixes() {
    let file = file(0);
    let primary = TextSpan::raw(file, range(4, 8));
    let secondary = TextSpan::raw(file, range(0, 1));
    let edit = TextEdit {
        file_id: file,
        range: range(4, 8),
        replacement: "x".to_string(),
    };
    let fix = Fix {
        message: "replace".to_string(),
        applicability: FixApplicability::Safe,
        edits: vec![edit],
    };

    let diagnostic = Diagnostic::error(
        "SAS-SYN-001",
        DiagnosticCategory::Syntax,
        "expected semicolon",
    )
    .with_primary_label(primary, "error here")
    .with_secondary_label(secondary, "opened here")
    .with_note("note")
    .with_help("add `;`")
    .with_origin(DiagnosticOrigin::Expanded)
    .with_fix(fix);

    assert!(diagnostic.is_error());
    assert_eq!(diagnostic.code, "SAS-SYN-001");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.labels.len(), 2);
    assert_eq!(diagnostic.labels[0].style, LabelStyle::Primary);
    assert_eq!(diagnostic.labels[1].style, LabelStyle::Secondary);
    assert_eq!(diagnostic.notes, vec!["note".to_string()]);
    assert_eq!(diagnostic.help.as_deref(), Some("add `;`"));
    assert_eq!(diagnostic.origin, DiagnosticOrigin::Expanded);
    assert_eq!(diagnostic.fixes.len(), 1);
    assert_eq!(diagnostic.fixes[0].edits[0].replacement, "x");

    let warning = Diagnostic::warning("SAS-LINT-001", DiagnosticCategory::Lint, "warning");
    assert!(!warning.is_error());
    assert_eq!(warning.origin, DiagnosticOrigin::Raw);
}

fn expanded_fixture() -> (SourceMap, FileId, ExpansionId, ExpansionId) {
    let file = file(0);
    let mut map = SourceMap::empty();
    let macro_call_site = TextSpan::raw(file, range(300, 310));
    let var_call_site = TextSpan::raw(file, range(200, 205));
    let macro_id = map.push_expansion(
        ExpansionKind::MacroCall,
        macro_call_site,
        None,
        Some("inner".to_string()),
        None,
    );
    let var_id = map.push_expansion(
        ExpansionKind::VarRef,
        var_call_site,
        None,
        Some("bad".to_string()),
        None,
    );
    map.push_segment(range(0, 10), TextSpan::raw(file, range(0, 10)), true);
    map.push_segment(
        range(10, 20),
        TextSpan::expanded(file, range(100, 110), macro_id),
        true,
    );
    map.push_segment(
        range(20, 23),
        TextSpan::expanded(file, range(200, 205), var_id),
        false,
    );
    map.push_segment(range(23, 30), TextSpan::raw(file, range(300, 307)), true);
    (map, file, macro_id, var_id)
}

fn sample_fix(file: FileId) -> Fix {
    Fix {
        message: "replace".to_string(),
        applicability: FixApplicability::Unsafe,
        edits: vec![TextEdit {
            file_id: file,
            range: range(0, 1),
            replacement: "x".to_string(),
        }],
    }
}

#[test]
fn source_map_segments_coalesce_only_adjacent_linear_compatible_segments() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let expansion = ExpansionId(3);

    map.push_segment(range(0, 5), TextSpan::raw(file, range(10, 15)), true);
    map.push_segment(range(5, 8), TextSpan::raw(file, range(15, 18)), true);
    assert_eq!(map.segments().len(), 1);
    assert_eq!(map.segments()[0].expanded_range, range(0, 8));
    assert_eq!(map.segments()[0].origin_span.range, range(10, 18));

    map.push_segment(range(8, 10), TextSpan::raw(file, range(18, 20)), false);
    assert_eq!(map.segments().len(), 2);

    map.push_segment(range(10, 12), TextSpan::raw(file, range(20, 22)), true);
    map.push_segment(range(12, 14), TextSpan::raw(file, range(22, 24)), true);
    assert_eq!(map.segments().len(), 3);
    assert_eq!(map.segments()[2].expanded_range, range(10, 14));

    map.push_segment(
        range(14, 16),
        TextSpan::expanded(file, range(24, 26), expansion),
        true,
    );
    assert_eq!(map.segments().len(), 4);
    map.push_segment(
        range(16, 18),
        TextSpan::expanded(file, range(26, 28), expansion),
        true,
    );
    assert_eq!(map.segments().len(), 4);
    assert_eq!(map.segments()[3].expanded_range, range(14, 18));

    map.push_segment(
        range(20, 22),
        TextSpan::expanded(file, range(28, 30), expansion),
        true,
    );
    assert_eq!(map.segments().len(), 5);

    let before = map.segments().len();
    map.push_segment(
        TextRange::empty(22),
        TextSpan::raw(file, TextRange::empty(30)),
        true,
    );
    assert_eq!(map.segments().len(), before);
}

#[test]
fn source_map_push_expansion_records_kind_and_accessors() {
    let file = file(0);
    let call_site = TextSpan::raw(file, range(5, 10));
    let def_site = TextSpan::raw(file, range(0, 4));
    let mut map = SourceMap::empty();
    let id = map.push_expansion(
        ExpansionKind::VarRef,
        call_site,
        Some(def_site),
        Some("name".to_string()),
        None,
    );

    assert_eq!(map.records()[0].id, id);
    assert_eq!(map.records()[0].kind, ExpansionKind::VarRef);
    assert_eq!(map.records()[0].call_site, call_site);
    assert_eq!(map.records()[0].def_site, Some(def_site));
    assert_eq!(map.records()[0].macro_name.as_deref(), Some("name"));
}

#[test]
fn source_map_map_range_projects_linear_and_nonlinear_segments() {
    let (map, file, macro_id, var_id) = expanded_fixture();

    let raw = map.map_range(range(2, 5)).expect("raw range");
    assert_eq!(raw.span, TextSpan::raw(file, range(2, 5)));
    assert!(!raw.touched_expansion);

    let body = map.map_range(range(12, 18)).expect("macro body range");
    assert_eq!(
        body.span,
        TextSpan::expanded(file, range(102, 108), macro_id)
    );
    assert!(body.touched_expansion);

    let var = map.map_range(range(21, 22)).expect("var replacement");
    assert_eq!(var.span, TextSpan::expanded(file, range(200, 205), var_id));
    assert!(var.touched_expansion);

    assert!(map.map_range(range(30, 31)).is_none());
}

#[test]
fn source_map_map_range_handles_cross_segment_and_empty_ranges() {
    let (map, file, macro_id, var_id) = expanded_fixture();

    let cross = map.map_range(range(8, 12)).expect("cross segment range");
    assert_eq!(cross.span.file_id, file);
    assert_eq!(cross.span.range, range(8, 102));
    assert_eq!(cross.span.expansion, Some(macro_id));
    assert!(cross.touched_expansion);

    let inside_macro = map.map_range(TextRange::empty(15)).expect("empty in macro");
    assert_eq!(inside_macro.span.range, TextRange::empty(105));
    assert_eq!(inside_macro.span.expansion, Some(macro_id));

    let boundary = map
        .map_range(TextRange::empty(10))
        .expect("empty at boundary");
    assert_eq!(boundary.span, TextSpan::raw(file, TextRange::empty(10)));
    assert!(!boundary.touched_expansion);

    let var_boundary = map
        .map_range(TextRange::empty(23))
        .expect("empty at non-linear boundary");
    assert_eq!(
        var_boundary.span,
        TextSpan::expanded(file, range(200, 205), var_id)
    );

    let eof = map.map_range(TextRange::empty(30)).expect("empty at eof");
    assert_eq!(eof.span, TextSpan::raw(file, TextRange::empty(307)));
    let past_eof = map.map_range(TextRange::empty(35)).expect("empty past eof");
    assert_eq!(past_eof.span, eof.span);
}

#[test]
fn remap_diagnostic_preserves_raw_diagnostic_spans_origin_and_fixes() {
    let file = file(0);
    let mut map = SourceMap::empty();
    map.push_segment(range(0, 10), TextSpan::raw(file, range(0, 10)), true);
    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(file, range(2, 5)), "error here")
        .with_fix(sample_fix(file));

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(remapped, diagnostic);
    assert_eq!(remapped.origin, DiagnosticOrigin::Raw);
    assert_eq!(remapped.fixes.len(), 1);
}

#[test]
fn remap_diagnostic_macro_body_error_uses_body_primary_and_call_secondary() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let call_site = TextSpan::raw(file, range(300, 310));
    let macro_id = map.push_expansion(
        ExpansionKind::MacroCall,
        call_site,
        Some(TextSpan::raw(file, range(50, 60))),
        Some("inner".to_string()),
        None,
    );
    map.push_segment(
        range(0, 10),
        TextSpan::expanded(file, range(100, 110), macro_id),
        true,
    );
    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(file, range(2, 5)), "error here")
        .with_secondary_label(TextSpan::raw(file, range(3, 4)), "inner detail")
        .with_fix(sample_fix(file));

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(remapped.origin, DiagnosticOrigin::Expanded);
    assert!(remapped.fixes.is_empty());
    assert_eq!(remapped.labels.len(), 3);
    assert_eq!(remapped.labels[0].style, LabelStyle::Primary);
    assert_eq!(
        remapped.labels[0].span,
        TextSpan::expanded(file, range(102, 105), macro_id)
    );
    assert_eq!(
        remapped.labels[1].span,
        TextSpan::expanded(file, range(103, 104), macro_id)
    );
    assert_eq!(remapped.labels[2].style, LabelStyle::Secondary);
    assert_eq!(remapped.labels[2].span, call_site);
    assert_eq!(
        remapped.labels[2].message,
        "in this expansion of macro `%inner`"
    );
}

#[test]
fn remap_diagnostic_include_error_chains_including_file_secondary_label() {
    let root = file(0);
    let included = file(1);
    let mut map = SourceMap::empty();
    let include_site = TextSpan::raw(root, range(20, 40));
    let include_id = map.push_expansion(
        ExpansionKind::Include,
        include_site,
        None,
        Some("sub.sas".to_string()),
        None,
    );
    map.push_segment(
        range(0, 10),
        TextSpan::expanded(included, range(5, 15), include_id),
        true,
    );
    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(included, range(1, 4)), "error here");

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(remapped.origin, DiagnosticOrigin::Expanded);
    assert_eq!(
        remapped.labels[0].span,
        TextSpan::expanded(included, range(6, 9), include_id)
    );
    assert_eq!(remapped.labels.len(), 2);
    assert_eq!(remapped.labels[1].style, LabelStyle::Secondary);
    assert_eq!(remapped.labels[1].span, include_site);
    assert_eq!(remapped.labels[1].message, "included `sub.sas` from here");
}

#[test]
fn remap_diagnostic_nested_macro_body_error_chains_inner_then_outer_call_sites() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let outer_call = TextSpan::raw(file, range(300, 310));
    let inner_call = TextSpan::raw(file, range(150, 160));
    let outer_id = map.push_expansion(
        ExpansionKind::MacroCall,
        outer_call,
        None,
        Some("outer".to_string()),
        None,
    );
    let inner_id = map.push_expansion(
        ExpansionKind::MacroCall,
        inner_call,
        None,
        Some("inner".to_string()),
        Some(outer_id),
    );
    map.push_segment(
        range(0, 10),
        TextSpan::expanded(file, range(100, 110), inner_id),
        true,
    );
    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(file, range(2, 5)), "error here")
        .with_fix(sample_fix(file));

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(
        remapped.labels[0].span,
        TextSpan::expanded(file, range(102, 105), inner_id)
    );
    assert_eq!(remapped.labels.len(), 3);
    assert_eq!(remapped.labels[1].span, inner_call);
    assert_eq!(
        remapped.labels[1].message,
        "in this expansion of macro `%inner`"
    );
    assert_eq!(remapped.labels[2].span, outer_call);
    assert_eq!(
        remapped.labels[2].message,
        "in this expansion of macro `%outer`"
    );
    assert_eq!(remapped.origin, DiagnosticOrigin::Expanded);
    assert!(remapped.fixes.is_empty());
}

#[test]
fn remap_diagnostic_var_ref_error_uses_call_primary_and_definition_secondary() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let call_site = TextSpan::raw(file, range(200, 205));
    let def_site = TextSpan::raw(file, range(50, 58));
    let var_id = map.push_expansion(
        ExpansionKind::VarRef,
        call_site,
        Some(def_site),
        Some("bad".to_string()),
        None,
    );
    map.push_segment(
        range(0, 3),
        TextSpan::expanded(file, range(200, 205), var_id),
        false,
    );
    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(file, range(1, 2)), "error here")
        .with_fix(sample_fix(file));

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(
        remapped.labels[0].span,
        TextSpan::expanded(file, range(200, 205), var_id)
    );
    assert_eq!(remapped.labels.len(), 2);
    assert_eq!(remapped.labels[1].span, def_site);
    assert_eq!(
        remapped.labels[1].message,
        "macro variable `bad` defined here"
    );
    assert!(remapped.notes.is_empty());
    assert_eq!(remapped.origin, DiagnosticOrigin::Expanded);
    assert!(remapped.fixes.is_empty());
}

#[test]
fn remap_diagnostic_nonempty_boundary_after_var_ref_uses_expansion_origin() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let call_site = TextSpan::raw(file, range(200, 205));
    let var_id = map.push_expansion(
        ExpansionKind::VarRef,
        call_site,
        None,
        Some("bad".to_string()),
        None,
    );
    map.push_segment(range(0, 1), TextSpan::raw(file, range(0, 1)), true);
    map.push_segment(
        range(1, 4),
        TextSpan::expanded(file, range(200, 205), var_id),
        false,
    );
    map.push_segment(range(4, 5), TextSpan::raw(file, range(20, 21)), true);
    let diagnostic = Diagnostic::error("SAS-SYN-002", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(file, range(4, 5)), "expected expression");

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(
        remapped.labels[0].span,
        TextSpan::expanded(file, range(200, 205), var_id)
    );
    assert_eq!(remapped.origin, DiagnosticOrigin::Expanded);
}

#[test]
fn remap_diagnostic_external_var_ref_adds_initial_macro_table_note() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let call_site = TextSpan::raw(file, range(200, 205));
    let var_id = map.push_expansion(
        ExpansionKind::VarRef,
        call_site,
        None,
        Some("ext".to_string()),
        None,
    );
    map.push_segment(
        range(0, 3),
        TextSpan::expanded(file, range(200, 205), var_id),
        false,
    );
    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(file, range(1, 2)), "error here")
        .with_fix(sample_fix(file));

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(
        remapped.labels[0].span,
        TextSpan::expanded(file, range(200, 205), var_id)
    );
    assert_eq!(remapped.labels.len(), 1);
    assert_eq!(
        remapped.notes,
        vec!["macro variable `ext` came from initial MacroTable".to_string()]
    );
    assert_eq!(remapped.origin, DiagnosticOrigin::Expanded);
    assert!(remapped.fixes.is_empty());
}

#[test]
fn remap_diagnostic_nested_var_ref_chains_parent_macro_call() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let macro_call = TextSpan::raw(file, range(300, 310));
    let var_call = TextSpan::raw(file, range(200, 205));
    let def_site = TextSpan::raw(file, range(50, 58));
    let macro_id = map.push_expansion(
        ExpansionKind::MacroCall,
        macro_call,
        None,
        Some("outer".to_string()),
        None,
    );
    let var_id = map.push_expansion(
        ExpansionKind::VarRef,
        var_call,
        Some(def_site),
        Some("bad".to_string()),
        Some(macro_id),
    );
    map.push_segment(
        range(0, 3),
        TextSpan::expanded(file, range(200, 205), var_id),
        false,
    );
    let diagnostic = Diagnostic::error("SAS-SYN-001", DiagnosticCategory::Syntax, "error")
        .with_primary_label(TextSpan::raw(file, range(1, 2)), "error here");

    let remapped = map.remap_diagnostic(&diagnostic);
    assert_eq!(remapped.labels.len(), 3);
    assert_eq!(remapped.labels[1].span, def_site);
    assert_eq!(remapped.labels[2].span, macro_call);
    assert_eq!(
        remapped.labels[2].message,
        "in this expansion of macro `%outer`"
    );
}

fn expansion_record(
    map: &mut SourceMap,
    kind: ExpansionKind,
    file: FileId,
    call_range: TextRange,
    name: &str,
    parent: Option<ExpansionId>,
) -> ExpansionId {
    map.push_expansion(
        kind,
        TextSpan::raw(file, call_range),
        None,
        Some(name.to_string()),
        parent,
    )
}

#[test]
fn resolve_origin_single_macro_call() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let call_site = TextSpan::raw(file, range(100, 112));
    let macro_id = map.push(call_site, None, Some("build_step".to_string()), None);
    map.push_segment(
        range(0, 5),
        TextSpan::expanded(file, range(20, 25), macro_id),
        true,
    );

    let origin = map.resolve_origin(range(0, 5)).expect("origin");
    assert_eq!(origin.macro_stack, vec!["build_step".to_string()]);
    assert_eq!(
        origin.format_compact_macro(),
        Some("%build_step".to_string())
    );
    assert_eq!(origin.root_call_site, Some(call_site));
    assert!(origin.touched_vars.is_empty());
    assert_eq!(origin.touched_macros, vec!["build_step".to_string()]);
}

#[test]
fn resolve_origin_nested_macro_call_and_var_ref() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let outer_call_site = TextSpan::raw(file, range(100, 112));
    let outer = map.push(outer_call_site, None, Some("build_step".to_string()), None);
    let inner = expansion_record(
        &mut map,
        ExpansionKind::MacroCall,
        file,
        range(120, 130),
        "add_flag",
        Some(outer),
    );
    let var = expansion_record(
        &mut map,
        ExpansionKind::VarRef,
        file,
        range(140, 150),
        "threshold",
        Some(inner),
    );
    map.push_segment(
        range(0, 2),
        TextSpan::expanded(file, range(20, 22), inner),
        true,
    );
    map.push_segment(
        range(2, 4),
        TextSpan::expanded(file, range(30, 32), var),
        false,
    );

    let origin = map.resolve_origin(range(0, 4)).expect("origin");
    assert_eq!(
        origin.macro_stack,
        vec!["build_step".to_string(), "add_flag".to_string()]
    );
    assert_eq!(
        origin.format_compact_macro(),
        Some("%add_flag < %build_step".to_string())
    );
    assert_eq!(origin.root_call_site, Some(outer_call_site));
    assert_eq!(origin.touched_vars, vec!["threshold".to_string()]);
}

#[test]
fn resolve_origin_open_code_var_ref_has_no_macro_stack() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let var = expansion_record(
        &mut map,
        ExpansionKind::VarRef,
        file,
        range(100, 110),
        "threshold",
        None,
    );
    map.push_segment(range(0, 3), TextSpan::raw(file, range(0, 3)), true);
    map.push_segment(
        range(3, 6),
        TextSpan::expanded(file, range(20, 23), var),
        false,
    );

    let origin = map.resolve_origin(range(0, 6)).expect("origin");
    assert!(origin.macro_stack.is_empty());
    assert_eq!(origin.format_compact_macro(), None);
    assert_eq!(origin.touched_vars, vec!["threshold".to_string()]);
    assert_eq!(origin.root_call_site, None);
}

#[test]
fn resolve_origin_open_code_partial_macro_call_has_no_common_macro() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let macro_id = expansion_record(
        &mut map,
        ExpansionKind::MacroCall,
        file,
        range(100, 110),
        "get_val",
        None,
    );
    map.push_segment(range(0, 3), TextSpan::raw(file, range(0, 3)), true);
    map.push_segment(
        range(3, 6),
        TextSpan::expanded(file, range(20, 23), macro_id),
        true,
    );

    let origin = map.resolve_origin(range(0, 6)).expect("origin");
    assert!(origin.macro_stack.is_empty());
    assert_eq!(origin.format_compact_macro(), None);
    assert_eq!(origin.touched_macros, vec!["get_val".to_string()]);
}

#[test]
fn resolve_origin_include_without_macro_uses_include_call_site() {
    let file = file(0);
    let mut map = SourceMap::empty();
    let include_call_site = TextSpan::raw(file, range(100, 120));
    let include = map.push_expansion(
        ExpansionKind::Include,
        include_call_site,
        None,
        Some("common.sas".to_string()),
        None,
    );
    map.push_segment(
        range(0, 4),
        TextSpan::expanded(file, range(20, 24), include),
        true,
    );

    let origin = map.resolve_origin(range(0, 4)).expect("origin");
    assert!(origin.macro_stack.is_empty());
    assert_eq!(origin.format_compact_macro(), None);
    assert_eq!(origin.root_call_site, Some(include_call_site));
}

#[test]
fn resolve_origin_empty_source_map_returns_none() {
    let map = SourceMap::empty();
    assert_eq!(map.resolve_origin(range(0, 1)), None);
}

#[cfg(feature = "serde")]
fn assert_serialize<T: serde::Serialize>() {}

#[cfg(feature = "serde")]
#[test]
fn span_origin_and_source_map_implement_serialize() {
    assert_serialize::<SpanOrigin>();
    assert_serialize::<SourceMap>();
}

#[test]
fn severity_ranking_and_constructors() {
    use sast_source::{Diagnostic, DiagnosticCategory, Severity};
    assert!(Severity::Error.meets(Severity::Warning));
    assert!(Severity::Warning.meets(Severity::Note));
    assert!(!Severity::Info.meets(Severity::Note));
    assert_eq!(Severity::Info.rank(), 1);
    assert_eq!(Severity::Error.rank(), 4);
    assert_eq!(
        Diagnostic::note("X", DiagnosticCategory::Lint, "m").severity,
        Severity::Note
    );
    assert_eq!(
        Diagnostic::info("X", DiagnosticCategory::Lint, "m").severity,
        Severity::Info
    );
    assert_eq!(
        Diagnostic::with_severity("X", DiagnosticCategory::Lint, Severity::Error, "m").severity,
        Severity::Error
    );
}

#[test]
fn offset_from_utf16_ascii_and_round_trip() {
    let text = "abc\ndef\n";
    let index = LineIndex::new(text);
    for (line, col, expected) in [
        (0, 0, 0),
        (0, 1, 1),
        (0, 3, 3),
        (1, 0, 4),
        (1, 2, 6),
        (1, 99, 7),
    ] {
        assert_eq!(
            index.offset_from_utf16(
                text,
                sast_source::Utf16Pos {
                    line,
                    col_utf16: col
                }
            ),
            expected
        );
    }
    for offset in 0..=text.len() as u32 {
        let pos = index.utf16_position(text, offset);
        assert_eq!(index.offset_from_utf16(text, pos), offset);
    }
}

#[test]
fn offset_from_utf16_japanese_and_emoji_boundaries() {
    let text = "あ😀z";
    let index = LineIndex::new(text);
    let pos = |line, col_utf16| sast_source::Utf16Pos { line, col_utf16 };
    assert_eq!(index.offset_from_utf16(text, pos(0, 0)), 0);
    assert_eq!(index.offset_from_utf16(text, pos(0, 1)), 3);
    assert_eq!(index.offset_from_utf16(text, pos(0, 2)), 3);
    assert_eq!(index.offset_from_utf16(text, pos(0, 3)), 7);
    assert_eq!(index.offset_from_utf16(text, pos(0, 4)), 8);
    assert_eq!(index.offset_from_utf16(text, pos(0, 99)), 8);
    for offset in [0, 3, 7, 8] {
        let utf16 = index.utf16_position(text, offset);
        assert_eq!(index.offset_from_utf16(text, utf16), offset);
    }
}

#[test]
fn offset_from_utf16_line_endings_empty_and_out_of_range() {
    for text in ["a\nb\r\nc\rd", "", "\n", "a\r\rb"] {
        let index = LineIndex::new(text);
        for offset in 0..=text.len() as u32 {
            let byte_index = offset as usize;
            let in_line_terminator = text.as_bytes().get(byte_index).copied() == Some(b'\n')
                || (text.as_bytes().get(byte_index).copied() == Some(b'\r')
                    && text.as_bytes().get(byte_index + 1).copied() != Some(b'\n'));
            if text.is_char_boundary(byte_index) && !in_line_terminator {
                let pos = index.utf16_position(text, offset);
                assert_eq!(
                    index.offset_from_utf16(text, pos),
                    offset,
                    "{text:?}:{offset}"
                );
            }
        }
        assert_eq!(
            index.offset_from_utf16(
                text,
                sast_source::Utf16Pos {
                    line: 99,
                    col_utf16: 0
                }
            ),
            text.len() as u32
        );
    }
    let empty = "";
    let index = LineIndex::new(empty);
    assert_eq!(
        index.offset_from_utf16(
            empty,
            sast_source::Utf16Pos {
                line: 0,
                col_utf16: 99
            }
        ),
        0
    );
}

#[test]
fn source_file_offset_from_utf16_round_trip() {
    let source = sast_source::SourceFile::new(file(0), "utf16.sas", "data x;\n/* あ😀 */\nrun;\n");
    for offset in 0..=source.text().len() as u32 {
        if source.text().is_char_boundary(offset as usize) {
            let pos = source.utf16_position(offset);
            assert_eq!(source.offset_from_utf16(pos), offset);
        }
    }
}
