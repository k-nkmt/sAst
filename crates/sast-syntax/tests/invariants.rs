use sast_syntax::{lower_expression, lower_program, parse_expression, parse_program};

fn utf8_boundaries(src: &str) -> Vec<usize> {
    src.char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(src.len()))
        .collect()
}

fn assert_program_prefixes(src: &str) {
    for end in utf8_boundaries(src) {
        let prefix = &src[..end];
        let parsed = parse_program(sast_source::FileId(0), prefix);
        assert_eq!(
            parsed.cst.text(),
            prefix,
            "program round-trip failed at byte {end}"
        );
        let _ = lower_program(&parsed.cst);
    }
}

fn assert_expression_prefixes(src: &str) {
    for end in utf8_boundaries(src) {
        let prefix = &src[..end];
        let parsed = parse_expression(sast_source::FileId(0), prefix);
        assert_eq!(
            parsed.cst.text(),
            prefix,
            "expression round-trip failed at byte {end}"
        );
        let _ = lower_expression(&parsed.cst);
    }
}

#[test]
fn roundtrip_representative_valid_invalid_and_trivia_heavy_programs() {
    let programs = [
        "data x; x = 1; run;\n",
        "data x; if x then do; y = 1; end; else y = 2; run;\n",
        "data x; do i = 1 to 10 by 2; leave; end; run;\n",
        "data x; do while(x < 1); x + 1; end; do until(x > 1); end; run;\n",
        "data x; select; when (1) output; otherwise delete; end; run;\n",
        "data out(keep=x where=(x > 0)); set a end=eof indsname=dsn; run;\n",
        "data x; retain a b 0 c 'hi' d; array arr{*} x1 x2; format x best12.; run;\n",
        "data x; input x y; datalines;\n1 2\n;\nrun;\n",
        "data x; cards4;\na;;;;b\n;;;;\nrun;\n",
        "proc sql; select * from x; quit;\nproc print data=x; run;\n",
        "%macro m(x); %if &x %then %put x; data y; x = 1; run; %mend m;\n",
        "options mprint; libname x 'path';\n",
        "data x; ??? bad; x = 1; run;\n",
        "data x; s = 'multi\nline'; /* block */ * statement;\n%* macro comment;\nrun;\n",
        "data x; /* 日本語コメント */ s = 'こんにちは'; run;\n",
        "data out(keep=a1-a3); set ds1 - ds3 lib.in:; keep a1 - a3 a -- b c: _all_; run;\n",
    ];
    for src in programs {
        let parsed = parse_program(sast_source::FileId(0), src);
        assert_eq!(parsed.cst.text(), src);
        let _ = lower_program(&parsed.cst);
    }
}

#[test]
fn all_utf8_prefixes_of_representative_programs_roundtrip_and_lower_without_panic() {
    let programs = [
        "data x; x = 1; run;\n",
        "data x; if x then y = 1; else y = 2; run;\n",
        "data x; do; x = 1; end; run;\n",
        "data x; do i = 1 to 3 by 1; output; end; run;\n",
        "data x; do while(x < 2); x + 1; end; run;\n",
        "data x; do until(x > 2); x + 1; end; run;\n",
        "data x; select (x); when (1) output; otherwise delete; end; run;\n",
        "data out(keep=x where=(x > 0)); set a end=eof indsname=dsn; run;\n",
        "data x; retain a b 0 c 'hi' d; run;\n",
        "data x; array arr{*} x1 x2; format x best12.; run;\n",
        "data x; input x y; datalines;\n1 2\n;\nrun;\n",
        "data x; cards4;\na;;;;b\n;;;;\nrun;\n",
        "proc sql; select x from a; quit;\n",
        "proc print data=x\nrun;\n",
        "proc sql; select x from a\nquit;\n",
        "proc sql; create table out(drop=tmp keep=id) as select distinct a.id, count(*) as cnt from lib.raw(where=(x > 0) keep=id) as a left join ref(rename=(k=id)) as b on a.id = b.id where a.id in (select id from ids) and exists (select 1 from c) group by a.id having count(*) > 1 order by cnt desc; insert into t values (1, 'a'), (2, 'b'); update t set x = x + 1 where x > 0; delete from t where x < 0; quit;\n",
        "options mprint\ndata x; x = 1; run;\n",
        "foo bar;\n",
        "%macro m(x); %put &x; %mend m;\n%call m(1)\ndata y; x = 1; run;\n",
        "data x; /* 日本語 */ s = 'こんにちは'; * コメント;\nrun;\n",
        "data out(keep=a1-a3 drop=x--z); set ds1 - ds3 lib.in:; keep a1 - a3 a -- b c: _all_; run;\n",
    ];
    assert!(programs.len() >= 15);
    for src in programs {
        assert_program_prefixes(src);
    }
}

#[test]
fn all_utf8_prefixes_of_representative_expressions_roundtrip_and_lower_without_panic() {
    let expressions = [
        "-a ** b + input(x, best12.)",
        "case when x = 1 then 'one' else 'other' end",
        "x in (1, 2 3) and not y is missing",
        "put(x, yymmdd10.) || &prefix.col",
        "arr{i + 1, 2} * (a - -b)",
        "'日本語' || trim(text)",
    ];
    assert!(expressions.len() >= 5);
    for src in expressions {
        assert_expression_prefixes(src);
    }
}

#[test]
fn adversarial_inputs_finish_without_panic_and_roundtrip() {
    let deep_parens = format!("{}x{}", "(".repeat(128), ")".repeat(128));
    let many_do = "do;\n".repeat(128);
    let many_if = "if a then ".repeat(96) + "x = 1;";
    let random_symbols = ")(][}{,,;;++--**//==!=^=~~<<>>||&&%%@@##$$\n";
    let inputs = [
        deep_parens.as_str(),
        many_do.as_str(),
        many_if.as_str(),
        "data x; s = 'unclosed\nrun;\n",
        "data x; /* unclosed\nrun;\n",
        random_symbols,
        "",
        " \t\r\n",
        "?????",
        "data",
        "%macro x;",
    ];
    for src in inputs {
        let parsed = parse_program(sast_source::FileId(0), src);
        assert_eq!(parsed.cst.text(), src, "program input: {src:?}");
        let _ = lower_program(&parsed.cst);

        let parsed_expr = parse_expression(sast_source::FileId(0), src);
        assert_eq!(parsed_expr.cst.text(), src, "expression input: {src:?}");
        let _ = lower_expression(&parsed_expr.cst);
    }
}
