use sast_macro::{ExpandOptions, MacroTable, expand};
use sast_source::FileId;

fn file() -> FileId {
    FileId(0)
}

fn expand_src(source: &str, options: &ExpandOptions) -> sast_macro::ExpandResult {
    expand(file(), source, &MacroTable::new(), options)
}

fn assert_segment_bounds(result: &sast_macro::ExpandResult, source_len: usize) {
    let expanded_len = result.expanded_text.len() as u32;
    for segment in result.source_map.segments() {
        assert!(
            segment.expanded_range.end <= expanded_len,
            "expanded segment {:?} exceeds output length {expanded_len}",
            segment.expanded_range
        );
        assert!(
            segment.origin_span.range.end <= source_len as u32,
            "origin segment {:?} exceeds input length {source_len}",
            segment.origin_span.range
        );
    }
    for diagnostic in &result.diagnostics {
        for label in &diagnostic.labels {
            assert!(
                label.span.range.end <= source_len as u32,
                "diagnostic label {:?} exceeds input length {source_len}",
                label.span.range
            );
        }
    }
}

#[test]
fn utf8_boundary_prefixes_never_panic_and_never_emit_out_of_bounds_spans() {
    let inputs = [
        "%let x=1;%put &x;",
        "%macro m(a,b=2);x=&a + &b;%mend;%m(1);",
        "%macro outer;%macro inner;I%mend inner;%inner%mend outer;%outer",
        "%let i=1;%let var1=ok;&&var&i.",
        "%let lib=work;%let ds=sales;&lib..&ds",
        "%let x=1;'&raw' \"&exp\"",
        "/* &x %let y=1; */ %* removed &x ;data a;run;",
        "data a; datalines;\n&x %let y=1;\n;\ndata b; cards4;\n&x ;\n;;;;\nrun;",
        "%let 変数=値; /* 日本語 😀 &変数 */ \"%put 日本語😀;&変数\"",
        "%macro broken(a=;'unclosed \"double /* comment data",
        "%local x;%global y;%macro missing;",
        "%eval((1 + 2) * 3)",
        "%sysevalf(1.5 ** 2, ceil)",
        "%upcase(%scan(alpha beta 日本語, -1))",
        "%substr(あいうえお, 2, 2)",
        "%let a=1;%let k=0;%if &a = 1 %then %do i = 1 %to 3; x&i = &i; %end; %else %do %while(&k < 2); %let k = %eval(&k + 1); %end;",
        "%macro ctrl(a,k);%if &a = 1 %then %do i = 1 %to 3; x&i = &i; %end; %else %do %while(&k < 2); %let k = %eval(&k + 1); %end;%mend;%ctrl(1,0)",
        "%let var1=one;%let var2=two;%macro inner(x);[&x]%mend;%macro outer;%do i = 1 %to 2;%inner(&&var&i.)%end;%mend;%outer",
        "%let x=%str(don%'t;a,b);%put %superq(x);",
        "%nrstr(&missing %missing;a,b) %bquote(don't) %unquote(%str(1+1))",
        "%qscan(a;b c 日本語, -1,  ) %qsubstr(あ;い;う, 1, 3) %qupcase(%str(a;b))",
        "%sysfunc(countw(alpha beta 日本語)) %sysfunc(round(3.14159, 0.01), 8.2)",
        "%let x=%qsysfunc(catx(;, alpha, 日本語));&x",
        "%include ;",
        "%include 'missing.sas'",
        "%inc \"a.sas\" / source2;",
        "%nrstr(%include \"x\";)",
        "%inc \"日本語/include😀.sas\" / source2; %sysfunc(upcase(%str(a;b)))",
        "%let path=%str(日本語/ファイル.sas);%inc \"&path\" / source2;%nrstr(&missing %missing;a,b)",
    ];

    for source in inputs {
        for (byte_index, _) in source.char_indices().chain([(source.len(), '\0')]) {
            if byte_index == source.len() || source.is_char_boundary(byte_index) {
                let prefix = &source[..byte_index];
                for options in [ExpandOptions::default(), ExpandOptions::strict()] {
                    let result = expand_src(prefix, &options);
                    assert_segment_bounds(&result, prefix.len());
                }
            }
        }
    }
}

#[test]
fn pathological_inputs_never_panic_and_respect_safety_limits() {
    let inputs = [
        "&&&&&&&&&x".to_string(),
        format!(
            "{}{}",
            (0..64)
                .map(|index| format!("%macro m{index};"))
                .collect::<String>(),
            (0..64)
                .rev()
                .map(|index| format!("%mend m{index};"))
                .collect::<String>()
        ),
        "%macro a;%a%mend;%a".to_string(),
        "%let a = &a &a;&a".to_string(),
        "\0\u{1}\u{7f}%&;(){}[]<>+-*/=,.:'\"😀あ\0".repeat(16),
    ];

    for source in inputs {
        for options in [ExpandOptions::default(), ExpandOptions::strict()] {
            let result = expand_src(&source, &options);
            assert_segment_bounds(&result, source.len());
            assert!(result.expanded_text.len() <= options.limits.max_output_bytes);
        }
    }
}

#[test]
fn multi_submission_error_preserves_previous_session_table_atomically() {
    let options = ExpandOptions::strict();
    let empty = MacroTable::new();

    let submission1 = "%let base = 10;%macro add(v);&base + &v%mend;";
    let result1 = expand(file(), submission1, &empty, &options);
    let session_table = result1.macro_table.clone();
    assert!(!result1.has_errors());
    assert_eq!(session_table.get_value("base"), Some("10"));
    assert!(session_table.get_macro("add").is_some());

    let submission2 = "%let base = 999;&undefined";
    let result2 = expand(file(), submission2, &session_table, &options);
    assert!(result2.into_ok_or_errors().is_err());
    assert_eq!(session_table.get_value("base"), Some("10"));
    assert!(session_table.get_macro("add").is_some());

    let result3 = expand(file(), "%add(5)", &session_table, &options);
    assert!(!result3.has_errors());
    assert_eq!(result3.expanded_text, "10 + 5");
}
