use crate::codes;
use crate::cst::{
    DatasetRefCst, ExprCst, NameCst, NamePartCst, SqlAssignmentCst, SqlColumnDefCst,
    SqlCreateKindCst, SqlInsertSourceCst, SqlIntoTargetCst, SqlJoinKindCst, SqlOrderByItemCst,
    SqlQueryBodyCst, SqlQueryCst, SqlSelectCst, SqlSelectItemCst, SqlStmtCst, SqlTableRefCst,
};
use crate::token::{Token, TokenKind};

use super::Parser;

impl Parser<'_> {
    pub(crate) fn parse_sql_stmt(&mut self) -> SqlStmtCst {
        self.parse_sql_stmt_inner()
    }

    fn parse_sql_stmt_inner(&mut self) -> SqlStmtCst {
        let mark = self.mark();
        if self.at(TokenKind::Semi) {
            self.bump();
            return SqlStmtCst::Empty {
                tokens: self.tokens_since(mark),
            };
        }
        if self.current().kind == TokenKind::MacroIdent {
            let stmt = self.parse_macro_stmt();
            return SqlStmtCst::Macro {
                stmt,
                tokens: self.tokens_since(mark),
            };
        }

        if self.at_keyword("select") || (self.at(TokenKind::LParen) && self.starts_sql_subquery()) {
            let query = self.parse_sql_query();
            self.finish_sql_statement();
            return SqlStmtCst::Select {
                query,
                tokens: self.tokens_since(mark),
            };
        }
        if self.at_keyword("create") {
            return self.parse_sql_create_stmt(mark);
        }
        if self.at_keyword("insert") {
            return self.parse_sql_insert_stmt(mark);
        }
        if self.at_keyword("update") {
            return self.parse_sql_update_stmt(mark);
        }
        if self.at_keyword("delete") {
            return self.parse_sql_delete_stmt(mark);
        }
        if self.at_keyword("drop") {
            return self.parse_sql_drop_stmt(mark);
        }
        if self.at_keyword("alter") {
            return self.parse_sql_alter_stmt(mark);
        }
        if self.at_keyword("reset") {
            self.bump();
            self.consume_sql_tail();
            return self.raw_sql_stmt(mark, SqlRawKind::Reset);
        }
        if self.at_keyword("describe") {
            self.bump();
            self.consume_sql_tail();
            return self.raw_sql_stmt(mark, SqlRawKind::Describe);
        }
        if self.at_keyword("validate") {
            return self.parse_sql_validate_stmt(mark);
        }
        if self.at_keyword("connect") {
            return self.parse_sql_connect_stmt(mark);
        }
        if self.at_keyword("execute") {
            return self.parse_sql_execute_stmt(mark);
        }
        if self.at_keyword("disconnect") {
            return self.parse_sql_disconnect_stmt(mark);
        }

        let keyword = matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp)
            .then(|| self.current().clone());
        self.consume_sql_generic_tail();
        if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        SqlStmtCst::Generic {
            keyword,
            tokens: self.tokens_since(mark),
        }
    }

    pub(crate) fn parse_sql_query(&mut self) -> SqlQueryCst {
        let mark = self.mark();
        let (body, inherited_order_by) = self.parse_sql_query_body();
        let mut order_by = inherited_order_by;
        if self.at_keyword("order") {
            self.bump();
            if !self.eat_keyword("by").is_some() {
                self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected BY after ORDER");
            }
            while !self.at_sql_statement_end()
                && !self.at(TokenKind::RParen)
                && !self.at_sql_set_op_start()
            {
                let item_mark = self.mark();
                let expr = self.parse_expr(0);
                let descending = if self.at_keyword("desc") || self.at_keyword("descending") {
                    self.bump();
                    true
                } else {
                    if self.at_keyword("asc") || self.at_keyword("ascending") {
                        self.bump();
                    }
                    false
                };
                order_by.push(SqlOrderByItemCst {
                    expr,
                    descending,
                    tokens: self.tokens_since(item_mark),
                });
                if self.at(TokenKind::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
        }
        SqlQueryCst {
            body,
            order_by,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_query_body(&mut self) -> (SqlQueryBodyCst, Vec<SqlOrderByItemCst>) {
        let mark = self.mark();
        let (mut left, mut primary_order_by) = self.parse_sql_query_primary();
        while let Some((op, outer_kw)) = self.eat_sql_set_op() {
            let mut all_kw = None;
            let mut corr_kw = None;
            for _ in 0..2 {
                if all_kw.is_none() && self.at_keyword("all") {
                    all_kw = Some(self.bump());
                } else if corr_kw.is_none() && self.at_keyword("corr") {
                    corr_kw = Some(self.bump());
                }
            }
            primary_order_by.clear();
            let (right, _) = self.parse_sql_query_primary();
            left = SqlQueryBodyCst::SetOp {
                op,
                outer_kw,
                all_kw,
                corr_kw,
                left: Box::new(left),
                right: Box::new(right),
                tokens: self.tokens_since(mark),
            };
        }
        (left, primary_order_by)
    }

    fn parse_sql_query_primary(&mut self) -> (SqlQueryBodyCst, Vec<SqlOrderByItemCst>) {
        if self.at(TokenKind::LParen) && self.starts_sql_subquery() {
            let lparen = self.bump();
            let query = self.parse_sql_query();
            self.expected_close(TokenKind::RParen, &lparen);
            return (query.body, query.order_by);
        }
        (SqlQueryBodyCst::Select(self.parse_sql_select()), Vec::new())
    }

    fn parse_sql_select(&mut self) -> SqlSelectCst {
        let mark = self.mark();
        if self.at_keyword("select") {
            self.bump();
        } else {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected SELECT");
            if !self.at_sql_statement_end() && !self.at(TokenKind::RParen) {
                self.bump();
            }
        }
        let distinct_kw = self.eat_keyword("distinct");
        let mut items = Vec::new();
        let mut into = Vec::new();

        while !self.at_sql_query_clause_boundary() {
            let before = self.pos;
            let mut parse_item = |parser: &mut Self| {
                if parser.at(TokenKind::Comma) {
                    parser.bump();
                    return true;
                }
                if parser.at_sql_query_clause_boundary() || parser.at_eof() {
                    return false;
                }
                items.push(parser.parse_sql_select_item());
                true
            };
            if self.try_parse_inline_macro_control(&mut parse_item) {
                continue;
            }
            if self.at(TokenKind::Comma) {
                self.bump();
                continue;
            }
            if self.at_keyword("into") {
                self.parse_sql_into_targets(&mut into);
                continue;
            }
            items.push(self.parse_sql_select_item());
            if self.pos == before {
                self.bump();
            }
        }
        if items.is_empty() {
            self.unexpected_current("expected SELECT item");
        }

        let mut from = Vec::new();
        if self.at_keyword("from") {
            self.bump();
            while !self.at_sql_statement_end() && !self.at(TokenKind::RParen) {
                let before = self.pos;
                let mut parse_item = |parser: &mut Self| {
                    if parser.at_sql_statement_end()
                        || parser.at(TokenKind::RParen)
                        || parser.at(TokenKind::Comma)
                        || parser.at_sql_query_clause_boundary()
                    {
                        return false;
                    }
                    if matches!(
                        parser
                            .current()
                            .text(&parser.source)
                            .to_ascii_lowercase()
                            .as_str(),
                        "inner" | "left" | "right" | "full" | "cross" | "natural" | "join"
                    ) {
                        if parser.parse_sql_join_prefix().is_some() {
                            let right = parser.parse_sql_table_ref_base();
                            if parser.at_keyword("on") {
                                parser.bump();
                                let _ = parser.parse_sql_condition_with_inline_macro();
                            }
                            from.push(right);
                        }
                    } else if matches!(
                        parser.current().kind,
                        TokenKind::Ident | TokenKind::MacroAmp | TokenKind::LParen
                    ) {
                        from.push(parser.parse_sql_table_ref_chain());
                    } else {
                        parser.bump();
                    }
                    true
                };
                if self.try_parse_inline_macro_control(&mut parse_item) {
                    if self.at(TokenKind::Comma) {
                        self.bump();
                    }
                    continue;
                }
                if self.at_sql_query_clause_boundary() {
                    break;
                }
                from.push(self.parse_sql_table_ref_chain());
                if self.pos == before {
                    self.bump();
                }
                if self.at(TokenKind::Comma) {
                    self.bump();
                    continue;
                }
                if self.at_inline_macro_control() {
                    continue;
                }
                break;
            }
        }

        let where_clause = if self.at_keyword("where") {
            self.bump();
            Some(self.parse_sql_condition_with_inline_macro())
        } else {
            None
        };

        let mut group_by = Vec::new();
        if self.at_keyword("group") {
            self.bump();
            if !self.eat_keyword("by").is_some() {
                self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected BY after GROUP");
            }
            while !self.at_sql_statement_end()
                && !self.at(TokenKind::RParen)
                && !self.at_keyword("having")
                && !self.at_keyword("order")
                && !self.at_sql_set_op_start()
            {
                let before = self.pos;
                let mut parse_item = |parser: &mut Self| {
                    if parser.at_sql_statement_end()
                        || parser.at(TokenKind::RParen)
                        || parser.at_keyword("having")
                        || parser.at_keyword("order")
                        || parser.at_sql_set_op_start()
                    {
                        return false;
                    }
                    group_by.push(parser.parse_expr(0));
                    true
                };
                if self.try_parse_inline_macro_control(&mut parse_item) {
                    if self.at(TokenKind::Comma) {
                        self.bump();
                        continue;
                    }
                    break;
                }
                group_by.push(self.parse_expr(0));
                if self.pos == before {
                    self.bump();
                }
                if self.at(TokenKind::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
        }

        let having = if self.at_keyword("having") {
            self.bump();
            Some(self.parse_sql_condition_with_inline_macro())
        } else {
            None
        };

        SqlSelectCst {
            distinct_kw,
            items,
            into,
            from,
            where_clause,
            group_by,
            having,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_condition_with_inline_macro(&mut self) -> ExprCst {
        let mut first = None;
        loop {
            if self.at_inline_macro_control() {
                let mut parse_item = |parser: &mut Self| {
                    if parser.at_sql_query_clause_boundary() || parser.at(TokenKind::Comma) {
                        return false;
                    }
                    let expr = parser.parse_expr(0);
                    if first.is_none() {
                        first = Some(expr);
                    }
                    true
                };
                if self.try_parse_inline_macro_control(&mut parse_item) {
                    continue;
                }
            }
            if self.at_sql_query_clause_boundary() || self.at(TokenKind::Comma) {
                break;
            }
            let before = self.pos;
            let expr = self.parse_expr(0);
            if first.is_none() {
                first = Some(expr);
            }
            if self.pos == before || !self.at_inline_macro_control() {
                break;
            }
        }
        first.unwrap_or_else(|| self.parse_expr(0))
    }

    fn parse_sql_select_item(&mut self) -> SqlSelectItemCst {
        let mark = self.mark();
        if self.at(TokenKind::Star) {
            self.bump();
            return SqlSelectItemCst::Wildcard {
                qualifier: None,
                tokens: self.tokens_since(mark),
            };
        }
        if self.at_qualified_wildcard() {
            let qualifier = self.parse_sql_wildcard_qualifier();
            if self.at(TokenKind::Dot) {
                self.bump();
            }
            if self.at(TokenKind::Star) {
                self.bump();
            }
            return SqlSelectItemCst::Wildcard {
                qualifier: Some(qualifier),
                tokens: self.tokens_since(mark),
            };
        }

        let expr = self.parse_expr(0);
        let mut alias = None;
        let mut modifiers = Vec::new();
        loop {
            if self.at_keyword("as") {
                self.bump();
                if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                    alias = Some(self.bump());
                }
                continue;
            }
            if self.at_sql_column_modifier() {
                modifiers.push(self.parse_sql_column_modifier());
                continue;
            }
            if alias.is_none() && self.at_sql_bare_alias() {
                alias = Some(self.bump());
                continue;
            }
            break;
        }
        SqlSelectItemCst::Expr {
            expr,
            alias,
            modifiers,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_into_targets(&mut self, targets: &mut Vec<SqlIntoTargetCst>) {
        self.bump();
        loop {
            if !self.at(TokenKind::Colon) {
                break;
            }
            let mark = self.mark();
            self.bump();
            let name = if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                let parsed = self.parse_name();
                sql_into_name_token(&parsed)
            } else {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected macro variable name",
                );
                self.synthetic_token(TokenKind::Ident)
            };
            let mut range_end = None;
            if self.at(TokenKind::Minus) || self.at_keyword("through") {
                self.bump();
                self.eat(TokenKind::Colon);
                if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                    let parsed = self.parse_name();
                    range_end = Some(sql_into_name_token(&parsed));
                }
            }

            let mut trimmed = false;
            let mut separated_by_tokens = Vec::new();
            loop {
                if self.at_keyword("trimmed") {
                    self.bump();
                    trimmed = true;
                    continue;
                }
                if self.at_keyword("notrimmed") {
                    self.bump();
                    trimmed = false;
                    continue;
                }
                if self.at_keyword("separated") {
                    self.bump();
                    self.eat_keyword("by");
                    separated_by_tokens = self.consume_sql_into_separator();
                    continue;
                }
                break;
            }
            targets.push(SqlIntoTargetCst {
                name,
                range_end,
                separated_by_tokens,
                trimmed,
                tokens: self.tokens_since(mark),
            });
            if self.at(TokenKind::Comma) && self.nth(1).kind == TokenKind::Colon {
                self.bump();
                continue;
            }
            break;
        }
    }

    fn consume_sql_into_separator(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        let mut depth = 0usize;
        while !self.at_eof() {
            if depth == 0
                && (self.at(TokenKind::Comma)
                    || self.at(TokenKind::Semi)
                    || self.at(TokenKind::RParen)
                    || self.at_sql_query_clause_boundary())
            {
                break;
            }
            if depth == 0 && (self.at_keyword("trimmed") || self.at_keyword("notrimmed")) {
                break;
            }
            let token = self.bump();
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            tokens.push(token);
        }
        tokens
    }

    fn parse_sql_table_ref_chain(&mut self) -> SqlTableRefCst {
        let mark = self.mark();
        let mut left = self.parse_sql_table_ref_base();
        while let Some(kind) = self.parse_sql_join_prefix() {
            let right = self.parse_sql_table_ref_base();
            let on = if self.at_keyword("on") {
                self.bump();
                Some(self.parse_sql_condition_with_inline_macro())
            } else {
                None
            };
            left = SqlTableRefCst::Join {
                left: Box::new(left),
                kind,
                right: Box::new(right),
                on,
                tokens: self.tokens_since(mark),
            };
        }
        left
    }

    fn parse_sql_table_ref_base(&mut self) -> SqlTableRefCst {
        let mark = self.mark();
        if self.at_keyword("connection") {
            self.bump();
            self.eat_keyword("to");
            let dbms_or_alias =
                matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp)
                    .then(|| self.bump());
            if self.at(TokenKind::LParen) {
                self.consume_balanced_parens();
            }
            let alias = self.parse_sql_alias();
            return SqlTableRefCst::Connection {
                dbms_or_alias,
                alias,
                tokens: self.tokens_since(mark),
            };
        }
        if self.at(TokenKind::LParen) && self.starts_sql_subquery() {
            let lparen = self.bump();
            let query = self.parse_sql_query();
            self.expected_close(TokenKind::RParen, &lparen);
            let alias = self.parse_sql_alias();
            return SqlTableRefCst::Subquery {
                query: Box::new(query),
                alias,
                tokens: self.tokens_since(mark),
            };
        }
        let dataset = self.parse_sql_dataset_ref();
        let alias = self.parse_sql_alias();
        SqlTableRefCst::Table {
            dataset,
            alias,
            tokens: self.tokens_since(mark),
        }
    }

    pub(crate) fn parse_sql_dataset_ref(&mut self) -> DatasetRefCst {
        let mark = self.mark();
        let name = if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
            self.parse_name()
        } else {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected dataset name");
            NameCst { parts: Vec::new() }
        };
        let options = if self.looks_like_dataset_options() {
            Some(self.parse_dataset_options())
        } else {
            None
        };
        DatasetRefCst {
            name,
            options,
            tokens: self.tokens_since(mark),
        }
    }

    pub(crate) fn looks_like_dataset_options(&self) -> bool {
        self.at(TokenKind::LParen)
            && matches!(self.nth(1).kind, TokenKind::Ident | TokenKind::MacroAmp)
            && self.nth(2).kind == TokenKind::Eq
    }

    pub(crate) fn starts_sql_subquery(&self) -> bool {
        self.nth_starts_sql_subquery(0)
    }

    pub(crate) fn nth_starts_sql_subquery(&self, lparen_offset: usize) -> bool {
        if self.nth(lparen_offset).kind != TokenKind::LParen {
            return false;
        }
        let mut offset = lparen_offset;
        while self.nth(offset).kind == TokenKind::LParen {
            offset += 1;
        }
        self.nth(offset).is_keyword(&self.source, "select")
    }

    fn parse_sql_create_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        if self.at_keyword("table") {
            self.bump();
            let target = self.parse_sql_dataset_ref();
            let kind_mark = self.mark();
            let kind = if self.at_keyword("as") {
                self.bump();
                let query = self.parse_sql_query();
                SqlCreateKindCst::AsQuery {
                    query,
                    tokens: self.tokens_since(kind_mark),
                }
            } else if self.at(TokenKind::LParen) {
                let columns = self.parse_sql_column_defs();
                SqlCreateKindCst::Columns {
                    columns,
                    tokens: self.tokens_since(kind_mark),
                }
            } else if self.at_keyword("like") {
                self.bump();
                let dataset = self.parse_sql_dataset_ref();
                SqlCreateKindCst::Like {
                    dataset,
                    tokens: self.tokens_since(kind_mark),
                }
            } else {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected AS, column definition list, or LIKE in CREATE TABLE",
                );
                SqlCreateKindCst::Columns {
                    columns: Vec::new(),
                    tokens: self.tokens_since(kind_mark),
                }
            };
            self.finish_sql_statement();
            return SqlStmtCst::CreateTable {
                target,
                kind,
                tokens: self.tokens_since(mark),
            };
        }
        if self.at_keyword("view") {
            self.bump();
            let target = self.parse_sql_dataset_ref();
            if !self.eat_keyword("as").is_some() {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected AS in CREATE VIEW",
                );
            }
            let query = self.parse_sql_query();
            self.finish_sql_statement();
            return SqlStmtCst::CreateView {
                target,
                query,
                tokens: self.tokens_since(mark),
            };
        }

        let unique = self.at_keyword("unique");
        if unique {
            self.bump();
        }
        if self.at_keyword("index") {
            self.bump();
            let name = if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                self.bump()
            } else {
                self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected index name");
                self.synthetic_token(TokenKind::Ident)
            };
            if !self.eat_keyword("on").is_some() {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected ON in CREATE INDEX",
                );
            }
            let table = self.parse_sql_dataset_ref();
            let mut columns = Vec::new();
            if self.at(TokenKind::LParen) {
                let columns_lparen = self.bump();
                while !self.at(TokenKind::RParen) && !self.at_eof() {
                    if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                        columns.push(self.bump());
                    } else if !self.at(TokenKind::Comma) {
                        self.bump();
                    }
                    if self.at(TokenKind::Comma) {
                        self.bump();
                    } else {
                        break;
                    }
                }
                self.expected_close(TokenKind::RParen, &columns_lparen);
            }
            if columns.is_empty() {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected column list in CREATE INDEX",
                );
            }
            self.finish_sql_statement();
            return SqlStmtCst::CreateIndex {
                unique,
                name,
                table,
                columns,
                tokens: self.tokens_since(mark),
            };
        }

        self.consume_sql_tail();
        if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        SqlStmtCst::Generic {
            keyword: None,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_column_defs(&mut self) -> Vec<SqlColumnDefCst> {
        let mut columns = Vec::new();
        if !self.at(TokenKind::LParen) {
            return columns;
        }
        let lparen = self.bump();
        while !self.at(TokenKind::RParen) && !self.at_eof() {
            let before = self.pos;
            let item_mark = self.mark();
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                let name = self.bump();
                let mut type_tokens = Vec::new();
                let mut depth = 0usize;
                while !self.at_eof() {
                    if depth == 0
                        && matches!(self.current().kind, TokenKind::Comma | TokenKind::RParen)
                    {
                        break;
                    }
                    let token = self.bump();
                    match token.kind {
                        TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                        TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                            depth = depth.saturating_sub(1)
                        }
                        _ => {}
                    }
                    type_tokens.push(token);
                }
                columns.push(SqlColumnDefCst {
                    name,
                    type_tokens,
                    tokens: self.tokens_since(item_mark),
                });
            } else {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                self.bump();
            }
            if self.pos == before {
                break;
            }
        }
        self.expected_close(TokenKind::RParen, &lparen);
        columns
    }

    fn parse_sql_insert_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        if !self.eat_keyword("into").is_some() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected INTO in INSERT");
        }
        let target = self.parse_sql_dataset_ref();
        let mut columns = Vec::new();
        if self.at(TokenKind::LParen) && !self.starts_sql_subquery() {
            let lparen = self.bump();
            while !self.at(TokenKind::RParen) && !self.at_eof() {
                if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                    columns.push(self.bump());
                }
                if self.at(TokenKind::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
            self.expected_close(TokenKind::RParen, &lparen);
        }

        let source_mark = self.mark();
        let source = if self.at_keyword("select")
            || (self.at(TokenKind::LParen) && self.starts_sql_subquery())
        {
            SqlInsertSourceCst::Query {
                query: self.parse_sql_query(),
                tokens: self.tokens_since(source_mark),
            }
        } else if self.at_keyword("values") {
            let mut rows = Vec::new();
            loop {
                if self.at_keyword("values") {
                    self.bump();
                }
                if self.at(TokenKind::LParen) {
                    let row_lparen = self.bump();
                    let mut row = Vec::new();
                    while !self.at(TokenKind::RParen) && !self.at_eof() {
                        let before = self.pos;
                        row.push(self.parse_expr(0));
                        if self.pos == before {
                            self.bump();
                        }
                        if self.at(TokenKind::Comma) {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                    self.expected_close(TokenKind::RParen, &row_lparen);
                    rows.push(row);
                }
                if self.at(TokenKind::Comma) {
                    self.bump();
                    if self.at(TokenKind::LParen) || self.at_keyword("values") {
                        continue;
                    }
                } else if self.at_keyword("values") {
                    continue;
                }
                break;
            }
            SqlInsertSourceCst::Values {
                rows,
                tokens: self.tokens_since(source_mark),
            }
        } else if self.at_keyword("set") {
            self.bump();
            SqlInsertSourceCst::SetClauses {
                assignments: self.parse_sql_assignments_until_clause(),
                tokens: self.tokens_since(source_mark),
            }
        } else {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected SELECT, VALUES, or SET in INSERT",
            );
            SqlInsertSourceCst::Values {
                rows: Vec::new(),
                tokens: self.tokens_since(source_mark),
            }
        };
        if matches!(&source, SqlInsertSourceCst::Values { rows, .. } if rows.is_empty())
            && !self.in_stmt_recovery
        {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected INSERT source");
        }
        self.finish_sql_statement();
        SqlStmtCst::Insert {
            target,
            columns,
            source,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_update_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        let target = self.parse_sql_dataset_ref();
        let alias = self.parse_sql_alias();
        if !self.eat_keyword("set").is_some() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected SET in UPDATE");
        }
        let assignments = self.parse_sql_assignments_until_clause();
        let where_clause = if self.at_keyword("where") {
            self.bump();
            Some(self.parse_sql_condition_with_inline_macro())
        } else {
            None
        };
        self.finish_sql_statement();
        SqlStmtCst::Update {
            target,
            alias,
            assignments,
            where_clause,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_delete_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        if !self.eat_keyword("from").is_some() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected FROM in DELETE");
        }
        let target = self.parse_sql_dataset_ref();
        let alias = self.parse_sql_alias();
        let where_clause = if self.at_keyword("where") {
            self.bump();
            Some(self.parse_sql_condition_with_inline_macro())
        } else {
            None
        };
        self.finish_sql_statement();
        SqlStmtCst::Delete {
            target,
            alias,
            where_clause,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_drop_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        let object_kind = if matches!(self.current().kind, TokenKind::Ident) {
            self.bump()
        } else {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected TABLE, VIEW, or INDEX",
            );
            self.synthetic_token(TokenKind::Ident)
        };
        if !matches!(
            object_kind.text(&self.source).to_ascii_lowercase().as_str(),
            "table" | "view" | "index"
        ) {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected TABLE, VIEW, or INDEX",
            );
        }
        let mut targets = Vec::new();
        while !self.at_sql_statement_end() {
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                targets.push(self.parse_name());
            }
            if self.at(TokenKind::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        if targets.is_empty() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected DROP target");
        }
        self.finish_sql_statement();
        SqlStmtCst::Drop {
            object_kind,
            targets,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_alter_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        if !self.eat_keyword("table").is_some() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected TABLE in ALTER");
        }
        let target = self.parse_sql_dataset_ref();
        self.consume_sql_tail();
        if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        SqlStmtCst::AlterTable {
            target,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_validate_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        let query = if self.at_keyword("select")
            || (self.at(TokenKind::LParen) && self.starts_sql_subquery())
        {
            Some(self.parse_sql_query())
        } else {
            self.consume_sql_tail();
            None
        };
        if query.is_some() {
            self.finish_sql_statement();
        } else if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        SqlStmtCst::Validate {
            query,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_connect_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        if !self.eat_keyword("to").is_some() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected TO in CONNECT");
        }
        let dbms = matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp)
            .then(|| self.bump());
        let mut alias = None;
        if self.at_keyword("as") {
            self.bump();
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                alias = Some(self.bump());
            }
        }
        self.consume_sql_tail();
        if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        SqlStmtCst::Connect {
            dbms,
            alias,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_execute_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        if self.at(TokenKind::LParen) {
            self.consume_balanced_parens();
        }
        let mut by_alias = None;
        if self.at_keyword("by") {
            self.bump();
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                by_alias = Some(self.bump());
            }
        }
        self.consume_sql_tail();
        if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        SqlStmtCst::Execute {
            by_alias,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_sql_disconnect_stmt(&mut self, mark: usize) -> SqlStmtCst {
        self.bump();
        if !self.eat_keyword("from").is_some() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected FROM in DISCONNECT");
        }
        let alias = matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp)
            .then(|| self.bump());
        self.consume_sql_tail();
        if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        SqlStmtCst::Disconnect {
            alias,
            tokens: self.tokens_since(mark),
        }
    }

    fn raw_sql_stmt(&mut self, mark: usize, kind: SqlRawKind) -> SqlStmtCst {
        if !self.sql_tail_had_semi {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC statement",
            );
        }
        let tokens = self.tokens_since(mark);
        match kind {
            SqlRawKind::Reset => SqlStmtCst::Reset { tokens },
            SqlRawKind::Describe => SqlStmtCst::Describe { tokens },
        }
    }

    fn parse_sql_assignments_until_clause(&mut self) -> Vec<SqlAssignmentCst> {
        let mut assignments = Vec::new();
        while !self.at_sql_statement_end()
            && !self.at(TokenKind::RParen)
            && !self.at_keyword("where")
        {
            let before = self.pos;
            let mark = self.mark();
            let target = self.parse_name();
            if self.at(TokenKind::Eq) {
                self.bump();
            } else {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected `=` in assignment",
                );
            }
            let value = self.parse_expr(0);
            assignments.push(SqlAssignmentCst {
                target,
                value,
                tokens: self.tokens_since(mark),
            });
            if self.pos == before {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        if assignments.is_empty() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected assignment");
        }
        assignments
    }

    fn finish_sql_statement(&mut self) {
        if self.at(TokenKind::Semi) {
            self.bump();
            return;
        }
        self.report_statement_error(
            codes::SYN_EXPECTED_TOKEN,
            "expected `;` after PROC statement",
        );
        let before = self.pos;
        self.consume_sql_trailing_after_structured();
        if self.at(TokenKind::Semi) {
            self.bump();
        } else if self.pos == before {
            // Leave RUN/QUIT, step boundaries, and the next clear SQL statement untouched.
        }
    }

    fn consume_sql_trailing_after_structured(&mut self) {
        let mut consumed = false;
        let mut depth = 0usize;
        while !self.at_eof() && !self.at(TokenKind::Semi) {
            if self.at_keyword("run")
                || self.at_keyword("quit")
                || self.at_sql_step_boundary_start()
            {
                break;
            }
            if !consumed && self.at_sql_statement_start() {
                break;
            }
            let token = self.bump();
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            consumed = true;
        }
    }

    fn consume_sql_generic_tail(&mut self) {
        self.sql_tail_had_semi = false;
        let mut depth = 0usize;
        let mut consumed = false;
        while !self.at_eof() {
            if depth == 0
                && (self.at_keyword("run")
                    || self.at_keyword("quit")
                    || self.at_sql_step_boundary_start()
                    || (consumed && self.at_sql_statement_start()))
            {
                break;
            }
            let token = self.bump();
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1)
                }
                TokenKind::Semi if depth == 0 => {
                    self.sql_tail_had_semi = true;
                    break;
                }
                _ => {}
            }
            consumed = true;
        }
    }

    fn consume_sql_tail(&mut self) {
        self.sql_tail_had_semi = false;
        let mut depth = 0usize;
        while !self.at_eof() {
            if depth == 0
                && (self.at_keyword("run")
                    || self.at_keyword("quit")
                    || self.at_sql_step_boundary_start())
            {
                break;
            }
            let token = self.bump();
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1)
                }
                TokenKind::Semi if depth == 0 => {
                    self.sql_tail_had_semi = true;
                    break;
                }
                _ => {}
            }
        }
    }

    fn consume_balanced_parens(&mut self) {
        if !self.at(TokenKind::LParen) {
            return;
        }
        let open = self.current().clone();
        let mut depth = 0usize;
        let mut closed = false;
        while !self.at_eof() {
            let token = self.bump();
            match token.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        closed = true;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !closed {
            let near = self.current().clone();
            self.report_unclosed_delimiter_token(&open, &near);
        }
    }

    fn parse_sql_join_prefix(&mut self) -> Option<SqlJoinKindCst> {
        if self.at_keyword("join") {
            self.bump();
            return Some(SqlJoinKindCst::Inner);
        }
        let kind = if self.at_keyword("inner") {
            Some(SqlJoinKindCst::Inner)
        } else if self.at_keyword("left") {
            Some(SqlJoinKindCst::Left)
        } else if self.at_keyword("right") {
            Some(SqlJoinKindCst::Right)
        } else if self.at_keyword("full") {
            Some(SqlJoinKindCst::Full)
        } else if self.at_keyword("cross") {
            Some(SqlJoinKindCst::Cross)
        } else if self.at_keyword("natural") {
            Some(SqlJoinKindCst::Natural)
        } else {
            None
        }?;
        self.bump();
        if kind == SqlJoinKindCst::Natural
            && (self.at_keyword("inner")
                || self.at_keyword("left")
                || self.at_keyword("right")
                || self.at_keyword("full"))
        {
            self.bump();
        }
        self.eat_keyword("outer");
        if self.at_keyword("join") {
            self.bump();
        } else {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected JOIN");
        }
        Some(kind)
    }

    fn parse_sql_alias(&mut self) -> Option<Token> {
        if self.at_keyword("as") {
            self.bump();
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                return Some(self.bump());
            }
            return None;
        }
        if self.at_sql_bare_alias() {
            return Some(self.bump());
        }
        None
    }

    fn at_sql_bare_alias(&self) -> bool {
        if !matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
            return false;
        }
        !self.is_sql_reserved_word() && !self.at_sql_step_boundary_start()
    }

    fn at_sql_step_boundary_start(&self) -> bool {
        self.at_macro("%macro")
            || self.at_macro("%mend")
            || ((self.at_keyword("data") || self.at_keyword("proc"))
                && matches!(self.nth(1).kind, TokenKind::Ident | TokenKind::MacroAmp))
    }

    fn is_sql_reserved_word(&self) -> bool {
        if self.current().kind != TokenKind::Ident {
            return false;
        }
        matches!(
            self.current()
                .text(&self.source)
                .to_ascii_lowercase()
                .as_str(),
            "select"
                | "from"
                | "where"
                | "group"
                | "having"
                | "order"
                | "into"
                | "union"
                | "outer"
                | "intersect"
                | "except"
                | "on"
                | "join"
                | "inner"
                | "left"
                | "right"
                | "full"
                | "cross"
                | "natural"
                | "as"
                | "asc"
                | "desc"
                | "values"
                | "set"
                | "and"
                | "or"
                | "not"
                | "in"
                | "is"
                | "between"
                | "like"
                | "contains"
                | "quit"
                | "run"
                | "create"
                | "insert"
                | "update"
                | "delete"
                | "drop"
                | "alter"
                | "table"
                | "view"
                | "index"
                | "connection"
                | "connect"
                | "execute"
                | "disconnect"
                | "by"
                | "all"
                | "corr"
                | "distinct"
                | "trimmed"
                | "notrimmed"
                | "separated"
                | "through"
                | "format"
                | "informat"
                | "label"
                | "length"
                | "transcode"
        )
    }

    fn at_sql_column_modifier(&self) -> bool {
        self.current().kind == TokenKind::Ident
            && matches!(
                self.current()
                    .text(&self.source)
                    .to_ascii_lowercase()
                    .as_str(),
                "format" | "informat" | "label" | "length" | "transcode"
            )
            && self.nth(1).kind == TokenKind::Eq
    }

    fn parse_sql_column_modifier(&mut self) -> Vec<Token> {
        let mut tokens = vec![self.bump()];
        if self.at(TokenKind::Eq) {
            tokens.push(self.bump());
        }
        let mut first = true;
        while !self.at_eof() {
            if !first {
                if self.at(TokenKind::Comma)
                    || self.at(TokenKind::Semi)
                    || self.at(TokenKind::RParen)
                    || self.at_keyword("as")
                    || self.at_sql_query_clause_boundary()
                    || self.at_sql_column_modifier()
                {
                    break;
                }
                let Some(previous) = tokens.last() else {
                    break;
                };
                let adjacent_value_part = previous.is_adjacent_to(self.current())
                    && matches!(
                        self.current().kind,
                        TokenKind::Ident | TokenKind::Number | TokenKind::Dot | TokenKind::Dollar
                    );
                if !adjacent_value_part {
                    break;
                }
            }
            tokens.push(self.bump());
            first = false;
        }
        tokens
    }

    fn at_qualified_wildcard(&self) -> bool {
        if !matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
            return false;
        }
        let mut index = self.pos + 1;
        loop {
            if self
                .tokens
                .get(index)
                .is_some_and(|token| token.kind == TokenKind::Dot)
                && self
                    .tokens
                    .get(index + 1)
                    .is_some_and(|token| token.kind == TokenKind::Star)
            {
                return true;
            }
            if self
                .tokens
                .get(index)
                .is_some_and(|token| token.kind == TokenKind::Dot)
                && self.tokens.get(index + 1).is_some_and(|token| {
                    matches!(token.kind, TokenKind::Ident | TokenKind::MacroAmp)
                })
            {
                index += 2;
                continue;
            }
            return false;
        }
    }

    fn parse_sql_wildcard_qualifier(&mut self) -> NameCst {
        let mut parts = Vec::new();
        if self.at(TokenKind::Ident) {
            parts.push(NamePartCst::Ident(self.bump()));
        } else if self.at(TokenKind::MacroAmp) {
            // Macro-qualified wildcards are rare; retain the first macro token as a simple part.
            parts.push(NamePartCst::Ident(self.bump()));
        }
        while self.at(TokenKind::Dot) && matches!(self.nth(1).kind, TokenKind::Ident) {
            let dot = self.bump();
            let ident = self.bump();
            parts.push(NamePartCst::Dot(dot));
            parts.push(NamePartCst::Ident(ident));
        }
        NameCst { parts }
    }

    fn at_sql_query_clause_boundary(&self) -> bool {
        self.at_sql_statement_end()
            || self.at(TokenKind::RParen)
            || self.at_keyword("from")
            || self.at_keyword("where")
            || self.at_keyword("group")
            || self.at_keyword("having")
            || self.at_keyword("order")
            || self.at_sql_set_op_start()
    }

    fn at_sql_statement_end(&self) -> bool {
        self.at_eof()
            || self.at(TokenKind::Semi)
            || self.at_keyword("run")
            || self.at_keyword("quit")
    }

    fn at_sql_set_op_start(&self) -> bool {
        self.at_keyword("union")
            || self.at_keyword("intersect")
            || self.at_keyword("except")
            || (self.at_keyword("outer") && self.nth_keyword(1, "union"))
    }

    fn eat_sql_set_op(&mut self) -> Option<(Token, Option<Token>)> {
        let outer_kw = if self.at_keyword("outer") && self.nth_keyword(1, "union") {
            Some(self.bump())
        } else {
            None
        };
        if self.at_keyword("union") || self.at_keyword("intersect") || self.at_keyword("except") {
            Some((self.bump(), outer_kw))
        } else {
            None
        }
    }

    fn at_sql_statement_start(&self) -> bool {
        self.at_keyword("select")
            || (self.at(TokenKind::LParen) && self.starts_sql_subquery())
            || self.at_keyword("create")
            || self.at_keyword("insert")
            || self.at_keyword("update")
            || self.at_keyword("delete")
            || self.at_keyword("drop")
            || self.at_keyword("alter")
            || self.at_keyword("reset")
            || self.at_keyword("describe")
            || self.at_keyword("validate")
            || self.at_keyword("connect")
            || self.at_keyword("execute")
            || self.at_keyword("disconnect")
            || self.current().kind == TokenKind::MacroIdent
    }
}

enum SqlRawKind {
    Reset,
    Describe,
}

fn sql_into_name_token(name: &NameCst) -> Token {
    let mut first = None;
    let mut last = None;
    for part in &name.parts {
        let tokens: &[Token] = match part {
            NamePartCst::Ident(token) | NamePartCst::Dot(token) => std::slice::from_ref(token),
            NamePartCst::MacroVar(macro_var) => &macro_var.tokens,
        };
        for token in tokens {
            first.get_or_insert(token.clone());
            last = Some(token.clone());
        }
    }
    match (first, last) {
        (Some(first), Some(last)) => Token {
            kind: TokenKind::Ident,
            range: sast_source::TextRange::new(first.range.start, last.range.end),
            leading_trivia: Vec::new(),
            trailing_trivia: Vec::new(),
        },
        _ => Token {
            kind: TokenKind::Ident,
            range: sast_source::TextRange::empty(0),
            leading_trivia: Vec::new(),
            trailing_trivia: Vec::new(),
        },
    }
}
