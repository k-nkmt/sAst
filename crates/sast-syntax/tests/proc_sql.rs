use sast_syntax::ast::{
    BinaryOp, DatasetOption, Expr, ProcBody, ProgramItem, SqlCreateKind, SqlJoinKind, SqlQueryBody,
    SqlSelectItem, SqlStmt, SqlTableRef,
};
use sast_syntax::{ParseResult, ProgramCst, lower_program, parse_program};

fn parse(src: &str) -> ParseResult<ProgramCst> {
    parse_program(sast_source::FileId(0), src)
}

fn roundtrip(src: &str) -> ParseResult<ProgramCst> {
    let result = parse(src);
    assert_eq!(result.cst.text(), src, "round-trip failed");
    result
}

fn valid_roundtrip(src: &str) -> ParseResult<ProgramCst> {
    let result = roundtrip(src);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics for {src}: {:?}",
        result.diagnostics
    );
    result
}

fn first_proc_sql_stmt(src: &str) -> SqlStmt {
    let result = valid_roundtrip(src);
    let program = lower_program(&result.cst);
    let ProgramItem::ProcStep(step) = &program.items[0] else {
        panic!("expected PROC step")
    };
    let ProcBody::Sql(stmts) = &step.body else {
        panic!("expected SQL body: {:?}", step.body)
    };
    stmts[0].clone()
}

#[test]
fn parses_simple_select_as_sql_body() {
    let stmt = first_proc_sql_stmt("proc sql; select * from a; quit;");
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select: {stmt:?}")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert!(matches!(
        select.items[0],
        SqlSelectItem::Wildcard {
            qualifier: None,
            ..
        }
    ));
    assert!(matches!(select.from[0], SqlTableRef::Table { .. }));
}

#[test]
fn parses_complex_create_table_select_with_options_joins_modifiers_and_clauses() {
    let src = "proc sql; CREATE TABLE out(drop=tmp keep=id amt) AS SELECT DISTINCT a.id, sum(a.amt) format=dollar12.2 label='Total' AS total, count(*) AS cnt, count(distinct b.code) AS codes FROM lib.raw(where=(amt > 0 and flag = 1) keep=id amt) AS a LEFT JOIN ref(rename=(k=id)) AS b ON a.id = b.id WHERE a.dt BETWEEN '01JAN2024'd AND '31DEC2024'd AND a.name LIKE 'A%' AND CALCULATED total > 100 GROUP BY a.id HAVING count(*) >= 2 ORDER BY total DESC; quit;";
    let stmt = first_proc_sql_stmt(src);
    let SqlStmt::CreateTable { target, kind, .. } = stmt else {
        panic!("expected create table: {stmt:?}")
    };
    assert_eq!(target.name.raw, "out");
    assert_eq!(target.options.len(), 2);
    let sast_syntax::ast::SqlCreateKind::AsQuery(query) = kind else {
        panic!("expected AS query")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select")
    };
    assert!(select.distinct);
    assert_eq!(select.items.len(), 4);

    let SqlSelectItem::Expr {
        expr,
        alias,
        modifiers,
        ..
    } = &select.items[1]
    else {
        panic!("expected expression select item")
    };
    assert!(matches!(expr, Expr::Call { .. }));
    assert_eq!(alias.as_ref().unwrap().raw, "total");
    assert_eq!(
        modifiers,
        &vec!["format=dollar12.2".to_string(), "label='Total'".to_string()]
    );

    let SqlSelectItem::Expr { expr, alias, .. } = &select.items[2] else {
        panic!("expected count(*) item")
    };
    assert_eq!(alias.as_ref().unwrap().raw, "cnt");
    let Expr::Call { args, .. } = expr else {
        panic!("expected count call")
    };
    assert!(matches!(args[0], Expr::Wildcard { .. }));

    let SqlSelectItem::Expr { expr, alias, .. } = &select.items[3] else {
        panic!("expected count(distinct ...) item")
    };
    assert_eq!(alias.as_ref().unwrap().raw, "codes");
    let Expr::Call { args, .. } = expr else {
        panic!("expected count call")
    };
    assert!(matches!(args[0], Expr::Distinct { .. }));

    assert_eq!(select.from.len(), 1);
    let SqlTableRef::Join {
        left,
        kind,
        right,
        on,
        ..
    } = &select.from[0]
    else {
        panic!("expected join: {:?}", select.from[0])
    };
    assert_eq!(*kind, SqlJoinKind::Left);
    let SqlTableRef::Table { dataset, alias, .. } = left.as_ref() else {
        panic!("expected left table")
    };
    assert_eq!(dataset.name.raw, "lib.raw");
    assert_eq!(alias.as_ref().unwrap().raw, "a");
    assert!(matches!(dataset.options[0], DatasetOption::Where { .. }));
    assert!(matches!(dataset.options[1], DatasetOption::Keep { .. }));
    let SqlTableRef::Table { dataset, alias, .. } = right.as_ref() else {
        panic!("expected right table")
    };
    assert_eq!(dataset.name.raw, "ref");
    assert_eq!(alias.as_ref().unwrap().raw, "b");
    assert!(matches!(dataset.options[0], DatasetOption::Rename { .. }));
    assert!(matches!(
        on,
        Some(Expr::Binary {
            op: BinaryOp::Eq,
            ..
        })
    ));

    let Some(Expr::Binary {
        op: BinaryOp::And,
        lhs: and_lhs,
        rhs: calculated_gt,
        ..
    }) = &select.where_clause
    else {
        panic!("expected outer AND where clause: {:?}", select.where_clause)
    };
    let Expr::Binary {
        op: BinaryOp::Gt,
        lhs: calculated_lhs,
        ..
    } = calculated_gt.as_ref()
    else {
        panic!("expected CALCULATED comparison")
    };
    assert!(matches!(calculated_lhs.as_ref(), Expr::Calculated { .. }));
    let Expr::Binary {
        op: BinaryOp::And,
        lhs: between,
        rhs: like,
        ..
    } = and_lhs.as_ref()
    else {
        panic!("expected BETWEEN/LIKE conjunction")
    };
    assert!(matches!(
        between.as_ref(),
        Expr::Between { negated: false, .. }
    ));
    assert!(matches!(
        like.as_ref(),
        Expr::Binary {
            op: BinaryOp::Like,
            ..
        }
    ));

    assert_eq!(select.group_by.len(), 1);
    assert!(select.having.is_some());
    assert_eq!(query.order_by.len(), 1);
    assert!(query.order_by[0].descending);
}

#[test]
fn parses_create_table_column_defs_like_and_view_with_dataset_options() {
    for (src, expected_columns) in [
        (
            "proc sql; CREATE TABLE schema_only (id num, name char(20)); quit;",
            2,
        ),
        (
            "proc sql; CREATE TABLE with_opts(compress=yes) (id num, name char(20)); quit;",
            2,
        ),
    ] {
        let stmt = first_proc_sql_stmt(src);
        let SqlStmt::CreateTable { kind, .. } = stmt else {
            panic!("expected create table")
        };
        let sast_syntax::ast::SqlCreateKind::Columns(columns) = kind else {
            panic!("expected column definitions")
        };
        assert_eq!(columns.len(), expected_columns);
    }

    let stmt = first_proc_sql_stmt(
        "proc sql; CREATE TABLE copy_tbl LIKE lib.template(keep=id name); quit;",
    );
    let SqlStmt::CreateTable { kind, .. } = stmt else {
        panic!("expected create table")
    };
    let sast_syntax::ast::SqlCreateKind::Like(template) = kind else {
        panic!("expected LIKE")
    };
    assert_eq!(template.name.raw, "lib.template");
    assert_eq!(template.options.len(), 1);

    let stmt = first_proc_sql_stmt("proc sql; CREATE VIEW v(keep=id) AS SELECT id FROM a; quit;");
    let SqlStmt::CreateView { target, .. } = stmt else {
        panic!("expected create view")
    };
    assert_eq!(target.options.len(), 1);
}

#[test]
fn parses_into_targets_ranges_separated_by_and_trimmed() {
    let stmt = first_proc_sql_stmt(
        "proc sql; SELECT count(*) INTO :n TRIMMED, id INTO :id_list SEPARATED BY ',' FROM raw(where=(active=1)); quit;",
    );
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert_eq!(select.items.len(), 2);
    assert_eq!(select.into.len(), 2);
    assert_eq!(select.into[0].name.raw, "n");
    assert!(select.into[0].trimmed);
    assert_eq!(select.into[1].name.raw, "id_list");
    assert_eq!(select.into[1].separated_by.as_deref(), Some("','"));

    let stmt = first_proc_sql_stmt("proc sql; SELECT id INTO :id1 - :id5 FROM raw; quit;");
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert_eq!(select.into.len(), 1);
    assert_eq!(select.into[0].range_end.as_ref().unwrap().raw, "id5");
}

#[test]
fn parses_into_through_range_and_trimmed_separator_orderings() {
    for src in [
        "proc sql; SELECT id INTO :id1 THROUGH :id3 SEPARATED BY ',' TRIMMED FROM raw; quit;",
        "proc sql; SELECT id INTO :id1 THROUGH :id3 TRIMMED SEPARATED BY ',' FROM raw; quit;",
    ] {
        let stmt = first_proc_sql_stmt(src);
        let SqlStmt::Select { query, .. } = stmt else {
            panic!("expected select")
        };
        let SqlQueryBody::Select(select) = &query.body else {
            panic!("expected select body")
        };
        assert_eq!(select.into.len(), 1);
        assert_eq!(select.into[0].range_end.as_ref().unwrap().raw, "id3");
        assert!(select.into[0].trimmed);
        assert_eq!(select.into[0].separated_by.as_deref(), Some("','"));
    }
}

#[test]
fn parses_set_operations() {
    for op_src in [
        "select a from x union select a from y",
        "select a from x union all select a from y",
        "select a from x outer union corr select a from y",
        "select a from x intersect select a from y",
        "select a from x except select a from y",
    ] {
        let src = format!("proc sql; {op_src}; quit;");
        let stmt = first_proc_sql_stmt(&src);
        let SqlStmt::Select { query, .. } = stmt else {
            panic!("expected select")
        };
        assert!(
            matches!(query.body, SqlQueryBody::SetOp { .. }),
            "expected set operation for {op_src}"
        );
    }
}

#[test]
fn parses_from_and_expression_subqueries() {
    let stmt = first_proc_sql_stmt(
        "proc sql; SELECT id FROM (SELECT id FROM a(where=(x>0))) AS sub; quit;",
    );
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert!(matches!(select.from[0], SqlTableRef::Subquery { .. }));

    let stmt = first_proc_sql_stmt(
        "proc sql; SELECT id FROM a WHERE id IN (SELECT id FROM b(keep=id)); quit;",
    );
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    let Some(Expr::In { items, .. }) = &select.where_clause else {
        panic!("expected IN where clause: {:?}", select.where_clause)
    };
    assert!(matches!(items[0], Expr::Subquery { .. }));

    let stmt = first_proc_sql_stmt(
        "proc sql; SELECT id FROM a WHERE EXISTS (SELECT 1 FROM c WHERE c.id = a.id); quit;",
    );
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert!(matches!(
        select.where_clause,
        Some(Expr::Exists { negated: false, .. })
    ));

    let stmt =
        first_proc_sql_stmt("proc sql; SELECT id FROM a WHERE NOT EXISTS (SELECT 1 FROM d); quit;");
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert!(matches!(
        select.where_clause,
        Some(Expr::Exists { negated: true, .. })
    ));

    let stmt = first_proc_sql_stmt("proc sql; SELECT (SELECT max(x) FROM e) FROM a; quit;");
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    let SqlSelectItem::Expr { expr, .. } = &select.items[0] else {
        panic!("expected scalar item")
    };
    assert!(matches!(expr, Expr::Subquery { .. }));
}

#[test]
fn parses_insert_update_delete_drop_and_alter() {
    let stmt = first_proc_sql_stmt(
        "proc sql; INSERT INTO t(obs=10) (id, name) VALUES (1, 'a'), (2, 'b'); quit;",
    );
    let SqlStmt::Insert {
        target,
        columns,
        source,
        ..
    } = stmt
    else {
        panic!("expected insert")
    };
    assert_eq!(target.options.len(), 1);
    assert_eq!(columns.len(), 2);
    let sast_syntax::ast::SqlInsertSource::Values(rows) = source else {
        panic!("expected VALUES source")
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].len(), 2);

    for src in [
        "proc sql; INSERT INTO t VALUES (1, 'a') VALUES (2, 'b'); quit;",
        "proc sql; INSERT INTO t VALUES (1, 'a'), VALUES (2, 'b'); quit;",
    ] {
        let stmt = first_proc_sql_stmt(src);
        let SqlStmt::Insert { source, .. } = stmt else {
            panic!("expected insert")
        };
        let sast_syntax::ast::SqlInsertSource::Values(rows) = source else {
            panic!("expected repeated VALUES source")
        };
        assert_eq!(rows.len(), 2);
    }

    let stmt = first_proc_sql_stmt("proc sql; INSERT INTO t SET id=1, name='a'; quit;");
    let SqlStmt::Insert { source, .. } = stmt else {
        panic!("expected insert")
    };
    let sast_syntax::ast::SqlInsertSource::SetClauses(assignments) = source else {
        panic!("expected SET source")
    };
    assert_eq!(assignments.len(), 2);

    let stmt = first_proc_sql_stmt("proc sql; INSERT INTO t SELECT * FROM s; quit;");
    let SqlStmt::Insert { source, .. } = stmt else {
        panic!("expected insert")
    };
    assert!(matches!(
        source,
        sast_syntax::ast::SqlInsertSource::Query(_)
    ));

    let stmt = first_proc_sql_stmt(
        "proc sql; UPDATE t(where=(x>0)) AS u SET x = x + 1 WHERE u.id = 1; quit;",
    );
    let SqlStmt::Update {
        target,
        alias,
        assignments,
        where_clause,
        ..
    } = stmt
    else {
        panic!("expected update")
    };
    assert_eq!(target.options.len(), 1);
    assert_eq!(alias.unwrap().raw, "u");
    assert_eq!(assignments.len(), 1);
    assert!(where_clause.is_some());

    let stmt = first_proc_sql_stmt("proc sql; DELETE FROM t(where=(flag=0)) WHERE id < 0; quit;");
    let SqlStmt::Delete {
        target,
        where_clause,
        ..
    } = stmt
    else {
        panic!("expected delete")
    };
    assert_eq!(target.options.len(), 1);
    assert!(where_clause.is_some());

    let stmt = first_proc_sql_stmt("proc sql; DROP TABLE a, b; quit;");
    let SqlStmt::Drop { targets, .. } = stmt else {
        panic!("expected drop")
    };
    assert_eq!(targets.len(), 2);

    let stmt = first_proc_sql_stmt("proc sql; ALTER TABLE t ADD z num; quit;");
    assert!(matches!(stmt, SqlStmt::AlterTable { .. }));
}

#[test]
fn parses_passthrough_and_utility_statements() {
    let src = "proc sql; CONNECT TO oracle AS db (user=u); SELECT * FROM CONNECTION TO db (select 1 from dual); EXECUTE (commit) BY db; DISCONNECT FROM db; RESET NOPRINT; DESCRIBE TABLE t; VALIDATE SELECT * FROM t; quit;";
    let result = valid_roundtrip(src);
    let program = lower_program(&result.cst);
    let ProgramItem::ProcStep(step) = &program.items[0] else {
        panic!("expected proc")
    };
    let ProcBody::Sql(stmts) = &step.body else {
        panic!("expected SQL")
    };
    assert!(matches!(stmts[0], SqlStmt::Connect { .. }));
    let SqlStmt::Select { query, .. } = &stmts[1] else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert!(matches!(select.from[0], SqlTableRef::Connection { .. }));
    assert!(matches!(stmts[2], SqlStmt::Execute { .. }));
    assert!(matches!(stmts[3], SqlStmt::Disconnect { .. }));
    assert!(matches!(stmts[4], SqlStmt::Reset { .. }));
    assert!(matches!(stmts[5], SqlStmt::Describe { .. }));
    assert!(matches!(stmts[6], SqlStmt::Validate { query: Some(_), .. }));
}

#[test]
fn data_identifiers_do_not_split_proc_sql_or_generic_proc_steps() {
    let stmt = first_proc_sql_stmt("proc sql; SELECT data.id FROM data WHERE data.x = 1; quit;");
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert!(matches!(select.from[0], SqlTableRef::Table { .. }));

    let src = "proc sort data=raw; by data; run;";
    let result = valid_roundtrip(src);
    let program = lower_program(&result.cst);
    let ProgramItem::ProcStep(step) = &program.items[0] else {
        panic!("expected proc")
    };
    let ProcBody::Generic(stmts) = &step.body else {
        panic!("expected generic body")
    };
    assert_eq!(stmts.len(), 1);
    assert!(stmts[0].raw_text.to_ascii_lowercase().contains("by data"));
}

#[test]
fn preserves_order_by_inside_fully_parenthesized_queries() {
    let stmt =
        first_proc_sql_stmt("proc sql; CREATE TABLE t AS (SELECT x FROM a ORDER BY x DESC); quit;");
    let SqlStmt::CreateTable { kind, .. } = stmt else {
        panic!("expected create table")
    };
    let SqlCreateKind::AsQuery(query) = kind else {
        panic!("expected AS query")
    };
    assert_eq!(query.order_by.len(), 1);
    assert!(query.order_by[0].descending);
}

#[test]
fn parses_create_index_join_variants_and_qualified_wildcards() {
    let stmt = first_proc_sql_stmt(
        "proc sql; CREATE UNIQUE INDEX idx ON lib.t(keep=id) (id, name); quit;",
    );
    let SqlStmt::CreateIndex {
        unique,
        name,
        table,
        columns,
        ..
    } = stmt
    else {
        panic!("expected create index: {stmt:?}")
    };
    assert!(unique);
    assert_eq!(name.raw, "idx");
    assert_eq!(table.name.raw, "lib.t");
    assert_eq!(table.options.len(), 1);
    assert_eq!(columns.len(), 2);

    let stmt = first_proc_sql_stmt("proc sql; SELECT a.*, b.id FROM a CROSS JOIN b; quit;");
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    assert!(matches!(
        select.items[0],
        SqlSelectItem::Wildcard {
            qualifier: Some(_),
            ..
        }
    ));
    assert!(matches!(
        select.from[0],
        SqlTableRef::Join {
            kind: SqlJoinKind::Cross,
            ..
        }
    ));

    let stmt = first_proc_sql_stmt("proc sql; SELECT x.y.* FROM x.y; quit;");
    let SqlStmt::Select { query, .. } = stmt else {
        panic!("expected select")
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select body")
    };
    let SqlSelectItem::Wildcard {
        qualifier: Some(qualifier),
        ..
    } = &select.items[0]
    else {
        panic!("expected qualified wildcard")
    };
    assert_eq!(qualifier.raw, "x.y");
}

#[test]
fn parses_macro_empty_and_generic_sql_statements() {
    let src = "proc sql; %let sqlvar = 1;; unknown sql construct here; quit;";
    let result = valid_roundtrip(src);
    let program = lower_program(&result.cst);
    let ProgramItem::ProcStep(step) = &program.items[0] else {
        panic!("expected proc")
    };
    let ProcBody::Sql(stmts) = &step.body else {
        panic!("expected SQL")
    };
    assert!(matches!(stmts[0], SqlStmt::Macro(_)));
    assert!(matches!(stmts[1], SqlStmt::Empty { .. }));
    let SqlStmt::Generic {
        keyword, raw_text, ..
    } = &stmts[2]
    else {
        panic!("expected generic SQL statement: {:?}", stmts)
    };
    assert_eq!(keyword.as_ref().unwrap().raw, "unknown");
    assert_eq!(raw_text, "unknown sql construct here;");
}

#[test]
fn generic_sql_recovers_at_next_clear_statement() {
    let src = "proc sql; unknown sql construct
select * from a; quit;";
    let result = roundtrip(src);
    assert!(result.diagnostics.iter().any(|d| d.is_error()));
    let program = lower_program(&result.cst);
    let ProgramItem::ProcStep(step) = &program.items[0] else {
        panic!("expected proc")
    };
    let ProcBody::Sql(stmts) = &step.body else {
        panic!("expected SQL")
    };
    assert!(matches!(stmts[0], SqlStmt::Generic { .. }));
    assert!(matches!(stmts[1], SqlStmt::Select { .. }));
}

#[test]
fn missing_semicolon_does_not_swallow_following_data_step() {
    let src = "proc sql; select * from a
data x; x = 1; run;";
    let result = roundtrip(src);
    assert!(result.diagnostics.iter().any(|d| d.is_error()));
    let program = lower_program(&result.cst);
    assert!(matches!(program.items[0], ProgramItem::ProcStep(_)));
    assert!(matches!(program.items[1], ProgramItem::DataStep(_)));
}

#[test]
fn surface_preserves_mixed_case_sql_for_reconstruction() {
    let src = "PrOc SqL; SeLeCt a.id AS X FRoM lib.raw WhErE a.id = 1; CrEaTe TaBlE out AS SeLeCt * FRoM raw; QuIt;";
    let result = valid_roundtrip(src);
    let surfaces = sast_syntax::extract_program_surfaces(&result.cst);
    let sast_syntax::ItemSurface::ProcStep(surface) = &surfaces[0] else {
        panic!("expected proc surface")
    };
    assert_eq!(surface.keyword, "PrOc");
    assert_eq!(surface.header, "PrOc SqL;");
    assert_eq!(surface.terminator.as_deref(), Some("QuIt;"));
    assert_eq!(surface.body.len(), 2);
    assert!(surface.body[0].starts_with("SeLeCt"));
    assert!(surface.body[1].starts_with("CrEaTe TaBlE"));

    let reconstructed = format!(
        "{}
{}
{}",
        surface.header,
        surface.body.join(
            "
"
        ),
        surface.terminator.as_deref().unwrap_or_default()
    );
    let reparsed = parse(&reconstructed);
    assert!(
        reparsed.diagnostics.is_empty(),
        "reconstructed SQL did not parse cleanly: {:?}",
        reparsed.diagnostics
    );
    assert_eq!(reparsed.cst.text(), reconstructed);
}

#[test]
fn recovers_malformed_sql_without_panic_and_roundtrips() {
    for src in [
        "proc sql; select * from a\nquit;",
        "proc sql; select; quit;",
        "proc sql; select * from (select id from a; quit;",
        "proc sql; create table; quit;",
        "proc sql; create table t; quit;",
        "proc sql; insert into t; quit;",
        "proc sql; validate nonsense\nquit;",
        "proc sql; create table t as select; quit;",
        "proc sql; insert into t values (; quit;",
        "proc sql; insert into t (id, name values (1, 'a'); quit;",
        "proc sql; insert into t values (1, 'a'; quit;",
        "proc sql; select * from connection to db (select 1 from dual; quit;",
        "proc sql; update t set where x = 1; quit;",
        "proc sql; delete from where x = 1; quit;",
        "proc sql; select (select max(x) from e from a; quit;",
        "proc sql; select * from a where id in (select id from b; quit;",
    ] {
        let result = roundtrip(src);
        assert!(
            result.diagnostics.iter().any(|d| d.is_error()),
            "expected an error for {src:?}"
        );
    }

    let result = roundtrip("proc sql; select * from a\nquit;");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message == "expected `;` after PROC statement")
    );
    let program = lower_program(&result.cst);
    let ProgramItem::ProcStep(step) = &program.items[0] else {
        panic!("expected proc")
    };
    let ProcBody::Sql(stmts) = &step.body else {
        panic!("expected SQL body")
    };
    let SqlStmt::Select { query, .. } = &stmts[0] else {
        panic!(
            "expected partial SELECT AST to be preserved: {:?}",
            stmts[0]
        )
    };
    let SqlQueryBody::Select(select) = &query.body else {
        panic!("expected select query body")
    };
    assert_eq!(select.from.len(), 1);
    assert!(
        matches!(&select.from[0], SqlTableRef::Table { dataset, .. } if dataset.name.raw == "a")
    );
}

#[test]
fn missing_semicolon_after_raw_sql_statement_does_not_swallow_data_step() {
    let src = "proc sql; reset noprint
data next; x = 1; run;";
    let result = roundtrip(src);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message == "expected `;` after PROC statement")
    );
    let program = lower_program(&result.cst);
    assert!(matches!(program.items[0], ProgramItem::ProcStep(_)));
    assert!(matches!(program.items[1], ProgramItem::DataStep(_)));
}
