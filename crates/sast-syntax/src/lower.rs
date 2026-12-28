use sast_source::{FileId, TextRange, TextSpan};

use crate::ast::*;
use crate::cst::{
    self, DatasetOptionCst, DoKindCst, ExprCst, FormatLiteralCst, NameCst, NamePartCst,
    ProgramItemCst, RetainElementCst, StmtCst,
};
use crate::parser::stmt::{RenameSpecTokens, rename_spec_end_tokens, strip_outer_parens};
use crate::token::{Token, TokenKind};

pub fn lower_program(cst: &crate::cst::ProgramCst) -> Program {
    let lowerer = Lowerer {
        file_id: cst.file_id,
        source: &cst.source,
    };
    let items = cst
        .items
        .iter()
        .map(|item| lowerer.lower_program_item(item))
        .collect();
    Program {
        file_id: cst.file_id,
        items,
        span: TextSpan::raw(cst.file_id, TextRange::new(0, cst.source.len() as u32)),
    }
}

pub fn lower_expression(cst: &crate::cst::ExprRootCst) -> Expr {
    let lowerer = Lowerer {
        file_id: cst.file_id,
        source: &cst.source,
    };
    lowerer.lower_expr(&cst.expr)
}

struct StaticRenameRange {
    prefix: String,
    start: u64,
    end: u64,
    width: usize,
}

struct NumberedName {
    prefix: String,
    number: u64,
    width: usize,
}

fn single_ident_token(tokens: &[Token], start: usize, end: usize) -> Option<&Token> {
    if end - start == 1 && tokens[start].kind == TokenKind::Ident {
        Some(&tokens[start])
    } else {
        None
    }
}

fn split_numbered_name(text: &str) -> Option<NumberedName> {
    let width = text
        .bytes()
        .rev()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if width == 0 {
        return None;
    }
    let split = text.len() - width;
    let number = text[split..].parse().ok()?;
    Some(NumberedName {
        prefix: text[..split].to_string(),
        number,
        width,
    })
}

fn format_numbered_name(prefix: &str, number: u64, width: usize) -> String {
    format!("{prefix}{number:0width$}")
}

struct Lowerer<'a> {
    file_id: FileId,
    source: &'a str,
}

impl<'a> Lowerer<'a> {
    fn token_span(&self, token: &Token) -> TextSpan {
        TextSpan::raw(self.file_id, token.range)
    }

    fn empty_span(&self) -> TextSpan {
        TextSpan::raw(self.file_id, TextRange::empty(0))
    }

    fn span_tokens(&self, tokens: &[Token]) -> TextSpan {
        let Some(first) = tokens.first() else {
            return self.empty_span();
        };
        let Some(last) = tokens.last() else {
            return self.empty_span();
        };
        TextSpan::raw(
            self.file_id,
            TextRange::new(first.range.start, last.range.end),
        )
    }

    fn raw_tokens(&self, tokens: &[Token]) -> String {
        let Some(first) = tokens.first() else {
            return String::new();
        };
        let Some(last) = tokens.last() else {
            return String::new();
        };
        self.source
            .get(first.range.start as usize..last.range.end as usize)
            .unwrap_or_default()
            .to_string()
    }

    fn compact_tokens(&self, tokens: &[Token]) -> String {
        tokens.iter().map(|token| token.text(self.source)).collect()
    }

    fn ident(&self, token: &Token) -> Ident {
        let raw = token.text(self.source).to_string();
        Ident {
            normalized: raw.to_ascii_lowercase(),
            raw,
            span: self.token_span(token),
        }
    }

    fn fallback_ident(&self, raw: &str, span: TextSpan) -> Ident {
        Ident {
            raw: raw.to_string(),
            normalized: raw.to_ascii_lowercase(),
            span,
        }
    }

    fn lower_name(&self, name: &NameCst) -> DottedName {
        let mut parts = Vec::new();
        let mut has_macro = false;
        let mut start = None;
        let mut end = None;
        for part in &name.parts {
            match part {
                NamePartCst::Ident(token) => {
                    start.get_or_insert(token.range.start);
                    end = Some(token.range.end);
                    parts.push(self.ident(token));
                }
                NamePartCst::Dot(token) => {
                    start.get_or_insert(token.range.start);
                    end = Some(token.range.end);
                }
                NamePartCst::MacroVar(macro_var) => {
                    has_macro = true;
                    if let (Some(first), Some(last)) =
                        (macro_var.tokens.first(), macro_var.tokens.last())
                    {
                        start.get_or_insert(first.range.start);
                        end = Some(last.range.end);
                        let raw = macro_var
                            .tokens
                            .iter()
                            .map(|token| token.text(self.source))
                            .collect::<String>();
                        let span = TextSpan::raw(
                            self.file_id,
                            TextRange::new(first.range.start, last.range.end),
                        );
                        parts.push(Ident {
                            normalized: raw.to_ascii_lowercase(),
                            raw,
                            span,
                        });
                    }
                }
            }
        }
        let (start, end) = match (start, end) {
            (Some(start), Some(end)) => (start, end),
            _ => (0, 0),
        };
        let span = TextSpan::raw(self.file_id, TextRange::new(start, end));
        let raw = self
            .source
            .get(start as usize..end as usize)
            .unwrap_or_default()
            .to_string();
        DottedName {
            raw,
            parts,
            has_macro,
            span,
        }
    }

    fn lower_program_item(&self, item: &ProgramItemCst) -> ProgramItem {
        match item {
            ProgramItemCst::DataStep(node) => ProgramItem::DataStep(self.lower_data_step(node)),
            ProgramItemCst::ProcStep(node) => ProgramItem::ProcStep(self.lower_proc_step(node)),
            ProgramItemCst::MacroDef(node) => ProgramItem::MacroDef(self.lower_macro_def(node)),
            ProgramItemCst::MacroStmt(node) => ProgramItem::MacroStmt(self.lower_macro_stmt(node)),
            ProgramItemCst::GlobalStmt(node) => {
                let keyword = node
                    .tokens
                    .first()
                    .filter(|token| token.kind == TokenKind::Ident)
                    .map(|token| self.ident(token));
                ProgramItem::GlobalStmt {
                    keyword,
                    raw_text: self.raw_tokens(&node.tokens),
                    span: self.span_tokens(&node.tokens),
                }
            }
            ProgramItemCst::Empty(token) => ProgramItem::Empty {
                span: self.token_span(token),
            },
            ProgramItemCst::Error(node) => ProgramItem::Error {
                span: self.span_tokens(&node.tokens),
            },
        }
    }

    fn lower_sql_stmt(&self, stmt: &cst::SqlStmtCst) -> SqlStmt {
        match stmt {
            cst::SqlStmtCst::CreateTable {
                target,
                kind,
                tokens,
            } => SqlStmt::CreateTable {
                target: self.lower_dataset_ref(target),
                kind: self.lower_sql_create_kind(kind),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::CreateView {
                target,
                query,
                tokens,
            } => SqlStmt::CreateView {
                target: self.lower_dataset_ref(target),
                query: Box::new(self.lower_sql_query(query)),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::CreateIndex {
                unique,
                name,
                table,
                columns,
                tokens,
            } => SqlStmt::CreateIndex {
                unique: *unique,
                name: self.ident(name),
                table: self.lower_dataset_ref(table),
                columns: columns.iter().map(|column| self.ident(column)).collect(),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Select { query, tokens } => SqlStmt::Select {
                query: Box::new(self.lower_sql_query(query)),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Insert {
                target,
                columns,
                source,
                tokens,
            } => SqlStmt::Insert {
                target: self.lower_dataset_ref(target),
                columns: columns.iter().map(|column| self.ident(column)).collect(),
                source: self.lower_sql_insert_source(source),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Update {
                target,
                alias,
                assignments,
                where_clause,
                tokens,
            } => SqlStmt::Update {
                target: self.lower_dataset_ref(target),
                alias: alias.as_ref().map(|token| self.ident(token)),
                assignments: assignments
                    .iter()
                    .map(|assignment| self.lower_sql_assignment(assignment))
                    .collect(),
                where_clause: where_clause.as_ref().map(|expr| self.lower_expr(expr)),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Delete {
                target,
                alias,
                where_clause,
                tokens,
            } => SqlStmt::Delete {
                target: self.lower_dataset_ref(target),
                alias: alias.as_ref().map(|token| self.ident(token)),
                where_clause: where_clause.as_ref().map(|expr| self.lower_expr(expr)),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Drop {
                object_kind,
                targets,
                tokens,
            } => SqlStmt::Drop {
                object_kind: match object_kind.text(self.source).to_ascii_lowercase().as_str() {
                    "view" => SqlObjectKind::View,
                    "index" => SqlObjectKind::Index,
                    _ => SqlObjectKind::Table,
                },
                targets: targets
                    .iter()
                    .map(|target| self.lower_name(target))
                    .collect(),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::AlterTable { target, tokens } => SqlStmt::AlterTable {
                target: self.lower_dataset_ref(target),
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Reset { tokens } => SqlStmt::Reset {
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Describe { tokens } => SqlStmt::Describe {
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Validate { query, tokens } => SqlStmt::Validate {
                query: query
                    .as_ref()
                    .map(|query| Box::new(self.lower_sql_query(query))),
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Connect {
                dbms,
                alias,
                tokens,
            } => SqlStmt::Connect {
                dbms: dbms.as_ref().map(|token| self.ident(token)),
                alias: alias.as_ref().map(|token| self.ident(token)),
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Execute { by_alias, tokens } => SqlStmt::Execute {
                by_alias: by_alias.as_ref().map(|token| self.ident(token)),
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Disconnect { alias, tokens } => SqlStmt::Disconnect {
                alias: alias.as_ref().map(|token| self.ident(token)),
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Macro { stmt, .. } => SqlStmt::Macro(self.lower_macro_stmt(stmt)),
            cst::SqlStmtCst::Empty { tokens } => SqlStmt::Empty {
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Generic { keyword, tokens } => SqlStmt::Generic {
                keyword: keyword.as_ref().map(|token| self.ident(token)),
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlStmtCst::Error { tokens } => SqlStmt::Error {
                span: self.span_tokens(tokens),
            },
        }
    }

    fn lower_sql_create_kind(&self, kind: &cst::SqlCreateKindCst) -> SqlCreateKind {
        match kind {
            cst::SqlCreateKindCst::AsQuery { query, .. } => {
                SqlCreateKind::AsQuery(Box::new(self.lower_sql_query(query)))
            }
            cst::SqlCreateKindCst::Columns { columns, .. } => SqlCreateKind::Columns(
                columns
                    .iter()
                    .map(|column| SqlColumnDef {
                        name: self.ident(&column.name),
                        data_type: self.raw_tokens(&column.type_tokens),
                        raw_text: self.raw_tokens(&column.tokens),
                        span: self.span_tokens(&column.tokens),
                    })
                    .collect(),
            ),
            cst::SqlCreateKindCst::Like { dataset, .. } => {
                SqlCreateKind::Like(self.lower_dataset_ref(dataset))
            }
        }
    }

    fn lower_sql_insert_source(&self, source: &cst::SqlInsertSourceCst) -> SqlInsertSource {
        match source {
            cst::SqlInsertSourceCst::Query { query, .. } => {
                SqlInsertSource::Query(Box::new(self.lower_sql_query(query)))
            }
            cst::SqlInsertSourceCst::Values { rows, .. } => SqlInsertSource::Values(
                rows.iter()
                    .map(|row| row.iter().map(|expr| self.lower_expr(expr)).collect())
                    .collect(),
            ),
            cst::SqlInsertSourceCst::SetClauses { assignments, .. } => SqlInsertSource::SetClauses(
                assignments
                    .iter()
                    .map(|assignment| self.lower_sql_assignment(assignment))
                    .collect(),
            ),
        }
    }

    fn lower_sql_assignment(&self, assignment: &cst::SqlAssignmentCst) -> SqlAssignment {
        SqlAssignment {
            target: self.lower_name(&assignment.target),
            value: self.lower_expr(&assignment.value),
            span: self.span_tokens(&assignment.tokens),
        }
    }

    fn lower_sql_query(&self, query: &cst::SqlQueryCst) -> SqlQuery {
        SqlQuery {
            body: self.lower_sql_query_body(&query.body),
            order_by: query
                .order_by
                .iter()
                .map(|item| SqlOrderByItem {
                    expr: self.lower_expr(&item.expr),
                    descending: item.descending,
                    span: self.span_tokens(&item.tokens),
                })
                .collect(),
            span: self.span_tokens(&query.tokens),
        }
    }

    fn lower_sql_query_body(&self, body: &cst::SqlQueryBodyCst) -> SqlQueryBody {
        match body {
            cst::SqlQueryBodyCst::Select(select) => {
                SqlQueryBody::Select(self.lower_sql_select(select))
            }
            cst::SqlQueryBodyCst::SetOp {
                op,
                outer_kw,
                all_kw,
                corr_kw,
                left,
                right,
                tokens,
            } => {
                let op = if outer_kw.is_some() {
                    SqlSetOp::OuterUnion
                } else {
                    match op.text(self.source).to_ascii_lowercase().as_str() {
                        "intersect" => SqlSetOp::Intersect,
                        "except" => SqlSetOp::Except,
                        _ => SqlSetOp::Union,
                    }
                };
                SqlQueryBody::SetOp {
                    op,
                    all: all_kw.is_some(),
                    corr: corr_kw.is_some(),
                    left: Box::new(self.lower_sql_query_body(left)),
                    right: Box::new(self.lower_sql_query_body(right)),
                    span: self.span_tokens(tokens),
                }
            }
        }
    }

    fn lower_sql_select(&self, select: &cst::SqlSelectCst) -> SqlSelect {
        SqlSelect {
            distinct: select.distinct_kw.is_some(),
            items: select
                .items
                .iter()
                .map(|item| self.lower_sql_select_item(item))
                .collect(),
            into: select
                .into
                .iter()
                .map(|target| self.lower_sql_into_target(target))
                .collect(),
            from: select
                .from
                .iter()
                .map(|table| self.lower_sql_table_ref(table))
                .collect(),
            where_clause: select
                .where_clause
                .as_ref()
                .map(|expr| self.lower_expr(expr)),
            group_by: select
                .group_by
                .iter()
                .map(|expr| self.lower_expr(expr))
                .collect(),
            having: select.having.as_ref().map(|expr| self.lower_expr(expr)),
            span: self.span_tokens(&select.tokens),
        }
    }

    fn lower_sql_select_item(&self, item: &cst::SqlSelectItemCst) -> SqlSelectItem {
        match item {
            cst::SqlSelectItemCst::Wildcard { qualifier, tokens } => SqlSelectItem::Wildcard {
                qualifier: qualifier.as_ref().map(|name| self.lower_name(name)),
                span: self.span_tokens(tokens),
            },
            cst::SqlSelectItemCst::Expr {
                expr,
                alias,
                modifiers,
                tokens,
            } => SqlSelectItem::Expr {
                expr: self.lower_expr(expr),
                alias: alias.as_ref().map(|token| self.ident(token)),
                modifiers: modifiers
                    .iter()
                    .map(|modifier| self.compact_tokens(modifier))
                    .collect(),
                span: self.span_tokens(tokens),
            },
        }
    }

    fn lower_sql_into_target(&self, target: &cst::SqlIntoTargetCst) -> SqlIntoTarget {
        SqlIntoTarget {
            name: self.ident(&target.name),
            range_end: target.range_end.as_ref().map(|token| self.ident(token)),
            separated_by: (!target.separated_by_tokens.is_empty())
                .then(|| self.raw_tokens(&target.separated_by_tokens)),
            trimmed: target.trimmed,
            span: self.span_tokens(&target.tokens),
        }
    }

    fn lower_sql_table_ref(&self, table: &cst::SqlTableRefCst) -> SqlTableRef {
        match table {
            cst::SqlTableRefCst::Table {
                dataset,
                alias,
                tokens,
            } => SqlTableRef::Table {
                dataset: self.lower_dataset_ref(dataset),
                alias: alias.as_ref().map(|token| self.ident(token)),
                span: self.span_tokens(tokens),
            },
            cst::SqlTableRefCst::Subquery {
                query,
                alias,
                tokens,
            } => SqlTableRef::Subquery {
                query: Box::new(self.lower_sql_query(query)),
                alias: alias.as_ref().map(|token| self.ident(token)),
                span: self.span_tokens(tokens),
            },
            cst::SqlTableRefCst::Connection {
                dbms_or_alias,
                alias,
                tokens,
            } => SqlTableRef::Connection {
                dbms_or_alias: dbms_or_alias.as_ref().map(|token| self.ident(token)),
                alias: alias.as_ref().map(|token| self.ident(token)),
                raw_text: self.raw_tokens(tokens),
                span: self.span_tokens(tokens),
            },
            cst::SqlTableRefCst::Join {
                left,
                kind,
                right,
                on,
                tokens,
            } => {
                let kind = match kind {
                    cst::SqlJoinKindCst::Inner => SqlJoinKind::Inner,
                    cst::SqlJoinKindCst::Left => SqlJoinKind::Left,
                    cst::SqlJoinKindCst::Right => SqlJoinKind::Right,
                    cst::SqlJoinKindCst::Full => SqlJoinKind::Full,
                    cst::SqlJoinKindCst::Cross => SqlJoinKind::Cross,
                    cst::SqlJoinKindCst::Natural => SqlJoinKind::Natural,
                };
                SqlTableRef::Join {
                    left: Box::new(self.lower_sql_table_ref(left)),
                    kind,
                    right: Box::new(self.lower_sql_table_ref(right)),
                    on: on.as_ref().map(|expr| self.lower_expr(expr)),
                    span: self.span_tokens(tokens),
                }
            }
        }
    }

    fn lower_data_step(&self, node: &cst::DataStepCst) -> DataStep {
        DataStep {
            outputs: node
                .datasets
                .iter()
                .map(|dataset| self.lower_dataset_ref(dataset))
                .collect(),
            body: node.body.iter().map(|stmt| self.lower_stmt(stmt)).collect(),
            has_run: node.run_kw.is_some(),
            span: self.span_tokens(&node.tokens),
        }
    }

    fn lower_proc_step(&self, node: &cst::ProcStepCst) -> ProcStep {
        let body = match &node.body {
            cst::ProcBodyCst::Generic(statements) => ProcBody::Generic(
                statements
                    .iter()
                    .map(|stmt| GenericStmt {
                        raw_text: self.raw_tokens(&stmt.tokens),
                        span: self.span_tokens(&stmt.tokens),
                    })
                    .collect(),
            ),
            cst::ProcBodyCst::Sql(statements) => ProcBody::Sql(
                statements
                    .iter()
                    .map(|stmt| self.lower_sql_stmt(stmt))
                    .collect(),
            ),
        };
        ProcStep {
            name: node.name.as_ref().map(|token| self.ident(token)),
            header_text: self.raw_tokens(&node.header_tokens),
            body,
            terminator: node
                .terminator
                .as_ref()
                .map(|terminator| self.ident(&terminator.keyword)),
            span: self.span_tokens(&node.tokens),
        }
    }

    fn lower_dataset_ref(&self, node: &cst::DatasetRefCst) -> DatasetRef {
        let options = node
            .options
            .as_ref()
            .map(|options| {
                options
                    .options
                    .iter()
                    .map(|option| self.lower_dataset_option(option))
                    .collect()
            })
            .unwrap_or_default();
        DatasetRef {
            name: self.lower_name(&node.name),
            options,
            span: self.span_tokens(&node.tokens),
        }
    }

    fn lower_dataset_option(&self, node: &DatasetOptionCst) -> DatasetOption {
        let span = self.span_tokens(&node.tokens);
        let keyword = node.name.text(self.source).to_ascii_lowercase();
        let idents = node
            .value_tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Ident)
            .map(|token| self.ident(token))
            .collect::<Vec<_>>();
        match keyword.as_str() {
            "in" => DatasetOption::In {
                var: idents
                    .first()
                    .cloned()
                    .unwrap_or_else(|| self.fallback_ident("", span)),
                span,
            },
            "keep" => DatasetOption::Keep {
                items: self.lower_var_list_items(&node.value_tokens),
                span,
            },
            "drop" => DatasetOption::Drop {
                items: self.lower_var_list_items(&node.value_tokens),
                span,
            },
            "rename" => DatasetOption::Rename {
                pairs: self.lower_rename_pairs(strip_outer_parens(&node.value_tokens)),
                span,
            },
            "where" => DatasetOption::Where {
                expr: node
                    .where_expr
                    .as_ref()
                    .map(|expr| self.lower_expr(expr))
                    .unwrap_or(Expr::Error {
                        span: self.empty_span(),
                    }),
                span,
            },
            "firstobs" => DatasetOption::FirstObs {
                value: self.compact_tokens(&node.value_tokens),
                span,
            },
            "obs" => DatasetOption::Obs {
                value: self.compact_tokens(&node.value_tokens),
                span,
            },
            "label" => DatasetOption::Label {
                value: self.compact_tokens(&node.value_tokens),
                span,
            },
            _ => DatasetOption::Unknown {
                name: self.ident(&node.name),
                raw_value: self.raw_tokens(&node.value_tokens),
                span,
            },
        }
    }

    fn lower_rename_pairs(&self, tokens: &[Token]) -> Vec<RenamePair> {
        let mut pairs = Vec::new();
        let mut index = 0;
        while index < tokens.len() {
            let Some(old_spec) = rename_spec_end_tokens(tokens, index) else {
                break;
            };
            if tokens
                .get(old_spec.end)
                .is_none_or(|token| token.kind != TokenKind::Eq)
            {
                break;
            }
            let Some(new_spec) = rename_spec_end_tokens(tokens, old_spec.end + 1) else {
                break;
            };
            let pair_span = self.span_tokens(&tokens[index..new_spec.end]);

            if old_spec.is_range && new_spec.is_range {
                let old_range = self.static_rename_range(tokens, old_spec);
                let new_range = self.static_rename_range(tokens, new_spec);
                if let (Some(old_range), Some(new_range)) = (old_range, new_range) {
                    let width = old_range.end - old_range.start;
                    if width == new_range.end - new_range.start && width < 1024 {
                        let count = width + 1;
                        let old_span = self.span_tokens(&tokens[old_spec.start..old_spec.end]);
                        let new_span = self.span_tokens(&tokens[new_spec.start..new_spec.end]);
                        for offset in 0..count {
                            let old = self.fallback_ident(
                                &format_numbered_name(
                                    &old_range.prefix,
                                    old_range.start + offset,
                                    old_range.width,
                                ),
                                old_span,
                            );
                            let new = self.fallback_ident(
                                &format_numbered_name(
                                    &new_range.prefix,
                                    new_range.start + offset,
                                    new_range.width,
                                ),
                                new_span,
                            );
                            pairs.push(RenamePair {
                                old,
                                new,
                                span: pair_span,
                            });
                        }
                        index = new_spec.end;
                        continue;
                    }
                }
            }

            let old = self.ident_from_rename_spec(tokens, old_spec);
            let new = self.ident_from_rename_spec(tokens, new_spec);
            pairs.push(RenamePair {
                old,
                new,
                span: pair_span,
            });
            index = new_spec.end;
        }
        pairs
    }

    fn ident_from_rename_spec(&self, tokens: &[Token], spec: RenameSpecTokens) -> Ident {
        let slice = &tokens[spec.start..spec.end];
        if slice.len() == 1 {
            return self.ident(&slice[0]);
        }
        let span = self.span_tokens(slice);
        let raw = if spec.is_range {
            self.raw_tokens(slice)
        } else {
            self.compact_tokens(slice)
        };
        self.fallback_ident(&raw, span)
    }

    fn static_rename_range(
        &self,
        tokens: &[Token],
        spec: RenameSpecTokens,
    ) -> Option<StaticRenameRange> {
        let second_start = spec.second_start?;
        let start_token = single_ident_token(tokens, spec.start, spec.first_end)?;
        let end_token = single_ident_token(tokens, second_start, spec.end)?;
        let start = split_numbered_name(start_token.text(self.source))?;
        let end = split_numbered_name(end_token.text(self.source))?;
        if !start.prefix.eq_ignore_ascii_case(&end.prefix) || start.number > end.number {
            return None;
        }
        Some(StaticRenameRange {
            prefix: start.prefix,
            start: start.number,
            end: end.number,
            width: start.width,
        })
    }

    fn lower_stmt(&self, stmt: &StmtCst) -> Stmt {
        match stmt {
            StmtCst::Assign(node) => Stmt::Assign {
                target: self.lower_assign_target(&node.target),
                value: self.lower_expr(&node.value),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Sum(node) => Stmt::Sum {
                target: self.expr_as_name(&node.target),
                value: self.lower_expr(&node.value),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::SubsettingIf(node) => Stmt::SubsettingIf {
                condition: self.lower_expr(&node.condition),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::If(node) => Stmt::If {
                condition: self.lower_expr(&node.condition),
                then_branch: node
                    .then_branch
                    .as_ref()
                    .map(|stmt| Box::new(self.lower_stmt(stmt))),
                else_branch: node
                    .else_branch
                    .as_ref()
                    .map(|stmt| Box::new(self.lower_stmt(stmt))),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Do(node) => self.lower_do_stmt(node),
            StmtCst::Select(node) => Stmt::Select {
                expr: node.expr.as_ref().map(|expr| self.lower_expr(expr)),
                when_clauses: node
                    .when_clauses
                    .iter()
                    .map(|clause| SelectWhen {
                        conditions: clause
                            .conditions
                            .iter()
                            .map(|item| self.lower_expr(&item.item))
                            .collect(),
                        stmt: clause
                            .stmt
                            .as_ref()
                            .map(|stmt| Box::new(self.lower_stmt(stmt))),
                        span: self.span_tokens(&clause.tokens),
                    })
                    .collect(),
                otherwise: node
                    .otherwise
                    .as_ref()
                    .and_then(|clause| clause.stmt.as_ref())
                    .map(|stmt| Box::new(self.lower_stmt(stmt))),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Leave(node) => Stmt::Leave {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Continue(node) => Stmt::Continue {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Set(node) => {
                let (end_var, indsname_var) = self.lower_dataset_io_vars(&node.tokens);
                Stmt::Set {
                    datasets: node
                        .datasets
                        .iter()
                        .map(|dataset| self.lower_dataset_list_item(dataset))
                        .collect(),
                    end_var,
                    indsname_var,
                    span: self.span_tokens(&node.tokens),
                }
            }
            StmtCst::Merge(node) => {
                let (end_var, indsname_var) = self.lower_dataset_io_vars(&node.tokens);
                Stmt::Merge {
                    datasets: node
                        .datasets
                        .iter()
                        .map(|dataset| self.lower_dataset_list_item(dataset))
                        .collect(),
                    end_var,
                    indsname_var,
                    span: self.span_tokens(&node.tokens),
                }
            }
            StmtCst::Modify(node) => {
                let (end_var, _) = self.lower_dataset_io_vars(&node.tokens);
                Stmt::Modify {
                    datasets: node
                        .datasets
                        .iter()
                        .map(|dataset| self.lower_dataset_list_item(dataset))
                        .collect(),
                    end_var,
                    span: self.span_tokens(&node.tokens),
                }
            }
            StmtCst::Where(node) => Stmt::Where {
                condition: self.lower_expr(&node.condition),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::By(node) => Stmt::By {
                items: self.lower_by_items(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Output(node) => Stmt::Output {
                targets: node
                    .targets
                    .iter()
                    .map(|target| self.lower_dataset_ref(target))
                    .collect(),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Delete(node) => Stmt::Delete {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Stop(node) => Stmt::Stop {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Abort(node) => Stmt::Abort {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Goto(node) => {
                let skip =
                    usize::from(node.keyword.text(self.source).eq_ignore_ascii_case("go")) + 1;
                Stmt::Goto {
                    target: self.simple_stmt_target_ident(node, skip),
                    raw_text: self.raw_tokens(&node.tokens),
                    span: self.span_tokens(&node.tokens),
                }
            }
            StmtCst::Link(node) => Stmt::Link {
                target: self.simple_stmt_target_ident(node, 1),
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Return(node) => Stmt::Return {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Replace(node) => Stmt::Replace {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Remove(node) => Stmt::Remove {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::ErrorStmt(node) => Stmt::ErrorStmt {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::List(node) => Stmt::List {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Lostcard(node) => Stmt::Lostcard {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Run(node) => Stmt::Run {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Keep(node) => Stmt::Keep {
                items: self.lower_var_list_items(&node.tokens[1..]),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Drop(node) => Stmt::Drop {
                items: self.lower_var_list_items(&node.tokens[1..]),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Rename(node) => {
                let payload_end = node
                    .tokens
                    .len()
                    .saturating_sub(usize::from(node.semi.is_some()));
                Stmt::Rename {
                    pairs: self.lower_rename_pairs(&node.tokens[1..payload_end]),
                    span: self.span_tokens(&node.tokens),
                }
            }
            StmtCst::Retain(node) => Stmt::Retain {
                items: self.lower_retain_items(node),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Array(node) => self.lower_array_stmt(node),
            StmtCst::Label(node) => Stmt::Label {
                pairs: self.lower_label_pairs(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Format(node) => Stmt::Format {
                formats: node
                    .formats
                    .iter()
                    .map(|format| self.format_text(format))
                    .collect(),
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Informat(node) => Stmt::Informat {
                formats: node
                    .formats
                    .iter()
                    .map(|format| self.format_text(format))
                    .collect(),
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Length(node) => Stmt::Length {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Attrib(node) => Stmt::Attrib {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Call(node) => Stmt::Call {
                routine: self.lower_name(&node.routine),
                args: node
                    .args
                    .iter()
                    .map(|arg| self.lower_expr(&arg.item))
                    .collect(),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Input(node) => Stmt::Input {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Put(node) => Stmt::Put {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::File(node) => Stmt::File {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Infile(node) => Stmt::Infile {
                raw_text: self.raw_tokens(&node.tokens),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Datalines(node) => Stmt::Datalines {
                is_cards4: node
                    .keyword
                    .text(self.source)
                    .eq_ignore_ascii_case("cards4")
                    || node
                        .keyword
                        .text(self.source)
                        .eq_ignore_ascii_case("datalines4"),
                payload: node
                    .payload
                    .as_ref()
                    .map(|token| token.text(self.source).to_string())
                    .unwrap_or_default(),
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Macro(node) => Stmt::Macro(self.lower_macro_stmt(node)),
            StmtCst::MacroDef(node) => Stmt::MacroDef(self.lower_macro_def(node)),
            StmtCst::Empty(token) => Stmt::Empty {
                span: self.token_span(token),
            },
            StmtCst::Generic(node) => Stmt::Error {
                span: self.span_tokens(&node.tokens),
            },
            StmtCst::Error(node) => Stmt::Error {
                span: self.span_tokens(&node.tokens),
            },
        }
    }

    fn simple_stmt_target_ident(
        &self,
        node: &crate::cst::SimpleStmtCst,
        skip: usize,
    ) -> Option<Ident> {
        node.tokens
            .iter()
            .skip(skip)
            .take_while(|token| token.kind != TokenKind::Semi)
            .next()
            .filter(|token| token.kind == TokenKind::Ident)
            .map(|token| self.ident(token))
    }

    fn lower_do_loop_condition(
        &self,
        condition: &crate::cst::DoLoopConditionCst,
    ) -> crate::ast::DoLoopCondition {
        let condition_expr = self.lower_expr(&condition.condition);
        let start = condition.kw.range.start;
        let end = self.expr_span(&condition.condition).range.end;
        crate::ast::DoLoopCondition {
            kind: if condition.kw.text(self.source).eq_ignore_ascii_case("while") {
                crate::ast::DoLoopConditionKind::While
            } else {
                crate::ast::DoLoopConditionKind::Until
            },
            condition: condition_expr,
            span: TextSpan::raw(self.file_id, TextRange::new(start, end)),
        }
    }

    fn lower_do_stmt(&self, node: &cst::DoStmtCst) -> Stmt {
        let span = self.span_tokens(&node.tokens);
        let body = node.body.iter().map(|stmt| self.lower_stmt(stmt)).collect();
        match &node.kind {
            DoKindCst::Block => Stmt::DoBlock { body, span },
            DoKindCst::Iterative {
                var,
                start,
                stop,
                step,
                loop_cond,
                ..
            } => Stmt::DoIterative {
                var: self.lower_name(var),
                start: self.lower_expr(start),
                stop: stop.as_ref().map(|expr| self.lower_expr(expr)),
                step: step.as_ref().map(|expr| self.lower_expr(expr)),
                condition: loop_cond
                    .as_ref()
                    .map(|cond| self.lower_do_loop_condition(cond)),
                body,
                span,
            },
            DoKindCst::ValueList { var, items, .. } => Stmt::DoValueList {
                var: self.lower_name(var),
                items: items
                    .iter()
                    .map(|item| {
                        let start = self.lower_expr(&item.start);
                        let end = item
                            .loop_cond
                            .as_ref()
                            .map(|condition| self.expr_span(&condition.condition).range.end)
                            .or_else(|| {
                                item.step
                                    .as_ref()
                                    .map(|expr| self.expr_span(expr).range.end)
                                    .into_iter()
                                    .chain(
                                        item.stop
                                            .as_ref()
                                            .map(|expr| self.expr_span(expr).range.end),
                                    )
                                    .max()
                            })
                            .unwrap_or_else(|| self.expr_span(&item.start).range.end);
                        let start_span = self.expr_span(&item.start);
                        crate::ast::DoValueItem {
                            start,
                            stop: item.stop.as_ref().map(|expr| self.lower_expr(expr)),
                            step: item.step.as_ref().map(|expr| self.lower_expr(expr)),
                            condition: item
                                .loop_cond
                                .as_ref()
                                .map(|cond| self.lower_do_loop_condition(cond)),
                            span: TextSpan::raw(
                                self.file_id,
                                TextRange::new(start_span.range.start, end),
                            ),
                        }
                    })
                    .collect(),
                body,
                span,
            },
            DoKindCst::Over { array, .. } => Stmt::DoOver {
                array: self.lower_name(array),
                body,
                span,
            },
            DoKindCst::While { condition, .. } => Stmt::DoWhile {
                condition: self.lower_expr(condition),
                body,
                span,
            },
            DoKindCst::Until { condition, .. } => Stmt::DoUntil {
                condition: self.lower_expr(condition),
                body,
                span,
            },
        }
    }

    fn lower_assign_target(&self, expr: &ExprCst) -> AssignTarget {
        match expr {
            ExprCst::Name(name) => AssignTarget::Var(self.lower_name(name)),
            ExprCst::Call {
                callee,
                args,
                lparen: _,
                rparen: _,
            } => AssignTarget::Call {
                target: self.lower_name(callee),
                args: args.iter().map(|arg| self.lower_expr(&arg.item)).collect(),
                span: self.expr_span(expr),
            },
            ExprCst::Subscript {
                target,
                indices,
                open: _,
                close: _,
            } => AssignTarget::Subscript {
                target: self.lower_name(target),
                indices: indices
                    .iter()
                    .map(|index| self.lower_expr(&index.item))
                    .collect(),
                span: self.expr_span(expr),
            },
            _ => AssignTarget::Error {
                span: self.expr_span(expr),
            },
        }
    }

    fn expr_as_name(&self, expr: &ExprCst) -> DottedName {
        match expr {
            ExprCst::Name(name) => self.lower_name(name),
            ExprCst::Subscript { target, .. } | ExprCst::Call { callee: target, .. } => {
                self.lower_name(target)
            }
            _ => DottedName {
                raw: String::new(),
                parts: Vec::new(),
                has_macro: false,
                span: self.expr_span(expr),
            },
        }
    }

    fn lower_dataset_list_item(&self, item: &cst::DatasetListItemCst) -> DatasetListItem {
        match item {
            cst::DatasetListItemCst::Ref(dataset) => {
                DatasetListItem::Ref(self.lower_dataset_ref(dataset))
            }
            cst::DatasetListItemCst::NumberedRange {
                start, end, tokens, ..
            } => {
                let start_name = self.lower_name(&start.name);
                let end_name = end
                    .as_ref()
                    .map(|dataset| self.lower_name(&dataset.name))
                    .unwrap_or_else(|| DottedName {
                        raw: String::new(),
                        parts: Vec::new(),
                        has_macro: false,
                        span: self.span_tokens(tokens),
                    });
                DatasetListItem::NumberedRange {
                    start: start_name,
                    end: end_name,
                    span: self.span_tokens(tokens),
                }
            }
            cst::DatasetListItemCst::Prefix {
                dataset, tokens, ..
            } => DatasetListItem::Prefix {
                prefix: self.lower_name(&dataset.name),
                span: self.span_tokens(tokens),
            },
        }
    }

    fn lower_var_list_items(&self, tokens: &[Token]) -> Vec<VarListItem> {
        let mut items = Vec::new();
        let mut index = 0usize;
        while index < tokens.len() {
            if matches!(tokens[index].kind, TokenKind::Semi | TokenKind::Eof) {
                break;
            }
            if matches!(
                tokens[index].kind,
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace
            ) {
                index = skip_balanced_tokens(tokens, index);
                continue;
            }
            let Some(name_end) = var_name_end(tokens, index) else {
                index += 1;
                continue;
            };
            let name_tokens = &tokens[index..name_end];
            let ident = self.ident_from_token_slice(name_tokens);
            let mut consumed_end = name_end;

            if name_tokens.len() == 1 && name_tokens[0].kind == TokenKind::Ident {
                let special = match name_tokens[0]
                    .text(self.source)
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "_all_" => Some(SpecialVarList::All),
                    "_numeric_" => Some(SpecialVarList::Numeric),
                    "_character_" => Some(SpecialVarList::Character),
                    _ => None,
                };
                if let Some(kind) = special {
                    items.push(VarListItem::Special {
                        kind,
                        raw: ident.raw,
                        span: ident.span,
                    });
                    index = name_end;
                    continue;
                }
            }

            if tokens.get(name_end).is_some_and(|token| {
                token.kind == TokenKind::Colon
                    && name_tokens
                        .last()
                        .is_some_and(|last| last.is_adjacent_to(token))
            }) {
                consumed_end = name_end + 1;
                let span = self.span_tokens(&tokens[index..consumed_end]);
                items.push(VarListItem::Prefix {
                    prefix: ident,
                    span,
                });
                index = consumed_end;
                continue;
            }

            if tokens
                .get(name_end)
                .is_some_and(|token| token.kind == TokenKind::Minus)
            {
                let first_minus = name_end;
                let mut type_filter = None;
                let mut end_start = first_minus + 1;
                let mut is_name_range = false;
                if tokens
                    .get(end_start)
                    .is_some_and(|token| token.kind == TokenKind::Minus)
                {
                    is_name_range = true;
                    end_start += 1;
                } else if tokens.get(end_start).is_some_and(|token| {
                    token.kind == TokenKind::Ident
                        && matches!(
                            token.text(self.source).to_ascii_lowercase().as_str(),
                            "numeric" | "character"
                        )
                        && tokens
                            .get(end_start + 1)
                            .is_some_and(|minus| minus.kind == TokenKind::Minus)
                }) {
                    is_name_range = true;
                    type_filter = Some(
                        if tokens[end_start]
                            .text(self.source)
                            .eq_ignore_ascii_case("numeric")
                        {
                            VarListTypeFilter::Numeric
                        } else {
                            VarListTypeFilter::Character
                        },
                    );
                    end_start += 2;
                }

                if let Some(end_name_end) = var_name_end(tokens, end_start) {
                    let end_ident = self.ident_from_token_slice(&tokens[end_start..end_name_end]);
                    consumed_end = end_name_end;
                    let span = self.span_tokens(&tokens[index..consumed_end]);
                    if is_name_range {
                        items.push(VarListItem::NameRange {
                            start: ident,
                            end: end_ident,
                            type_filter,
                            span,
                        });
                    } else {
                        items.push(VarListItem::NumberedRange {
                            start: ident,
                            end: end_ident,
                            span,
                        });
                    }
                    index = consumed_end;
                    continue;
                }
            }

            items.push(VarListItem::Single(ident));
            index = consumed_end.max(name_end);
        }
        items
    }

    fn ident_from_token_slice(&self, tokens: &[Token]) -> Ident {
        if tokens.len() == 1 {
            return self.ident(&tokens[0]);
        }
        let Some(first) = tokens.first() else {
            return self.fallback_ident("", self.empty_span());
        };
        let last = tokens.last().expect("non-empty token slice");
        let span = TextSpan::raw(
            self.file_id,
            TextRange::new(first.range.start, last.range.end),
        );
        let raw = self
            .source
            .get(first.range.start as usize..last.range.end as usize)
            .unwrap_or_default()
            .to_string();
        Ident {
            normalized: raw.to_ascii_lowercase(),
            raw,
            span,
        }
    }

    fn lower_dataset_io_vars(&self, tokens: &[Token]) -> (Option<Ident>, Option<Ident>) {
        let mut end_var = None;
        let mut indsname_var = None;
        let mut depth = 0usize;
        let mut index = 0;
        while index < tokens.len() {
            let token = &tokens[index];
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1)
                }
                TokenKind::Ident
                    if depth == 0
                        && index + 2 < tokens.len()
                        && tokens[index + 1].kind == TokenKind::Eq
                        && tokens[index + 2].kind == TokenKind::Ident =>
                {
                    if token.text(self.source).eq_ignore_ascii_case("end") {
                        end_var = Some(self.ident(&tokens[index + 2]));
                    } else if token.text(self.source).eq_ignore_ascii_case("indsname") {
                        indsname_var = Some(self.ident(&tokens[index + 2]));
                    }
                }
                _ => {}
            }
            index += 1;
        }
        (end_var, indsname_var)
    }

    fn lower_by_items(&self, tokens: &[Token]) -> Vec<ByItem> {
        let mut items = Vec::new();
        let mut descending = false;
        let mut index = 1usize;
        while index < tokens.len() {
            let token = &tokens[index];
            if token.kind == TokenKind::Semi {
                break;
            }
            if token.kind == TokenKind::Ident
                && token.text(self.source).eq_ignore_ascii_case("descending")
            {
                descending = true;
                index += 1;
                continue;
            }
            if token.kind == TokenKind::Ident
                && token.text(self.source).eq_ignore_ascii_case("notsorted")
            {
                index += 1;
                continue;
            }
            if token.kind == TokenKind::Ident {
                let var = self.ident(token);
                items.push(ByItem {
                    descending,
                    span: var.span,
                    var,
                });
                descending = false;
                index += 1;
                continue;
            }
            if token.kind == TokenKind::MacroAmp {
                let start = index;
                index += 1;
                while index < tokens.len()
                    && tokens[index - 1].is_adjacent_to(&tokens[index])
                    && matches!(
                        tokens[index].kind,
                        TokenKind::MacroAmp | TokenKind::Ident | TokenKind::Dot
                    )
                {
                    index += 1;
                }
                let end = index;
                let range = TextRange::new(tokens[start].range.start, tokens[end - 1].range.end);
                let raw = range.slice(self.source).to_string();
                let var = Ident {
                    normalized: raw.to_ascii_lowercase(),
                    raw,
                    span: TextSpan::raw(self.file_id, range),
                };
                items.push(ByItem {
                    descending,
                    span: var.span,
                    var,
                });
                descending = false;
                continue;
            }
            index += 1;
        }
        items
    }

    fn first_ident_of_name(&self, name: &NameCst) -> Ident {
        let dotted = self.lower_name(name);
        dotted.parts.first().cloned().unwrap_or(Ident {
            raw: dotted.raw.clone(),
            normalized: dotted.raw.to_ascii_lowercase(),
            span: dotted.span,
        })
    }

    fn lower_retain_items(&self, node: &cst::RetainStmtCst) -> Vec<RetainItem> {
        #[derive(Clone)]
        struct PendingVar {
            ident: Ident,
        }

        let mut items = Vec::new();
        let mut pending: Vec<PendingVar> = Vec::new();
        let mut index = 0;
        while index < node.elements.len() {
            if let RetainElementCst::InitValue(token) = &node.elements[index]
                && matches!(token.kind, TokenKind::LParen | TokenKind::RParen)
            {
                index += 1;
                continue;
            }
            match &node.elements[index] {
                RetainElementCst::Var(name) => {
                    pending.push(PendingVar {
                        ident: self.first_ident_of_name(name),
                    });
                    index += 1;
                }
                RetainElementCst::VarListItem(item) => {
                    match item {
                        cst::VarListItemCst::Single(name)
                        | cst::VarListItemCst::Prefix { prefix: name, .. }
                        | cst::VarListItemCst::NumberedRange { start: name, .. }
                        | cst::VarListItemCst::NameRange { start: name, .. } => {
                            pending.push(PendingVar {
                                ident: self.first_ident_of_name(name),
                            });
                        }
                        cst::VarListItemCst::Special(token) => {
                            pending.push(PendingVar {
                                ident: self.ident(token),
                            });
                        }
                    }
                    index += 1;
                }
                RetainElementCst::InitValue(token) => {
                    let mut text = token.text(self.source).to_string();
                    let mut init_kind = token.kind;
                    if matches!(token.kind, TokenKind::Plus | TokenKind::Minus)
                        && index + 1 < node.elements.len()
                        && let RetainElementCst::InitValue(next) = &node.elements[index + 1]
                    {
                        text.push_str(next.text(self.source));
                        init_kind = next.kind;
                        index += 1;
                    }
                    let init = if init_kind == TokenKind::Dot {
                        Some(RetainInit::Missing)
                    } else if matches!(
                        init_kind,
                        TokenKind::String
                            | TokenKind::DateLiteral
                            | TokenKind::DatetimeLiteral
                            | TokenKind::TimeLiteral
                    ) {
                        Some(RetainInit::String(text))
                    } else if matches!(init_kind, TokenKind::Number) {
                        Some(RetainInit::Number(text))
                    } else {
                        None
                    };
                    for var in pending.drain(..) {
                        items.push(RetainItem {
                            span: var.ident.span,
                            var: var.ident,
                            initial: init.clone(),
                        });
                    }
                    index += 1;
                }
            }
        }
        for var in pending.drain(..) {
            items.push(RetainItem {
                span: var.ident.span,
                var: var.ident,
                initial: None,
            });
        }
        items
    }

    fn lower_array_stmt(&self, node: &cst::SimpleStmtCst) -> Stmt {
        let span = self.span_tokens(&node.tokens);
        let tokens = &node.tokens;
        let name = tokens
            .get(1)
            .filter(|token| token.kind == TokenKind::Ident)
            .map(|token| self.ident(token));
        let mut index = 2usize;
        let mut dim = None;
        if matches!(
            tokens.get(index).map(|token| token.kind),
            Some(TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace)
        ) {
            let close = match tokens[index].kind {
                TokenKind::LParen => TokenKind::RParen,
                TokenKind::LBracket => TokenKind::RBracket,
                _ => TokenKind::RBrace,
            };
            index += 1;
            let start = index;
            while index < tokens.len() && tokens[index].kind != close {
                index += 1;
            }
            if index > start {
                let dim_tokens = &tokens[start..index];
                let dim_span = self.span_tokens(dim_tokens);
                if dim_tokens.len() == 1 && dim_tokens[0].kind == TokenKind::Star {
                    dim = Some(ArrayDim::Asterisk { span: dim_span });
                } else {
                    dim = Some(ArrayDim::Bound {
                        value: self.compact_tokens(dim_tokens),
                        span: dim_span,
                    });
                }
            }
            index = index.saturating_add(1);
        } else if matches!(
            tokens.get(index).map(|token| token.kind),
            Some(TokenKind::Number | TokenKind::Star)
        ) {
            let token = &tokens[index];
            let span = self.token_span(token);
            dim = Some(if token.kind == TokenKind::Star {
                ArrayDim::Asterisk { span }
            } else {
                ArrayDim::Bound {
                    value: token.text(self.source).to_string(),
                    span,
                }
            });
            index += 1;
        }
        let mut is_char = false;
        if matches!(
            tokens.get(index).map(|token| token.kind),
            Some(TokenKind::Dollar)
        ) {
            is_char = true;
            index += 1;
        }
        let mut length = None;
        if matches!(
            tokens.get(index).map(|token| token.kind),
            Some(TokenKind::Number)
        ) {
            length = Some(tokens[index].text(self.source).to_string());
            index += 1;
        }
        let vars = self.lower_var_list_items(tokens.get(index..).unwrap_or(&[]));
        Stmt::Array {
            name,
            dim,
            is_char,
            length,
            vars,
            span,
        }
    }

    fn lower_label_pairs(&self, tokens: &[Token]) -> Vec<LabelPair> {
        let mut pairs = Vec::new();
        let mut index = 0;
        while index + 2 < tokens.len() {
            if tokens[index].kind == TokenKind::Ident
                && tokens[index + 1].kind == TokenKind::Eq
                && matches!(
                    tokens[index + 2].kind,
                    TokenKind::String | TokenKind::UnclosedString
                )
            {
                let var = self.ident(&tokens[index]);
                let label_token = &tokens[index + 2];
                let span = TextSpan::raw(
                    self.file_id,
                    TextRange::new(var.span.range.start, label_token.range.end),
                );
                pairs.push(LabelPair {
                    var,
                    label: label_token.text(self.source).to_string(),
                    span,
                });
                index += 3;
            } else {
                index += 1;
            }
        }
        pairs
    }

    fn format_text(&self, format: &FormatLiteralCst) -> String {
        format
            .tokens
            .iter()
            .map(|token| token.text(self.source))
            .collect()
    }

    fn lower_macro_stmt(&self, node: &crate::cst::MacroStmtCst) -> MacroStmt {
        let directive = match node {
            crate::cst::MacroStmtCst::Let(node)
            | crate::cst::MacroStmtCst::Put(node)
            | crate::cst::MacroStmtCst::Local(node)
            | crate::cst::MacroStmtCst::Global(node)
            | crate::cst::MacroStmtCst::Call(node)
            | crate::cst::MacroStmtCst::Directive(node)
            | crate::cst::MacroStmtCst::Generic(node) => node,
        };
        MacroStmt {
            name: directive.macro_token.text(self.source).to_string(),
            raw_text: self.raw_tokens(&directive.tokens),
            span: self.span_tokens(&directive.tokens),
        }
    }

    fn lower_macro_def(&self, node: &cst::MacroDefCst) -> MacroDef {
        MacroDef {
            name: node.name.as_ref().map(|token| self.ident(token)),
            body: node
                .body
                .iter()
                .map(|item| self.lower_program_item(item))
                .collect(),
            span: self.span_tokens(&node.tokens),
        }
    }

    fn lower_expr(&self, expr: &ExprCst) -> Expr {
        match expr {
            ExprCst::Omitted(range) => Expr::Omitted {
                span: TextSpan::raw(self.file_id, *range),
            },
            ExprCst::Literal(token) => self.lower_literal(token),
            ExprCst::FormatLiteral(format) => Expr::Literal {
                kind: LiteralKind::Format(self.format_text(format)),
                span: self.span_tokens(&format.tokens),
            },
            ExprCst::Name(name) => Expr::Var(self.lower_name(name)),
            ExprCst::MacroCall(call) => {
                let name_token = call.name.clone();
                let name = self.ident(&name_token);
                Expr::MacroCall {
                    name,
                    args_text: self.raw_tokens(&call.raw_tokens),
                    span: self.expr_span(expr),
                }
            }
            ExprCst::Paren { expr, .. } => self.lower_expr(expr),
            ExprCst::Unary { op, operand } => Expr::Unary {
                op: if op.text(self.source).eq_ignore_ascii_case("not")
                    || matches!(
                        op.kind,
                        TokenKind::Caret | TokenKind::Tilde | TokenKind::NotSign
                    ) {
                    UnaryOp::Not
                } else if op.kind == TokenKind::Minus {
                    UnaryOp::Minus
                } else {
                    UnaryOp::Plus
                },
                operand: Box::new(self.lower_expr(operand)),
                span: self.expr_span(expr),
            },
            ExprCst::Binary {
                lhs,
                not_kw,
                op,
                colon,
                rhs,
            } => {
                let mut binary_op = self.binary_op(op);
                if not_kw.is_some() {
                    binary_op = match binary_op {
                        BinaryOp::Like => BinaryOp::NotLike,
                        BinaryOp::Contains => BinaryOp::NotContains,
                        other => other,
                    };
                }
                Expr::Binary {
                    lhs: Box::new(self.lower_expr(lhs)),
                    op: binary_op,
                    colon_modifier: colon.is_some(),
                    rhs: Box::new(self.lower_expr(rhs)),
                    span: self.expr_span(expr),
                }
            }
            ExprCst::Between {
                lhs,
                not_kw,
                low,
                high,
                ..
            } => Expr::Between {
                lhs: Box::new(self.lower_expr(lhs)),
                negated: not_kw.is_some(),
                low: Box::new(self.lower_expr(low)),
                high: Box::new(self.lower_expr(high)),
                span: self.expr_span(expr),
            },
            ExprCst::Calculated { name, .. } => Expr::Calculated {
                name: self.lower_name(name),
                span: self.expr_span(expr),
            },
            ExprCst::Wildcard(_) => Expr::Wildcard {
                span: self.expr_span(expr),
            },
            ExprCst::Distinct { expr: inner, .. } => Expr::Distinct {
                expr: Box::new(self.lower_expr(inner)),
                span: self.expr_span(expr),
            },
            ExprCst::In {
                lhs,
                not_kw,
                colon,
                items,
                ..
            } => Expr::In {
                lhs: Box::new(self.lower_expr(lhs)),
                negated: not_kw.is_some(),
                colon_modifier: colon.is_some(),
                items: items
                    .iter()
                    .map(|item| self.lower_expr(&item.item))
                    .collect(),
                span: self.expr_span(expr),
            },
            ExprCst::IsNull {
                lhs,
                not_kw,
                target_kw,
                ..
            } => Expr::IsNull {
                lhs: Box::new(self.lower_expr(lhs)),
                negated: not_kw.is_some(),
                target: if target_kw.text(self.source).eq_ignore_ascii_case("null") {
                    IsNullTarget::Null
                } else if target_kw.text(self.source).eq_ignore_ascii_case("missing") {
                    IsNullTarget::Missing
                } else {
                    IsNullTarget::Unknown
                },
                span: self.expr_span(expr),
            },
            ExprCst::Case {
                operand,
                when_clauses,
                else_clause,
                ..
            } => Expr::Case {
                operand: operand.as_ref().map(|expr| Box::new(self.lower_expr(expr))),
                when_clauses: when_clauses
                    .iter()
                    .map(|clause| {
                        let condition = self.lower_expr(&clause.condition);
                        let value = self.lower_expr(&clause.value);
                        let span = TextSpan::raw(
                            self.file_id,
                            TextRange::new(
                                clause.when_kw.range.start,
                                self.expr_span(&clause.value).range.end,
                            ),
                        );
                        CaseWhen {
                            condition,
                            value,
                            span,
                        }
                    })
                    .collect(),
                else_expr: else_clause
                    .as_ref()
                    .map(|clause| Box::new(self.lower_expr(&clause.value))),
                span: self.expr_span(expr),
            },
            ExprCst::Call { callee, args, .. } => Expr::Call {
                callee: self.lower_name(callee),
                args: args.iter().map(|arg| self.lower_expr(&arg.item)).collect(),
                span: self.expr_span(expr),
            },
            ExprCst::Subscript {
                target, indices, ..
            } => Expr::Subscript {
                target: self.lower_name(target),
                indices: indices
                    .iter()
                    .map(|index| self.lower_expr(&index.item))
                    .collect(),
                span: self.expr_span(expr),
            },
            ExprCst::Subquery { query, .. } => Expr::Subquery {
                query: Box::new(self.lower_sql_query(query)),
                span: self.expr_span(expr),
            },
            ExprCst::Exists { negated, query, .. } => Expr::Exists {
                negated: *negated,
                query: Box::new(self.lower_sql_query(query)),
                span: self.expr_span(expr),
            },
            ExprCst::NamedArg { name, value, .. } => Expr::NamedArg {
                name: self.ident(name),
                value: Box::new(self.lower_expr(value)),
                span: self.expr_span(expr),
            },
            ExprCst::OfVarList { tokens } => Expr::OfVarList {
                raw_text: self.raw_tokens(tokens),
                span: self.expr_span(expr),
            },
            ExprCst::Error { .. } => Expr::Error {
                span: self.expr_span(expr),
            },
        }
    }

    fn lower_literal(&self, token: &Token) -> Expr {
        let text = token.text(self.source).to_string();
        let kind = match token.kind {
            TokenKind::Number => LiteralKind::Number(text),
            TokenKind::String | TokenKind::UnclosedString => LiteralKind::String(text),
            TokenKind::Dot => LiteralKind::Missing,
            TokenKind::DateLiteral => LiteralKind::Date(text),
            TokenKind::DatetimeLiteral => LiteralKind::Datetime(text),
            TokenKind::TimeLiteral => LiteralKind::Time(text),
            _ => LiteralKind::String(text),
        };
        Expr::Literal {
            kind,
            span: self.token_span(token),
        }
    }

    fn binary_op(&self, token: &Token) -> BinaryOp {
        let text = token.text(self.source).to_ascii_lowercase();
        match (token.kind, text.as_str()) {
            (TokenKind::PipePipe | TokenKind::BangBang, _) => BinaryOp::Concat,
            (TokenKind::Pipe, _) | (_, "or") => BinaryOp::Or,
            (TokenKind::Ampersand, _) | (_, "and") => BinaryOp::And,
            (_, "eq") => BinaryOp::Eq,
            (_, "ne") => BinaryOp::Ne,
            (_, "lt") => BinaryOp::Lt,
            (_, "le") => BinaryOp::Le,
            (_, "gt") => BinaryOp::Gt,
            (_, "ge") => BinaryOp::Ge,
            (_, "like") => BinaryOp::Like,
            (_, "contains") => BinaryOp::Contains,
            (TokenKind::Question, _) => BinaryOp::Contains,
            (_, "mod") => BinaryOp::Mod,
            (TokenKind::Eq | TokenKind::EqEq, _) => BinaryOp::Eq,
            (TokenKind::BangEq | TokenKind::CaretEq | TokenKind::TildeEq | TokenKind::NotEq, _) => {
                BinaryOp::Ne
            }
            (TokenKind::Lt, _) => BinaryOp::Lt,
            (TokenKind::Le, _) => BinaryOp::Le,
            (TokenKind::Gt, _) => BinaryOp::Gt,
            (TokenKind::Ge, _) => BinaryOp::Ge,
            (TokenKind::Plus, _) => BinaryOp::Add,
            (TokenKind::Minus, _) => BinaryOp::Sub,
            (TokenKind::Star, _) => BinaryOp::Mul,
            (TokenKind::Slash, _) => BinaryOp::Div,
            (TokenKind::StarStar, _) => BinaryOp::Pow,
            _ => BinaryOp::Eq,
        }
    }

    fn expr_span(&self, expr: &ExprCst) -> TextSpan {
        match expr {
            ExprCst::Omitted(range) => TextSpan::raw(self.file_id, *range),
            ExprCst::Literal(token) => self.token_span(token),
            ExprCst::FormatLiteral(format) => self.span_tokens(&format.tokens),
            ExprCst::Name(name) => self.lower_name(name).span,
            ExprCst::MacroCall(call) => {
                let end = call
                    .rparen
                    .as_ref()
                    .or(call.raw_tokens.last())
                    .or(call.lparen.as_ref())
                    .map_or(call.name.range.end, |token| token.range.end);
                TextSpan::raw(self.file_id, TextRange::new(call.name.range.start, end))
            }
            ExprCst::Paren {
                lparen,
                expr,
                rparen,
            } => TextSpan::raw(
                self.file_id,
                TextRange::new(
                    lparen.range.start,
                    rparen
                        .as_ref()
                        .map_or(self.expr_span(expr).range.end, |token| token.range.end),
                ),
            ),
            ExprCst::Unary { op, operand } => TextSpan::raw(
                self.file_id,
                TextRange::new(op.range.start, self.expr_span(operand).range.end),
            ),
            ExprCst::Binary { lhs, rhs, .. } => TextSpan::raw(
                self.file_id,
                TextRange::new(
                    self.expr_span(lhs).range.start,
                    self.expr_span(rhs).range.end,
                ),
            ),
            ExprCst::Between { lhs, high, .. } => TextSpan::raw(
                self.file_id,
                TextRange::new(
                    self.expr_span(lhs).range.start,
                    self.expr_span(high).range.end,
                ),
            ),
            ExprCst::Calculated {
                calculated_kw,
                name,
            } => TextSpan::raw(
                self.file_id,
                TextRange::new(
                    calculated_kw.range.start,
                    self.lower_name(name).span.range.end,
                ),
            ),
            ExprCst::Wildcard(token) => self.token_span(token),
            ExprCst::Distinct { distinct_kw, expr } => TextSpan::raw(
                self.file_id,
                TextRange::new(distinct_kw.range.start, self.expr_span(expr).range.end),
            ),
            ExprCst::In {
                lhs,
                rparen,
                items,
                in_kw,
                ..
            } => {
                let end = rparen.as_ref().map_or_else(
                    || {
                        items
                            .last()
                            .map_or(in_kw.range.end, |item| self.expr_span(&item.item).range.end)
                    },
                    |token| token.range.end,
                );
                TextSpan::raw(
                    self.file_id,
                    TextRange::new(self.expr_span(lhs).range.start, end),
                )
            }
            ExprCst::IsNull { lhs, target_kw, .. } => TextSpan::raw(
                self.file_id,
                TextRange::new(self.expr_span(lhs).range.start, target_kw.range.end),
            ),
            ExprCst::Case {
                case_kw,
                end_kw,
                else_clause,
                when_clauses,
                operand,
                ..
            } => {
                let end = end_kw.as_ref().map_or_else(
                    || {
                        else_clause.as_ref().map_or_else(
                            || {
                                when_clauses.last().map_or_else(
                                    || {
                                        operand.as_ref().map_or(case_kw.range.end, |expr| {
                                            self.expr_span(expr).range.end
                                        })
                                    },
                                    |clause| self.expr_span(&clause.value).range.end,
                                )
                            },
                            |clause| self.expr_span(&clause.value).range.end,
                        )
                    },
                    |token| token.range.end,
                );
                TextSpan::raw(self.file_id, TextRange::new(case_kw.range.start, end))
            }
            ExprCst::Call {
                callee,
                rparen,
                args,
                lparen,
                ..
            } => {
                let name = self.lower_name(callee);
                let end = rparen.as_ref().map_or_else(
                    || {
                        args.last().map_or_else(
                            || lparen.range.end,
                            |arg| self.expr_span(&arg.item).range.end,
                        )
                    },
                    |token| token.range.end,
                );
                TextSpan::raw(self.file_id, TextRange::new(name.span.range.start, end))
            }
            ExprCst::Subscript {
                target,
                close,
                indices,
                open,
                ..
            } => {
                let name = self.lower_name(target);
                let end = close.as_ref().map_or_else(
                    || {
                        indices.last().map_or_else(
                            || open.range.end,
                            |index| self.expr_span(&index.item).range.end,
                        )
                    },
                    |token| token.range.end,
                );
                TextSpan::raw(self.file_id, TextRange::new(name.span.range.start, end))
            }
            ExprCst::Subquery { tokens, .. } | ExprCst::Exists { tokens, .. } => {
                self.span_tokens(tokens)
            }
            ExprCst::NamedArg { name, value, .. } => TextSpan::raw(
                self.file_id,
                TextRange::new(name.range.start, self.expr_span(value).range.end),
            ),
            ExprCst::OfVarList { tokens } => self.span_tokens(tokens),
            ExprCst::Error { tokens } => self.span_tokens(tokens),
        }
    }
}

fn var_name_end(tokens: &[Token], start: usize) -> Option<usize> {
    if start >= tokens.len() {
        return None;
    }
    if tokens[start].kind == TokenKind::Ident {
        let mut end = start + 1;
        while end + 1 < tokens.len()
            && tokens[end - 1].is_adjacent_to(&tokens[end])
            && tokens[end].kind == TokenKind::Dot
            && matches!(tokens[end + 1].kind, TokenKind::Ident | TokenKind::MacroAmp)
        {
            end += 2;
        }
        return Some(end);
    }
    if tokens[start].kind == TokenKind::MacroAmp {
        let mut end = start + 1;
        while end < tokens.len()
            && tokens[end - 1].is_adjacent_to(&tokens[end])
            && matches!(
                tokens[end].kind,
                TokenKind::MacroAmp | TokenKind::Ident | TokenKind::Dot
            )
        {
            end += 1;
        }
        return Some(end);
    }
    None
}

fn skip_balanced_tokens(tokens: &[Token], start: usize) -> usize {
    let mut depth = 0usize;
    let mut index = start;
    while index < tokens.len() {
        match tokens[index].kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1;
                }
            }
            TokenKind::Semi | TokenKind::Eof if depth == 0 => break,
            _ => {}
        }
        index += 1;
    }
    index.max(start + 1)
}
