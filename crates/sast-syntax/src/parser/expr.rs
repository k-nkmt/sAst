use std::sync::Arc;

use sast_source::{Diagnostic, DiagnosticCategory, FileId, TextRange, TextSpan};

use crate::codes;
use crate::cst::{
    ElseExprClauseCst, ExprCst, ExprRootCst, FormatLiteralCst, MacroCallCst, MacroVarRefCst,
    NameCst, NamePartCst, ParseResult, SeparatedItem, WhenExprClauseCst,
};
use crate::lexer::{LexerMode, lex};
use crate::token::{Token, TokenKind};

use super::Parser;

pub fn parse_expression(file_id: FileId, source: impl Into<Arc<str>>) -> ParseResult<ExprRootCst> {
    let source = source.into();
    let lexed = lex(file_id, &source, LexerMode::Expression);
    let eof = lexed
        .tokens
        .last()
        .cloned()
        .expect("lexer always emits eof");
    let mut parser = Parser::new(
        file_id,
        Arc::clone(&source),
        &lexed.tokens,
        lexed.diagnostics,
        false,
    );
    let expr = parser.parse_expr(0);
    let mut trailing_tokens = Vec::new();
    while !parser.at_eof() {
        trailing_tokens.push(parser.bump());
    }
    if let Some(first) = trailing_tokens.first() {
        let span = parser.span(first);
        parser.push_syntax_diagnostic(
            Diagnostic::error(
                codes::SYN_UNEXPECTED_TOKEN,
                DiagnosticCategory::Syntax,
                "unexpected tokens after expression",
            )
            .with_primary_label(span, "unexpected token after expression"),
        );
    }

    ParseResult {
        cst: ExprRootCst {
            file_id,
            source,
            expr,
            trailing_tokens,
            eof,
        },
        diagnostics: parser.diagnostics,
    }
}

impl Parser<'_> {
    pub(crate) fn parse_expr(&mut self, min_bp: u8) -> ExprCst {
        let mut lhs = self.parse_prefix();

        loop {
            if self.at_eof() {
                break;
            }

            if let Some((l_bp, r_bp)) = self.in_binding_power() {
                if l_bp < min_bp {
                    break;
                }

                if self.at_keyword("is") {
                    lhs = self.parse_is_null(lhs);
                    continue;
                }
                if self.at_keyword("in") || (self.at_keyword("not") && self.nth_keyword(1, "in")) {
                    lhs = self.parse_in_expr(lhs);
                    continue;
                }
                if self.at_keyword("between")
                    || (self.at_keyword("not") && self.nth_keyword(1, "between"))
                {
                    lhs = self.parse_between_expr(lhs);
                    continue;
                }
                if self.at_keyword("like")
                    || self.at_keyword("contains")
                    || (self.at_keyword("not")
                        && (self.nth_keyword(1, "like") || self.nth_keyword(1, "contains")))
                {
                    let not_kw = if self.at_keyword("not") {
                        Some(self.bump())
                    } else {
                        None
                    };
                    let op = self.bump();
                    let rhs = self.parse_expr(r_bp);
                    lhs = ExprCst::Binary {
                        lhs: Box::new(lhs),
                        not_kw,
                        op,
                        colon: None,
                        rhs: Box::new(rhs),
                    };
                    continue;
                }

                let op = self.bump();
                let colon = if self.is_comparison_op(&op)
                    && self.at(TokenKind::Colon)
                    && op.is_adjacent_to(self.current())
                {
                    Some(self.bump())
                } else {
                    None
                };
                let rhs = self.parse_expr(r_bp);
                lhs = ExprCst::Binary {
                    lhs: Box::new(lhs),
                    not_kw: None,
                    op,
                    colon,
                    rhs: Box::new(rhs),
                };
                continue;
            }

            break;
        }

        lhs
    }

    fn parse_prefix(&mut self) -> ExprCst {
        if self.at_keyword("not")
            && self.nth_keyword(1, "exists")
            && self.nth_starts_sql_subquery(2)
        {
            let mark = self.mark();
            self.bump();
            self.bump();
            let lparen = self.bump();
            let query = self.parse_sql_query();
            self.expected_close(TokenKind::RParen, &lparen);
            return ExprCst::Exists {
                negated: true,
                query: Box::new(query),
                tokens: self.tokens_since(mark),
            };
        }
        if self.at_keyword("exists") && self.nth_starts_sql_subquery(1) {
            let mark = self.mark();
            self.bump();
            let lparen = self.bump();
            let query = self.parse_sql_query();
            self.expected_close(TokenKind::RParen, &lparen);
            return ExprCst::Exists {
                negated: false,
                query: Box::new(query),
                tokens: self.tokens_since(mark),
            };
        }

        if self.at_keyword("not")
            || self.at(TokenKind::Plus)
            || self.at(TokenKind::Minus)
            || self.at(TokenKind::Caret)
            || self.at(TokenKind::Tilde)
            || self.at(TokenKind::NotSign)
        {
            let op = self.bump();
            let operand = self.parse_expr(70);
            return ExprCst::Unary {
                op,
                operand: Box::new(operand),
            };
        }

        if self.at_keyword("case") {
            return self.parse_case_expr();
        }

        if self.at_keyword("calculated")
            && matches!(self.nth(1).kind, TokenKind::Ident | TokenKind::MacroAmp)
            && !self.is_expr_infix_or_clause_keyword(self.nth(1))
        {
            let calculated_kw = self.bump();
            let name = self.parse_name();
            return ExprCst::Calculated {
                calculated_kw,
                name,
            };
        }

        match self.current().kind {
            TokenKind::Number
            | TokenKind::String
            | TokenKind::UnclosedString
            | TokenKind::DateLiteral
            | TokenKind::DatetimeLiteral
            | TokenKind::TimeLiteral
            | TokenKind::Dot => ExprCst::Literal(self.bump()),
            TokenKind::Ident => {
                let name = self.parse_name();
                self.parse_postfix_name(name)
            }
            TokenKind::MacroAmp => {
                let name = self.parse_name();
                self.parse_postfix_name(name)
            }
            TokenKind::MacroIdent => self.parse_macro_call(),
            TokenKind::LParen => {
                if self.starts_sql_subquery() {
                    let mark = self.mark();
                    let lparen = self.bump();
                    let query = self.parse_sql_query();
                    self.expected_close(TokenKind::RParen, &lparen);
                    return ExprCst::Subquery {
                        query: Box::new(query),
                        tokens: self.tokens_since(mark),
                    };
                }
                let lparen = self.bump();
                let expr = self.parse_expr(0);
                let rparen = self.expected_close(TokenKind::RParen, &lparen);
                ExprCst::Paren {
                    lparen,
                    expr: Box::new(expr),
                    rparen,
                }
            }
            _ => self.parse_error_expr(),
        }
    }

    fn parse_error_expr(&mut self) -> ExprCst {
        if self.is_sync_token() {
            self.unexpected_current("expected expression");
            return ExprCst::Error { tokens: Vec::new() };
        }

        self.unexpected_current("unexpected token in expression");
        let mut tokens = Vec::new();
        while !self.is_sync_token() {
            tokens.push(self.bump());
        }
        ExprCst::Error { tokens }
    }

    pub(crate) fn parse_postfix_name(&mut self, name: NameCst) -> ExprCst {
        if self.at(TokenKind::LParen) {
            return self.parse_call(name);
        }
        if self.at(TokenKind::LBracket) || self.at(TokenKind::LBrace) {
            return self.parse_subscript(name);
        }
        ExprCst::Name(name)
    }

    pub(crate) fn parse_name(&mut self) -> NameCst {
        let mut parts = Vec::new();
        let mut last_token: Option<Token> = None;

        if self.at(TokenKind::Ident) {
            let token = self.bump();
            last_token = Some(token.clone());
            parts.push(NamePartCst::Ident(token));
        } else if self.at(TokenKind::MacroAmp) {
            let macro_var = self.parse_macro_var_ref();
            last_token = macro_var.tokens.last().cloned();
            parts.push(NamePartCst::MacroVar(macro_var));
        }

        while let Some(last) = last_token.clone() {
            if !last.is_adjacent_to(self.current()) {
                break;
            }

            if self.at(TokenKind::MacroIdent)
                && self.nth(1).kind == TokenKind::LParen
                && self.current().is_adjacent_to(self.nth(1))
            {
                let mut tokens = vec![self.bump()];
                let mut depth = 0usize;
                while !self.at_eof() {
                    let token = self.bump();
                    match token.kind {
                        TokenKind::LParen => depth += 1,
                        TokenKind::RParen => {
                            depth = depth.saturating_sub(1);
                            tokens.push(token);
                            if depth == 0 {
                                break;
                            }
                            continue;
                        }
                        _ => {}
                    }
                    tokens.push(token);
                }
                last_token = tokens.last().cloned();
                parts.push(NamePartCst::MacroVar(MacroVarRefCst { tokens }));
                continue;
            }

            if self.at(TokenKind::MacroAmp) {
                let macro_var = self.parse_macro_var_ref();
                last_token = macro_var.tokens.last().cloned();
                parts.push(NamePartCst::MacroVar(macro_var));
                continue;
            }

            if self.at(TokenKind::Dot) {
                let dot = self.bump();
                last_token = Some(dot.clone());
                parts.push(NamePartCst::Dot(dot));
                continue;
            }

            if self.at(TokenKind::Ident)
                && last_token
                    .as_ref()
                    .is_some_and(|token| token.kind == TokenKind::Dot)
            {
                let ident = self.bump();
                last_token = Some(ident.clone());
                parts.push(NamePartCst::Ident(ident));
                continue;
            }

            break;
        }

        NameCst { parts }
    }

    fn parse_macro_var_ref(&mut self) -> MacroVarRefCst {
        let mut tokens = Vec::new();
        let mut previous: Option<Token> = None;

        while matches!(
            self.current().kind,
            TokenKind::MacroAmp | TokenKind::Ident | TokenKind::Dot
        ) {
            if let Some(previous) = &previous
                && !previous.is_adjacent_to(self.current())
            {
                break;
            }
            let token = self.bump();
            let stop_after_dot = token.kind == TokenKind::Dot
                && !matches!(self.current().kind, TokenKind::Dot | TokenKind::MacroAmp);
            previous = Some(token.clone());
            tokens.push(token);
            if stop_after_dot {
                break;
            }
        }

        MacroVarRefCst { tokens }
    }

    fn parse_macro_call(&mut self) -> ExprCst {
        let name = self.bump();
        let mut lparen = None;
        let mut raw_tokens = Vec::new();
        let mut rparen = None;

        if self.at(TokenKind::LParen) {
            let open = self.bump();
            lparen = Some(open.clone());
            let mut depth = 1usize;
            while !self.at_eof() && depth > 0 {
                let token = self.bump();
                match token.kind {
                    TokenKind::LParen => {
                        depth += 1;
                        raw_tokens.push(token);
                    }
                    TokenKind::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            rparen = Some(token);
                        } else {
                            raw_tokens.push(token);
                        }
                    }
                    _ => raw_tokens.push(token),
                }
            }
            if rparen.is_none() {
                let primary =
                    TextSpan::raw(self.file_id, TextRange::empty(self.current().range.start));
                self.push_syntax_diagnostic(
                    Diagnostic::error(
                        codes::SYN_EXPECTED_TOKEN,
                        DiagnosticCategory::Syntax,
                        "expected `)` after macro call arguments",
                    )
                    .with_primary_label(primary, "macro call is unclosed here")
                    .with_secondary_label(self.span(&open), "macro call opens here"),
                );
            }
        }

        ExprCst::MacroCall(MacroCallCst {
            name,
            lparen,
            raw_tokens,
            rparen,
        })
    }

    fn parse_call(&mut self, callee: NameCst) -> ExprCst {
        let lparen = self.bump();
        let mut args = Vec::new();
        let callee_text = name_text(&callee, &self.source).to_ascii_lowercase();
        let format_second_arg = matches!(
            callee_text.as_str(),
            "put" | "input" | "putn" | "inputn" | "putc" | "inputc"
        );

        while !self.at(TokenKind::RParen) && !self.at_eof() {
            let index = args.len();
            let item = if self.at(TokenKind::Comma) {
                ExprCst::Omitted(TextRange::empty(self.current().range.start))
            } else if self.at(TokenKind::Star)
                && matches!(self.nth(1).kind, TokenKind::Comma | TokenKind::RParen)
            {
                ExprCst::Wildcard(self.bump())
            } else if self.at_keyword("distinct")
                && !matches!(
                    self.nth(1).kind,
                    TokenKind::Comma | TokenKind::RParen | TokenKind::Eq
                )
            {
                let distinct_kw = self.bump();
                let expr = self.parse_expr(0);
                ExprCst::Distinct {
                    distinct_kw,
                    expr: Box::new(expr),
                }
            } else if let Some(special) = self.parse_special_call_arg() {
                special
            } else if format_second_arg && index == 1 {
                self.try_parse_format_literal()
                    .map(ExprCst::FormatLiteral)
                    .unwrap_or_else(|| self.parse_expr(0))
            } else {
                self.parse_expr(0)
            };
            let separator = self.eat(TokenKind::Comma);
            args.push(SeparatedItem { item, separator });
            if args.last().is_some_and(|arg| arg.separator.is_none()) {
                break;
            }
        }

        let rparen = self.expected_close(TokenKind::RParen, &lparen);
        ExprCst::Call {
            callee,
            lparen,
            args,
            rparen,
        }
    }

    pub(crate) fn parse_special_call_arg(&mut self) -> Option<ExprCst> {
        if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp)
            && self.nth(1).kind == TokenKind::Colon
        {
            let name = self.bump();
            let colon = self.bump();
            let value = self.parse_expr(0);
            return Some(ExprCst::NamedArg {
                name,
                colon,
                value: Box::new(value),
            });
        }

        if self.at_keyword("of")
            && !matches!(
                self.nth(1).kind,
                TokenKind::Comma | TokenKind::RParen | TokenKind::Eq
            )
        {
            let mut tokens = vec![self.bump()];
            let mut depth = 0usize;
            while !self.at_eof() {
                if depth == 0 && matches!(self.current().kind, TokenKind::Comma | TokenKind::RParen)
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
                tokens.push(token);
            }
            return Some(ExprCst::OfVarList { tokens });
        }

        None
    }

    fn parse_subscript(&mut self, target: NameCst) -> ExprCst {
        let open = self.bump();
        let close_kind = if open.kind == TokenKind::LBracket {
            TokenKind::RBracket
        } else {
            TokenKind::RBrace
        };
        let mut indices = Vec::new();
        while !self.at(close_kind) && !self.at_eof() {
            let item = self.parse_expr(0);
            let separator = self.eat(TokenKind::Comma);
            indices.push(SeparatedItem { item, separator });
            if indices
                .last()
                .is_some_and(|index| index.separator.is_none())
            {
                break;
            }
        }
        let close = self.expected_close(close_kind, &open);
        ExprCst::Subscript {
            target,
            open,
            indices,
            close,
        }
    }

    fn parse_case_expr(&mut self) -> ExprCst {
        let case_kw = self.bump();
        let operand = if self.at_keyword("when") {
            None
        } else {
            Some(Box::new(self.parse_expr(0)))
        };
        let mut when_clauses = Vec::new();
        let mut else_clause = None;

        while self.at_keyword("when") {
            let when_kw = self.bump();
            let condition = self.parse_expr(0);
            let then_kw = self.eat_keyword("then");
            if then_kw.is_none() {
                self.expected_keyword("then", &when_kw);
            }
            let value = self.parse_expr(0);
            when_clauses.push(WhenExprClauseCst {
                when_kw,
                condition,
                then_kw,
                value,
            });
        }

        if self.at_keyword("else") {
            let else_kw = self.bump();
            let value = self.parse_expr(0);
            else_clause = Some(ElseExprClauseCst {
                else_kw,
                value: Box::new(value),
            });
        }

        let end_kw = self.eat_keyword("end");
        if end_kw.is_none() {
            let primary = if self.at_eof() {
                TextSpan::raw(self.file_id, TextRange::empty(self.current().range.start))
            } else {
                self.span(self.current())
            };
            self.push_syntax_diagnostic(
                Diagnostic::error(
                    codes::SYN_EXPECTED_TOKEN,
                    DiagnosticCategory::Syntax,
                    "expected END for CASE expression",
                )
                .with_primary_label(primary, "CASE expression is unclosed here")
                .with_secondary_label(self.span(&case_kw), "CASE starts here"),
            );
        }

        ExprCst::Case {
            case_kw,
            operand,
            when_clauses,
            else_clause,
            end_kw,
        }
    }

    fn expected_keyword(&mut self, keyword: &'static str, open: &Token) {
        let primary = if self.at_eof() {
            TextSpan::raw(self.file_id, TextRange::empty(self.current().range.start))
        } else {
            self.span(self.current())
        };
        if self.in_stmt_recovery {
            return;
        }
        self.in_stmt_recovery = true;
        self.push_syntax_diagnostic(
            Diagnostic::error(
                codes::SYN_EXPECTED_TOKEN,
                DiagnosticCategory::Syntax,
                format!("expected {keyword}"),
            )
            .with_primary_label(primary, format!("expected {keyword} here"))
            .with_secondary_label(self.span(open), "related clause starts here"),
        );
    }

    fn parse_is_null(&mut self, lhs: ExprCst) -> ExprCst {
        let is_kw = self.bump();
        let not_kw = self.eat_keyword("not");
        let target_kw = if self.at_keyword("null") || self.at_keyword("missing") {
            self.bump()
        } else {
            self.unexpected_current("expected NULL or MISSING after IS");
            if self.at_eof() || self.is_sync_token() {
                self.synthetic_token(TokenKind::Ident)
            } else {
                self.bump()
            }
        };
        ExprCst::IsNull {
            lhs: Box::new(lhs),
            is_kw,
            not_kw,
            target_kw,
        }
    }

    fn parse_between_expr(&mut self, lhs: ExprCst) -> ExprCst {
        let not_kw = if self.at_keyword("not") {
            Some(self.bump())
        } else {
            None
        };
        let between_kw = self.bump();
        let low = self.parse_expr(41);
        let and_kw = self.eat_keyword("and");
        if and_kw.is_none() {
            self.expected_keyword("AND", &between_kw);
        }
        let high = self.parse_expr(41);
        ExprCst::Between {
            lhs: Box::new(lhs),
            not_kw,
            between_kw,
            low: Box::new(low),
            and_kw,
            high: Box::new(high),
        }
    }

    fn parse_in_expr(&mut self, lhs: ExprCst) -> ExprCst {
        let not_kw = if self.at_keyword("not") {
            Some(self.bump())
        } else {
            None
        };
        let in_kw = self.bump();
        let colon = if self.at(TokenKind::Colon) && in_kw.is_adjacent_to(self.current()) {
            Some(self.bump())
        } else {
            None
        };
        let lparen = if self.at(TokenKind::LParen) {
            self.bump()
        } else {
            self.expected_keyword("`(` after IN", &in_kw);
            self.synthetic_token(TokenKind::LParen)
        };

        let mut items = Vec::new();
        if !lparen.range.is_empty()
            && (self.at_keyword("select")
                || (self.at(TokenKind::LParen) && self.starts_sql_subquery()))
        {
            let query_mark = self.mark();
            let query = self.parse_sql_query();
            items.push(SeparatedItem {
                item: ExprCst::Subquery {
                    query: Box::new(query),
                    tokens: self.tokens_since(query_mark),
                },
                separator: None,
            });
            let rparen = self.expected_close(TokenKind::RParen, &lparen);
            return ExprCst::In {
                lhs: Box::new(lhs),
                not_kw,
                in_kw,
                colon,
                lparen,
                items,
                rparen,
            };
        }
        while !lparen.range.is_empty()
            && !self.at(TokenKind::RParen)
            && !self.at_eof()
            && !self.at(TokenKind::Semi)
        {
            if self.at_keyword("then") {
                self.unexpected_current("expected expression in IN list");
                let token = self.bump();
                let separator = self.eat(TokenKind::Comma);
                items.push(SeparatedItem {
                    item: ExprCst::Error {
                        tokens: vec![token],
                    },
                    separator,
                });
                continue;
            }
            let before = self.pos;
            let item = self.parse_expr(0);
            let separator = self.eat(TokenKind::Comma);
            items.push(SeparatedItem { item, separator });
            if self.pos == before {
                break;
            }
        }
        let rparen = if lparen.range.is_empty() {
            None
        } else {
            self.expected_close(TokenKind::RParen, &lparen)
        };

        ExprCst::In {
            lhs: Box::new(lhs),
            not_kw,
            in_kw,
            colon,
            lparen,
            items,
            rparen,
        }
    }

    fn try_parse_format_literal(&mut self) -> Option<FormatLiteralCst> {
        let mut cursor = self.pos;
        if matches!(
            self.tokens.get(cursor).map(|token| token.kind),
            Some(TokenKind::Question | TokenKind::QuestionQuestion)
        ) {
            cursor += 1;
        }

        let mut count = 0usize;
        let mut previous_index = cursor;
        if self.tokens.get(cursor)?.kind == TokenKind::Dollar {
            previous_index = cursor;
            cursor += 1;
            count = 1;
        }

        while matches!(
            self.tokens.get(cursor).map(|token| token.kind),
            Some(TokenKind::Ident | TokenKind::Number | TokenKind::Dot)
        ) {
            if count > 0 && !self.tokens[previous_index].is_adjacent_to(&self.tokens[cursor]) {
                break;
            }
            previous_index = cursor;
            cursor += 1;
            count += 1;
            if count > 4 {
                return None;
            }
        }
        if count == 0 {
            return None;
        }

        let format_end = cursor;
        let last = &self.tokens[format_end - 1];
        let ends_format = last.kind == TokenKind::Dot || last.text(&self.source).ends_with('.');
        if !ends_format {
            return None;
        }

        if self.tokens.get(cursor).map(|token| token.kind) == Some(TokenKind::Minus)
            && self.tokens.get(cursor + 1).is_some_and(|token| {
                token.kind == TokenKind::Ident
                    && matches!(
                        token.text(&self.source).to_ascii_lowercase().as_str(),
                        "l" | "c" | "r"
                    )
            })
        {
            cursor += 2;
        }

        let followed_by_boundary = matches!(
            self.tokens.get(cursor).map(|token| token.kind),
            Some(TokenKind::Comma | TokenKind::RParen)
        );
        if !followed_by_boundary {
            return None;
        }

        let mut tokens = Vec::new();
        while self.pos < cursor {
            tokens.push(self.bump());
        }
        Some(FormatLiteralCst { tokens })
    }

    fn is_comparison_op(&self, token: &Token) -> bool {
        if matches!(
            token.kind,
            TokenKind::Eq
                | TokenKind::EqEq
                | TokenKind::BangEq
                | TokenKind::CaretEq
                | TokenKind::TildeEq
                | TokenKind::NotEq
                | TokenKind::Gt
                | TokenKind::Ge
                | TokenKind::Lt
                | TokenKind::Le
                | TokenKind::Question
        ) {
            return true;
        }
        token.kind == TokenKind::Ident
            && matches!(
                token.text(&self.source).to_ascii_lowercase().as_str(),
                "eq" | "ne" | "gt" | "ge" | "lt" | "le"
            )
    }

    fn is_expr_infix_or_clause_keyword(&self, token: &Token) -> bool {
        token.kind == TokenKind::Ident
            && matches!(
                token.text(&self.source).to_ascii_lowercase().as_str(),
                "and"
                    | "or"
                    | "not"
                    | "eq"
                    | "ne"
                    | "lt"
                    | "le"
                    | "gt"
                    | "ge"
                    | "in"
                    | "is"
                    | "like"
                    | "contains"
                    | "between"
                    | "mod"
                    | "then"
                    | "else"
                    | "when"
                    | "end"
            )
    }

    fn in_binding_power(&self) -> Option<(u8, u8)> {
        if self.at_keyword("is") || self.at_keyword("in") {
            return Some((40, 41));
        }
        if self.at_keyword("not") && self.nth_keyword(1, "in") {
            return Some((40, 41));
        }
        if self.at_keyword("between") || self.at_keyword("like") || self.at_keyword("contains") {
            return Some((40, 41));
        }
        if self.at_keyword("not")
            && (self.nth_keyword(1, "between")
                || self.nth_keyword(1, "like")
                || self.nth_keyword(1, "contains"))
        {
            return Some((40, 41));
        }
        if self.at_keyword("or") {
            return Some((20, 21));
        }
        if self.at_keyword("and") {
            return Some((30, 31));
        }
        if self.at_keyword("mod") {
            return Some((60, 61));
        }
        if self.at_keyword("eq")
            || self.at_keyword("ne")
            || self.at_keyword("gt")
            || self.at_keyword("ge")
            || self.at_keyword("lt")
            || self.at_keyword("le")
        {
            return Some((40, 41));
        }

        match self.current().kind {
            TokenKind::PipePipe | TokenKind::BangBang => Some((10, 11)),
            TokenKind::Pipe => Some((20, 21)),
            TokenKind::Ampersand => Some((30, 31)),
            TokenKind::Eq
            | TokenKind::EqEq
            | TokenKind::BangEq
            | TokenKind::CaretEq
            | TokenKind::TildeEq
            | TokenKind::NotEq
            | TokenKind::Gt
            | TokenKind::Ge
            | TokenKind::Lt
            | TokenKind::Le
            | TokenKind::Question => Some((40, 41)),
            TokenKind::Plus | TokenKind::Minus => Some((50, 51)),
            TokenKind::Star | TokenKind::Slash => Some((60, 61)),
            TokenKind::StarStar => Some((81, 80)),
            _ => None,
        }
    }
}

fn name_text(name: &NameCst, source: &str) -> String {
    let mut out = String::new();
    for part in &name.parts {
        match part {
            NamePartCst::Ident(token) | NamePartCst::Dot(token) => {
                out.push_str(token.text(source));
            }
            NamePartCst::MacroVar(_) => {}
        }
    }
    out
}
