use sast_syntax::ast::{BinaryOp, Expr};
use sast_syntax::{
    DatasetListItemCst, DoKindCst, ExprCst, ParseOptions, ProgramItemCst, StmtCst, lower_program,
    parse_program, parse_program_with_options,
};

fn parse(src: &str) -> sast_syntax::ParseResult<sast_syntax::ProgramCst> {
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src, "round-trip failed");
    parsed
}

fn parse_mode(
    src: &str,
    strict_macro_syntax: bool,
) -> sast_syntax::ParseResult<sast_syntax::ProgramCst> {
    let parsed = parse_program_with_options(
        sast_source::FileId(0),
        src,
        ParseOptions {
            strict_macro_syntax,
        },
    );
    assert_eq!(parsed.cst.text(), src, "round-trip failed");
    parsed
}

fn exprs_in_stmt(stmt: &sast_syntax::ast::Stmt, out: &mut Vec<Expr>) {
    use sast_syntax::ast::Stmt;
    match stmt {
        Stmt::Assign { value, .. } => out.push(value.clone()),
        Stmt::SubsettingIf { condition, .. } => out.push(condition.clone()),
        Stmt::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            out.push(condition.clone());
            if let Some(stmt) = then_branch {
                exprs_in_stmt(stmt, out);
            }
            if let Some(stmt) = else_branch {
                exprs_in_stmt(stmt, out);
            }
        }
        Stmt::DoBlock { body, .. }
        | Stmt::DoIterative { body, .. }
        | Stmt::DoValueList { body, .. }
        | Stmt::DoOver { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::DoUntil { body, .. } => {
            for stmt in body {
                exprs_in_stmt(stmt, out);
            }
        }
        Stmt::Select { .. } => {}
        _ => {}
    }
}

#[test]
fn question_contains_bangbang_concat_and_format_modifiers_parse() {
    let src = r#"data x;
a = input(y, ?? best32.);
b = input(y, ??best32.);
c = input(y, ? $10.);
d = put(x, hex7. -L);
e = put(x, E8601DT19.-L);
if x ? 'abc' then f = "a" !! "b";
run;
"#;
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, []);
    let ast = lower_program(&parsed.cst);
    let ProgramItemCst::DataStep(step) = &parsed.cst.items[0] else {
        panic!("expected data step")
    };
    let mut exprs = Vec::new();
    for stmt in &ast.items {
        let sast_syntax::ast::ProgramItem::DataStep(step) = stmt else {
            panic!("expected lowered data step")
        };
        for stmt in &step.body {
            exprs_in_stmt(stmt, &mut exprs);
        }
    }
    assert!(exprs.iter().any(|expr| matches!(
        expr,
        Expr::Binary {
            op: BinaryOp::Contains,
            ..
        }
    )));
    assert!(exprs.iter().any(|expr| matches!(
        expr,
        Expr::Binary {
            op: BinaryOp::Concat,
            ..
        }
    )));
    assert!(step.body.iter().any(|stmt| {
        let StmtCst::Assign(assign) = stmt else {
            return false;
        };
        matches!(&assign.value, ExprCst::Call { args, .. } if args.len() > 1
            && matches!(&args[1].item, ExprCst::FormatLiteral(_)))
    }));
}

#[test]
fn macro_raw_mode_and_percent_quoted_strings_stay_lexically_clean() {
    let src =
        "%put # `%nrstr(%%let v = %%f(V);)` #;\n%let a = \"%str(%\")\";\n%let b = \"100%\";\n";
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, []);
}

#[test]
fn macro_statement_scanner_counts_only_parentheses_and_stops_before_mend() {
    let src = "%macro a;\n%let str = %qsysfunc(transtrn(%superq(str),%str([ ),[));\n%mend;\n%macro b;%put x;%mend;\n";
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, []);
    assert_eq!(parsed.cst.items.len(), 2);
    assert!(matches!(
        &parsed.cst.items[0],
        ProgramItemCst::MacroDef(def) if def.name.as_ref().is_some_and(|name| name.text(&parsed.cst.source) == "a")
    ));
    assert!(matches!(
        &parsed.cst.items[1],
        ProgramItemCst::MacroDef(def) if def.name.as_ref().is_some_and(|name| name.text(&parsed.cst.source) == "b")
    ));
}

#[test]
fn put_pointer_control_omitted_arguments_and_macro_do_list_parse() {
    let src = "data x;\nput +(-1) 'a';\ny = compress(fileshort,,\"KAD\");\ndo req = &list.;\nend;\nrun;\n";
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, []);
    let ProgramItemCst::DataStep(step) = &parsed.cst.items[0] else {
        panic!("expected data step")
    };
    assert!(step.body.iter().any(|stmt| matches!(stmt, StmtCst::Put(_))));
    assert!(step.body.iter().any(|stmt| {
        let StmtCst::Assign(assign) = stmt else {
            return false;
        };
        matches!(&assign.value, ExprCst::Call { args, .. } if args.iter().any(|arg| matches!(arg.item, ExprCst::Omitted(_))))
    }));
    assert!(step.body.iter().any(|stmt| {
        matches!(stmt, StmtCst::Do(node) if matches!(node.kind, DoKindCst::ValueList { .. }))
    }));

    let strict_iterative = parse("data x; do i = 1; end; run;\n");
    assert!(
        strict_iterative
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message == "expected TO in iterative DO")
    );
}

fn dataset_ref_text(item: &DatasetListItemCst, source: &str) -> Option<String> {
    let DatasetListItemCst::Ref(dataset) = item else {
        return None;
    };
    let mut text = String::new();
    for token in &dataset.tokens {
        token.write_lossless(source, &mut text);
    }
    Some(text.trim().to_string())
}

#[test]
fn inline_macro_control_is_accepted_in_data_proc_and_sql_statements() {
    let src = r#"data out;
set a;
put 'x' %if &c %then %do; 'y' %end; %else %do; 'z' %end;;
keep a %if &c %then %do; b %end; %else %do; c %end;;
run;
proc print %if &c %then %do; data=x %end; %else %do; data=y %end;;
var a %if &c %then %do; b %end; %else %do; c %end;;
run;
data %if &c %then %do; out1 %end; %else %do; out2 %end;;
set x;
output %if &c %then %do; out1 %end; %else %do; out2 %end;;
retain a %if &c %then %do; b 0 %end; %else %do; c 1 %end;;
format a %if &c %then %do; best12. %end; %else %do; comma12. %end;;
run;
data m;
merge test.tests_summary %if &c %then %do; test.testwork %end; %else %do; test.other %end;;
run;
proc sql;
select a, %if &c %then %do; b %end; %else %do; c %end; from x %if &c %then %do; inner join y on x.id=y.id %end; where x = 1 %if &c %then %do; and y = 2 %end;;
quit;
"#;
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics, []);
    let ProgramItemCst::DataStep(step) = &parsed.cst.items[3] else {
        panic!("expected merge data step")
    };
    let merge = step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            StmtCst::Merge(node) => Some(node),
            _ => None,
        })
        .expect("expected MERGE statement");
    let names = merge
        .datasets
        .iter()
        .filter_map(|item| dataset_ref_text(item, &parsed.cst.source))
        .collect::<Vec<_>>();
    assert!(names.iter().any(|name| name == "test.testwork"));
}

#[test]
fn tolerant_and_strict_macro_body_modes_differ_only_for_syntax_diagnostics() {
    let src = "%macro extra_cond;\n and status = 'OK'\n%mend;\n";
    let tolerant = parse_mode(src, false);
    assert_eq!(tolerant.diagnostics, []);
    let strict = parse_mode(src, true);
    assert!(
        strict
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.starts_with("SAS-SYN-"))
    );

    for src in [
        "%macro a;\n%let x = 'unclosed;\n",
        "%macro a;\ndata x; run;\n%mend b;\n",
    ] {
        for strict_mode in [false, true] {
            let parsed = parse_mode(src, strict_mode);
            assert!(
                parsed.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code.starts_with("SAS-LEX-")
                        || diagnostic.code == "SAS-MAC-001"
                        || diagnostic.code == "SAS-MAC-002"
                }),
                "expected lexical or macro diagnostic in strict={strict_mode} mode"
            );
        }
    }
}
