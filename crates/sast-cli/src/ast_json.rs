use std::collections::BTreeSet;
use std::path::Path;

use clap::ValueEnum;
use sast_source::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, LabelStyle, Severity, SourceDb, SourceMap,
    TextSpan,
};
use sast_syntax::ast::{
    AssignTarget, DatasetListItem, Expr, Program, ProgramItem, SqlCreateKind, SqlInsertSource,
    SqlQuery, SqlQueryBody, SqlSelectItem, SqlStmt, SqlTableRef, Stmt, VarListItem,
};
use sast_syntax::{ItemSurface, ProgramCst, StmtSurface, extract_program_surfaces};
use serde::Serialize;
use serde_json::{Map, Value, json};

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum ParseFormat {
    Debug,
    Json,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum AstDetail {
    Compact,
    Standard,
    Full,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_program_ast_json(
    file_path: &Path,
    sources: &SourceDb,
    cst: &ProgramCst,
    ast: &Program,
    expanded_text: Option<&str>,
    source_map: Option<&SourceMap>,
    diagnostics: &[Diagnostic],
    detail: AstDetail,
) -> String {
    let surfaces = extract_program_surfaces(cst);
    let mut root = Map::new();
    root.insert("schema_version".to_string(), json!(1));
    root.insert(
        "detail".to_string(),
        json!(match detail {
            AstDetail::Compact => "compact",
            AstDetail::Standard => "standard",
            AstDetail::Full => "full",
        }),
    );
    root.insert("file".to_string(), json!(file_path.display().to_string()));
    if detail == AstDetail::Full {
        root.insert("files".to_string(), files_json(sources));
    }
    if let Some(expanded_text) = expanded_text {
        root.insert("expanded_text".to_string(), json!(expanded_text));
    }
    let mut items = match detail {
        AstDetail::Compact => ast
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| compact_item(item, surfaces.get(index), source_map))
            .collect(),
        AstDetail::Standard | AstDetail::Full => ast
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| detailed_item(item, surfaces.get(index), sources, source_map))
            .collect(),
    };
    if detail == AstDetail::Standard {
        for item in &mut items {
            strip_span_keys(item);
        }
    }
    root.insert("items".to_string(), Value::Array(items));
    if detail == AstDetail::Full
        && let Some(source_map) = source_map
    {
        root.insert(
            "source_map".to_string(),
            serde_json::to_value(source_map).unwrap_or(Value::Null),
        );
    }
    root.insert(
        "diagnostics".to_string(),
        diagnostics_json(sources, diagnostics),
    );
    finish_json(Value::Object(root))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_expr_ast_json(
    file_path: &Path,
    sources: &SourceDb,
    expr_source: &str,
    ast: &Expr,
    expanded_text: Option<&str>,
    source_map: Option<&SourceMap>,
    diagnostics: &[Diagnostic],
    detail: AstDetail,
) -> String {
    let mut root = Map::new();
    root.insert("schema_version".to_string(), json!(1));
    root.insert(
        "detail".to_string(),
        json!(match detail {
            AstDetail::Compact => "compact",
            AstDetail::Standard => "standard",
            AstDetail::Full => "full",
        }),
    );
    root.insert("file".to_string(), json!(file_path.display().to_string()));
    if detail == AstDetail::Full {
        root.insert("files".to_string(), files_json(sources));
    }
    if let Some(expanded_text) = expanded_text {
        root.insert("expanded_text".to_string(), json!(expanded_text));
    }
    if detail == AstDetail::Compact {
        let mut expr_object = Map::new();
        expr_object.insert("text".to_string(), json!(expr_source.trim()));
        add_compact_attribution(&mut expr_object, ast.span(), source_map);
        root.insert("expr".to_string(), Value::Object(expr_object));
    } else {
        let mut ast_value = serde_json::to_value(ast).unwrap_or(Value::Null);
        if detail == AstDetail::Standard {
            strip_span_keys(&mut ast_value);
        }
        root.insert("ast".to_string(), ast_value);
        root.insert(
            "origin".to_string(),
            origin_json(ast.span(), sources, source_map),
        );
    }
    if detail == AstDetail::Full
        && let Some(source_map) = source_map
    {
        root.insert(
            "source_map".to_string(),
            serde_json::to_value(source_map).unwrap_or(Value::Null),
        );
    }
    root.insert(
        "diagnostics".to_string(),
        diagnostics_json(sources, diagnostics),
    );
    finish_json(Value::Object(root))
}

pub(crate) fn render_cst_json<T: Serialize>(
    file_path: &Path,
    sources: &SourceDb,
    cst: &T,
    expanded_text: Option<&str>,
    source_map: Option<&SourceMap>,
    diagnostics: &[Diagnostic],
) -> String {
    let mut root = Map::new();
    root.insert("schema_version".to_string(), json!(1));
    root.insert("file".to_string(), json!(file_path.display().to_string()));
    if let Some(expanded_text) = expanded_text {
        root.insert("expanded_text".to_string(), json!(expanded_text));
        root.insert("files".to_string(), files_json(sources));
    }
    root.insert(
        "cst".to_string(),
        serde_json::to_value(cst).unwrap_or(Value::Null),
    );
    if let Some(source_map) = source_map {
        root.insert(
            "source_map".to_string(),
            serde_json::to_value(source_map).unwrap_or(Value::Null),
        );
    }
    root.insert(
        "diagnostics".to_string(),
        diagnostics_json(sources, diagnostics),
    );
    finish_json(Value::Object(root))
}

fn compact_item(
    item: &ProgramItem,
    surface: Option<&ItemSurface>,
    source_map: Option<&SourceMap>,
) -> Value {
    let mut object = Map::new();
    match item {
        ProgramItem::DataStep(step) => {
            let surface = surface.and_then(|surface| match surface {
                ItemSurface::DataStep(surface) => Some(surface),
                _ => None,
            });
            object.insert("kind".to_string(), json!("DataStep"));
            if let Some(surface) = surface {
                object.insert("keyword".to_string(), json!(surface.keyword));
                object.insert("header".to_string(), json!(surface.header));
            }
            object.insert(
                "outputs".to_string(),
                Value::Array(
                    step.outputs
                        .iter()
                        .map(|output| json!(output.name.raw))
                        .collect(),
                ),
            );
            add_compact_attribution(&mut object, step.span, source_map);
            let empty_body = Vec::new();
            let body_surfaces = surface.map_or(&empty_body, |surface| &surface.body);
            object.insert(
                "body".to_string(),
                Value::Array(
                    step.body
                        .iter()
                        .enumerate()
                        .map(|(index, stmt)| {
                            compact_stmt(stmt, body_surfaces.get(index), source_map)
                        })
                        .collect(),
                ),
            );
            if let Some(terminator) = surface.and_then(|surface| surface.terminator.as_ref()) {
                object.insert("terminator".to_string(), json!(terminator));
            }
        }
        ProgramItem::ProcStep(step) => {
            let surface = surface.and_then(|surface| match surface {
                ItemSurface::ProcStep(surface) => Some(surface),
                _ => None,
            });
            object.insert("kind".to_string(), json!("ProcStep"));
            if let Some(surface) = surface {
                object.insert("keyword".to_string(), json!(surface.keyword));
                object.insert("header".to_string(), json!(surface.header));
            }
            if let Some(name) = &step.name {
                object.insert("name".to_string(), json!(name.raw));
            }
            add_compact_attribution(&mut object, step.span, source_map);
            let empty_body = Vec::new();
            let body_texts = surface.map_or(&empty_body, |surface| &surface.body);
            let body = match &step.body {
                sast_syntax::ast::ProcBody::Generic(stmts) => stmts
                    .iter()
                    .enumerate()
                    .map(|(index, stmt)| {
                        let mut stmt_object = Map::new();
                        stmt_object.insert("kind".to_string(), json!("Generic"));
                        stmt_object.insert(
                            "text".to_string(),
                            json!(body_texts.get(index).cloned().unwrap_or_default()),
                        );
                        add_compact_attribution(&mut stmt_object, stmt.span, source_map);
                        Value::Object(stmt_object)
                    })
                    .collect(),
                sast_syntax::ast::ProcBody::Sql(stmts) => stmts
                    .iter()
                    .enumerate()
                    .map(|(index, stmt)| compact_sql_stmt(stmt, body_texts.get(index), source_map))
                    .collect(),
            };
            object.insert("body".to_string(), Value::Array(body));
            if let Some(terminator) = surface.and_then(|surface| surface.terminator.as_ref()) {
                object.insert("terminator".to_string(), json!(terminator));
            }
        }
        ProgramItem::MacroDef(def) => {
            let surface = surface.and_then(|surface| match surface {
                ItemSurface::MacroDef(surface) => Some(surface),
                _ => None,
            });
            object.insert("kind".to_string(), json!("MacroDef"));
            if let Some(surface) = surface {
                object.insert("keyword".to_string(), json!(surface.keyword));
                object.insert("header".to_string(), json!(surface.header));
            }
            if let Some(name) = &def.name {
                object.insert("name".to_string(), json!(name.raw));
            }
            add_compact_attribution(&mut object, def.span, source_map);
            let empty_body = Vec::new();
            let body_surfaces = surface.map_or(&empty_body, |surface| &surface.body);
            object.insert(
                "body".to_string(),
                Value::Array(
                    def.body
                        .iter()
                        .enumerate()
                        .map(|(index, item)| {
                            compact_item(item, body_surfaces.get(index), source_map)
                        })
                        .collect(),
                ),
            );
            if let Some(terminator) = surface.and_then(|surface| surface.terminator.as_ref()) {
                object.insert("terminator".to_string(), json!(terminator));
            }
        }
        ProgramItem::MacroStmt(stmt) => {
            object.insert("kind".to_string(), json!("MacroStmt"));
            let text = other_surface_text(surface);
            if let Some((Some(keyword), _)) = other_surface_parts(surface) {
                object.insert("keyword".to_string(), json!(keyword));
            }
            object.insert("name".to_string(), json!(stmt.name));
            object.insert("text".to_string(), json!(text));
            add_compact_attribution(&mut object, stmt.span, source_map);
        }
        ProgramItem::GlobalStmt {
            keyword,
            raw_text,
            span,
        } => {
            object.insert("kind".to_string(), json!("GlobalStmt"));
            if let Some(keyword) = keyword {
                object.insert("keyword".to_string(), json!(keyword.raw));
            }
            object.insert(
                "text".to_string(),
                json!(if other_surface_text(surface).is_empty() {
                    raw_text.clone()
                } else {
                    other_surface_text(surface)
                }),
            );
            add_compact_attribution(&mut object, *span, source_map);
        }
        ProgramItem::Empty { span } => {
            object.insert("kind".to_string(), json!("Empty"));
            object.insert("text".to_string(), json!(other_surface_text(surface)));
            add_compact_attribution(&mut object, *span, source_map);
        }
        ProgramItem::Error { span } => {
            object.insert("kind".to_string(), json!("Error"));
            object.insert("text".to_string(), json!(other_surface_text(surface)));
            add_compact_attribution(&mut object, *span, source_map);
        }
    }
    Value::Object(object)
}

fn compact_stmt(
    stmt: &Stmt,
    surface: Option<&StmtSurface>,
    source_map: Option<&SourceMap>,
) -> Value {
    let mut object = Map::new();
    object.insert("kind".to_string(), json!(stmt_kind(stmt)));
    if let Some(keyword) = surface.and_then(|surface| surface.keyword.as_ref()) {
        object.insert("keyword".to_string(), json!(keyword));
    }
    object.insert(
        "text".to_string(),
        json!(surface.map_or("", |surface| surface.text.as_str())),
    );
    add_compact_attribution(&mut object, stmt_span(stmt), source_map);

    match stmt {
        Stmt::Assign { target, .. } => {
            if let Some(target) = assign_target_text(target) {
                object.insert("target".to_string(), json!(target));
            }
        }
        Stmt::Sum { target, .. } => {
            object.insert("target".to_string(), json!(target.raw));
        }
        Stmt::Set { datasets, .. }
        | Stmt::Merge { datasets, .. }
        | Stmt::Modify { datasets, .. } => {
            insert_nonempty_strings(
                &mut object,
                "datasets",
                datasets.iter().map(dataset_list_item_text).collect(),
            );
        }
        Stmt::Goto { target, .. } | Stmt::Link { target, .. } => {
            if let Some(target) = target {
                object.insert("target".to_string(), json!(target.raw));
            }
        }
        Stmt::Output { targets, .. } => {
            insert_nonempty_strings(
                &mut object,
                "targets",
                targets
                    .iter()
                    .map(|target| target.name.raw.clone())
                    .collect(),
            );
        }
        Stmt::Call { routine, .. } => {
            object.insert("routine".to_string(), json!(routine.raw));
        }
        Stmt::By { items, .. } => {
            insert_nonempty_strings(
                &mut object,
                "vars",
                items.iter().map(|item| item.var.raw.clone()).collect(),
            );
        }
        Stmt::Keep { items, .. } | Stmt::Drop { items, .. } => {
            insert_nonempty_strings(
                &mut object,
                "vars",
                items.iter().map(var_list_item_text).collect(),
            );
        }
        Stmt::Retain { items, .. } => {
            insert_nonempty_strings(
                &mut object,
                "vars",
                items.iter().map(|item| item.var.raw.clone()).collect(),
            );
        }
        Stmt::Rename { pairs, .. } => {
            insert_nonempty_strings(
                &mut object,
                "vars",
                pairs
                    .iter()
                    .map(|pair| format!("{}={}", pair.old.raw, pair.new.raw))
                    .collect(),
            );
        }
        Stmt::Label { pairs, .. } => {
            insert_nonempty_strings(
                &mut object,
                "vars",
                pairs.iter().map(|pair| pair.var.raw.clone()).collect(),
            );
        }
        Stmt::Array { name, vars, .. } => {
            if let Some(name) = name {
                object.insert("name".to_string(), json!(name.raw));
            }
            insert_nonempty_strings(
                &mut object,
                "vars",
                vars.iter().map(var_list_item_text).collect(),
            );
        }
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            if let Some(branch) = then_branch {
                object.insert(
                    "then_branch".to_string(),
                    compact_stmt(
                        branch,
                        surface.and_then(|surface| surface.then_branch.as_deref()),
                        source_map,
                    ),
                );
            }
            if let Some(branch) = else_branch {
                object.insert(
                    "else_branch".to_string(),
                    compact_stmt(
                        branch,
                        surface.and_then(|surface| surface.else_branch.as_deref()),
                        source_map,
                    ),
                );
            }
        }
        Stmt::DoBlock { body, .. }
        | Stmt::DoIterative { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::DoUntil { body, .. } => {
            insert_compound_stmt_parts(&mut object, stmt, surface, body, source_map);
        }
        Stmt::Select {
            when_clauses,
            otherwise,
            ..
        } => {
            if let Some(header) = surface.and_then(|surface| surface.header.as_ref()) {
                object.insert("header".to_string(), json!(header));
            }
            object.insert(
                "when_branches".to_string(),
                Value::Array(
                    when_clauses
                        .iter()
                        .enumerate()
                        .map(|(index, clause)| {
                            clause
                                .stmt
                                .as_ref()
                                .map(|branch| {
                                    compact_stmt(
                                        branch,
                                        surface
                                            .and_then(|surface| surface.when_branches.get(index))
                                            .and_then(Option::as_ref),
                                        source_map,
                                    )
                                })
                                .unwrap_or(Value::Null)
                        })
                        .collect(),
                ),
            );
            if let Some(branch) = otherwise {
                object.insert(
                    "otherwise_branch".to_string(),
                    compact_stmt(
                        branch,
                        surface.and_then(|surface| surface.otherwise_branch.as_deref()),
                        source_map,
                    ),
                );
            }
            if let Some(terminator) = surface.and_then(|surface| surface.terminator.as_ref()) {
                object.insert("terminator".to_string(), json!(terminator));
            }
        }
        _ => {}
    }
    Value::Object(object)
}

fn insert_compound_stmt_parts(
    object: &mut Map<String, Value>,
    _stmt: &Stmt,
    surface: Option<&StmtSurface>,
    body: &[Stmt],
    source_map: Option<&SourceMap>,
) {
    if let Some(header) = surface.and_then(|surface| surface.header.as_ref()) {
        object.insert("header".to_string(), json!(header));
    }
    let empty_body = Vec::new();
    let body_surfaces = surface.map_or(&empty_body, |surface| &surface.body);
    object.insert(
        "body".to_string(),
        Value::Array(
            body.iter()
                .enumerate()
                .map(|(index, stmt)| compact_stmt(stmt, body_surfaces.get(index), source_map))
                .collect(),
        ),
    );
    if let Some(terminator) = surface.and_then(|surface| surface.terminator.as_ref()) {
        object.insert("terminator".to_string(), json!(terminator));
    }
}

fn detailed_item(
    item: &ProgramItem,
    surface: Option<&ItemSurface>,
    sources: &SourceDb,
    source_map: Option<&SourceMap>,
) -> Value {
    let mut object = serialized_variant_fields(item);
    match item {
        ProgramItem::DataStep(step) => {
            let body_surfaces = surface.and_then(|surface| match surface {
                ItemSurface::DataStep(surface) => Some(&surface.body),
                _ => None,
            });
            object.insert(
                "body".to_string(),
                Value::Array(
                    step.body
                        .iter()
                        .enumerate()
                        .map(|(index, stmt)| {
                            detailed_stmt(
                                stmt,
                                body_surfaces.and_then(|surfaces| surfaces.get(index)),
                                sources,
                                source_map,
                            )
                        })
                        .collect(),
                ),
            );
        }
        ProgramItem::ProcStep(step) => {
            let body_texts = surface.and_then(|surface| match surface {
                ItemSurface::ProcStep(surface) => Some(&surface.body),
                _ => None,
            });
            let mut body = Map::new();
            match &step.body {
                sast_syntax::ast::ProcBody::Generic(stmts) => {
                    let generic = Value::Array(
                        stmts
                            .iter()
                            .enumerate()
                            .map(|(index, stmt)| {
                                detailed_generic_stmt(
                                    stmt,
                                    body_texts.and_then(|texts| texts.get(index)),
                                    sources,
                                    source_map,
                                )
                            })
                            .collect(),
                    );
                    body.insert("Generic".to_string(), generic);
                }
                sast_syntax::ast::ProcBody::Sql(stmts) => {
                    let sql = Value::Array(
                        stmts
                            .iter()
                            .enumerate()
                            .map(|(index, stmt)| {
                                detailed_sql_stmt(
                                    stmt,
                                    body_texts.and_then(|texts| texts.get(index)),
                                    sources,
                                    source_map,
                                )
                            })
                            .collect(),
                    );
                    body.insert("Sql".to_string(), sql);
                }
            }
            object.insert("body".to_string(), Value::Object(body));
        }
        ProgramItem::MacroDef(def) => {
            let body_surfaces = surface.and_then(|surface| match surface {
                ItemSurface::MacroDef(surface) => Some(&surface.body),
                _ => None,
            });
            object.insert(
                "body".to_string(),
                Value::Array(
                    def.body
                        .iter()
                        .enumerate()
                        .map(|(index, item)| {
                            detailed_item(
                                item,
                                body_surfaces.and_then(|surfaces| surfaces.get(index)),
                                sources,
                                source_map,
                            )
                        })
                        .collect(),
                ),
            );
        }
        _ => {}
    }

    object.insert("kind".to_string(), json!(program_item_kind(item)));
    match surface {
        Some(ItemSurface::DataStep(surface)) if matches!(item, ProgramItem::DataStep(_)) => {
            object.insert("keyword".to_string(), json!(surface.keyword));
            object.insert("header".to_string(), json!(surface.header));
            if let Some(terminator) = &surface.terminator {
                object.insert("terminator".to_string(), json!(terminator));
            }
        }
        Some(ItemSurface::ProcStep(surface)) if matches!(item, ProgramItem::ProcStep(_)) => {
            object.insert("keyword".to_string(), json!(surface.keyword));
            object.insert("header".to_string(), json!(surface.header));
            if let Some(terminator) = &surface.terminator {
                object.insert("terminator".to_string(), json!(terminator));
            } else {
                object.remove("terminator");
            }
        }
        Some(ItemSurface::MacroDef(surface)) if matches!(item, ProgramItem::MacroDef(_)) => {
            object.insert("keyword".to_string(), json!(surface.keyword));
            object.insert("header".to_string(), json!(surface.header));
            if let Some(terminator) = &surface.terminator {
                object.insert("terminator".to_string(), json!(terminator));
            }
        }
        Some(ItemSurface::Other { keyword, text }) => {
            if let Some(keyword) = keyword {
                object.insert("keyword".to_string(), json!(keyword));
            }
            object.insert("text".to_string(), json!(text));
        }
        _ => {}
    }
    object.insert(
        "origin".to_string(),
        origin_json(program_item_span(item), sources, source_map),
    );
    Value::Object(object)
}

fn compact_sql_stmt(
    stmt: &SqlStmt,
    text: Option<&String>,
    source_map: Option<&SourceMap>,
) -> Value {
    let mut object = Map::new();
    object.insert("kind".to_string(), json!(sql_stmt_kind(stmt)));
    let text = text.cloned().unwrap_or_default();
    if let Some(keyword) = sql_text_keyword(&text) {
        object.insert("keyword".to_string(), json!(keyword));
    }
    object.insert("text".to_string(), json!(text));
    match stmt {
        SqlStmt::CreateTable { target, .. }
        | SqlStmt::CreateView { target, .. }
        | SqlStmt::Insert { target, .. }
        | SqlStmt::Update { target, .. }
        | SqlStmt::Delete { target, .. }
        | SqlStmt::AlterTable { target, .. } => {
            object.insert("target".to_string(), json!(target.name.raw));
        }
        SqlStmt::CreateIndex { name, table, .. } => {
            object.insert("target".to_string(), json!(table.name.raw));
            object.insert("index".to_string(), json!(name.raw));
        }
        SqlStmt::Drop { targets, .. } => {
            insert_nonempty_strings(
                &mut object,
                "targets",
                targets.iter().map(|target| target.raw.clone()).collect(),
            );
        }
        _ => {}
    }
    let metadata = collect_sql_compact_metadata(stmt);
    insert_nonempty_strings(&mut object, "tables", metadata.tables);
    insert_nonempty_strings(&mut object, "into_vars", metadata.into_vars);
    add_compact_attribution(&mut object, stmt.span(), source_map);
    Value::Object(object)
}

#[derive(Default)]
struct SqlCompactMetadata {
    tables: Vec<String>,
    seen_tables: BTreeSet<String>,
    into_vars: Vec<String>,
}

impl SqlCompactMetadata {
    fn push_table(&mut self, raw: &str) {
        if self.seen_tables.insert(raw.to_ascii_lowercase()) {
            self.tables.push(raw.to_string());
        }
    }
}

fn collect_sql_compact_metadata(stmt: &SqlStmt) -> SqlCompactMetadata {
    let mut metadata = SqlCompactMetadata::default();
    match stmt {
        SqlStmt::CreateTable { kind, .. } => match kind {
            SqlCreateKind::AsQuery(query) => collect_sql_query_metadata(query, &mut metadata),
            SqlCreateKind::Like(dataset) => metadata.push_table(&dataset.name.raw),
            SqlCreateKind::Columns(_) => {}
        },
        SqlStmt::CreateView { query, .. } | SqlStmt::Select { query, .. } => {
            collect_sql_query_metadata(query, &mut metadata);
        }
        SqlStmt::Insert { source, .. } => match source {
            SqlInsertSource::Query(query) => collect_sql_query_metadata(query, &mut metadata),
            SqlInsertSource::Values(rows) => {
                for row in rows {
                    for expr in row {
                        collect_sql_expr_metadata(expr, &mut metadata);
                    }
                }
            }
            SqlInsertSource::SetClauses(assignments) => {
                for assignment in assignments {
                    collect_sql_expr_metadata(&assignment.value, &mut metadata);
                }
            }
        },
        SqlStmt::Update {
            assignments,
            where_clause,
            ..
        } => {
            for assignment in assignments {
                collect_sql_expr_metadata(&assignment.value, &mut metadata);
            }
            if let Some(expr) = where_clause {
                collect_sql_expr_metadata(expr, &mut metadata);
            }
        }
        SqlStmt::Delete {
            where_clause: Some(expr),
            ..
        } => collect_sql_expr_metadata(expr, &mut metadata),
        SqlStmt::Validate {
            query: Some(query), ..
        } => collect_sql_query_metadata(query, &mut metadata),
        _ => {}
    }
    metadata
}

fn collect_sql_query_metadata(query: &SqlQuery, metadata: &mut SqlCompactMetadata) {
    collect_sql_query_body_metadata(&query.body, metadata);
    for item in &query.order_by {
        collect_sql_expr_metadata(&item.expr, metadata);
    }
}

fn collect_sql_query_body_metadata(body: &SqlQueryBody, metadata: &mut SqlCompactMetadata) {
    match body {
        SqlQueryBody::Select(select) => {
            for target in &select.into {
                let name = if let Some(end) = &target.range_end {
                    format!("{}-{}", target.name.raw, end.raw)
                } else {
                    target.name.raw.clone()
                };
                metadata.into_vars.push(name);
            }
            for table in &select.from {
                collect_sql_table_metadata(table, metadata);
            }
            for item in &select.items {
                if let SqlSelectItem::Expr { expr, .. } = item {
                    collect_sql_expr_metadata(expr, metadata);
                }
            }
            if let Some(expr) = &select.where_clause {
                collect_sql_expr_metadata(expr, metadata);
            }
            for expr in &select.group_by {
                collect_sql_expr_metadata(expr, metadata);
            }
            if let Some(expr) = &select.having {
                collect_sql_expr_metadata(expr, metadata);
            }
        }
        SqlQueryBody::SetOp { left, right, .. } => {
            collect_sql_query_body_metadata(left, metadata);
            collect_sql_query_body_metadata(right, metadata);
        }
    }
}

fn collect_sql_table_metadata(table: &SqlTableRef, metadata: &mut SqlCompactMetadata) {
    match table {
        SqlTableRef::Table { dataset, .. } => metadata.push_table(&dataset.name.raw),
        SqlTableRef::Subquery { query, .. } => collect_sql_query_metadata(query, metadata),
        SqlTableRef::Join {
            left, right, on, ..
        } => {
            collect_sql_table_metadata(left, metadata);
            collect_sql_table_metadata(right, metadata);
            if let Some(expr) = on {
                collect_sql_expr_metadata(expr, metadata);
            }
        }
        SqlTableRef::Connection { .. } => {}
    }
}

fn collect_sql_expr_metadata(expr: &Expr, metadata: &mut SqlCompactMetadata) {
    match expr {
        Expr::Literal { .. }
        | Expr::Var(_)
        | Expr::MacroCall { .. }
        | Expr::Calculated { .. }
        | Expr::Wildcard { .. }
        | Expr::OfVarList { .. }
        | Expr::Omitted { .. }
        | Expr::Error { .. } => {}
        Expr::Unary { operand, .. } => collect_sql_expr_metadata(operand, metadata),
        Expr::Binary { lhs, rhs, .. } => {
            collect_sql_expr_metadata(lhs, metadata);
            collect_sql_expr_metadata(rhs, metadata);
        }
        Expr::In { lhs, items, .. } => {
            collect_sql_expr_metadata(lhs, metadata);
            for item in items {
                collect_sql_expr_metadata(item, metadata);
            }
        }
        Expr::IsNull { lhs, .. } => collect_sql_expr_metadata(lhs, metadata),
        Expr::Between { lhs, low, high, .. } => {
            collect_sql_expr_metadata(lhs, metadata);
            collect_sql_expr_metadata(low, metadata);
            collect_sql_expr_metadata(high, metadata);
        }
        Expr::Distinct { expr, .. } => collect_sql_expr_metadata(expr, metadata),
        Expr::NamedArg { value, .. } => collect_sql_expr_metadata(value, metadata),
        Expr::Subquery { query, .. } | Expr::Exists { query, .. } => {
            collect_sql_query_metadata(query, metadata);
        }
        Expr::Case {
            operand,
            when_clauses,
            else_expr,
            ..
        } => {
            if let Some(operand) = operand {
                collect_sql_expr_metadata(operand, metadata);
            }
            for when in when_clauses {
                collect_sql_expr_metadata(&when.condition, metadata);
                collect_sql_expr_metadata(&when.value, metadata);
            }
            if let Some(else_expr) = else_expr {
                collect_sql_expr_metadata(else_expr, metadata);
            }
        }
        Expr::Call { args, .. } => {
            for arg in args {
                collect_sql_expr_metadata(arg, metadata);
            }
        }
        Expr::Subscript { indices, .. } => {
            for index in indices {
                collect_sql_expr_metadata(index, metadata);
            }
        }
    }
}

fn sql_stmt_kind(stmt: &SqlStmt) -> &'static str {
    match stmt {
        SqlStmt::CreateTable { .. } => "CreateTable",
        SqlStmt::CreateView { .. } => "CreateView",
        SqlStmt::CreateIndex { .. } => "CreateIndex",
        SqlStmt::Select { .. } => "Select",
        SqlStmt::Insert { .. } => "Insert",
        SqlStmt::Update { .. } => "Update",
        SqlStmt::Delete { .. } => "Delete",
        SqlStmt::Drop { .. } => "Drop",
        SqlStmt::AlterTable { .. } => "AlterTable",
        SqlStmt::Reset { .. } => "Reset",
        SqlStmt::Describe { .. } => "Describe",
        SqlStmt::Validate { .. } => "Validate",
        SqlStmt::Connect { .. } => "Connect",
        SqlStmt::Execute { .. } => "Execute",
        SqlStmt::Disconnect { .. } => "Disconnect",
        SqlStmt::Macro(_) => "Macro",
        SqlStmt::Empty { .. } => "Empty",
        SqlStmt::Generic { .. } => "Generic",
        SqlStmt::Error { .. } => "Error",
    }
}

fn sql_text_keyword(text: &str) -> Option<String> {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if let Some(block) = rest.strip_prefix("/*") {
            let end = block.find("*/")?;
            rest = &block[end + 2..];
            continue;
        }
        if rest.starts_with('*') {
            let end = rest.find(';')?;
            rest = &rest[end + 1..];
            continue;
        }
        break;
    }

    let mut chars = rest.char_indices();
    let keyword_end = match chars.next() {
        Some((_, '%')) => chars
            .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || *ch == '_'))
            .map(|(index, _)| index)
            .unwrap_or(rest.len()),
        Some((_, first)) if first.is_ascii_alphabetic() => chars
            .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || *ch == '_'))
            .map(|(index, _)| index)
            .unwrap_or(rest.len()),
        _ => return None,
    };
    Some(rest[..keyword_end].to_string())
}

fn detailed_sql_stmt(
    stmt: &SqlStmt,
    text: Option<&String>,
    sources: &SourceDb,
    source_map: Option<&SourceMap>,
) -> Value {
    let mut object = serialized_variant_fields(stmt);
    if let Some(create_kind) = object.remove("kind") {
        object.insert("create_kind".to_string(), create_kind);
    }
    object.insert("kind".to_string(), json!(sql_stmt_kind(stmt)));
    if let Some(text) = text {
        if let Some(keyword) = sql_text_keyword(text) {
            object.insert("keyword".to_string(), json!(keyword));
        }
        object.insert("text".to_string(), json!(text));
    }
    object.insert(
        "origin".to_string(),
        origin_json(stmt.span(), sources, source_map),
    );
    Value::Object(object)
}

fn detailed_generic_stmt(
    stmt: &sast_syntax::ast::GenericStmt,
    text: Option<&String>,
    sources: &SourceDb,
    source_map: Option<&SourceMap>,
) -> Value {
    let mut object = serialized_struct_fields(stmt);
    object.insert("kind".to_string(), json!("Generic"));
    if let Some(text) = text {
        object.insert("text".to_string(), json!(text));
    }
    object.insert(
        "origin".to_string(),
        origin_json(stmt.span, sources, source_map),
    );
    Value::Object(object)
}

fn detailed_stmt(
    stmt: &Stmt,
    surface: Option<&StmtSurface>,
    sources: &SourceDb,
    source_map: Option<&SourceMap>,
) -> Value {
    let mut object = serialized_variant_fields(stmt);
    match stmt {
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            object.insert(
                "then_branch".to_string(),
                then_branch
                    .as_ref()
                    .map(|branch| {
                        detailed_stmt(
                            branch,
                            surface.and_then(|surface| surface.then_branch.as_deref()),
                            sources,
                            source_map,
                        )
                    })
                    .unwrap_or(Value::Null),
            );
            object.insert(
                "else_branch".to_string(),
                else_branch
                    .as_ref()
                    .map(|branch| {
                        detailed_stmt(
                            branch,
                            surface.and_then(|surface| surface.else_branch.as_deref()),
                            sources,
                            source_map,
                        )
                    })
                    .unwrap_or(Value::Null),
            );
        }
        Stmt::DoBlock { body, .. }
        | Stmt::DoIterative { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::DoUntil { body, .. } => {
            let empty_body = Vec::new();
            let body_surfaces = surface.map_or(&empty_body, |surface| &surface.body);
            object.insert(
                "body".to_string(),
                Value::Array(
                    body.iter()
                        .enumerate()
                        .map(|(index, stmt)| {
                            detailed_stmt(stmt, body_surfaces.get(index), sources, source_map)
                        })
                        .collect(),
                ),
            );
        }
        Stmt::Select {
            when_clauses,
            otherwise,
            ..
        } => {
            object.insert(
                "when_clauses".to_string(),
                Value::Array(
                    when_clauses
                        .iter()
                        .enumerate()
                        .map(|(index, clause)| {
                            let mut clause_object = serialized_struct_fields(clause);
                            clause_object.insert(
                                "stmt".to_string(),
                                clause
                                    .stmt
                                    .as_ref()
                                    .map(|branch| {
                                        detailed_stmt(
                                            branch,
                                            surface
                                                .and_then(|surface| {
                                                    surface.when_branches.get(index)
                                                })
                                                .and_then(Option::as_ref),
                                            sources,
                                            source_map,
                                        )
                                    })
                                    .unwrap_or(Value::Null),
                            );
                            Value::Object(clause_object)
                        })
                        .collect(),
                ),
            );
            object.insert(
                "otherwise".to_string(),
                otherwise
                    .as_ref()
                    .map(|branch| {
                        detailed_stmt(
                            branch,
                            surface.and_then(|surface| surface.otherwise_branch.as_deref()),
                            sources,
                            source_map,
                        )
                    })
                    .unwrap_or(Value::Null),
            );
        }
        Stmt::MacroDef(def) => {
            object.insert(
                "body".to_string(),
                Value::Array(
                    def.body
                        .iter()
                        .map(|item| detailed_item(item, None, sources, source_map))
                        .collect(),
                ),
            );
        }
        _ => {}
    }

    object.insert("kind".to_string(), json!(stmt_kind(stmt)));
    if let Some(surface) = surface {
        if let Some(keyword) = &surface.keyword {
            object.insert("keyword".to_string(), json!(keyword));
        }
        object.insert("text".to_string(), json!(surface.text));
        if let Some(header) = &surface.header {
            object.insert("header".to_string(), json!(header));
        }
        if let Some(terminator) = &surface.terminator {
            object.insert("terminator".to_string(), json!(terminator));
        }
    }
    object.insert(
        "origin".to_string(),
        origin_json(stmt_span(stmt), sources, source_map),
    );
    Value::Object(object)
}

fn serialized_variant_fields<T: Serialize>(value: &T) -> Map<String, Value> {
    let value = serde_json::to_value(value).unwrap_or(Value::Null);
    let Value::Object(outer) = value else {
        return Map::new();
    };
    if outer.len() == 1
        && let Some((_, inner)) = outer.into_iter().next()
        && let Value::Object(inner) = inner
    {
        return inner;
    }
    Map::new()
}

fn serialized_struct_fields<T: Serialize>(value: &T) -> Map<String, Value> {
    match serde_json::to_value(value).unwrap_or(Value::Null) {
        Value::Object(object) => object,
        _ => Map::new(),
    }
}

fn compact_attribution(
    span: TextSpan,
    source_map: Option<&SourceMap>,
) -> (Option<String>, Vec<String>) {
    let Some(source_map) = source_map else {
        return (None, Vec::new());
    };
    let Some(origin) = source_map.resolve_origin(span.range) else {
        return (None, Vec::new());
    };
    let macro_text = origin.format_compact_macro();
    let touched_vars = if macro_text.is_none() {
        origin.touched_vars
    } else {
        Vec::new()
    };
    (macro_text, touched_vars)
}

fn add_compact_attribution(
    object: &mut Map<String, Value>,
    span: TextSpan,
    source_map: Option<&SourceMap>,
) {
    let (macro_text, touched_vars) = compact_attribution(span, source_map);
    if let Some(macro_text) = macro_text {
        object.insert("macro".to_string(), json!(macro_text));
    }
    if !touched_vars.is_empty() {
        object.insert("touched_vars".to_string(), json!(touched_vars));
    }
}

fn origin_json(span: TextSpan, sources: &SourceDb, source_map: Option<&SourceMap>) -> Value {
    let resolved = source_map.and_then(|source_map| source_map.resolve_origin(span.range));
    let origin_span = resolved.as_ref().map_or(span, |origin| origin.origin_span);
    let mut object = site_fields(origin_span, sources);
    object.insert(
        "macro_stack".to_string(),
        json!(
            resolved
                .as_ref()
                .map_or_else(Vec::new, |origin| origin.macro_stack.clone())
        ),
    );
    if let Some(root_call_site) = resolved.as_ref().and_then(|origin| origin.root_call_site) {
        object.insert(
            "root_call_site".to_string(),
            Value::Object(site_fields(root_call_site, sources)),
        );
    }
    if let Some(origin) = &resolved {
        if !origin.touched_vars.is_empty() {
            object.insert("touched_vars".to_string(), json!(origin.touched_vars));
        }
        if !origin.touched_macros.is_empty() {
            object.insert("touched_macros".to_string(), json!(origin.touched_macros));
        }
    }
    Value::Object(object)
}

fn site_fields(span: TextSpan, sources: &SourceDb) -> Map<String, Value> {
    let mut object = Map::new();
    let file = sources.get(span.file_id);
    object.insert(
        "file".to_string(),
        json!(file.map_or_else(
            || format!("<file:{}>", span.file_id.0),
            |file| { file.name().to_string() }
        )),
    );
    let line_col = file.map(|file| file.line_col(span.range.start));
    object.insert(
        "line".to_string(),
        json!(line_col.map_or(1, |pos| pos.line)),
    );
    object.insert(
        "col".to_string(),
        json!(line_col.map_or(1, |pos| pos.col_chars)),
    );
    object
}

fn diagnostics_json(sources: &SourceDb, diagnostics: &[Diagnostic]) -> Value {
    Value::Array(
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic_json(sources, diagnostic))
            .collect(),
    )
}

fn diagnostic_json(sources: &SourceDb, diagnostic: &Diagnostic) -> Value {
    let mut object = Map::new();
    object.insert("code".to_string(), json!(diagnostic.code));
    object.insert(
        "category".to_string(),
        json!(match diagnostic.category {
            DiagnosticCategory::Lex => "lex",
            DiagnosticCategory::Macro => "macro",
            DiagnosticCategory::Syntax => "syntax",
            DiagnosticCategory::Semantic => "semantic",
            DiagnosticCategory::Capability => "capability",
            DiagnosticCategory::Lint => "lint",
        }),
    );
    object.insert(
        "severity".to_string(),
        json!(match diagnostic.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
            Severity::Note => "note",
        }),
    );
    object.insert(
        "origin".to_string(),
        json!(match diagnostic.origin {
            DiagnosticOrigin::Raw => "raw",
            DiagnosticOrigin::Expanded => "expanded",
        }),
    );
    object.insert("message".to_string(), json!(diagnostic.message));
    object.insert(
        "labels".to_string(),
        Value::Array(
            diagnostic
                .labels
                .iter()
                .map(|label| {
                    let mut label_object = Map::new();
                    label_object.insert(
                        "style".to_string(),
                        json!(match label.style {
                            LabelStyle::Primary => "primary",
                            LabelStyle::Secondary => "secondary",
                        }),
                    );
                    let file = sources.get(label.span.file_id);
                    label_object.insert(
                        "file".to_string(),
                        json!(file.map_or_else(
                            || format!("<file:{}>", label.span.file_id.0),
                            |file| file.name().to_string()
                        )),
                    );
                    let line_col = file.map(|file| file.line_col(label.span.range.start));
                    label_object.insert(
                        "line".to_string(),
                        json!(line_col.map_or(1, |pos| pos.line)),
                    );
                    label_object.insert(
                        "col".to_string(),
                        json!(line_col.map_or(1, |pos| pos.col_chars)),
                    );
                    label_object.insert("start".to_string(), json!(label.span.range.start));
                    label_object.insert("end".to_string(), json!(label.span.range.end));
                    label_object.insert("message".to_string(), json!(label.message));
                    Value::Object(label_object)
                })
                .collect(),
        ),
    );
    object.insert("notes".to_string(), json!(diagnostic.notes));
    if let Some(help) = &diagnostic.help {
        object.insert("help".to_string(), json!(help));
    }
    Value::Object(object)
}

fn files_json(sources: &SourceDb) -> Value {
    Value::Array(
        sources
            .iter()
            .map(|file| json!({ "id": file.id().0, "path": file.name() }))
            .collect(),
    )
}

fn strip_span_keys(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("span");
            for value in object.values_mut() {
                strip_span_keys(value);
            }
        }
        Value::Array(values) => {
            for value in values {
                strip_span_keys(value);
            }
        }
        _ => {}
    }
}

fn finish_json(value: Value) -> String {
    let mut out = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    out.push('\n');
    out
}

fn other_surface_parts(surface: Option<&ItemSurface>) -> Option<(Option<String>, String)> {
    match surface {
        Some(ItemSurface::Other { keyword, text }) => Some((keyword.clone(), text.clone())),
        _ => None,
    }
}

fn other_surface_text(surface: Option<&ItemSurface>) -> String {
    other_surface_parts(surface)
        .map(|(_, text)| text)
        .unwrap_or_default()
}

fn insert_nonempty_strings(object: &mut Map<String, Value>, key: &str, values: Vec<String>) {
    if !values.is_empty() {
        object.insert(key.to_string(), json!(values));
    }
}

fn assign_target_text(target: &AssignTarget) -> Option<String> {
    match target {
        AssignTarget::Var(name) => Some(name.raw.clone()),
        AssignTarget::Call { target, .. } => Some(target.raw.clone()),
        AssignTarget::Subscript { target, .. } => Some(target.raw.clone()),
        AssignTarget::Error { .. } => None,
    }
}

fn dataset_list_item_text(item: &DatasetListItem) -> String {
    match item {
        DatasetListItem::Ref(dataset) => dataset.name.raw.clone(),
        DatasetListItem::NumberedRange { start, end, .. } => format!("{}-{}", start.raw, end.raw),
        DatasetListItem::Prefix { prefix, .. } => format!("{}:", prefix.raw),
    }
}

fn var_list_item_text(item: &VarListItem) -> String {
    match item {
        VarListItem::Single(var) => var.raw.clone(),
        VarListItem::NumberedRange { start, end, .. } => format!("{}-{}", start.raw, end.raw),
        VarListItem::NameRange { start, end, .. } => format!("{}--{}", start.raw, end.raw),
        VarListItem::Prefix { prefix, .. } => format!("{}:", prefix.raw),
        VarListItem::Special { raw, .. } => raw.clone(),
    }
}

fn program_item_kind(item: &ProgramItem) -> &'static str {
    match item {
        ProgramItem::DataStep(_) => "DataStep",
        ProgramItem::ProcStep(_) => "ProcStep",
        ProgramItem::MacroDef(_) => "MacroDef",
        ProgramItem::MacroStmt(_) => "MacroStmt",
        ProgramItem::GlobalStmt { .. } => "GlobalStmt",
        ProgramItem::Empty { .. } => "Empty",
        ProgramItem::Error { .. } => "Error",
    }
}

fn program_item_span(item: &ProgramItem) -> TextSpan {
    match item {
        ProgramItem::DataStep(step) => step.span,
        ProgramItem::ProcStep(step) => step.span,
        ProgramItem::MacroDef(def) => def.span,
        ProgramItem::MacroStmt(stmt) => stmt.span,
        ProgramItem::GlobalStmt { span, .. } => *span,
        ProgramItem::Empty { span } | ProgramItem::Error { span } => *span,
    }
}

fn stmt_kind(stmt: &Stmt) -> &'static str {
    match stmt {
        Stmt::Assign { .. } => "Assign",
        Stmt::Sum { .. } => "Sum",
        Stmt::SubsettingIf { .. } => "SubsettingIf",
        Stmt::If { .. } => "If",
        Stmt::DoBlock { .. } => "DoBlock",
        Stmt::DoIterative { .. } => "DoIterative",
        Stmt::DoValueList { .. } => "DoValueList",
        Stmt::DoOver { .. } => "DoOver",
        Stmt::DoWhile { .. } => "DoWhile",
        Stmt::DoUntil { .. } => "DoUntil",
        Stmt::Select { .. } => "Select",
        Stmt::Leave { .. } => "Leave",
        Stmt::Continue { .. } => "Continue",
        Stmt::Set { .. } => "Set",
        Stmt::Merge { .. } => "Merge",
        Stmt::Modify { .. } => "Modify",
        Stmt::Where { .. } => "Where",
        Stmt::By { .. } => "By",
        Stmt::Output { .. } => "Output",
        Stmt::Delete { .. } => "Delete",
        Stmt::Stop { .. } => "Stop",
        Stmt::Abort { .. } => "Abort",
        Stmt::Goto { .. } => "Goto",
        Stmt::Link { .. } => "Link",
        Stmt::Return { .. } => "Return",
        Stmt::Replace { .. } => "Replace",
        Stmt::Remove { .. } => "Remove",
        Stmt::ErrorStmt { .. } => "ErrorStmt",
        Stmt::List { .. } => "List",
        Stmt::Lostcard { .. } => "Lostcard",
        Stmt::Run { .. } => "Run",
        Stmt::Keep { .. } => "Keep",
        Stmt::Drop { .. } => "Drop",
        Stmt::Rename { .. } => "Rename",
        Stmt::Retain { .. } => "Retain",
        Stmt::Array { .. } => "Array",
        Stmt::Label { .. } => "Label",
        Stmt::Format { .. } => "Format",
        Stmt::Informat { .. } => "Informat",
        Stmt::Length { .. } => "Length",
        Stmt::Attrib { .. } => "Attrib",
        Stmt::Call { .. } => "Call",
        Stmt::Input { .. } => "Input",
        Stmt::Put { .. } => "Put",
        Stmt::File { .. } => "File",
        Stmt::Infile { .. } => "Infile",
        Stmt::Datalines { .. } => "Datalines",
        Stmt::Macro(_) => "Macro",
        Stmt::MacroDef(_) => "MacroDef",
        Stmt::Empty { .. } => "Empty",
        Stmt::Error { .. } => "Error",
    }
}

fn stmt_span(stmt: &Stmt) -> TextSpan {
    match stmt {
        Stmt::Assign { span, .. }
        | Stmt::Sum { span, .. }
        | Stmt::SubsettingIf { span, .. }
        | Stmt::If { span, .. }
        | Stmt::DoBlock { span, .. }
        | Stmt::DoIterative { span, .. }
        | Stmt::DoValueList { span, .. }
        | Stmt::DoOver { span, .. }
        | Stmt::DoWhile { span, .. }
        | Stmt::DoUntil { span, .. }
        | Stmt::Select { span, .. }
        | Stmt::Leave { span }
        | Stmt::Continue { span }
        | Stmt::Set { span, .. }
        | Stmt::Merge { span, .. }
        | Stmt::Modify { span, .. }
        | Stmt::Where { span, .. }
        | Stmt::By { span, .. }
        | Stmt::Output { span, .. }
        | Stmt::Delete { span }
        | Stmt::Stop { span }
        | Stmt::Abort { span, .. }
        | Stmt::Goto { span, .. }
        | Stmt::Link { span, .. }
        | Stmt::Return { span }
        | Stmt::Replace { span, .. }
        | Stmt::Remove { span, .. }
        | Stmt::ErrorStmt { span, .. }
        | Stmt::List { span, .. }
        | Stmt::Lostcard { span }
        | Stmt::Run { span }
        | Stmt::Keep { span, .. }
        | Stmt::Drop { span, .. }
        | Stmt::Rename { span, .. }
        | Stmt::Retain { span, .. }
        | Stmt::Array { span, .. }
        | Stmt::Label { span, .. }
        | Stmt::Format { span, .. }
        | Stmt::Informat { span, .. }
        | Stmt::Length { span, .. }
        | Stmt::Attrib { span, .. }
        | Stmt::Call { span, .. }
        | Stmt::Input { span, .. }
        | Stmt::Put { span, .. }
        | Stmt::File { span, .. }
        | Stmt::Infile { span, .. }
        | Stmt::Datalines { span, .. }
        | Stmt::Empty { span }
        | Stmt::Error { span } => *span,
        Stmt::Macro(stmt) => stmt.span,
        Stmt::MacroDef(def) => def.span,
    }
}
