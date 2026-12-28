use sast_source::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, FileId, Fix, FixApplicability, Label,
    RenderOptions, ScopeIndex, ScopeSpan, Severity, SourceDb, TextEdit, TextRange, TextSpan,
    render_full,
};

fn span(file_id: FileId, start: usize, end: usize) -> TextSpan {
    TextSpan::raw(file_id, TextRange::new(start as u32, end as u32))
}

fn diagnostic(severity: Severity, code: &'static str, message: &str) -> Diagnostic {
    Diagnostic::with_severity(code, DiagnosticCategory::Lint, severity, message)
}

fn one_file(text: &str) -> (SourceDb, FileId) {
    let mut db = SourceDb::new();
    let id = db.add_file("/tmp/example.sas", text);
    (db, id)
}

fn render(db: &SourceDb, file_id: FileId, diagnostics: &[Diagnostic]) -> String {
    render_full(
        db,
        file_id,
        diagnostics,
        None,
        &RenderOptions {
            base_dir: None,
            ..RenderOptions::default()
        },
    )
}

#[test]
fn no_diagnostics_render_empty_output() {
    let (db, id) = one_file("data x; run;\n");
    assert_eq!(render(&db, id, &[]), "");
}

#[test]
fn context_lines_zero_one_and_two_are_respected() {
    let text = "l1\nl2\nl3\nl4 bad\nl5\nl6\nl7\n";
    let (db, id) = one_file(text);
    let start = text.find("bad").unwrap();
    let mut d = diagnostic(Severity::Error, "T001", "bad token");
    d.labels
        .push(Label::primary(span(id, start, start + 3), "here"));

    for (context, shown, hidden) in [
        (0, vec!["4 | l4 bad"], vec!["3 | l3", "5 | l5"]),
        (1, vec!["3 | l3", "4 | l4 bad", "5 | l5"], vec!["2 | l2"]),
        (
            2,
            vec!["2 | l2", "3 | l3", "4 | l4 bad", "5 | l5", "6 | l6"],
            vec!["1 | l1"],
        ),
    ] {
        let out = render_full(
            &db,
            id,
            &[d.clone()],
            None,
            &RenderOptions {
                context_lines: context,
                base_dir: None,
                ..RenderOptions::default()
            },
        );
        for expected in shown {
            assert!(
                out.contains(expected),
                "context {context}: missing {expected}\n{out}"
            );
        }
        for unexpected in hidden {
            assert!(
                !out.contains(unexpected),
                "context {context}: unexpectedly showed {unexpected}\n{out}"
            );
        }
    }
}

#[test]
fn context_is_clamped_at_file_boundaries_and_empty_file_has_eof_marker() {
    let (db, id) = one_file("bad\n");
    let mut d = diagnostic(Severity::Error, "T001", "bad");
    d.labels.push(Label::primary(span(id, 0, 3), ""));
    let out = render(&db, id, &[d]);
    assert!(out.contains("1 | bad"), "{out}");
    assert!(out.contains("^"), "{out}");

    let (empty_db, empty_id) = one_file("");
    let mut eof = diagnostic(Severity::Error, "T002", "empty");
    eof.labels.push(Label::primary(span(empty_id, 0, 0), "eof"));
    let out = render(&empty_db, empty_id, &[eof]);
    assert!(out.contains("--> /tmp/example.sas:1:1"), "{out}");
    assert!(out.contains("^ eof"), "{out}");
}

#[test]
fn crlf_lines_are_rendered_without_carriage_returns() {
    let (db, id) = one_file("one\r\ntwo bad\r\nthree\r\n");
    let start = 8;
    let mut d = diagnostic(Severity::Error, "T001", "bad");
    d.labels
        .push(Label::primary(span(id, start, start + 3), ""));
    let out = render(&db, id, &[d]);
    assert!(out.contains("2 | two bad\n"), "{out:?}");
    assert!(!out.contains('\r'), "{out:?}");
}

#[test]
fn all_four_severities_render_and_color_only_when_enabled() {
    let (db, id) = one_file("x\n");
    let mut diagnostics = Vec::new();
    for (severity, code, word) in [
        (Severity::Error, "E001", "error"),
        (Severity::Warning, "W001", "warning"),
        (Severity::Note, "N001", "note"),
        (Severity::Info, "I001", "info"),
    ] {
        let mut d = diagnostic(severity, code, word);
        d.labels.push(Label::primary(span(id, 0, 1), ""));
        diagnostics.push(d);
    }
    let plain = render(&db, id, &diagnostics);
    for word in ["error[E001]", "warning[W001]", "note[N001]", "info[I001]"] {
        assert!(plain.contains(word), "{plain}");
    }
    assert!(!plain.contains("\x1b["));
    assert!(!plain.contains("4 errors"));

    let colored = render_full(
        &db,
        id,
        &diagnostics,
        None,
        &RenderOptions {
            use_color: true,
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    for escape in [
        "\x1b[1;31merror",
        "\x1b[1;33mwarning",
        "\x1b[1;36mnote",
        "\x1b[1;34minfo",
    ] {
        assert!(colored.contains(escape), "{colored:?}");
    }
}

#[test]
fn scope_breadcrumb_outer_to_inner_and_eof_fallback() {
    let mut index = ScopeIndex::new();
    let id = FileId(0);
    index.insert(
        id,
        vec![
            ScopeSpan {
                range: TextRange::new(0, 100),
                label: "%macro calc".into(),
            },
            ScopeSpan {
                range: TextRange::new(10, 80),
                label: "data work.tmp".into(),
            },
            ScopeSpan {
                range: TextRange::new(20, 40),
                label: "proc sql".into(),
            },
        ],
    );
    assert_eq!(
        index.breadcrumb(id, 25),
        Some("%macro calc > data work.tmp > proc sql".to_string())
    );
    assert_eq!(
        index.breadcrumb(id, 50),
        Some("%macro calc > data work.tmp".to_string())
    );
    assert_eq!(index.breadcrumb(id, 100), Some("%macro calc".to_string()));
    assert_eq!(index.breadcrumb(id, 101), None);

    let (db, file) = one_file("data x;\nbad\nrun;\n");
    let start = 8;
    let mut d = diagnostic(Severity::Error, "T001", "bad");
    d.labels
        .push(Label::primary(span(file, start, start + 3), ""));
    let mut scopes = ScopeIndex::new();
    scopes.insert(
        file,
        vec![ScopeSpan {
            range: TextRange::new(0, db.get(file).unwrap().text().len() as u32),
            label: "data x".into(),
        }],
    );
    let out = render_full(
        &db,
        file,
        &[d],
        Some(&scopes),
        &RenderOptions {
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    assert!(out.contains("(in data x)"), "{out}");
}

fn char_col(line: &str, needle: char) -> usize {
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == needle {
            return col;
        }
        col += if (0x1100..=0x115f).contains(&(ch as u32))
            || (0x2e80..=0xa4cf).contains(&(ch as u32))
            || (0xac00..=0xd7af).contains(&(ch as u32))
            || (0xff00..=0xff60).contains(&(ch as u32))
        {
            2
        } else {
            1
        };
    }
    panic!("missing {needle}");
}

#[test]
fn fullwidth_cjk_text_and_tabs_align_underlines_by_display_width() {
    let text = "data x;\nx = \"日本\"; y = &bad;\n\t&bad2;\nrun;\n";
    let (db, id) = one_file(text);
    let first = text.find("&bad;").unwrap();
    let second = text.find("&bad2;").unwrap();
    let mut d = diagnostic(Severity::Error, "T001", "macro refs");
    d.labels
        .push(Label::primary(span(id, first, first + 4), ""));
    d.labels
        .push(Label::secondary(span(id, second, second + 5), "second"));
    let out = render(&db, id, &[d]);
    let lines = out.lines().collect::<Vec<_>>();
    let source = lines
        .iter()
        .find(|line| line.contains("y = &bad;"))
        .unwrap();
    let marker = lines.iter().find(|line| line.contains('^')).unwrap();
    assert_eq!(char_col(source, '&'), char_col(marker, '^'), "{out}");

    let tab_source = lines.iter().find(|line| line.contains("&bad2;")).unwrap();
    let tab_marker = lines.iter().find(|line| line.contains("-----")).unwrap();
    assert_eq!(
        char_col(tab_source, '&'),
        char_col(tab_marker, '-'),
        "{out}"
    );
    assert!(tab_source.contains("    &bad2;"), "{out}");
}

#[test]
fn overlapping_same_line_labels_are_stacked_on_separate_rows() {
    let text = "abcdef\n";
    let (db, id) = one_file(text);
    let mut d = diagnostic(Severity::Error, "T001", "overlap");
    d.labels.push(Label::primary(span(id, 0, 3), "first"));
    d.labels.push(Label::secondary(span(id, 2, 5), "second"));
    let out = render(&db, id, &[d]);
    let rows = out
        .lines()
        .filter(|line| line.contains("^^^") || line.contains("---"))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2, "{out}");
    assert!(rows.iter().any(|line| line.contains("^^^ first")), "{out}");
    assert!(rows.iter().any(|line| line.contains("--- second")), "{out}");
}

#[test]
fn multiline_span_over_limit_is_collapsed_with_ellipsis() {
    let text = (1..=10).map(|n| format!("line{n}\n")).collect::<String>();
    let (db, id) = one_file(&text);
    let start = text.find("line2").unwrap();
    let end = text.find("line9").unwrap() + 5;
    let mut d = diagnostic(Severity::Error, "T001", "long span");
    d.labels.push(Label::primary(span(id, start, end), ""));
    let out = render_full(
        &db,
        id,
        &[d],
        None,
        &RenderOptions {
            context_lines: 0,
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    assert!(out.contains("2 | line2"), "{out}");
    assert!(out.contains("3 | line3"), "{out}");
    assert!(out.contains("9 | line9"), "{out}");
    assert!(out.contains("..."), "{out}");
    assert!(!out.contains("4 | line4"), "{out}");
    assert!(!out.contains("8 | line8"), "{out}");
}

#[test]
fn long_lines_are_trimmed_around_the_highlight() {
    let mut text = "a".repeat(180);
    text.push('X');
    text.push_str(&"z".repeat(80));
    text.push('\n');
    let (db, id) = one_file(&text);
    let x = text.find('X').unwrap();
    let mut d = diagnostic(Severity::Error, "T001", "long line");
    d.labels.push(Label::primary(span(id, x, x + 1), "target"));
    let out = render_full(
        &db,
        id,
        &[d],
        None,
        &RenderOptions {
            max_line_width: 80,
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    let source = out.lines().find(|line| line.contains('X')).unwrap();
    assert!(source.contains("..."), "{out}");
    assert!(source.len() <= 100, "{source} ({}) in {out}", source.len());
    assert!(out.contains("^ target"), "{out}");
    let marker = out.lines().find(|line| line.contains("^ target")).unwrap();
    assert_eq!(source.find('X'), marker.find('^'), "{out}");
}

#[test]
fn multifile_labels_render_secondary_file_header_and_snippet() {
    let mut db = SourceDb::new();
    let main = db.add_file("/tmp/main.sas", "%include 'bad.sas';\n");
    let bad = db.add_file("/tmp/bad.sas", "data broken; x = ; run;\n");
    let mut d = diagnostic(Severity::Error, "T001", "bad include");
    d.labels
        .push(Label::primary(span(bad, 18, 19), "expected expression"));
    d.labels
        .push(Label::secondary(span(main, 0, 19), "included from here"));
    let out = render(&db, main, &[d]);
    assert!(out.contains("--> /tmp/bad.sas:1:19"), "{out}");
    assert!(out.contains("::: /tmp/main.sas:1:1"), "{out}");
    assert!(out.contains("data broken; x = ; run;"), "{out}");
    assert!(out.contains("%include 'bad.sas';"), "{out}");
    assert!(out.contains("included from here"), "{out}");
}

#[test]
fn base_dir_shortens_relative_paths_and_outside_paths_fall_back() {
    let mut db = SourceDb::new();
    let inside = db.add_file("/tmp/proj/a.sas", "bad\n");
    let outside = db.add_file("/elsewhere/b.sas", "bad\n");
    let mut d = diagnostic(Severity::Error, "T001", "paths");
    d.labels.push(Label::primary(span(inside, 0, 3), ""));
    d.labels
        .push(Label::secondary(span(outside, 0, 3), "outside"));
    let out = render_full(
        &db,
        inside,
        &[d],
        None,
        &RenderOptions {
            base_dir: Some(std::path::PathBuf::from("/tmp/proj")),
            ..RenderOptions::default()
        },
    );
    assert!(out.contains("--> a.sas:1:1"), "{out}");
    assert!(out.contains("::: /elsewhere/b.sas:1:1"), "{out}");
}

#[test]
fn summary_counts_pluralization_and_fixability() {
    let (db, id) = one_file("x\n");
    let make = |severity, code| {
        let mut d = diagnostic(severity, code, "message");
        d.labels.push(Label::primary(span(id, 0, 1), ""));
        d
    };
    let mut safe = make(Severity::Error, "E001");
    safe.fixes.push(Fix {
        message: "safe".into(),
        applicability: FixApplicability::Safe,
        edits: vec![TextEdit {
            file_id: id,
            range: TextRange::new(0, 1),
            replacement: "y".into(),
        }],
    });
    let mut unsafe_only = make(Severity::Warning, "W001");
    unsafe_only.fixes.push(Fix {
        message: "unsafe".into(),
        applicability: FixApplicability::Unsafe,
        edits: vec![TextEdit {
            file_id: id,
            range: TextRange::new(0, 1),
            replacement: "z".into(),
        }],
    });
    let note = make(Severity::Note, "N001");
    let info = make(Severity::Info, "I001");
    let mut expanded_safe = make(Severity::Error, "E002");
    expanded_safe.origin = DiagnosticOrigin::Expanded;
    expanded_safe.fixes.push(Fix {
        message: "expanded".into(),
        applicability: FixApplicability::Safe,
        edits: vec![],
    });
    let diagnostics = [safe, unsafe_only, note, info, expanded_safe];
    let out = render(&db, id, &diagnostics);
    assert!(
        out.contains(
            "Found 5 diagnostics (2 errors, 1 warning, 1 note, 1 info). 1 fixable with `--fix` (+1 with `--unsafe-fixes`)."
        ),
        "{out}"
    );

    let one = &diagnostics[2..3];
    let out = render(&db, id, one);
    assert!(out.contains("Found 1 diagnostic (1 note)."), "{out}");
}

#[test]
fn help_and_notes_are_rendered() {
    let (db, id) = one_file("x\n");
    let mut d = diagnostic(Severity::Warning, "W001", "message");
    d.labels.push(Label::primary(span(id, 0, 1), ""));
    d.help = Some("do this".into());
    d.notes.push("first note".into());
    d.notes.push("second note".into());
    let out = render(&db, id, &[d]);
    assert!(out.contains("= help: do this"), "{out}");
    assert!(out.contains("= note: first note"), "{out}");
    assert!(out.contains("= note: second note"), "{out}");
}

#[test]
fn multiline_span_within_limit_renders_every_line() {
    let text = "one\ntwo\nthree\nfour\nfive\n";
    let (db, id) = one_file(text);
    let start = text.find("two").unwrap();
    let end = text.find("four").unwrap() + 4;
    let mut d = diagnostic(Severity::Error, "T001", "span");
    d.labels.push(Label::primary(span(id, start, end), "end"));
    let out = render_full(
        &db,
        id,
        &[d],
        None,
        &RenderOptions {
            context_lines: 0,
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    for line in ["2 | two", "3 | three", "4 | four"] {
        assert!(out.contains(line), "{out}");
    }
    assert!(!out.contains("..."), "{out}");
}

#[test]
fn disjoint_hunks_are_separated_but_one_line_gaps_are_merged() {
    let text = (1..=12).map(|n| format!("line{n}\n")).collect::<String>();
    let (db, id) = one_file(&text);
    let first = text.find("line2").unwrap();
    let second = text.find("line4").unwrap();
    let third = text.find("line10").unwrap();
    let mut d = diagnostic(Severity::Error, "T001", "hunks");
    d.labels
        .push(Label::primary(span(id, first, first + 1), ""));
    d.labels
        .push(Label::secondary(span(id, second, second + 1), "near"));
    d.labels
        .push(Label::secondary(span(id, third, third + 1), "far"));
    let out = render_full(
        &db,
        id,
        &[d],
        None,
        &RenderOptions {
            context_lines: 0,
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    assert!(out.contains("2 | line2"), "{out}");
    assert!(
        out.contains("3 | line3"),
        "one-line gap should be merged:\n{out}"
    );
    assert!(out.contains("4 | line4"), "{out}");
    assert!(out.contains("..."), "{out}");
    assert!(out.contains("10 | line10"), "{out}");
    assert!(!out.contains("8 | line8"), "{out}");
}

#[test]
fn clipped_cjk_lines_keep_underline_display_alignment() {
    let mut text = "日".repeat(90);
    text.push('X');
    text.push_str(&"あ".repeat(40));
    text.push('\n');
    let (db, id) = one_file(&text);
    let x = text.find('X').unwrap();
    let mut d = diagnostic(Severity::Error, "T001", "cjk clip");
    d.labels.push(Label::primary(span(id, x, x + 1), ""));
    let out = render_full(
        &db,
        id,
        &[d],
        None,
        &RenderOptions {
            max_line_width: 80,
            context_lines: 0,
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    let source = out.lines().find(|line| line.contains('X')).unwrap();
    let marker = out.lines().find(|line| line.contains('^')).unwrap();
    assert_eq!(char_col(source, 'X'), char_col(marker, '^'), "{out}");
}

#[test]
fn show_summary_false_omits_summary() {
    let (db, id) = one_file("x\n");
    let mut d = diagnostic(Severity::Error, "E001", "message");
    d.labels.push(Label::primary(span(id, 0, 1), ""));
    let out = render_full(
        &db,
        id,
        &[d],
        None,
        &RenderOptions {
            show_summary: false,
            base_dir: None,
            ..RenderOptions::default()
        },
    );
    assert!(!out.contains("Found 1 diagnostic"), "{out}");
}

#[test]
fn nonoverlapping_same_line_labels_can_share_one_marker_row() {
    let text = "a   z\n";
    let (db, id) = one_file(text);
    let mut d = diagnostic(Severity::Error, "T001", "same row");
    d.labels.push(Label::primary(span(id, 0, 1), ""));
    d.labels.push(Label::secondary(span(id, 4, 5), ""));
    let out = render(&db, id, &[d]);
    let rows = out
        .lines()
        .filter(|line| line.contains('|') && (line.contains('^') || line.contains('-')))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1, "{out}");
    assert!(rows[0].contains("^   -"), "{out}");
}

#[test]
fn phantom_trailing_eof_line_is_not_shown_as_context() {
    let (db, id) = one_file("one\nbad\n");
    let start = 4;
    let mut d = diagnostic(Severity::Error, "T001", "bad");
    d.labels
        .push(Label::primary(span(id, start, start + 3), ""));
    let out = render(&db, id, &[d]);
    assert!(out.contains("2 | bad"), "{out}");
    assert!(
        !out.contains("3 | \n"),
        "phantom trailing line rendered:\n{out}"
    );

    let eof_start = "one\nbad\n".len();
    let mut eof = diagnostic(Severity::Error, "T002", "eof");
    eof.labels
        .push(Label::primary(span(id, eof_start, eof_start), "eof"));
    let out = render(&db, id, &[eof]);
    assert!(out.contains("--> /tmp/example.sas:3:1"), "{out}");
    assert!(out.contains("3 | "), "{out}");
    assert!(out.contains("^ eof"), "{out}");
}
