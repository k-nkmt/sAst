use sast_source::FileId;
use sast_syntax::{ExprCst, ExprRootCst, ParseResult, TokenKind, parse_expression};

fn parse(source: &str) -> ParseResult<ExprRootCst> {
    parse_expression(FileId(0), source)
}

fn assert_roundtrip(source: &str) -> ParseResult<ExprRootCst> {
    let result = parse(source);
    assert_eq!(result.cst.text(), source, "round-trip failed");
    result
}

fn assert_valid_roundtrip(source: &str) -> ParseResult<ExprRootCst> {
    let result = assert_roundtrip(source);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics for {source}: {:?}",
        result.diagnostics
    );
    result
}

#[test]
fn exponent_is_right_associative_and_binds_inside_unary_minus() {
    let result = assert_valid_roundtrip("-a ** b");
    let ExprCst::Unary { operand, .. } = &result.cst.expr else {
        panic!("expected unary: {:?}", result.cst.expr)
    };
    assert!(matches!(**operand, ExprCst::Binary { .. }));

    let result = assert_valid_roundtrip("a ** -b");
    let ExprCst::Binary { rhs, op, .. } = &result.cst.expr else {
        panic!("expected binary: {:?}", result.cst.expr)
    };
    assert_eq!(op.kind, TokenKind::StarStar);
    assert!(matches!(**rhs, ExprCst::Unary { .. }));

    let result = assert_valid_roundtrip("a ** b ** c");
    let ExprCst::Binary { lhs, rhs, .. } = &result.cst.expr else {
        panic!("expected binary")
    };
    assert!(matches!(**lhs, ExprCst::Name(_)));
    assert!(matches!(**rhs, ExprCst::Binary { .. }));
}

#[test]
fn not_binds_tighter_than_comparison() {
    let result = assert_valid_roundtrip("not a = b");
    let ExprCst::Binary { lhs, op, .. } = &result.cst.expr else {
        panic!("expected comparison binary: {:?}", result.cst.expr)
    };
    assert_eq!(op.kind, TokenKind::Eq);
    assert!(matches!(**lhs, ExprCst::Unary { .. }));
}

#[test]
fn parses_all_precedence_levels() {
    for source in [
        "a || b",
        "a or b",
        "a | b",
        "a and b",
        "a & b",
        "a = b",
        "a == b",
        "a != b",
        "a ^= b",
        "a ~= b",
        "a ¬= b",
        "a > b",
        "a >= b",
        "a < b",
        "a <= b",
        "a eq b",
        "a ne b",
        "a gt b",
        "a ge b",
        "a lt b",
        "a le b",
        "a + b",
        "a - b",
        "a * b",
        "a / b",
        "a mod b",
        "a || b or c and d + e * f mod g",
    ] {
        assert_valid_roundtrip(source);
    }
}

#[test]
fn parses_in_lists_with_commas_or_spaces_and_not_in() {
    for (source, expected_items, has_not) in [
        ("x in (1, 2, 3)", 3, false),
        ("x in (1 2 3)", 3, false),
        ("x not in ('a', 'b')", 2, true),
    ] {
        let result = assert_valid_roundtrip(source);
        let ExprCst::In {
            not_kw,
            items,
            rparen,
            ..
        } = &result.cst.expr
        else {
            panic!("expected IN expression: {:?}", result.cst.expr)
        };
        assert_eq!(items.len(), expected_items);
        assert_eq!(not_kw.is_some(), has_not);
        assert!(rparen.is_some());
    }
}

#[test]
fn parses_is_null_and_is_not_missing() {
    for (source, has_not) in [("x is null", false), ("x is not missing", true)] {
        let result = assert_valid_roundtrip(source);
        let ExprCst::IsNull { not_kw, .. } = &result.cst.expr else {
            panic!("expected IS NULL expression")
        };
        assert_eq!(not_kw.is_some(), has_not);
    }
}

#[test]
fn parses_case_expression() {
    let source = "case x when 1 then 'one' when 2 then 'two' else 'other' end";
    let result = assert_valid_roundtrip(source);
    let ExprCst::Case {
        when_clauses,
        else_clause,
        end_kw,
        ..
    } = &result.cst.expr
    else {
        panic!("expected CASE: {:?}", result.cst.expr)
    };
    assert_eq!(when_clauses.len(), 2);
    assert!(else_clause.is_some());
    assert!(end_kw.is_some());
}

#[test]
fn parses_put_input_bare_format_literals() {
    for format in [
        "best12.",
        "$char.",
        "z8.2.",
        "comma8.2.",
        "8.2.",
        "yymmdd10.",
        "$20.",
    ] {
        for function in ["put", "input"] {
            let source = format!("{function}(x, {format})");
            let result = assert_valid_roundtrip(&source);
            let ExprCst::Call { args, .. } = &result.cst.expr else {
                panic!("expected call for {source}: {:?}", result.cst.expr)
            };
            assert!(
                matches!(args[1].item, ExprCst::FormatLiteral(_)),
                "second arg is not a format literal in {source}: {:?}",
                args[1].item
            );
        }
    }
}

#[test]
fn parses_subscripts_dotted_names_macro_refs_and_macro_calls() {
    for source in ["a[i]", "a{i, j}", "FIRST.id", "&var.", "&&var&i.", "%fn(x)"] {
        assert_valid_roundtrip(source);
    }

    let result = parse("FIRST.id");
    assert!(matches!(result.cst.expr, ExprCst::Name(_)));
    let result = parse("a[i]");
    assert!(matches!(result.cst.expr, ExprCst::Subscript { .. }));
    let result = parse("%fn(x)");
    assert!(matches!(result.cst.expr, ExprCst::MacroCall(_)));
}

#[test]
fn recovers_unclosed_paren_with_multispan_diagnostic_and_roundtrip() {
    let source = "(a + b";
    let result = assert_roundtrip(source);
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-SYN-001")
        .expect("missing close diagnostic");
    assert_eq!(diagnostic.labels.len(), 2);
}

#[test]
fn recovers_invalid_expression_and_preserves_trailing_tokens() {
    let source = "a + ;";
    let result = assert_roundtrip(source);
    assert!(!result.diagnostics.is_empty());
    assert!(!result.cst.trailing_tokens.is_empty());
}

#[test]
fn recovers_unclosed_case_and_call() {
    for source in ["case x when 1 then 2", "put(x, best12."] {
        let result = assert_roundtrip(source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SAS-SYN-001"),
            "missing unclosed diagnostic for {source}"
        );
    }
}

#[test]
fn in_recovery_never_loops_and_roundtrips() {
    for src in ["x in (then)", "x in (])", "x in"] {
        let result = parse(src);
        assert_eq!(result.cst.text(), src);
    }
}

#[test]
fn parses_macro_template_names_as_single_names() {
    for src in ["&lib..&ds", "&prefix.col", "ds_&i._v2"] {
        let result = parse(src);
        assert_eq!(result.cst.text(), src);
        assert!(matches!(result.cst.expr, ExprCst::Name(_)), "{src}");
    }
}

#[test]
fn parses_colon_comparison_modifiers_losslessly() {
    for source in [
        "a =: 'b'",
        "a ==: 'b'",
        "a !=: 'b'",
        "a ^=: 'b'",
        "a ~=: 'b'",
        "a ¬=: 'b'",
        "a >: 'b'",
        "a >=: 'b'",
        "a <: 'b'",
        "a <=: 'b'",
        "a eq: 'foo'",
        "a ne: 'foo'",
        "a gt: 'foo'",
        "a ge: 'foo'",
        "a lt: 'foo'",
        "a le: 'foo'",
    ] {
        let result = assert_valid_roundtrip(source);
        let ExprCst::Binary { colon, .. } = &result.cst.expr else {
            panic!(
                "expected binary comparison for {source}: {:?}",
                result.cst.expr
            )
        };
        assert!(colon.is_some(), "expected colon modifier for {source}");
    }

    for source in ["a in: ('ab', 'cd')", "a not in: ('x')"] {
        let result = assert_valid_roundtrip(source);
        let ExprCst::In { colon, .. } = &result.cst.expr else {
            panic!("expected IN expression for {source}: {:?}", result.cst.expr)
        };
        assert!(colon.is_some(), "expected colon modifier for {source}");
    }

    for source in ["a = 'b'", "a in ('ab')"] {
        let result = assert_valid_roundtrip(source);
        match &result.cst.expr {
            ExprCst::Binary { colon, .. } => assert!(colon.is_none()),
            ExprCst::In { colon, .. } => assert!(colon.is_none()),
            other => panic!("unexpected expression for {source}: {other:?}"),
        }
    }
}

#[test]
fn rejects_non_adjacent_or_non_comparison_colon_modifier() {
    for source in ["a = : 'b'", "a +: 1"] {
        let result = assert_roundtrip(source);
        assert!(
            result.diagnostics.iter().any(|d| d.is_error()),
            "expected error for {source}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn parses_between_and_trailing_logical_and_with_correct_precedence() {
    let source = "x between 1 and 10 and y > 0";
    let result = assert_valid_roundtrip(source);
    let ExprCst::Binary {
        lhs,
        op,
        rhs,
        not_kw,
        ..
    } = &result.cst.expr
    else {
        panic!("expected outer AND binary: {:?}", result.cst.expr)
    };
    assert!(op.is_keyword(source, "and"));
    assert!(not_kw.is_none());
    let ExprCst::Between {
        low,
        and_kw,
        high,
        not_kw,
        ..
    } = lhs.as_ref()
    else {
        panic!("expected BETWEEN lhs: {lhs:?}")
    };
    assert!(matches!(low.as_ref(), ExprCst::Literal(_)));
    assert!(and_kw.is_some());
    assert!(matches!(high.as_ref(), ExprCst::Literal(_)));
    assert!(not_kw.is_none());
    let ExprCst::Binary { op, .. } = rhs.as_ref() else {
        panic!("expected y > 0 rhs: {rhs:?}")
    };
    assert_eq!(op.kind, TokenKind::Gt);
}

#[test]
fn parses_not_between_with_arithmetic_bounds() {
    let source = "x not between a + 1 and b * 2";
    let result = assert_valid_roundtrip(source);
    let ExprCst::Between {
        not_kw,
        low,
        and_kw,
        high,
        ..
    } = &result.cst.expr
    else {
        panic!("expected NOT BETWEEN: {:?}", result.cst.expr)
    };
    assert!(not_kw.is_some());
    assert!(and_kw.is_some());
    assert!(matches!(low.as_ref(), ExprCst::Binary { .. }));
    assert!(matches!(high.as_ref(), ExprCst::Binary { .. }));
}

#[test]
fn parses_like_and_contains_with_optional_not() {
    for (source, operator, negated) in [
        ("name like 'A%'", "like", false),
        ("name not like '%Z'", "like", true),
        ("title contains 'SAS'", "contains", false),
        ("title not contains 'old'", "contains", true),
    ] {
        let result = assert_valid_roundtrip(source);
        let ExprCst::Binary { not_kw, op, .. } = &result.cst.expr else {
            panic!("expected binary for {source}: {:?}", result.cst.expr)
        };
        assert!(op.is_keyword(source, operator), "{source}");
        assert_eq!(not_kw.is_some(), negated, "{source}");
    }
}

#[test]
fn parses_calculated_sql_modifier_without_hijacking_calculated_variable() {
    let result = assert_valid_roundtrip("calculated total > 100");
    let ExprCst::Binary { lhs, op, .. } = &result.cst.expr else {
        panic!("expected comparison: {:?}", result.cst.expr)
    };
    assert_eq!(op.kind, TokenKind::Gt);
    assert!(matches!(lhs.as_ref(), ExprCst::Calculated { .. }));

    for source in [
        "calculated = 1",
        "calculated + 1",
        "calculated eq 1",
        "calculated and flag",
        "calculated not in (1, 2)",
    ] {
        let result = assert_valid_roundtrip(source);
        assert!(
            !matches!(result.cst.expr, ExprCst::Calculated { .. }),
            "calculated variable was hijacked in {source}: {:?}",
            result.cst.expr
        );
    }
}

#[test]
fn parses_count_wildcard_and_distinct_call_arguments() {
    let result = assert_valid_roundtrip("count(*)");
    let ExprCst::Call { args, .. } = &result.cst.expr else {
        panic!("expected count call: {:?}", result.cst.expr)
    };
    assert!(matches!(args[0].item, ExprCst::Wildcard(_)));

    for source in ["count(distinct customer_id)", "sum(distinct amount)"] {
        let result = assert_valid_roundtrip(source);
        let ExprCst::Call { args, .. } = &result.cst.expr else {
            panic!("expected call for {source}: {:?}", result.cst.expr)
        };
        assert!(
            matches!(args[0].item, ExprCst::Distinct { .. }),
            "expected DISTINCT argument in {source}: {:?}",
            args[0].item
        );
    }
}
