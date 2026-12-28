use sast_syntax::ast::{
    ArrayDim, BinaryOp, DatasetListItem, DatasetOption, Expr, IsNullTarget, LiteralKind,
    ProgramItem, RetainInit, SpecialVarList, Stmt, UnaryOp, VarListItem, VarListTypeFilter,
};
use sast_syntax::{lower_expression, lower_program, parse_expression, parse_program};

fn program(src: &str) -> sast_syntax::ast::Program {
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src);
    lower_program(&parsed.cst)
}

fn expr(src: &str) -> Expr {
    let parsed = parse_expression(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src);
    lower_expression(&parsed.cst)
}

fn first_data_step(ast: &sast_syntax::ast::Program) -> &sast_syntax::ast::DataStep {
    let ProgramItem::DataStep(step) = &ast.items[0] else {
        panic!("expected data step")
    };
    step
}

#[test]
fn normalizes_identifiers_and_operators_and_expands_parens() {
    let ast = program("data OutPut;\nXyZ = (A + 1);\nrun;\n");
    let step = first_data_step(&ast);
    assert_eq!(step.outputs[0].name.parts[0].raw, "OutPut");
    assert_eq!(step.outputs[0].name.parts[0].normalized, "output");
    let Stmt::Assign { target, value, .. } = &step.body[0] else {
        panic!("expected assign")
    };
    let sast_syntax::ast::AssignTarget::Var(name) = target else {
        panic!("expected var target")
    };
    assert_eq!(name.parts[0].raw, "XyZ");
    assert_eq!(name.parts[0].normalized, "xyz");
    assert!(matches!(
        value,
        Expr::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));

    for (src, expected) in [
        ("a eq b", BinaryOp::Eq),
        ("a ^= b", BinaryOp::Ne),
        ("a ¬= b", BinaryOp::Ne),
        ("a | b", BinaryOp::Or),
        ("a & b", BinaryOp::And),
        ("a || b", BinaryOp::Concat),
        ("a mod b", BinaryOp::Mod),
        ("a ** b", BinaryOp::Pow),
    ] {
        let Expr::Binary { op, .. } = expr(src) else {
            panic!("expected binary: {src}")
        };
        assert_eq!(op, expected, "{src}");
    }

    let Expr::Unary {
        op: UnaryOp::Not, ..
    } = expr("not (a eq b)")
    else {
        panic!("expected unary not")
    };
    let Expr::IsNull { target, .. } = expr("x is missing") else {
        panic!("expected is null")
    };
    assert_eq!(target, IsNullTarget::Missing);
}

#[test]
fn lowers_literals_and_paren_transparently() {
    let Expr::Binary { lhs, op, .. } = expr("(1) + ('x')") else {
        panic!("expected binary")
    };
    assert_eq!(op, BinaryOp::Add);
    assert!(
        matches!(lhs.as_ref(), Expr::Literal { kind: LiteralKind::Number(value), .. } if value == "1")
    );
    assert!(matches!(
        expr("."),
        Expr::Literal {
            kind: LiteralKind::Missing,
            ..
        }
    ));
    assert!(matches!(
        expr("'1 jan 2024'd"),
        Expr::Literal {
            kind: LiteralKind::Date(_),
            ..
        }
    ));
    assert!(matches!(
        expr("'1 jan 2024:01:02'dt"),
        Expr::Literal {
            kind: LiteralKind::Datetime(_),
            ..
        }
    ));
    assert!(matches!(
        expr("'01:02't"),
        Expr::Literal {
            kind: LiteralKind::Time(_),
            ..
        }
    ));
}

#[test]
fn lowers_nested_control_flow() {
    let src = r#"data x;
if x then do;
  do i = 1 to 10 by 2;
    leave;
  end;
end;
else if y then stop;
do while(x < 1);
  continue;
end;
do until(x > 1);
end;
select (x);
  when (1, 2) output;
  otherwise delete;
end;
run;
"#;
    let ast = program(src);
    let step = first_data_step(&ast);
    assert!(matches!(step.body[0], Stmt::If { .. }));
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::DoWhile { .. }))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::DoUntil { .. }))
    );
    let select = step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Stmt::Select {
                when_clauses,
                otherwise,
                ..
            } => Some((when_clauses, otherwise)),
            _ => None,
        })
        .expect("select");
    assert_eq!(select.0.len(), 1);
    assert_eq!(select.0[0].conditions.len(), 2);
    assert!(select.1.is_some());

    let Stmt::If { then_branch, .. } = &step.body[0] else {
        panic!("if")
    };
    let Some(Stmt::DoBlock { body, .. }) = then_branch.as_deref() else {
        panic!("do block")
    };
    assert!(matches!(body[0], Stmt::DoIterative { .. }));
}

#[test]
fn applies_retain_group_initial_values() {
    let ast = program("data x;\nretain a b -1.5 c 'ok' d . e;\nrun;\n");
    let step = first_data_step(&ast);
    let items = &step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Stmt::Retain { items, .. } => Some(items),
            _ => None,
        })
        .expect("retain");
    assert_eq!(items.len(), 5);
    assert_eq!(items[0].initial, Some(RetainInit::Number("-1.5".into())));
    assert_eq!(items[1].initial, Some(RetainInit::Number("-1.5".into())));
    assert_eq!(items[2].initial, Some(RetainInit::String("'ok'".into())));
    assert_eq!(items[3].initial, Some(RetainInit::Missing));
    assert_eq!(items[4].initial, None);
}

#[test]
fn lowers_dataset_options_and_set_merge_options() {
    let src = "data out;\nset a(in=aa keep=x y drop=z rename=(old=new) where=(x > 0) firstobs=1 obs=99 label='lab') end=eof indsname=dsn;\nmerge a b end=last;\nrun;\n";
    let ast = program(src);
    let step = first_data_step(&ast);
    let Stmt::Set {
        datasets,
        end_var,
        indsname_var,
        ..
    } = &step.body[0]
    else {
        panic!("expected set")
    };
    assert_eq!(end_var.as_ref().unwrap().raw, "eof");
    assert_eq!(indsname_var.as_ref().unwrap().raw, "dsn");
    let DatasetListItem::Ref(dataset) = &datasets[0] else {
        panic!("expected dataset reference")
    };
    let options = &dataset.options;
    assert!(
        options
            .iter()
            .any(|option| matches!(option, DatasetOption::In { .. }))
    );
    assert!(
        options
            .iter()
            .any(|option| matches!(option, DatasetOption::Keep { items, .. } if items.len() == 2))
    );
    assert!(
        options
            .iter()
            .any(|option| matches!(option, DatasetOption::Drop { .. }))
    );
    assert!(
        options.iter().any(
            |option| matches!(option, DatasetOption::Rename { pairs, .. } if pairs.len() == 1)
        )
    );
    assert!(
        options
            .iter()
            .any(|option| matches!(option, DatasetOption::Where { .. }))
    );
    assert!(
        options
            .iter()
            .any(|option| matches!(option, DatasetOption::FirstObs { value, .. } if value == "1"))
    );
    assert!(
        options
            .iter()
            .any(|option| matches!(option, DatasetOption::Obs { value, .. } if value == "99"))
    );
    assert!(
        options
            .iter()
            .any(|option| matches!(option, DatasetOption::Label { value, .. } if value == "'lab'"))
    );
    assert!(matches!(&step.body[1], Stmt::Merge { end_var: Some(end), .. } if end.raw == "last"));
}

#[test]
fn lowers_by_keep_drop_rename_array_label_call_and_datalines() {
    let src = "data x;\nby descending id grp;\nkeep x y;\ndrop z;\nrename a=b c=d;\narray arr{*} $ 20 x1 x2;\nlabel x = 'ex' y = 'why';\ncall missing(x, 1 + 2);\ninput x y;\nput x y;\ndatalines;\n1 2\n;\nrun;\n";
    let ast = program(src);
    let step = first_data_step(&ast);
    assert!(step.body.iter().any(|stmt| matches!(stmt, Stmt::By { items, .. } if items.len() == 2 && items[0].descending && !items[1].descending)));
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Keep { items, .. } if items.len() == 2))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Drop { items, .. } if items.len() == 1))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Rename { pairs, .. } if pairs.len() == 2))
    );
    assert!(step.body.iter().any(|stmt| matches!(stmt, Stmt::Array { name: Some(name), dim: Some(ArrayDim::Asterisk { .. }), is_char: true, length: Some(len), vars, .. } if name.raw == "arr" && len == "20" && vars.len() == 2)));
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Label { pairs, .. } if pairs.len() == 2))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Call { args, .. } if args.len() == 2))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Input { .. }))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Put { .. }))
    );
    assert!(step.body.iter().any(|stmt| matches!(stmt, Stmt::Datalines { is_cards4: false, payload, .. } if payload.contains("1 2"))));
}

#[test]
fn lowers_dotted_output_targets_as_groups() {
    let ast = program("data x; output work.out other x; run;\n");
    let step = first_data_step(&ast);
    let Stmt::Output { targets, .. } = &step.body[0] else {
        panic!("expected output")
    };
    assert_eq!(targets.len(), 3);
    assert_eq!(targets[0].name.raw, "work.out");
    assert_eq!(targets[0].name.parts.len(), 2);
    assert_eq!(targets[1].name.raw, "other");
}

#[test]
fn lowers_error_mixed_program_partially_without_panic() {
    let src = "data x;\nbefore = 1;\n??? bad;\nafter = 2;\nrun;\n";
    let ast = program(src);
    let step = first_data_step(&ast);
    assert!(matches!(step.body[0], Stmt::Assign { .. }));
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Error { .. }))
    );
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Assign { .. }))
    );
}

#[test]
fn regression_keyword_assignments_macro_call_and_unclosed_where() {
    let src = "data x;\ndata = 1;\nrun = 2;\ndo;\nend = 3;\nend;\n%my_macro(a, b)\ny = 4;\nrun;\n";
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src);
    let ast = lower_program(&parsed.cst);
    let step = first_data_step(&ast);
    assert_eq!(
        step.body
            .iter()
            .filter(|stmt| matches!(stmt, Stmt::Assign { .. }))
            .count(),
        3
    );
    assert!(step.body.iter().any(|stmt| matches!(
        stmt,
        Stmt::DoBlock { body, .. } if body.iter().any(|inner| matches!(inner, Stmt::Assign { .. }))
    )));

    let src = "data x;\nselect;\nwhen (1) end;\nrun;\n";
    let parsed = parse_program(sast_source::FileId(0), src);
    assert!(
        !parsed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == sast_syntax::codes::SYN_ORPHAN_END)
    );
    assert_eq!(parsed.cst.text(), src);

    let src = "data x;\nset a(where=(x > 0;\nrun;\n";
    let parsed = parse_program(sast_source::FileId(0), src);
    assert!(parsed.diagnostics.iter().any(|diagnostic| diagnostic.code
        == sast_syntax::codes::SYN_EXPECTED_TOKEN
        && diagnostic.labels.len() >= 2));
    assert_eq!(parsed.cst.text(), src);
}

#[test]
fn retain_parenthesized_initial_value_applies_to_group() {
    let ast = program("data x; retain a b (0); run;\n");
    let step = first_data_step(&ast);
    let items = &step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Stmt::Retain { items, .. } => Some(items),
            _ => None,
        })
        .expect("retain");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].initial, Some(RetainInit::Number("0".into())));
    assert_eq!(items[1].initial, Some(RetainInit::Number("0".into())));
}

#[test]
fn lowers_variable_and_dataset_list_ranges() {
    let src = "data out(keep=a1-a3 drop=x--z);\nset ds1 - ds3 lib.in: end=last;\nmerge m1-m2;\nkeep a1 - a3 a -- b c -numeric- d e: _all_;\ndrop _character_;\narray x{*} x1-x5;\nrun;\n";
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src);
    assert!(
        !parsed.diagnostics.iter().any(|d| d.is_error()),
        "unexpected diagnostics: {:?}",
        parsed.diagnostics
    );
    let ast = lower_program(&parsed.cst);
    let step = first_data_step(&ast);

    let Stmt::Set { datasets, .. } = &step.body[0] else {
        panic!("expected set")
    };
    assert!(matches!(
        &datasets[0],
        DatasetListItem::NumberedRange { start, end, .. }
            if start.raw == "ds1" && end.raw == "ds3"
    ));
    assert!(matches!(
        &datasets[1],
        DatasetListItem::Prefix { prefix, .. } if prefix.raw == "lib.in"
    ));

    let Stmt::Merge { datasets, .. } = &step.body[1] else {
        panic!("expected merge")
    };
    assert!(matches!(
        &datasets[0],
        DatasetListItem::NumberedRange { start, end, .. }
            if start.raw == "m1" && end.raw == "m2"
    ));

    let keep_items = step
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Stmt::Keep { items, .. } => Some(items),
            _ => None,
        })
        .expect("keep");
    assert_eq!(keep_items.len(), 5);
    assert!(matches!(
        &keep_items[0],
        VarListItem::NumberedRange { start, end, .. } if start.raw == "a1" && end.raw == "a3"
    ));
    assert!(matches!(
        &keep_items[1],
        VarListItem::NameRange {
            start,
            end,
            type_filter: None,
            ..
        } if start.raw == "a" && end.raw == "b"
    ));
    assert!(matches!(
        &keep_items[2],
        VarListItem::NameRange {
            start,
            end,
            type_filter: Some(VarListTypeFilter::Numeric),
            ..
        } if start.raw == "c" && end.raw == "d"
    ));
    assert!(matches!(
        &keep_items[3],
        VarListItem::Prefix { prefix, .. } if prefix.raw == "e"
    ));
    assert!(matches!(
        &keep_items[4],
        VarListItem::Special {
            kind: SpecialVarList::All,
            ..
        }
    ));

    assert!(step.body.iter().any(|stmt| matches!(
        stmt,
        Stmt::Drop { items, .. }
            if matches!(&items[0], VarListItem::Special { kind: SpecialVarList::Character, .. })
    )));
    assert!(step.body.iter().any(|stmt| matches!(
        stmt,
        Stmt::Array { vars, .. }
            if matches!(&vars[0], VarListItem::NumberedRange { start, end, .. } if start.raw == "x1" && end.raw == "x5")
    )));

    let keep_option = step.outputs[0]
        .options
        .iter()
        .find_map(|option| match option {
            DatasetOption::Keep { items, .. } => Some(items),
            _ => None,
        })
        .expect("keep option");
    assert!(matches!(
        &keep_option[0],
        VarListItem::NumberedRange { start, end, .. } if start.raw == "a1" && end.raw == "a3"
    ));
    let drop_option = step.outputs[0]
        .options
        .iter()
        .find_map(|option| match option {
            DatasetOption::Drop { items, .. } => Some(items),
            _ => None,
        })
        .expect("drop option");
    assert!(matches!(
        &drop_option[0],
        VarListItem::NameRange { start, end, .. } if start.raw == "x" && end.raw == "z"
    ));
}

#[test]
fn retain_accepts_variable_list_ranges_without_errors() {
    let src = "data x; retain a1-a3 a--b c -character- d e: _all_ 0; run;\n";
    let parsed = parse_program(sast_source::FileId(0), src);
    assert_eq!(parsed.cst.text(), src);
    assert!(
        !parsed.diagnostics.iter().any(|d| d.is_error()),
        "unexpected diagnostics: {:?}",
        parsed.diagnostics
    );
    let ast = lower_program(&parsed.cst);
    let step = first_data_step(&ast);
    assert!(
        step.body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Retain { items, .. } if !items.is_empty()))
    );
}

#[test]
fn strict_statement_and_dataset_option_errors_are_errors_and_roundtrip() {
    for statement in [
        "delete foo;",
        "keep;",
        "keep 123;",
        "keep a1 - ;",
        "keep a -- ;",
        "rename a = ;",
        "by descending;",
        "label x = 123;",
        "array a(3 x1;",
        "set a end=;",
        "set a b",
        "retain a = 1;",
    ] {
        let src = format!("data x;\n{statement}\nrun;\n");
        let parsed = parse_program(sast_source::FileId(0), src.as_str());
        assert_eq!(parsed.cst.text(), src, "{statement}");
        assert!(
            parsed.diagnostics.iter().any(|d| d.is_error()),
            "expected error for {statement}: {:?}",
            parsed.diagnostics
        );
    }

    for program_src in [
        "data out(keep=);\nrun;\n",
        "data out(rename=(a=));\nrun;\n",
        "data out(keep=123);\nrun;\n",
        "data out(label=123);\nrun;\n",
        "data out(in=);\nrun;\n",
        "data out(firstobs=);\nrun;\n",
        "data out(firstobs=abc);\nrun;\n",
        "data out(obs=);\nrun;\n",
        "data out(obs=abc);\nrun;\n",
        "data out(keep);\nrun;\n",
    ] {
        let parsed = parse_program(sast_source::FileId(0), program_src);
        assert_eq!(parsed.cst.text(), program_src, "{program_src}");
        assert!(
            parsed.diagnostics.iter().any(|d| d.is_error()),
            "expected error for {program_src}: {:?}",
            parsed.diagnostics
        );
    }
}

#[test]
fn lowers_output_dataset_options_as_dataset_refs() {
    let ast = program("data x; output out(keep=id rename=(id=key) label='Shared'); run;\n");
    let step = first_data_step(&ast);
    let Stmt::Output { targets, .. } = &step.body[0] else {
        panic!("expected output")
    };
    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert_eq!(target.name.raw, "out");
    assert_eq!(target.options.len(), 3);

    let DatasetOption::Keep { items, .. } = &target.options[0] else {
        panic!("expected KEEP option")
    };
    assert!(matches!(&items[0], VarListItem::Single(var) if var.raw == "id"));

    let DatasetOption::Rename { pairs, .. } = &target.options[1] else {
        panic!("expected RENAME option")
    };
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].old.raw, "id");
    assert_eq!(pairs[0].new.raw, "key");

    let DatasetOption::Label { value, .. } = &target.options[2] else {
        panic!("expected LABEL option")
    };
    assert_eq!(value, "'Shared'");
}

#[test]
fn lowers_bare_array_dimensions() {
    for (array_stmt, expected_dim, expected_char, expected_len, expected_vars) in [
        (
            "array names 3 $ first second third;",
            Some("3"),
            true,
            None,
            3,
        ),
        ("array nums 3 a b c;", Some("3"), false, None, 3),
        (
            "array names 3 $ 12 first second;",
            Some("3"),
            true,
            Some("12"),
            2,
        ),
        ("array arr * a b c;", None, false, None, 3),
    ] {
        let src = format!("data x; {array_stmt} run;\n");
        let ast = program(&src);
        let step = first_data_step(&ast);
        let Stmt::Array {
            dim,
            is_char,
            length,
            vars,
            ..
        } = &step.body[0]
        else {
            panic!("expected array for {array_stmt}")
        };
        match expected_dim {
            Some(value) => {
                assert!(
                    matches!(dim, Some(ArrayDim::Bound { value: actual, .. }) if actual == value),
                    "unexpected dimension for {array_stmt}: {dim:?}"
                );
            }
            None => assert!(
                matches!(dim, Some(ArrayDim::Asterisk { .. })),
                "expected asterisk dimension for {array_stmt}: {dim:?}"
            ),
        }
        assert_eq!(*is_char, expected_char, "{array_stmt}");
        assert_eq!(length.as_deref(), expected_len, "{array_stmt}");
        assert_eq!(vars.len(), expected_vars, "{array_stmt}");
    }
}

#[test]
fn lowers_colon_comparison_modifier_flag() {
    for (source, expected) in [
        ("a =: 'b'", true),
        ("a eq: 'foo'", true),
        ("a = 'b'", false),
    ] {
        let Expr::Binary { colon_modifier, .. } = expr(source) else {
            panic!("expected binary for {source}")
        };
        assert_eq!(colon_modifier, expected, "{source}");
    }

    for (source, expected, expected_negated) in [
        ("a in: ('ab', 'cd')", true, false),
        ("a not in: ('x')", true, true),
        ("a in ('ab')", false, false),
    ] {
        let Expr::In {
            colon_modifier,
            negated,
            ..
        } = expr(source)
        else {
            panic!("expected IN for {source}")
        };
        assert_eq!(colon_modifier, expected, "{source}");
        assert_eq!(negated, expected_negated, "{source}");
    }
}

#[test]
fn lowers_file_infile_and_file_assignment() {
    let ast = program("data x; file log; infile datalines dsd; file = 1; run;\n");
    let step = first_data_step(&ast);
    assert!(
        matches!(&step.body[0], Stmt::File { raw_text, .. } if raw_text == "file log;"),
        "unexpected FILE lowering: {:?}",
        step.body[0]
    );
    assert!(
        matches!(&step.body[1], Stmt::Infile { raw_text, .. } if raw_text == "infile datalines dsd;"),
        "unexpected INFILE lowering: {:?}",
        step.body[1]
    );
    assert!(
        matches!(&step.body[2], Stmt::Assign { .. }),
        "file = 1 must lower as assignment: {:?}",
        step.body[2]
    );
}

#[test]
fn lowers_between_like_contains_and_calculated_sql_expressions() {
    let Expr::Binary {
        lhs,
        op: BinaryOp::And,
        rhs,
        ..
    } = expr("x between 1 and 10 and y > 0")
    else {
        panic!("expected outer AND")
    };
    assert!(matches!(lhs.as_ref(), Expr::Between { negated: false, .. }));
    assert!(matches!(
        rhs.as_ref(),
        Expr::Binary {
            op: BinaryOp::Gt,
            ..
        }
    ));

    let Expr::Between {
        negated, low, high, ..
    } = expr("x not between a + 1 and b * 2")
    else {
        panic!("expected not between")
    };
    assert!(negated);
    assert!(matches!(
        low.as_ref(),
        Expr::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));
    assert!(matches!(
        high.as_ref(),
        Expr::Binary {
            op: BinaryOp::Mul,
            ..
        }
    ));

    for (src, expected) in [
        ("name like 'A%'", BinaryOp::Like),
        ("name not like '%Z'", BinaryOp::NotLike),
        ("title contains 'SAS'", BinaryOp::Contains),
        ("title not contains 'old'", BinaryOp::NotContains),
    ] {
        let Expr::Binary { op, .. } = expr(src) else {
            panic!("expected binary for {src}")
        };
        assert_eq!(op, expected, "{src}");
    }

    let Expr::Binary {
        lhs,
        op: BinaryOp::Gt,
        ..
    } = expr("calculated total > 100")
    else {
        panic!("expected calculated comparison")
    };
    let Expr::Calculated { name, .. } = lhs.as_ref() else {
        panic!("expected calculated lhs")
    };
    assert_eq!(name.raw, "total");
}

#[test]
fn lowers_wildcard_and_distinct_call_arguments() {
    let Expr::Call { args, .. } = expr("count(*)") else {
        panic!("expected count call")
    };
    assert!(matches!(args[0], Expr::Wildcard { .. }));

    let Expr::Call { args, .. } = expr("count(distinct customer_id)") else {
        panic!("expected count distinct call")
    };
    let Expr::Distinct { expr: inner, .. } = &args[0] else {
        panic!("expected distinct argument")
    };
    assert!(matches!(inner.as_ref(), Expr::Var(name) if name.raw == "customer_id"));

    let Expr::Call { args, .. } = expr("sum(distinct amount)") else {
        panic!("expected sum distinct call")
    };
    assert!(matches!(args[0], Expr::Distinct { .. }));
}

#[test]
fn exists_function_call_is_not_confused_with_exists_subquery() {
    let valid_expr = |src: &str| {
        let parsed = parse_expression(sast_source::FileId(0), src);
        assert!(
            parsed.diagnostics.is_empty(),
            "unexpected diagnostics for {src}: {:?}",
            parsed.diagnostics
        );
        lower_expression(&parsed.cst)
    };

    let Expr::Call { .. } = valid_expr("exists(x)") else {
        panic!("expected ordinary exists(x) call")
    };

    let Expr::Unary {
        op: UnaryOp::Not,
        operand,
        ..
    } = valid_expr("not exists(x)")
    else {
        panic!("expected not exists(x) to remain a unary function call")
    };
    assert!(matches!(operand.as_ref(), Expr::Call { .. }));

    let Expr::Exists { negated, .. } = valid_expr("exists(select 1 from a)") else {
        panic!("expected EXISTS subquery")
    };
    assert!(!negated);

    let Expr::Exists { negated, .. } = valid_expr("not exists(select 1 from a)") else {
        panic!("expected NOT EXISTS subquery")
    };
    assert!(negated);
}

#[test]
fn calculated_remains_a_normal_variable_in_data_steps() {
    let src = "data a; calculated = 1; y = calculated + 2; if calculated eq 1 then output; run;";
    let parsed = parse_program(sast_source::FileId(0), src);
    assert!(
        parsed.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        parsed.diagnostics
    );
    let ast = lower_program(&parsed.cst);
    let step = first_data_step(&ast);
    assert!(matches!(step.body[0], Stmt::Assign { .. }));
    let Stmt::Assign { value, .. } = &step.body[1] else {
        panic!("expected y assignment")
    };
    let Expr::Binary { lhs, .. } = value else {
        panic!("expected calculated + 2")
    };
    assert!(matches!(lhs.as_ref(), Expr::Var(name) if name.raw == "calculated"));
    let Stmt::If { condition, .. } = &step.body[2] else {
        panic!("expected if statement")
    };
    let Expr::Binary { lhs, op, .. } = condition else {
        panic!("expected calculated eq comparison")
    };
    assert_eq!(*op, BinaryOp::Eq);
    assert!(matches!(lhs.as_ref(), Expr::Var(name) if name.raw == "calculated"));
}
