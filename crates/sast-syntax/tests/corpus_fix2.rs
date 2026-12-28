use sast_syntax::ast::{DatasetOption, ProgramItem, Stmt};
use sast_syntax::{ProgramItemCst, StmtCst, lower_program, parse_program};

fn parse_valid(src: &str) -> sast_syntax::ParseResult<sast_syntax::ProgramCst> {
    let result = parse_program(sast_source::FileId(0), src);
    assert_eq!(result.cst.text(), src, "round-trip failed for {src:?}");
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics for {src:?}: {:?}",
        result.diagnostics
    );
    result
}

#[test]
fn lexer_accepts_macro_text_hex_strings_and_name_literals_losslessly() {
    parse_valid(
        "%set_tmp_lib(lib=TEMP, winpath=C:\\Temp, otherpath=/tmp);\n\
         %put NOTE: dir — test;\n\
         data a;\n\
         x = countc(output, '0A'x);\n\
         y = 'My Var'n;\n\
         'My Var'n = 1;\n\
         run;\n",
    );
}

#[test]
fn datalines4_uses_four_semicolon_payload_terminator() {
    parse_valid("data a;\ninput x $;\ndatalines4;\na;;;;b\n;;;;\nrun;\n");
}

#[test]
fn proc_header_does_not_stop_at_memtype_data_value() {
    parse_valid("proc datasets lib=work memtype=data nolist; delete a b; quit;");
}

#[test]
fn macro_labels_and_mend_are_not_swallowed() {
    let result = parse_valid(
        "%macro m; data a; x=1; run; end_m: %mend m;\n%macro m2; %eoflabel: %mend m2;\n",
    );
    assert_eq!(result.cst.items.len(), 2);
    assert!(matches!(result.cst.items[0], ProgramItemCst::MacroDef(_)));
    assert!(matches!(result.cst.items[1], ProgramItemCst::MacroDef(_)));
}

#[test]
fn symbolic_unary_not_operators_parse_in_data_step_expressions() {
    parse_valid("data a; do while(^missing(target)); if ~flag then output; end; run;");
    parse_valid("data a; if ¬flag then output; run;");
}

#[test]
fn of_varlists_parse_in_function_and_call_arguments() {
    parse_valid("data a; x = cats(of mes:); call missing(of Age Sex); run;");
    parse_valid("data a; x = sum(of x1-x10); run;");
}

#[test]
fn value_list_do_and_do_over_parse_cleanly() {
    parse_valid("data a; do SEX = \"F\", \"M\"; output; end; run;");
    parse_valid("data a; do i = 1, 3, 5 to 10 by 2; output; end; run;");
    parse_valid("data a; do over arc; if missing(arc) then x = 1; end; run;");
}

#[test]
fn single_expression_iterative_do_still_requires_to() {
    let result = parse_program(sast_source::FileId(0), "data a; do i = 1; x = 1; end; run;");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message == "expected TO in iterative DO"),
        "expected strict iterative DO diagnostic: {:?}",
        result.diagnostics
    );
}

#[test]
fn where_same_and_where_also_parse_cleanly() {
    parse_valid("data a; where same libname = \"WORK\"; where also x > 0; set b; run;");
    parse_valid("data a; where same and libname = \"WORK\"; set b; run;");
}

#[test]
fn declare_hash_named_args_and_object_method_calls_parse_cleanly() {
    parse_valid(
        "data a;\n\
         declare hash h&sysindex(dataset:\"master(keep=Name Age)\", duplicate:'E');\n\
         h&sysindex.definekey(\"Name\");\n\
         h&sysindex.definedata(all:'Y');\n\
         h&sysindex.definedone();\n\
         h.definedone();\n\
         if h&sysindex.find() ne 0 then call missing(of Age Sex);\n\
         run;",
    );
}

#[test]
fn semicolon_terminated_macro_statements_include_sysexec_abort_and_return() {
    parse_valid(
        "%macro m; %sysexec\"start &output_folder./&make_nam\"; %abort cancel; %return; %mend m;",
    );
}

#[test]
fn composite_ident_macro_variable_assignment_and_sum_targets_parse_cleanly() {
    let result = parse_valid("data a; _N_&sysindex = 0; var_&i. = 1; pre_&i._suf + 1; run;");
    let ProgramItemCst::DataStep(step) = &result.cst.items[0] else {
        panic!("expected DATA step")
    };
    assert!(matches!(step.body[0], StmtCst::Assign(_)));
    assert!(matches!(step.body[1], StmtCst::Assign(_)));
    assert!(matches!(step.body[2], StmtCst::Sum(_)));

    let ast = lower_program(&result.cst);
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected lowered DATA step")
    };
    assert!(matches!(step.body[0], Stmt::Assign { .. }));
    assert!(matches!(step.body[1], Stmt::Assign { .. }));
    assert!(matches!(step.body[2], Stmt::Sum { .. }));
}

#[test]
fn macro_variable_assignments_parse_in_data_steps_and_macro_bodies() {
    parse_valid("data a; &fl = ifc(h&name..check()=0,\"Y\",\"N\"); run;");
    parse_valid(
        "%macro m; &fl = ifc(h&name..check()=0,\"Y\",\"N\"); &new_var = round(x, 1); %mend m;",
    );
    parse_valid("data a; &new_var + 1; run;");
}

#[test]
fn by_macro_variables_and_macro_variable_assignment_targets_parse_cleanly() {
    parse_valid("data a; by &_exp_obs_by_vars; if missing(x) then &_tmp = \"missing\"; run;");
    parse_valid("data a; by descending &_sort_var; set b; run;");
}

#[test]
fn proc_sql_into_accepts_composite_macro_variable_names() {
    parse_valid(
        "proc sql noprint; select type, length into :_kvar_type&_cnt_kvars, :_kvar_len&_cnt_kvars from dictionary.columns; quit;",
    );
}

#[test]
fn global_statements_are_accepted_inside_data_steps() {
    parse_valid("data a; title \"Inside Data\"; options mprint; set b; run;");
}

#[test]
fn lexer_accepts_utf8_bom_percent_str_escapes_and_raw_let_text() {
    parse_valid("\u{feff}data a; x = 1; run;");
    parse_valid("%plot(title=Swimmer%str(%')s Plot, x=1);");
    parse_valid("%let slash = \\;data a; run;");
}

#[test]
fn proc_headers_allow_macro_and_dotted_dataset_names_before_proc_keywords() {
    parse_valid("proc sort data=&data.(keep=x); by y; run;");
    parse_valid("proc lifetest data=&data. plots=survival; run;");
    parse_valid("proc sgplot data=&data. noborder; series x=x y=y; run;");
    parse_valid("proc print data=work.data; run;");
}

#[test]
fn missing_semicolon_proc_recovery_is_still_an_error() {
    let result = parse_program(sast_source::FileId(0), "proc print data=a\ndata b; run;");
    assert_eq!(result.cst.text(), "proc print data=a\ndata b; run;");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.is_error()),
        "expected missing-semicolon recovery diagnostic: {:?}",
        result.diagnostics
    );
}

#[test]
fn singular_option_and_putlog_are_simple_statements() {
    let result = parse_valid("option validvarname=any; data a; putlog x; option mprint; run;");
    let ProgramItemCst::DataStep(step) = &result.cst.items[1] else {
        panic!("expected DATA step")
    };
    let StmtCst::Put(put) = &step.body[0] else {
        panic!("expected PUTLOG to lower to the shared PUT CST form")
    };
    assert_eq!(put.keyword.text(&result.cst.source), "putlog");

    let ast = lower_program(&result.cst);
    let ProgramItem::DataStep(step) = &ast.items[1] else {
        panic!("expected lowered DATA step")
    };
    assert!(matches!(step.body[0], Stmt::Put { .. }));
}

#[test]
fn unparenthesized_single_pair_rename_dataset_option_lowers_cleanly() {
    let result = parse_valid(
        "data out(rename = created = created_before); set input(rename = old = new); run;",
    );
    let ast = lower_program(&result.cst);
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected lowered DATA step")
    };
    let DatasetOption::Rename { pairs, .. } = &step.outputs[0].options[0] else {
        panic!("expected output RENAME option")
    };
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].old.raw, "created");
    assert_eq!(pairs[0].new.raw, "created_before");

    let Stmt::Set { datasets, .. } = &step.body[0] else {
        panic!("expected SET")
    };
    let sast_syntax::ast::DatasetListItem::Ref(input) = &datasets[0] else {
        panic!("expected dataset reference")
    };
    let DatasetOption::Rename { pairs, .. } = &input.options[0] else {
        panic!("expected input RENAME option")
    };
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].old.raw, "old");
    assert_eq!(pairs[0].new.raw, "new");
}

#[test]
fn malformed_unparenthesized_rename_dataset_options_still_error() {
    for src in [
        "data out(rename = foo); run;",
        "data out(rename =); run;",
        "data out(rename a =); run;",
    ] {
        let result = parse_program(sast_source::FileId(0), src);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.is_error()),
            "expected error for {src:?}: {:?}",
            result.diagnostics
        );
    }
    parse_valid("data out(rename=(old=new)); run;");
}

#[test]
fn composite_identifiers_with_adjacent_macro_function_calls_parse_cleanly() {
    parse_valid("data out_%eval(&i+1); set table_info_1 - table_info_%left(&lastno.); run;");
    parse_valid("data table_info_%left(&lastno.); x = 1; run;");
}
