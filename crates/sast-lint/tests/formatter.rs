use sast_lint::formatter::{CaseStyle, StyleConfig, format_program};
use sast_source::FileId;
use sast_syntax::{lower_program, parse_program};

fn format_with_style(source: &str, style: StyleConfig) -> sast_lint::formatter::FormatResult {
    let parsed = parse_program(FileId(0), source);
    format_program(source, &parsed.cst, &parsed.diagnostics, &style)
}

fn assert_idempotent_with_style(
    source: &str,
    style: &StyleConfig,
) -> sast_lint::formatter::FormatResult {
    let first = format_with_style(source, style.clone());
    let parsed = parse_program(FileId(0), first.output.as_str());
    let second = format_program(&first.output, &parsed.cst, &parsed.diagnostics, style);
    assert_eq!(
        second.output, first.output,
        "not idempotent\nfirst:\n{}\nsecond:\n{}",
        first.output, second.output
    );
    assert!(!second.changed, "second pass changed:\n{}", first.output);
    first
}

fn assert_idempotent(source: &str) -> sast_lint::formatter::FormatResult {
    assert_idempotent_with_style(source, &StyleConfig::default())
}

fn normalize_macro_reference_terminators(text: String) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index < text.len() {
        let ch = text[index..].chars().next().expect("char boundary");
        out.push(ch);
        index += ch.len_utf8();
        if ch != '&' {
            continue;
        }
        let mut saw_name = false;
        while let Some(next) = text[index..].chars().next() {
            if !(next.is_ascii_alphanumeric() || next == '_') {
                break;
            }
            saw_name = true;
            out.extend(next.to_lowercase());
            index += next.len_utf8();
        }
        if saw_name && text[index..].starts_with('.') {
            index += 1;
        }
    }
    out
}

fn normalize_ast_debug(text: String) -> String {
    let text = normalize_macro_reference_terminators(text);
    let mut out = String::new();
    let mut index = 0;
    while index < text.len() {
        let key_len = if text[index..].starts_with("start: ") {
            Some(7)
        } else if text[index..].starts_with("end: ") {
            Some(5)
        } else {
            None
        };
        if let Some(key_len) = key_len {
            out.push_str(&text[index..index + key_len]);
            index += key_len;
            while text.as_bytes().get(index).is_some_and(u8::is_ascii_digit) {
                index += 1;
            }
        } else if text[index..].starts_with("raw_text: \"")
            || text[index..].starts_with("raw: \"")
            || text[index..].starts_with("name: \"")
        {
            let key_len = if text[index..].starts_with("raw_text: \"") {
                11
            } else if text[index..].starts_with("name: \"") {
                7
            } else {
                6
            };
            out.push_str(&text[index..index + key_len]);
            index += key_len;
            while index < text.len() {
                let ch = text[index..].chars().next().expect("char boundary");
                out.extend(ch.to_lowercase());
                index += ch.len_utf8();
                if ch == '"' {
                    break;
                }
            }
        } else {
            let ch = text[index..].chars().next().expect("char boundary");
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

fn assert_semantic_shape_preserved(source: &str, formatted: &str) {
    let before = parse_program(FileId(0), source);
    let after = parse_program(FileId(0), formatted);
    assert!(
        after.diagnostics.iter().all(|d| !d.is_error()),
        "formatted parse errors: {:?}\n{}",
        after.diagnostics,
        formatted
    );
    let before_ast = lower_program(&before.cst);
    let after_ast = lower_program(&after.cst);
    assert_eq!(
        normalize_ast_debug(format!("{before_ast:?}")),
        normalize_ast_debug(format!("{after_ast:?}")),
        "semantic AST changed"
    );
}

#[test]
fn end_to_end_data_sql_and_macro_formats_and_is_idempotent() {
    let src = "DATA work.out;\r\n\tSET work.in(keep=a);  \r\nIF a ne 1 THEN b=1;\r\nRUN;\r\nPROC SQL;\r\nSELECT a,b FROM work.out WHERE c ne 2;\r\nQUIT;\r\n%MACRO m;\r\n%IF &a ne 1 %THEN %PUT x;\r\n%MEND m;\r\n";
    let first = assert_idempotent(src);
    assert!(!first.output.contains('\r'));
    assert!(!first.output.contains('\t'));
    assert!(!first.output.contains("  \n"));
    assert!(first.output.contains("data work.out;"));
    assert!(first.output.contains("  set work.in(keep=a);"));
    assert!(first.output.contains("if a ^= 1 then b = 1;"));
    assert!(
        first
            .output
            .contains("select a, b from work.out where c <> 2;")
    );
    assert!(first.output.contains("%if &a. ne 1 %then %put x;"));
    assert!(first.output.contains("\n\nproc sql;") || first.output.contains("\n\nPROC SQL;"));
    assert!(first.output.ends_with('\n'));
    assert_semantic_shape_preserved(src, &first.output);
}

#[test]
fn comments_survive_verbatim() {
    let block = "/* block  comment\n   spaced  interior  \n*/";
    let src = format!(
        "{block}\ndata x; * statement  comment;\n%* macro  comment;\ny=f( /* gap */ a, b);\na=1;\nrun;\n"
    );
    let out = assert_idempotent(&src);
    assert!(out.output.contains(block), "{}", out.output);
    assert!(out.output.contains("* statement  comment;"));
    assert!(out.output.contains("%* macro  comment;"));
    assert!(out.output.contains("/* gap */"));
}

#[test]
fn datalines_payload_is_byte_exact() {
    let payload = "  leading\ttabs   \r\nweird    spacing  \n";
    let src = format!("data x;\ninput a $;\ndatalines;\n{payload};\nrun;\n");
    let out = assert_idempotent(&src);
    assert!(out.output.contains(payload), "{}", out.output);
}

#[test]
fn multiline_strings_are_byte_exact() {
    let literal = "'first line\n   indented   line  \nlast'";
    let src = format!("data x;\na={literal};\nrun;\n");
    let out = assert_idempotent(&src);
    assert!(out.output.contains(literal), "{}", out.output);
}

#[test]
fn macro_quoting_regions_are_byte_exact() {
    let src = "%let x = %str(  a = b  );\n%let y = %nrstr(  &x   );\ndata x; a=1; run;\n";
    let out = assert_idempotent(src);
    assert!(out.output.contains("%str(  a = b  )"), "{}", out.output);
    assert!(out.output.contains("%nrstr(  &x   )"), "{}", out.output);
    for name in [
        "%str",
        "%nrstr",
        "%bquote",
        "%nrbquote",
        "%superq",
        "%quote",
        "%nrquote",
        "%unquote",
    ] {
        let quoted = format!("{name}(  a = b;\r\n x  )");
        let source = format!("%let x={quoted};\n");
        let formatted = assert_idempotent(&source);
        assert!(
            formatted.output.contains(&quoted),
            "{name}: {}",
            formatted.output
        );
    }
}

#[test]
fn syntax_error_step_is_verbatim_and_healthy_step_formats() {
    let broken = "data broken\r\n  x = 1   ;\r\nrun;\r\n";
    let valid = "data good;\nx=1;\nrun;\n";
    let src = format!("{broken}{valid}");
    let out = assert_idempotent(&src);
    assert!(out.skipped_regions >= 1, "{out:?}");
    assert!(out.output.contains(broken), "{}", out.output);
    assert!(
        out.output.contains("data good;\n  x = 1;\nrun;"),
        "{}",
        out.output
    );
}

#[test]
fn fmt_off_region_is_verbatim_and_outside_formats() {
    let protected = "data off;   x=1;\nrun;\n";
    let src = format!("/* sast-fmt-off */\n{protected}/* sast-fmt-on */\ndata on;\nx=1;\nrun;\n");
    let out = assert_idempotent(&src);
    assert!(out.output.contains(protected), "{}", out.output);
    assert!(
        out.output.contains("data on;\n  x = 1;\nrun;"),
        "{}",
        out.output
    );
    assert!(out.skipped_regions >= 1);
}

#[test]
fn aligned_branch_block_is_preserved() {
    let aligned = "     if a = 0  then b = 1 ;\nelse if a = 10 then b = 2 ;\n";
    let src = format!("data work.out;\n  set work.in;\n{aligned}run;\n");
    let out = assert_idempotent(&src);
    assert!(out.output.contains(aligned), "{}", out.output);
    assert!(out.skipped_regions >= 1);
}

#[test]
fn keyword_casing_does_not_touch_names_or_proc_body_identifiers() {
    let src = "DATA WORK.OUT;\nSET WORK.ADSL;\nUSUBJID='01';\nRUN;\nPROC SGPLOT DATA=WORK.ADSL;\nSERIES X=VISIT Y=AVAL;\nRUN;\n";
    let out = assert_idempotent(src);
    assert!(out.output.contains("data WORK.OUT;"), "{}", out.output);
    assert!(out.output.contains("set WORK.ADSL;"), "{}", out.output);
    assert!(out.output.contains("USUBJID"), "{}", out.output);
    assert!(
        out.output.contains("SERIES X=VISIT Y=AVAL"),
        "{}",
        out.output
    );
    assert!(out.output.contains("run;"), "{}", out.output);
    assert_semantic_shape_preserved(src, &out.output);

    let style = StyleConfig {
        keyword_case: CaseStyle::Upper,
        ..StyleConfig::default()
    };
    let upper = assert_idempotent_with_style("data x; set y; run;", &style);
    assert!(upper.output.contains("DATA x;"));
    assert!(upper.output.contains("SET y;"));
    assert!(upper.output.contains("RUN;"));
}

#[test]
fn operator_styles_are_context_sensitive() {
    let src = "data x; if a ne 1 then b=1; run;\nproc sql; select * from x where a ne 1; quit;\n%macro m; %if &a ne 1 %then %put x; %mend m;\n";
    let out = assert_idempotent(src);
    assert!(out.output.contains("if a ^= 1"), "{}", out.output);
    assert!(!out.output.contains("if a <> 1"), "{}", out.output);
    assert!(out.output.contains("where a <> 1"), "{}", out.output);
    assert!(out.output.contains("%if &a. ne 1 %then"), "{}", out.output);
    assert_semantic_shape_preserved(src, &out.output);
}

#[test]
fn option_equals_spacing_is_preserved_unless_opted_in() {
    let src = "data x; set a(keep = x); run;\nproc print data = x; run;\n";
    let default = assert_idempotent(src);
    assert!(default.output.contains("keep = x"), "{}", default.output);
    assert!(
        default.output.contains("proc print data = x"),
        "{}",
        default.output
    );
    assert_semantic_shape_preserved(src, &default.output);

    let mut style = StyleConfig {
        option_eq_spaces: 0,
        format_option_eq_spaces: true,
        ..StyleConfig::default()
    };
    let compact = assert_idempotent_with_style(src, &style);
    assert!(compact.output.contains("keep=x"), "{}", compact.output);
    assert!(
        compact.output.contains("proc print data=x"),
        "{}",
        compact.output
    );

    style.option_eq_spaces = 1;
    let spaced = assert_idempotent_with_style("data x; set a(keep=x); run;", &style);
    assert!(spaced.output.contains("keep = x"), "{}", spaced.output);
}

#[test]
fn if_then_and_sql_layout_styles_are_applied() {
    let mut style = StyleConfig {
        if_then_newline: sast_lint::formatter::IfThenNewline::Always,
        sql_clause_layout: sast_lint::formatter::SqlClauseLayout::OneColPerLine,
        ..StyleConfig::default()
    };
    let first = assert_idempotent_with_style("data x; if a=1 then b=1; run;", &style);
    assert!(
        first.output.contains("then\n    b = 1;"),
        "{}",
        first.output
    );

    let sql = assert_idempotent_with_style("proc sql; select a,b from x; quit;", &style);
    assert!(sql.output.contains("a,\n"), "{}", sql.output);

    style.sql_clause_layout = sast_lint::formatter::SqlClauseLayout::Compact;
    let compact = assert_idempotent_with_style("proc sql; select a,b,c from x; quit;", &style);
    assert!(
        compact.output.contains("select a, b, c"),
        "{}",
        compact.output
    );
}

#[test]
fn macro_indirect_reference_ampersands_are_not_logical_operators() {
    let source = "%macro m; %if &&var ne 1 %then %put x; %mend m;\n";
    let first = format_with_style(source, StyleConfig::default()).output;
    assert!(first.contains("&&var"), "{first}");
    assert!(!first.contains("and&"), "{first}");
    assert!(!first.contains("and and"), "{first}");
    assert_idempotent(source);
}

#[test]
fn remaining_data_statements_and_extended_do_format_idempotently() {
    let src = concat!(
        "DATA out;\n",
        "MODIFY master trans(keep=x) KEY=idx / UNIQUE NOBS=n END=eof CUROBS=c POINT=p UPDATEMODE=nomissingcheck OPEN=defer;\n",
        "ABORT abend 12;\nGOTO done;\nGO TO other;\nLINK calc;\nRETURN;\nREPLACE;\nREMOVE;\nERROR 'x';\nLIST;\nLOSTCARD;\n",
        "done: x=1;\nRUN;\n",
        "DATA x;\n",
        "DO lineinfile = 1 BY 1 UNTIL(EOF);\nEND;\n",
        "DO i = 1 BY 2 TO 10;\nEND;\n",
        "DO i = 1 WHILE(i < 5);\nEND;\n",
        "DO x = 1 TO 3 WHILE(ok), 10 TO 20 BY 2;\nEND;\n",
        "RUN;\n"
    );
    let formatted = assert_idempotent(src);
    assert!(formatted.changed);
    assert!(
        formatted
            .output
            .contains("modify master trans(keep=x) KEY=idx")
    );
    assert!(formatted.output.contains("go to other;"));
    assert!(
        formatted
            .output
            .contains("do lineinfile = 1 by 1 until(EOF)")
    );
    assert_semantic_shape_preserved(src, &formatted.output);
}

#[test]
fn macro_variable_trailing_dots_are_inserted_safely() {
    let cases = [
        ("data x; y=&abc; run;", "y = &abc.;"),
        ("data work.&env._&suffix; run;", "data work.&env._&suffix.;"),
        (
            "%put env=&env suffix=&suffix;",
            "env = &env. suffix = &suffix.;",
        ),
        ("%put x=&a&b;", "x = &a.&b.;"),
    ];
    for (source, expected) in cases {
        let formatted = assert_idempotent(source);
        assert!(
            formatted.output.contains(expected),
            "expected {expected:?} in\n{}",
            formatted.output
        );
    }
}

#[test]
fn macro_variable_trailing_dot_existing_delimiters_are_preserved() {
    for source in [
        "%put x=&abc.;",
        "%put x=&prefix.01;",
        "%put x=&&abc;",
        "%put x=&&var&i;",
        "%put x=%superq(&abc);",
        "%put x=%nrstr(&abc);",
        "data x; title \"R&D Report\"; run;",
        "data x; y='&abc'; run;",
        "/* &abc */\ndata x; run;",
        "/* sast-fmt-off */\ndata x; y=&abc; run;",
    ] {
        let formatted = assert_idempotent(source);
        assert!(
            !formatted.output.contains(".."),
            "double dot in\n{}",
            formatted.output
        );
        assert!(
            !formatted.output.contains("& Report"),
            "string corrupted in\n{}",
            formatted.output
        );
    }

    for (source, preserved) in [
        ("%put x=&abc.;", "&abc.;"),
        ("%put x=&prefix.01;", "&prefix.01"),
        ("%put x=&&abc;", "&&abc"),
        ("%put x=%superq(&abc);", "%superq(&abc)"),
        ("%put x=%nrstr(&abc);", "%nrstr(&abc)"),
        ("data x; title \"R&D Report\"; run;", "\"R&D Report\""),
        ("data x; y='&abc'; run;", "'&abc'"),
        ("/* &abc */\ndata x; run;", "/* &abc */"),
        ("/* sast-fmt-off */\ndata x; y=&abc; run;", "y=&abc;"),
    ] {
        let formatted = assert_idempotent(source);
        assert!(
            formatted.output.contains(preserved),
            "expected preserved text {preserved:?} in\n{}",
            formatted.output
        );
    }

    let indirect = assert_idempotent("%put x=&&var&i;");
    assert!(indirect.output.contains("&&var&i."), "{}", indirect.output);
    assert!(!indirect.output.contains("&&var."), "{}", indirect.output);
}

#[test]
fn macro_variable_trailing_dot_style_can_be_disabled() {
    let style = StyleConfig {
        macro_var_trailing_dot: false,
        ..StyleConfig::default()
    };
    let formatted = assert_idempotent_with_style("data x; y=&abc; run;", &style);
    assert!(
        formatted.output.contains("y = &abc;"),
        "{}",
        formatted.output
    );
    assert!(!formatted.output.contains("&abc."), "{}", formatted.output);
}

#[test]
fn not_equal_styles_are_normalized_and_idempotent() {
    for (target, expected) in [
        (sast_lint::formatter::NeStyle::CaretEq, "^="),
        (sast_lint::formatter::NeStyle::TildeEq, "~="),
        (sast_lint::formatter::NeStyle::NotEq, "¬="),
        (sast_lint::formatter::NeStyle::Ne, "ne"),
    ] {
        let style = StyleConfig {
            data_step_ne: target,
            ..StyleConfig::default()
        };
        let result = assert_idempotent_with_style(
            "data x; if a ~= 1 then b=1; if a ¬= 2 then b=2; if a ^= 3 then b=3; run;",
            &style,
        );
        assert_eq!(
            result.output.matches(expected).count(),
            3,
            "{}",
            result.output
        );
        assert_semantic_shape_preserved(
            "data x; if a ~= 1 then b=1; if a ¬= 2 then b=2; if a ^= 3 then b=3; run;",
            &result.output,
        );
    }
}
