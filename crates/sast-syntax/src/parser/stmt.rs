use std::sync::Arc;

use sast_source::FileId;

use crate::codes;
use crate::cst::{
    AssignStmtCst, DataStepCst, DatalinesStmtCst, DatasetIoStmtCst, DatasetOptionCst,
    DatasetOptionsCst, DatasetRefCst, DoKindCst, DoStmtCst, DoValueItemCst, ErrorNodeCst, ExprCst,
    FormatStmtCst, GenericStmtCst, IfStmtCst, NameCst, OtherwiseStmtClauseCst, ParseResult,
    ProgramCst, ProgramItemCst, RetainElementCst, RetainStmtCst, SelectStmtCst, SeparatedItem,
    SimpleStmtCst, StmtCst, SubsettingIfStmtCst, SumStmtCst, WhenStmtClauseCst, WhereStmtCst,
};
use crate::lexer::{LexResult, LexerMode, lex};
use crate::token::TokenKind;

use super::Parser;

fn is_global_statement_keyword(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "options"
            | "option"
            | "libname"
            | "filename"
            | "ods"
            | "dm"
            | "endsas"
            | "run"
            | "quit"
            | "goptions"
            | "page"
            | "skip"
            | "x"
            | "systask"
            | "lock"
            | "rsubmit"
            | "endrsubmit"
            | "signon"
            | "signoff"
            | "catname"
            | "sasfile"
            | "missing"
            | "resetline"
    ) {
        return true;
    }
    ["title", "footnote", "symbol", "axis", "pattern", "legend"]
        .iter()
        .any(|prefix| {
            lower
                .strip_prefix(prefix)
                .is_some_and(|suffix| suffix.bytes().all(|byte| byte.is_ascii_digit()))
        })
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ParseOptions {
    pub strict_macro_syntax: bool,
}

pub fn parse_program(file_id: FileId, source: impl Into<Arc<str>>) -> ParseResult<ProgramCst> {
    parse_program_with_options(file_id, source, ParseOptions::default())
}

pub fn parse_program_with_options(
    file_id: FileId,
    source: impl Into<Arc<str>>,
    options: ParseOptions,
) -> ParseResult<ProgramCst> {
    let source = source.into();
    let lexed = lex(file_id, &source, LexerMode::Program);
    parse_program_from_lexed(file_id, source, &lexed, options)
}

pub fn parse_program_with_lexed(
    file_id: FileId,
    source: &str,
    lexed: &LexResult,
    options: ParseOptions,
) -> ParseResult<ProgramCst> {
    parse_program_from_lexed(file_id, Arc::from(source), lexed, options)
}

fn parse_program_from_lexed(
    file_id: FileId,
    source: Arc<str>,
    lexed: &LexResult,
    options: ParseOptions,
) -> ParseResult<ProgramCst> {
    let eof = lexed
        .tokens
        .last()
        .cloned()
        .expect("lexer always emits eof");
    let mut parser = Parser::new(
        file_id,
        Arc::clone(&source),
        &lexed.tokens,
        lexed.diagnostics.clone(),
        options.strict_macro_syntax,
    );
    let mut items = Vec::new();
    while !parser.at_eof() {
        let before = parser.pos;
        items.push(parser.parse_program_item());
        if parser.pos == before {
            parser.bump();
        }
    }

    ParseResult {
        cst: ProgramCst {
            file_id,
            source,
            items,
            eof,
        },
        diagnostics: parser.diagnostics,
    }
}

impl Parser<'_> {
    pub(crate) fn parse_program_item(&mut self) -> ProgramItemCst {
        self.in_stmt_recovery = false;
        if self.at(TokenKind::Semi) {
            return ProgramItemCst::Empty(self.bump());
        }
        if self.at_macro("%macro") {
            return ProgramItemCst::MacroDef(self.parse_macro_def());
        }
        if self.current().kind == TokenKind::MacroIdent {
            return ProgramItemCst::MacroStmt(self.parse_macro_stmt());
        }
        if self.at_keyword("data") {
            return ProgramItemCst::DataStep(self.parse_data_step());
        }
        if self.at_keyword("proc") {
            return ProgramItemCst::ProcStep(self.parse_proc_step());
        }
        if self.at(TokenKind::Ident) {
            let text = self.current().text(&self.source);
            let is_assignment_like = matches!(self.nth(1).kind, TokenKind::Eq | TokenKind::Plus);
            if is_global_statement_keyword(text) && !is_assignment_like {
                let tokens = self.consume_global_statement_tokens();
                let has_semi = tokens
                    .last()
                    .is_some_and(|token| token.kind == TokenKind::Semi);
                if !has_semi {
                    self.report_statement_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "expected `;` after global statement",
                    );
                }
                return ProgramItemCst::GlobalStmt(GenericStmtCst { tokens });
            }
            self.report_statement_error(
                codes::SYN_UNEXPECTED_TOKEN,
                "unexpected statement outside DATA or PROC step",
            );
            return ProgramItemCst::Error(ErrorNodeCst {
                tokens: self.consume_global_statement_tokens(),
            });
        }
        self.report_statement_error(codes::SYN_UNEXPECTED_TOKEN, "unexpected token at top level");
        ProgramItemCst::Error(self.parse_error_node())
    }

    fn at_global_statement_boundary(&self) -> bool {
        let boundary_keyword = |keyword: &str| {
            self.at_keyword(keyword) && !matches!(self.nth(1).kind, TokenKind::Eq | TokenKind::Plus)
        };
        boundary_keyword("data")
            || boundary_keyword("proc")
            || self.at_macro("%macro")
            || self.at_macro("%mend")
    }

    fn consume_global_statement_tokens(&mut self) -> Vec<crate::token::Token> {
        let mut tokens = Vec::new();
        let mut depth = 0usize;
        while !self.at_eof() {
            if self.consume_inline_macro_control_tokens(&mut tokens) {
                continue;
            }
            if depth == 0 && !tokens.is_empty() && self.at_global_statement_boundary() {
                break;
            }
            let token = self.bump();
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1)
                }
                TokenKind::Semi if depth == 0 => {
                    tokens.push(token);
                    break;
                }
                _ => {}
            }
            tokens.push(token);
        }
        tokens
    }

    pub(crate) fn parse_error_node(&mut self) -> ErrorNodeCst {
        let tokens = self.consume_through_semicolon();
        self.in_stmt_recovery = false;
        ErrorNodeCst { tokens }
    }

    pub(crate) fn parse_data_step(&mut self) -> DataStepCst {
        let mark = self.mark();
        let data_kw = self.bump();
        let mut datasets = Vec::new();
        while !self.at(TokenKind::Semi) && !self.at_eof() {
            let mut parse_item = |parser: &mut Self| {
                if matches!(
                    parser.current().kind,
                    TokenKind::Ident | TokenKind::MacroAmp
                ) {
                    datasets.push(parser.parse_dataset_ref());
                    true
                } else {
                    false
                }
            };
            if self.try_parse_inline_macro_control(&mut parse_item) {
                continue;
            }
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                datasets.push(self.parse_dataset_ref());
            } else {
                self.report_statement_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "unexpected token in DATA header",
                );
                self.bump();
            }
            if self.at_eof() {
                break;
            }
        }
        let header_semi = self.eat(TokenKind::Semi);
        if header_semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after DATA header",
            );
        }

        let mut body = Vec::new();
        let mut run_kw = None;
        let mut run_semi = None;
        while !self.at_eof() {
            if self.at_keyword("run") && !self.looks_like_assign_or_sum() {
                run_kw = Some(self.bump());
                run_semi = self.eat(TokenKind::Semi);
                if run_semi.is_none() {
                    if self.at_step_boundary() {
                        self.report_statement_error(
                            codes::SYN_EXPECTED_TOKEN,
                            "expected `;` after RUN",
                        );
                    } else {
                        self.report_statement_error(
                            codes::SYN_UNEXPECTED_TOKEN,
                            "unexpected argument in argumentless statement",
                        );
                    }
                }
                break;
            }
            if (self.at_keyword("data")
                || self.at_keyword("proc")
                || self.at_macro("%macro")
                || self.at_macro("%mend"))
                && !self.looks_like_assign_or_sum()
            {
                break;
            }
            let before = self.pos;
            body.push(self.parse_stmt());
            if self.pos == before {
                self.bump();
            }
        }

        DataStepCst {
            data_kw,
            datasets,
            header_semi,
            body,
            run_kw,
            run_semi,
            tokens: self.tokens_since(mark),
        }
    }

    pub(crate) fn parse_dataset_ref(&mut self) -> DatasetRefCst {
        let mark = self.mark();
        let name = if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
            self.parse_name()
        } else {
            NameCst { parts: Vec::new() }
        };
        let options = if self.at(TokenKind::LParen) {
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

    pub(crate) fn parse_dataset_options(&mut self) -> DatasetOptionsCst {
        let mark = self.mark();
        let lparen = self.bump();
        let mut options = Vec::new();
        while !self.at(TokenKind::RParen) && !self.at_eof() {
            let before = self.pos;
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                options.push(self.parse_dataset_option());
            } else {
                self.report_statement_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "unexpected token in dataset options",
                );
                self.bump();
            }
            if self.pos == before {
                break;
            }
        }
        let rparen = self.expected_close(TokenKind::RParen, &lparen);
        DatasetOptionsCst {
            lparen,
            options,
            rparen,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_dataset_option(&mut self) -> DatasetOptionCst {
        let mark = self.mark();
        let name = self.bump();
        let eq = self.eat(TokenKind::Eq);
        let mut where_expr = None;
        let mut value_tokens = Vec::new();
        if eq.is_some()
            && name.text(&self.source).eq_ignore_ascii_case("where")
            && self.at(TokenKind::LParen)
        {
            let where_lparen = self.bump();
            where_expr = Some(self.parse_expr(0));
            self.expected_close(TokenKind::RParen, &where_lparen);
        } else if eq.is_some()
            && name.text(&self.source).eq_ignore_ascii_case("rename")
            && !self.at(TokenKind::LParen)
        {
            let new_end = rename_spec_end_tokens(self.tokens, self.pos)
                .filter(|spec| {
                    self.tokens
                        .get(spec.end)
                        .is_some_and(|token| token.kind == TokenKind::Eq)
                })
                .and_then(|spec| rename_spec_end_tokens(self.tokens, spec.end + 1))
                .map(|spec| spec.end);
            if let Some(new_end) = new_end {
                while self.pos < new_end && !self.at_eof() {
                    value_tokens.push(self.bump());
                }
            }
        } else if eq.is_some() {
            let mut depth = 0usize;
            while !self.at_eof() {
                if depth == 0 && self.at(TokenKind::RParen) {
                    break;
                }
                if depth == 0 && self.at(TokenKind::Ident) && self.nth(1).kind == TokenKind::Eq {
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
                value_tokens.push(token);
            }
        }
        let node = DatasetOptionCst {
            name,
            eq,
            where_expr,
            value_tokens,
            tokens: self.tokens_since(mark),
        };
        self.validate_dataset_option(&node);
        node
    }

    fn validate_dataset_option(&mut self, node: &DatasetOptionCst) {
        let keyword = node.name.text(&self.source).to_ascii_lowercase();
        let known = matches!(
            keyword.as_str(),
            "in" | "keep" | "drop" | "rename" | "where" | "firstobs" | "obs" | "label"
        );
        if !known {
            return;
        }
        if node.eq.is_none() {
            self.report_token_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `=` in dataset option",
                &node.name,
            );
            return;
        }
        if keyword == "where" {
            if node.where_expr.is_none() {
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected parenthesized WHERE expression",
                    &node.name,
                );
            }
            return;
        }
        if node.value_tokens.is_empty() {
            self.report_token_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected dataset option value",
                &node.name,
            );
            return;
        }

        let value = strip_outer_parens(&node.value_tokens);
        match keyword.as_str() {
            "in" => {
                if value.is_empty() || var_name_end_tokens(value, 0) != Some(value.len()) {
                    self.report_token_error(
                        codes::SYN_UNEXPECTED_TOKEN,
                        "expected one variable name in IN= dataset option",
                        &value[0],
                    );
                }
            }
            "keep" | "drop" => {
                self.validate_var_list(value, false, false);
            }
            "rename" => self.validate_rename_payload(value),
            "firstobs" | "obs"
                if !((value.len() == 1 && value[0].kind == TokenKind::Number)
                    || (value[0].kind == TokenKind::MacroAmp
                        && var_name_end_tokens(value, 0) == Some(value.len()))) =>
            {
                self.report_token_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "expected numeric value in FIRSTOBS=/OBS= dataset option",
                    &value[0],
                );
            }
            "firstobs" | "obs" => {}
            "label"
                if value.len() != 1
                    || !matches!(value[0].kind, TokenKind::String | TokenKind::UnclosedString) =>
            {
                self.report_token_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "expected string literal in LABEL= dataset option",
                    &value[0],
                );
            }
            "label" => {}
            _ => {}
        }
    }

    pub(crate) fn parse_stmt(&mut self) -> StmtCst {
        self.in_stmt_recovery = false;
        if self.at(TokenKind::Semi) {
            return StmtCst::Empty(self.bump());
        }
        if self.current().kind == TokenKind::MacroIdent {
            return StmtCst::Macro(self.parse_macro_stmt());
        }
        if self.at(TokenKind::Ident) && self.nth(1).kind == TokenKind::Colon {
            let mark = self.mark();
            self.bump();
            self.bump();
            return StmtCst::Generic(GenericStmtCst {
                tokens: self.tokens_since(mark),
            });
        }
        if self.looks_like_assign_or_sum() {
            return self.parse_assign_or_sum();
        }
        if self.at_keyword("end") {
            self.report_statement_error(codes::SYN_ORPHAN_END, "orphan END");
            return StmtCst::Error(self.parse_error_node());
        }
        if self.at_keyword("else") {
            self.report_statement_error(codes::SYN_ORPHAN_ELSE, "orphan ELSE");
            return StmtCst::Error(self.parse_error_node());
        }
        if self.at_keyword("if") {
            return self.parse_if_stmt();
        }
        if self.at_keyword("do") {
            return self.parse_do_stmt();
        }
        if self.at_keyword("select") {
            return self.parse_select_stmt();
        }

        if self.at_keyword("call") {
            return self.parse_call_stmt();
        }
        if self.at_keyword("output") {
            return self.parse_output_stmt();
        }

        if self.at_keyword("go") && self.nth_keyword(1, "to") {
            return self.parse_simple_stmt("go");
        }
        for keyword in [
            "leave", "continue", "by", "delete", "stop", "abort", "goto", "link", "return",
            "replace", "remove", "error", "list", "lostcard", "run", "keep", "drop", "rename",
            "array", "label", "length", "attrib", "input", "put", "putlog", "file", "infile",
        ] {
            if self.at_keyword(keyword) {
                return self.parse_simple_stmt(keyword);
            }
        }
        if self.at_keyword("set") || self.at_keyword("merge") || self.at_keyword("modify") {
            return self.parse_dataset_io_stmt();
        }
        if self.at_keyword("where") {
            return self.parse_where_stmt();
        }
        if self.at_keyword("retain") {
            return self.parse_retain_stmt();
        }
        if self.at_keyword("format") || self.at_keyword("informat") {
            return self.parse_format_stmt();
        }
        if self.at_keyword("datalines")
            || self.at_keyword("cards")
            || self.at_keyword("cards4")
            || self.at_keyword("datalines4")
        {
            return self.parse_datalines_stmt();
        }
        if (self.at_keyword("declare") || self.at_keyword("dcl"))
            && self.nth(1).kind != TokenKind::Eq
        {
            let mut tokens = vec![self.bump()];
            tokens.extend(self.consume_simple_statement_tokens());
            return StmtCst::Generic(GenericStmtCst { tokens });
        }
        if self.looks_like_object_method_call_statement() {
            let mark = self.mark();
            self.parse_expr(0);
            self.eat(TokenKind::Semi);
            return StmtCst::Generic(GenericStmtCst {
                tokens: self.tokens_since(mark),
            });
        }
        if self.at(TokenKind::Ident) {
            let text = self.current().text(&self.source);
            let is_assignment_like = matches!(self.nth(1).kind, TokenKind::Eq | TokenKind::Plus);
            if is_global_statement_keyword(text)
                && !matches!(text.to_ascii_lowercase().as_str(), "run" | "quit")
                && !is_assignment_like
            {
                let mut tokens = vec![self.bump()];
                tokens.extend(self.consume_simple_statement_tokens());
                return StmtCst::Generic(GenericStmtCst { tokens });
            }
        }

        self.report_statement_error(codes::SYN_UNEXPECTED_TOKEN, "unexpected statement");
        StmtCst::Error(self.parse_error_node())
    }

    fn looks_like_assign_or_sum(&self) -> bool {
        if !matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
            return false;
        }
        let Some(name_end) = var_name_end_tokens(self.tokens, self.pos) else {
            return false;
        };
        if self.tokens.get(name_end).map(|token| token.kind) == Some(TokenKind::Plus)
            && matches!(
                self.current()
                    .text(&self.source)
                    .to_ascii_lowercase()
                    .as_str(),
                "put" | "putlog" | "input"
            )
        {
            return false;
        }
        if matches!(
            self.tokens.get(name_end).map(|token| token.kind),
            Some(TokenKind::Eq | TokenKind::Plus)
        ) {
            return true;
        }
        if matches!(
            self.tokens.get(name_end).map(|token| token.kind),
            Some(TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace)
        ) {
            let open_kind = self.tokens[name_end].kind;
            let close = match open_kind {
                TokenKind::LParen => TokenKind::RParen,
                TokenKind::LBracket => TokenKind::RBracket,
                _ => TokenKind::RBrace,
            };
            let mut depth = 0usize;
            let mut index = name_end;
            while index < self.tokens.len() {
                let kind = self.tokens[index].kind;
                if kind == open_kind {
                    depth += 1;
                } else if kind == close {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return matches!(
                            self.tokens.get(index + 1).map(|token| token.kind),
                            Some(TokenKind::Eq | TokenKind::Plus)
                        );
                    }
                } else if matches!(kind, TokenKind::Semi | TokenKind::Eof) {
                    break;
                }
                index += 1;
            }
        }
        false
    }

    fn looks_like_object_method_call_statement(&self) -> bool {
        if !matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
            return false;
        }
        let Some(name_end) = object_name_end_tokens(self.tokens, self.pos) else {
            return false;
        };
        if !self.tokens[self.pos..name_end]
            .iter()
            .any(|token| token.kind == TokenKind::Dot)
        {
            return false;
        }
        if self
            .tokens
            .get(name_end)
            .is_none_or(|token| token.kind != TokenKind::LParen)
        {
            return false;
        }
        let mut depth = 0usize;
        let mut index = name_end;
        while index < self.tokens.len() {
            match self.tokens[index].kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return self
                            .tokens
                            .get(index + 1)
                            .is_some_and(|token| token.kind == TokenKind::Semi);
                    }
                }
                TokenKind::Semi | TokenKind::Eof if depth == 0 => break,
                _ => {}
            }
            index += 1;
        }
        false
    }

    fn parse_assign_or_sum(&mut self) -> StmtCst {
        let mark = self.mark();
        let name = self.parse_name();
        let target = self.parse_postfix_name(name);
        if self.at(TokenKind::Eq) {
            let eq = self.bump();
            let value = self.parse_expr(0);
            let semi = self.eat(TokenKind::Semi);
            if semi.is_none() {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected `;` after assignment",
                );
                self.consume_through_semicolon();
            }
            StmtCst::Assign(AssignStmtCst {
                target,
                eq,
                value,
                semi,
                tokens: self.tokens_since(mark),
            })
        } else {
            let plus = self.bump();
            let value = self.parse_expr(0);
            let semi = self.eat(TokenKind::Semi);
            if semi.is_none() {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected `;` after SUM statement",
                );
                self.consume_through_semicolon();
            }
            StmtCst::Sum(SumStmtCst {
                target,
                plus,
                value,
                semi,
                tokens: self.tokens_since(mark),
            })
        }
    }

    fn parse_if_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let if_kw = self.bump();
        let condition = self.parse_expr(0);
        if self.at(TokenKind::Semi) {
            let semi = Some(self.bump());
            return StmtCst::SubsettingIf(SubsettingIfStmtCst {
                if_kw,
                condition,
                semi,
                tokens: self.tokens_since(mark),
            });
        }
        let then_kw = self.eat_keyword("then");
        if then_kw.is_none() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected THEN in IF statement");
        }
        let then_branch = if self.at(TokenKind::Semi) {
            Some(Box::new(StmtCst::Empty(self.bump())))
        } else if !self.at_eof() && !self.at_keyword("else") {
            Some(Box::new(self.parse_stmt()))
        } else {
            None
        };
        let else_kw = self.eat_keyword("else");
        let else_branch = if else_kw.is_some() && !self.at_eof() {
            Some(Box::new(self.parse_stmt()))
        } else {
            None
        };
        StmtCst::If(IfStmtCst {
            if_kw,
            condition,
            then_kw,
            then_branch,
            else_kw,
            else_branch,
            tokens: self.tokens_since(mark),
        })
    }

    fn parse_do_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let do_kw = self.bump();
        let kind = if self.at(TokenKind::Semi) {
            DoKindCst::Block
        } else if self.at_keyword("while") || self.at_keyword("until") {
            let kw = self.bump();
            let condition = self.parse_expr(0);
            if kw.text(&self.source).eq_ignore_ascii_case("while") {
                DoKindCst::While {
                    while_kw: kw,
                    condition,
                }
            } else {
                DoKindCst::Until {
                    until_kw: kw,
                    condition,
                }
            }
        } else if self.at_keyword("over") && self.nth(1).kind != TokenKind::Eq {
            let over_kw = self.bump();
            let array = self.parse_name();
            DoKindCst::Over { over_kw, array }
        } else {
            let var = self.parse_name();
            let eq = if self.at(TokenKind::Eq) {
                self.bump()
            } else {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected `=` in iterative DO",
                );
                self.synthetic_token(TokenKind::Eq)
            };
            let start_mark = self.mark();
            let start = self.parse_expr(0);
            let start_has_macro = self
                .tokens_since(start_mark)
                .iter()
                .any(|token| matches!(token.kind, TokenKind::MacroAmp | TokenKind::MacroIdent));
            let first = self.finish_do_value_item(start);
            if self.at(TokenKind::Comma) || (self.at(TokenKind::Semi) && start_has_macro) {
                let mut items = vec![first];
                while self.at(TokenKind::Comma) {
                    let separator = self.bump();
                    let start = self.parse_expr(0);
                    let mut item = self.finish_do_value_item(start);
                    item.separator = Some(separator);
                    items.push(item);
                    if self.at(TokenKind::Semi) || self.at_eof() {
                        break;
                    }
                }
                DoKindCst::ValueList { var, eq, items }
            } else {
                if first.to_kw.is_none() && first.by_kw.is_none() && first.loop_cond.is_none() {
                    self.report_statement_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "expected TO in iterative DO",
                    );
                }
                DoKindCst::Iterative {
                    var,
                    eq,
                    start: first.start,
                    to_kw: first.to_kw,
                    stop: first.stop,
                    by_kw: first.by_kw,
                    step: first.step,
                    loop_cond: first.loop_cond,
                }
            }
        };
        let header_semi = self.eat(TokenKind::Semi);
        if header_semi.is_none() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected `;` after DO header");
        }

        let mut body = Vec::new();
        let mut end_kw = None;
        let mut end_semi = None;
        while !self.at_eof() {
            if self.at_keyword("end") && !self.looks_like_assign_or_sum() {
                end_kw = Some(self.bump());
                end_semi = self.eat(TokenKind::Semi);
                break;
            }
            if self.at_step_boundary() && !self.looks_like_assign_or_sum() {
                break;
            }
            let before = self.pos;
            body.push(self.parse_stmt());
            if self.pos == before {
                break;
            }
        }
        if end_kw.is_none() {
            self.report_unclosed_block(&do_kw, "unclosed DO block");
        }
        StmtCst::Do(DoStmtCst {
            do_kw,
            kind,
            header_semi,
            body,
            end_kw,
            end_semi,
            tokens: self.tokens_since(mark),
        })
    }

    fn finish_do_value_item(&mut self, start: crate::cst::ExprCst) -> DoValueItemCst {
        let mut to_kw = None;
        let mut stop = None;
        let mut by_kw = None;
        let mut step = None;
        for _ in 0..2 {
            if to_kw.is_none() && self.at_keyword("to") {
                to_kw = Some(self.bump());
                stop = Some(self.parse_expr(0));
            } else if by_kw.is_none() && self.at_keyword("by") {
                by_kw = Some(self.bump());
                step = Some(self.parse_expr(0));
            } else {
                break;
            }
        }
        let loop_cond = self.parse_do_loop_condition();
        DoValueItemCst {
            start,
            to_kw,
            stop,
            by_kw,
            step,
            loop_cond,
            separator: None,
        }
    }

    fn parse_do_loop_condition(&mut self) -> Option<crate::cst::DoLoopConditionCst> {
        if !self.at_keyword("while") && !self.at_keyword("until") {
            return None;
        }
        let kw = self.bump();
        let condition = self.parse_expr(0);
        Some(crate::cst::DoLoopConditionCst { kw, condition })
    }

    fn parse_select_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let select_kw = self.bump();
        let expr = if self.at(TokenKind::LParen) {
            Some(self.parse_expr(0))
        } else {
            None
        };
        let header_semi = self.eat(TokenKind::Semi);
        let mut when_clauses = Vec::new();
        let mut otherwise = None;
        let mut end_kw = None;
        let mut end_semi = None;

        while !self.at_eof() {
            if self.at_keyword("when") {
                when_clauses.push(self.parse_when_stmt_clause());
            } else if self.at_keyword("otherwise") {
                otherwise = Some(self.parse_otherwise_clause());
            } else if self.at_keyword("end") && !self.looks_like_assign_or_sum() {
                end_kw = Some(self.bump());
                end_semi = self.eat(TokenKind::Semi);
                break;
            } else if self.at_step_boundary() && !self.looks_like_assign_or_sum() {
                break;
            } else {
                self.report_statement_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "unexpected token in SELECT block",
                );
                self.bump();
            }
        }
        if end_kw.is_none() {
            self.report_unclosed_block(&select_kw, "unclosed SELECT block");
        }
        StmtCst::Select(SelectStmtCst {
            select_kw,
            expr,
            header_semi,
            when_clauses,
            otherwise,
            end_kw,
            end_semi,
            tokens: self.tokens_since(mark),
        })
    }

    fn parse_when_stmt_clause(&mut self) -> WhenStmtClauseCst {
        let mark = self.mark();
        let when_kw = self.bump();
        let lparen = self.eat(TokenKind::LParen);
        let mut conditions = Vec::new();
        if lparen.is_some() {
            while !self.at(TokenKind::RParen) && !self.at_eof() {
                let before = self.pos;
                let item = self
                    .parse_special_call_arg()
                    .unwrap_or_else(|| self.parse_expr(0));
                let separator = self.eat(TokenKind::Comma);
                conditions.push(SeparatedItem { item, separator });
                if self.pos == before {
                    break;
                }
                if separator_none(&conditions) {
                    break;
                }
            }
        } else {
            let item = self.parse_expr(0);
            conditions.push(SeparatedItem {
                item,
                separator: None,
            });
        }
        let rparen = self.eat(TokenKind::RParen);
        let stmt = if !self.at_eof()
            && !self.at_keyword("when")
            && !self.at_keyword("otherwise")
            && !self.at_keyword("end")
        {
            Some(Box::new(self.parse_stmt()))
        } else {
            None
        };
        WhenStmtClauseCst {
            when_kw,
            lparen,
            conditions,
            rparen,
            stmt,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_otherwise_clause(&mut self) -> OtherwiseStmtClauseCst {
        let mark = self.mark();
        let otherwise_kw = self.bump();
        let stmt = if !self.at_eof() && !self.at_keyword("end") {
            Some(Box::new(self.parse_stmt()))
        } else {
            None
        };
        OtherwiseStmtClauseCst {
            otherwise_kw,
            stmt,
            tokens: self.tokens_since(mark),
        }
    }

    fn parse_call_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let call_kw = self.bump();
        let routine = self.parse_name();
        if routine.parts.is_empty() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected CALL routine name");
        }
        let lparen = self.eat(TokenKind::LParen);
        if lparen.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `(` after CALL routine name",
            );
        }
        let mut args = Vec::new();
        if lparen.is_some() {
            while !self.at(TokenKind::RParen) && !self.at_eof() {
                let before = self.pos;
                let item = self
                    .parse_special_call_arg()
                    .unwrap_or_else(|| self.parse_expr(0));
                let separator = self.eat(TokenKind::Comma);
                args.push(SeparatedItem { item, separator });
                if self.pos == before || args.last().is_some_and(|arg| arg.separator.is_none()) {
                    break;
                }
            }
        }
        let rparen = if let Some(open) = &lparen {
            self.expected_close(TokenKind::RParen, open)
        } else {
            None
        };
        let semi = self.eat(TokenKind::Semi);
        if semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after CALL statement",
            );
        }
        StmtCst::Call(crate::cst::CallStmtCst {
            call_kw,
            routine,
            lparen,
            args,
            rparen,
            semi,
            tokens: self.tokens_since(mark),
        })
    }

    fn consume_simple_statement_tokens(&mut self) -> Vec<crate::token::Token> {
        let mut tokens = Vec::new();
        let mut depth = 0usize;
        while !self.at_eof() {
            if self.consume_inline_macro_control_tokens(&mut tokens) {
                continue;
            }
            if depth == 0
                && !tokens.is_empty()
                && (self.at_keyword("run")
                    || self.at_keyword("data")
                    || self.at_keyword("proc")
                    || self.at_keyword("end"))
                && !self.looks_like_assign_or_sum()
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
                    tokens.push(token);
                    break;
                }
                _ => {}
            }
            tokens.push(token);
        }
        tokens
    }

    fn parse_output_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let keyword = self.bump();
        let mut targets = Vec::new();
        let mut semi = None;
        let mut recovered = false;

        while !self.at(TokenKind::Semi) && !self.at_eof() {
            if (self.at_keyword("run") || self.at_keyword("data") || self.at_keyword("proc"))
                && !self.looks_like_assign_or_sum()
            {
                break;
            }
            let mut parse_item = |parser: &mut Self| {
                if matches!(
                    parser.current().kind,
                    TokenKind::Ident | TokenKind::MacroAmp
                ) {
                    targets.push(parser.parse_dataset_ref());
                    true
                } else {
                    false
                }
            };
            if self.try_parse_inline_macro_control(&mut parse_item) {
                continue;
            }
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                targets.push(self.parse_dataset_ref());
                continue;
            }

            let token = self.current().clone();
            self.report_token_error(
                codes::SYN_UNEXPECTED_TOKEN,
                "expected dataset name in OUTPUT statement",
                &token,
            );
            let recovery_tokens = self.consume_through_semicolon();
            semi = recovery_tokens
                .last()
                .filter(|token| token.kind == TokenKind::Semi)
                .cloned();
            recovered = true;
            break;
        }

        if !recovered {
            semi = self.eat(TokenKind::Semi);
        }
        if semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after OUTPUT statement",
            );
        }
        StmtCst::Output(crate::cst::OutputStmtCst {
            keyword,
            targets,
            semi,
            tokens: self.tokens_since(mark),
        })
    }

    fn parse_simple_stmt(&mut self, _keyword: &str) -> StmtCst {
        let mark = self.mark();
        let keyword = self.bump();
        let mut tokens = vec![keyword.clone()];
        if keyword.text(&self.source).eq_ignore_ascii_case("go") && self.at_keyword("to") {
            tokens.push(self.bump());
        }
        tokens.extend(self.consume_simple_statement_tokens());
        let semi = tokens
            .last()
            .filter(|token| token.kind == TokenKind::Semi)
            .cloned();
        let payload_end = tokens.len().saturating_sub(usize::from(semi.is_some()));
        let payload = &tokens[1..payload_end];
        let keyword_text = keyword.text(&self.source).to_ascii_lowercase();
        let var_items = match keyword_text.as_str() {
            "keep" | "drop" => analyze_var_list_tokens(&self.source, payload),
            "array" => {
                let start = array_var_list_start(payload);
                analyze_var_list_tokens(&self.source, &payload[start.min(payload.len())..])
            }
            _ => Vec::new(),
        };
        let node = SimpleStmtCst {
            keyword,
            semi,
            var_items,
            tokens: self.tokens_since(mark),
        };
        self.validate_simple_stmt(&node);
        match node
            .keyword
            .text(&self.source)
            .to_ascii_lowercase()
            .as_str()
        {
            "leave" => StmtCst::Leave(node),
            "continue" => StmtCst::Continue(node),
            "by" => StmtCst::By(node),
            "delete" => StmtCst::Delete(node),
            "stop" => StmtCst::Stop(node),
            "abort" => StmtCst::Abort(node),
            "goto" | "go" => StmtCst::Goto(node),
            "link" => StmtCst::Link(node),
            "return" => StmtCst::Return(node),
            "replace" => StmtCst::Replace(node),
            "remove" => StmtCst::Remove(node),
            "error" => StmtCst::ErrorStmt(node),
            "list" => StmtCst::List(node),
            "lostcard" => StmtCst::Lostcard(node),
            "run" => StmtCst::Run(node),
            "keep" => StmtCst::Keep(node),
            "drop" => StmtCst::Drop(node),
            "rename" => StmtCst::Rename(node),
            "array" => StmtCst::Array(node),
            "label" => StmtCst::Label(node),
            "length" => StmtCst::Length(node),
            "attrib" => StmtCst::Attrib(node),
            "input" => StmtCst::Input(node),
            "put" | "putlog" => StmtCst::Put(node),
            "file" => StmtCst::File(node),
            "infile" => StmtCst::Infile(node),
            _ => StmtCst::Generic(GenericStmtCst {
                tokens: node.tokens,
            }),
        }
    }

    fn validate_simple_stmt(&mut self, node: &SimpleStmtCst) {
        let payload_end = node
            .tokens
            .len()
            .saturating_sub(usize::from(node.semi.is_some()));
        let payload = &node.tokens[1..payload_end];
        let keyword = node.keyword.text(&self.source).to_ascii_lowercase();
        let has_inline_macro_control = payload.iter().any(|token| {
            token.kind == TokenKind::MacroIdent
                && matches!(
                    token.text(&self.source).to_ascii_lowercase().as_str(),
                    "%if" | "%then" | "%else" | "%do" | "%end"
                )
        });
        if !has_inline_macro_control {
            match keyword.as_str() {
                "delete" | "stop" | "leave" | "continue" | "run" => {
                    if let Some(token) = payload.first() {
                        self.report_token_error(
                            codes::SYN_UNEXPECTED_TOKEN,
                            "unexpected argument in argumentless statement",
                            token,
                        );
                    }
                }
                "keep" | "drop" => {
                    self.validate_var_list(payload, false, false);
                }
                "rename" => self.validate_rename_payload(payload),
                "by" => self.validate_by_payload(payload),
                "label" => self.validate_label_payload(payload),
                "array" => self.validate_array_payload(payload),
                "length" | "attrib" | "input" | "put" | "putlog" => {}
                "file" | "infile" => {
                    if payload.is_empty() {
                        self.report_statement_error(
                            codes::SYN_EXPECTED_TOKEN,
                            "expected file specification",
                        );
                    }
                }
                _ => return,
            }
        }
        if node.semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` at end of statement",
            );
        }
    }

    fn validate_var_list(
        &mut self,
        tokens: &[crate::token::Token],
        allow_empty: bool,
        allow_parenthesized_values: bool,
    ) {
        let mut index = 0usize;
        let mut count = 0usize;
        while index < tokens.len() {
            if allow_parenthesized_values
                && matches!(
                    tokens[index].kind,
                    TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace
                )
            {
                let close = matching_close_kind(tokens[index].kind);
                if let Some(end) = find_matching_close(tokens, index, close) {
                    index = end + 1;
                } else {
                    let near = tokens.last().unwrap_or(&tokens[index]);
                    self.report_unclosed_delimiter_token(&tokens[index], near);
                    return;
                }
                continue;
            }
            if !self.validate_one_var_list_item(tokens, &mut index) {
                return;
            }
            count += 1;
        }
        if count == 0 && !allow_empty {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected variable list item");
        }
    }

    fn validate_one_var_list_item(
        &mut self,
        tokens: &[crate::token::Token],
        index: &mut usize,
    ) -> bool {
        let Some(name_end) = var_name_end_tokens(tokens, *index) else {
            self.report_token_error(
                codes::SYN_UNEXPECTED_TOKEN,
                "unexpected token in variable list",
                &tokens[*index],
            );
            return false;
        };
        *index = name_end;
        if tokens.get(*index).is_some_and(|token| {
            token.kind == TokenKind::Colon && tokens[name_end - 1].is_adjacent_to(token)
        }) {
            *index += 1;
            return true;
        }
        if !tokens
            .get(*index)
            .is_some_and(|token| token.kind == TokenKind::Minus)
        {
            return true;
        }

        *index += 1;
        if tokens
            .get(*index)
            .is_some_and(|token| token.kind == TokenKind::Minus)
        {
            *index += 1;
        } else if tokens
            .get(*index)
            .is_some_and(|token| token.kind == TokenKind::Ident)
            && tokens
                .get(*index + 1)
                .is_some_and(|token| token.kind == TokenKind::Minus)
        {
            let filter = tokens[*index].text(&self.source);
            if !filter.eq_ignore_ascii_case("numeric") && !filter.eq_ignore_ascii_case("character")
            {
                self.report_token_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "expected NUMERIC or CHARACTER in variable name range",
                    &tokens[*index],
                );
                return false;
            }
            *index += 2;
        }

        if let Some(end) = var_name_end_tokens(tokens, *index) {
            *index = end;
            true
        } else {
            if let Some(token) = tokens.get(*index) {
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected variable name after range operator",
                    token,
                );
            } else {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected variable name after range operator",
                );
            }
            false
        }
    }

    fn validate_rename_payload(&mut self, tokens: &[crate::token::Token]) {
        if tokens.is_empty() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected RENAME pair");
            return;
        }
        let mut index = 0usize;
        while index < tokens.len() {
            let Some(old_spec) = rename_spec_end_tokens(tokens, index) else {
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected old variable name in RENAME",
                    &tokens[index],
                );
                return;
            };
            if tokens
                .get(old_spec.end)
                .is_none_or(|token| token.kind != TokenKind::Eq)
            {
                let token = tokens.get(old_spec.end).unwrap_or(&tokens[index]);
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected `=` in RENAME pair",
                    token,
                );
                return;
            }
            let new_start = old_spec.end + 1;
            let Some(new_spec) = rename_spec_end_tokens(tokens, new_start) else {
                let token = tokens.get(new_start).unwrap_or(&tokens[old_spec.end]);
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected new variable name in RENAME",
                    token,
                );
                return;
            };
            if old_spec.is_range != new_spec.is_range {
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "RENAME range must be paired with a range of the same length",
                    &tokens[new_start],
                );
                return;
            }
            if old_spec.is_range && new_spec.is_range {
                let old_range = self.validate_static_rename_range(tokens, old_spec);
                let new_range = self.validate_static_rename_range(tokens, new_spec);
                if let (Some((old_start, old_end)), Some((new_start, new_end))) =
                    (old_range, new_range)
                    && old_end - old_start != new_end - new_start
                {
                    self.report_token_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "RENAME range must be paired with a range of the same length",
                        &tokens[new_spec.start],
                    );
                    return;
                }
            }
            index = new_spec.end;
        }
    }

    fn validate_static_rename_range(
        &mut self,
        tokens: &[crate::token::Token],
        spec: RenameSpecTokens,
    ) -> Option<(u64, u64)> {
        let start = self.static_numbered_endpoint(tokens, spec.start, spec.first_end)?;
        let end_start = spec.second_start?;
        let end = self.static_numbered_endpoint(tokens, end_start, spec.end)?;

        let (Some((start_prefix, start_number)), Some((end_prefix, end_number))) = (start, end)
        else {
            return None;
        };
        let mut valid = true;
        if !start_prefix.eq_ignore_ascii_case(&end_prefix) {
            self.report_token_error(
                codes::SYN_EXPECTED_TOKEN,
                "RENAME range endpoints must have the same prefix",
                &tokens[end_start],
            );
            valid = false;
        }
        if start_number > end_number {
            self.report_token_error(
                codes::SYN_EXPECTED_TOKEN,
                "RENAME range start must not exceed range end",
                &tokens[end_start],
            );
            valid = false;
        }
        valid.then_some((start_number, end_number))
    }

    fn static_numbered_endpoint(
        &mut self,
        tokens: &[crate::token::Token],
        start: usize,
        end: usize,
    ) -> Option<Option<(String, u64)>> {
        if end - start != 1 || tokens[start].kind != TokenKind::Ident {
            return None;
        }
        let text = tokens[start].text(&self.source);
        let digit_len = text
            .bytes()
            .rev()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let report_invalid = |this: &mut Self| {
            this.report_token_error(
                codes::SYN_EXPECTED_TOKEN,
                "RENAME range endpoints must end in ASCII digits",
                &tokens[start],
            );
        };
        if digit_len == 0 {
            report_invalid(self);
            return Some(None);
        }
        let digits = &text[text.len() - digit_len..];
        let Ok(number) = digits.parse::<u64>() else {
            report_invalid(self);
            return Some(None);
        };
        Some(Some((text[..text.len() - digit_len].to_string(), number)))
    }

    fn validate_by_payload(&mut self, tokens: &[crate::token::Token]) {
        let mut index = 0usize;
        let mut count = 0usize;
        while index < tokens.len() {
            if tokens[index].is_keyword(&self.source, "descending") {
                index += 1;
                if index >= tokens.len() {
                    self.report_statement_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "expected variable after DESCENDING",
                    );
                    return;
                }
            }
            if tokens[index].is_keyword(&self.source, "notsorted") {
                if index + 1 == tokens.len() {
                    break;
                }
                self.report_token_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "NOTSORTED is only allowed at the end of a BY statement",
                    &tokens[index],
                );
                return;
            }
            if tokens[index].kind == TokenKind::Ident {
                count += 1;
                index += 1;
                continue;
            }
            if tokens[index].kind == TokenKind::MacroAmp
                && var_name_end_tokens(tokens, index).is_some_and(|end| end > index + 1)
            {
                count += 1;
                index = var_name_end_tokens(tokens, index).expect("checked macro variable");
                continue;
            }
            self.report_token_error(
                codes::SYN_UNEXPECTED_TOKEN,
                "expected variable in BY statement",
                &tokens[index],
            );
            return;
        }
        if count == 0 {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected variable in BY statement",
            );
        }
    }

    fn validate_label_payload(&mut self, tokens: &[crate::token::Token]) {
        if tokens.is_empty() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected LABEL pair");
            return;
        }
        let mut index = 0usize;
        while index < tokens.len() {
            if tokens[index].kind != TokenKind::Ident {
                self.report_token_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "expected variable name in LABEL",
                    &tokens[index],
                );
                return;
            }
            if tokens
                .get(index + 1)
                .is_none_or(|token| token.kind != TokenKind::Eq)
            {
                let token = tokens.get(index + 1).unwrap_or(&tokens[index]);
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected `=` in LABEL pair",
                    token,
                );
                return;
            }
            if tokens.get(index + 2).is_none_or(|token| {
                !matches!(token.kind, TokenKind::String | TokenKind::UnclosedString)
            }) {
                let token = tokens.get(index + 2).unwrap_or(&tokens[index + 1]);
                self.report_token_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected string literal in LABEL pair",
                    token,
                );
                return;
            }
            index += 3;
        }
    }

    fn validate_array_payload(&mut self, tokens: &[crate::token::Token]) {
        if tokens.is_empty() {
            self.report_statement_error(codes::SYN_EXPECTED_TOKEN, "expected array name");
            return;
        }
        if tokens[0].kind != TokenKind::Ident {
            self.report_token_error(
                codes::SYN_UNEXPECTED_TOKEN,
                "expected array name",
                &tokens[0],
            );
            return;
        }
        let mut index = 1usize;
        if tokens.get(index).is_some_and(|token| {
            matches!(
                token.kind,
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace
            )
        }) {
            let open = tokens[index].clone();
            let close = matching_close_kind(open.kind);
            if let Some(end) = find_matching_close(tokens, index, close) {
                index = end + 1;
            } else {
                let near = tokens.last().unwrap_or(&open);
                self.report_unclosed_delimiter_token(&open, near);
                return;
            }
        } else if tokens
            .get(index)
            .is_some_and(|token| matches!(token.kind, TokenKind::Number | TokenKind::Star))
        {
            index += 1;
        }
        if tokens
            .get(index)
            .is_some_and(|token| token.kind == TokenKind::Dollar)
        {
            index += 1;
        }
        if tokens
            .get(index)
            .is_some_and(|token| token.kind == TokenKind::Number)
        {
            index += 1;
        }
        self.validate_var_list(&tokens[index.min(tokens.len())..], true, true);
    }

    fn parse_dataset_io_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let keyword = self.bump();
        let mut datasets = Vec::new();
        let is_modify = keyword.text(&self.source).eq_ignore_ascii_case("modify");
        let mut modify_options_started = false;
        while !self.at(TokenKind::Semi) && !self.at_eof() {
            if !datasets.is_empty()
                && (self.at_keyword("run") || self.at_keyword("data") || self.at_keyword("proc"))
                && !self.looks_like_assign_or_sum()
            {
                break;
            }
            if is_modify && !datasets.is_empty() {
                let mut ignored = Vec::new();
                if self.consume_inline_macro_control_tokens(&mut ignored) {
                    continue;
                }
                let is_option_assignment =
                    self.at(TokenKind::Ident) && self.nth(1).kind == TokenKind::Eq;
                if is_option_assignment {
                    modify_options_started = true;
                }
                let can_be_transaction_dataset = !modify_options_started
                    && datasets.len() == 1
                    && matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp)
                    && !is_option_assignment;
                if !can_be_transaction_dataset && !is_option_assignment {
                    if self.at(TokenKind::Slash) || self.at_keyword("unique") {
                        modify_options_started = true;
                    }
                    self.bump();
                    continue;
                }
            }
            let mut parse_item = |parser: &mut Self| {
                if matches!(
                    parser.current().kind,
                    TokenKind::Ident | TokenKind::MacroAmp
                ) {
                    datasets.push(parser.parse_dataset_list_item());
                    true
                } else {
                    false
                }
            };
            if self.try_parse_inline_macro_control(&mut parse_item) {
                continue;
            }
            if self.at(TokenKind::Ident) && self.nth(1).kind == TokenKind::Eq {
                self.bump();
                self.bump();
                if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                    let _ = self.parse_name();
                } else {
                    self.report_statement_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "expected identifier after dataset statement option `=`",
                    );
                    if !self.at(TokenKind::Semi) && !self.at_eof() {
                        self.bump();
                    }
                }
                continue;
            }
            if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                datasets.push(self.parse_dataset_list_item());
            } else {
                self.report_statement_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "unexpected token in SET/MERGE/MODIFY statement",
                );
                self.bump();
            }
        }
        let semi = self.eat(TokenKind::Semi);
        if semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after SET/MERGE/MODIFY statement",
            );
        }
        let node = DatasetIoStmtCst {
            keyword: keyword.clone(),
            datasets,
            semi,
            tokens: self.tokens_since(mark),
        };
        if keyword.text(&self.source).eq_ignore_ascii_case("set") {
            StmtCst::Set(node)
        } else if keyword.text(&self.source).eq_ignore_ascii_case("merge") {
            StmtCst::Merge(node)
        } else {
            StmtCst::Modify(node)
        }
    }

    fn parse_dataset_list_item(&mut self) -> crate::cst::DatasetListItemCst {
        let mark = self.mark();
        let start = self.parse_dataset_ref();
        if self.at(TokenKind::Colon)
            && start
                .tokens
                .last()
                .is_some_and(|last| last.is_adjacent_to(self.current()))
        {
            let colon = self.bump();
            return crate::cst::DatasetListItemCst::Prefix {
                dataset: start,
                colon,
                tokens: self.tokens_since(mark),
            };
        }
        if self.at(TokenKind::Minus) {
            let minus = self.bump();
            let end = if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                Some(self.parse_dataset_ref())
            } else {
                self.report_statement_error(
                    codes::SYN_EXPECTED_TOKEN,
                    "expected dataset name after `-` in dataset range",
                );
                None
            };
            return crate::cst::DatasetListItemCst::NumberedRange {
                start,
                minus,
                end,
                tokens: self.tokens_since(mark),
            };
        }
        crate::cst::DatasetListItemCst::Ref(start)
    }

    fn parse_where_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let where_kw = self.bump();
        if self.at_keyword("same") {
            self.bump();
            self.eat_keyword("and");
        } else if self.at_keyword("also") {
            self.bump();
        }
        let condition = self.parse_expr(0);
        let semi = self.eat(TokenKind::Semi);
        if semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after WHERE statement",
            );
        }
        StmtCst::Where(WhereStmtCst {
            where_kw,
            condition,
            semi,
            tokens: self.tokens_since(mark),
        })
    }

    fn parse_retain_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let retain_kw = self.bump();
        let mut elements = Vec::new();
        while !self.at(TokenKind::Semi) && !self.at_eof() {
            if !elements.is_empty()
                && (self.at_keyword("run") || self.at_keyword("data") || self.at_keyword("proc"))
                && !self.looks_like_assign_or_sum()
            {
                break;
            }
            let mut parse_item = |parser: &mut Self| match parser.current().kind {
                TokenKind::Ident | TokenKind::MacroAmp => {
                    elements.push(parser.parse_retain_variable_element());
                    true
                }
                TokenKind::Number
                | TokenKind::String
                | TokenKind::DateLiteral
                | TokenKind::DatetimeLiteral
                | TokenKind::TimeLiteral
                | TokenKind::Dot
                | TokenKind::Plus
                | TokenKind::Minus
                | TokenKind::LParen
                | TokenKind::RParen => {
                    elements.push(RetainElementCst::InitValue(parser.bump()));
                    true
                }
                _ => false,
            };
            if self.try_parse_inline_macro_control(&mut parse_item) {
                continue;
            }
            match self.current().kind {
                TokenKind::Ident | TokenKind::MacroAmp => {
                    elements.push(self.parse_retain_variable_element());
                }
                TokenKind::Number
                | TokenKind::String
                | TokenKind::DateLiteral
                | TokenKind::DatetimeLiteral
                | TokenKind::TimeLiteral
                | TokenKind::Dot
                | TokenKind::Plus
                | TokenKind::Minus
                | TokenKind::LParen
                | TokenKind::RParen => {
                    elements.push(RetainElementCst::InitValue(self.bump()));
                }
                _ => {
                    self.report_statement_error(
                        codes::SYN_UNEXPECTED_TOKEN,
                        "unexpected token in RETAIN statement",
                    );
                    self.bump();
                }
            }
        }
        let semi = self.eat(TokenKind::Semi);
        if semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after RETAIN statement",
            );
        }
        StmtCst::Retain(RetainStmtCst {
            retain_kw,
            elements,
            semi,
            tokens: self.tokens_since(mark),
        })
    }

    fn parse_retain_variable_element(&mut self) -> RetainElementCst {
        let mark = self.mark();
        let name = self.parse_name();
        if self.at(TokenKind::Colon)
            && name.parts.last().is_some_and(|part| match part {
                crate::cst::NamePartCst::Ident(token) | crate::cst::NamePartCst::Dot(token) => {
                    token.is_adjacent_to(self.current())
                }
                crate::cst::NamePartCst::MacroVar(macro_var) => macro_var
                    .tokens
                    .last()
                    .is_some_and(|token| token.is_adjacent_to(self.current())),
            })
        {
            let colon = self.bump();
            return RetainElementCst::VarListItem(crate::cst::VarListItemCst::Prefix {
                prefix: name,
                colon,
                tokens: self.tokens_since(mark),
            });
        }
        if self.at(TokenKind::Minus) && !matches!(self.nth(1).kind, TokenKind::Number) {
            let first_minus = self.bump();
            let mut type_filter = None;
            let mut second_minus = None;
            let mut is_name_range = false;
            if self.at(TokenKind::Minus) {
                is_name_range = true;
                second_minus = Some(self.bump());
            } else if self.at(TokenKind::Ident) && self.nth(1).kind == TokenKind::Minus {
                let filter = self.current().clone();
                if !filter.text(&self.source).eq_ignore_ascii_case("numeric")
                    && !filter.text(&self.source).eq_ignore_ascii_case("character")
                {
                    self.report_token_error(
                        codes::SYN_UNEXPECTED_TOKEN,
                        "expected NUMERIC or CHARACTER in variable name range",
                        &filter,
                    );
                }
                is_name_range = true;
                type_filter = Some(self.bump());
                second_minus = Some(self.bump());
            }
            if self.at(TokenKind::Minus)
                || is_name_range
                || matches!(
                    self.current().kind,
                    TokenKind::Ident | TokenKind::MacroAmp | TokenKind::Semi | TokenKind::Eof
                )
            {
                let end = if matches!(self.current().kind, TokenKind::Ident | TokenKind::MacroAmp) {
                    Some(self.parse_name())
                } else {
                    self.report_statement_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "expected variable name after range operator",
                    );
                    None
                };
                let tokens = self.tokens_since(mark);
                return RetainElementCst::VarListItem(if is_name_range {
                    crate::cst::VarListItemCst::NameRange {
                        start: name,
                        first_minus,
                        type_filter,
                        second_minus,
                        end,
                        tokens,
                    }
                } else {
                    crate::cst::VarListItemCst::NumberedRange {
                        start: name,
                        minus: first_minus,
                        end,
                        tokens,
                    }
                });
            }
        }
        if name.parts.len() == 1
            && let crate::cst::NamePartCst::Ident(token) = &name.parts[0]
            && matches!(
                token.text(&self.source).to_ascii_lowercase().as_str(),
                "_all_" | "_numeric_" | "_character_"
            )
        {
            return RetainElementCst::VarListItem(crate::cst::VarListItemCst::Special(
                token.clone(),
            ));
        }
        RetainElementCst::Var(name)
    }

    fn parse_format_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let keyword = self.bump();
        let mut formats = Vec::new();
        while !self.at(TokenKind::Semi) && !self.at_eof() {
            if !formats.is_empty()
                && (self.at_keyword("run") || self.at_keyword("data") || self.at_keyword("proc"))
                && !self.looks_like_assign_or_sum()
            {
                break;
            }
            let mut parse_item = |parser: &mut Self| {
                if let Some(format) = parser.try_parse_format_literal_in_stmt() {
                    formats.push(format);
                    true
                } else {
                    false
                }
            };
            if self.try_parse_inline_macro_control(&mut parse_item) {
                continue;
            }
            if let Some(format) = self.try_parse_format_literal_in_stmt() {
                formats.push(format);
            } else {
                self.bump();
            }
        }
        let semi = self.eat(TokenKind::Semi);
        if semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after FORMAT/INFORMAT statement",
            );
        }
        let node = FormatStmtCst {
            keyword: keyword.clone(),
            formats,
            semi,
            tokens: self.tokens_since(mark),
        };
        let end = node
            .tokens
            .len()
            .saturating_sub(usize::from(node.semi.is_some()));
        if end == 1 {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected variable or format in FORMAT/INFORMAT statement",
            );
        }
        let has_inline_macro_control = node.tokens[1..end].iter().any(|token| {
            token.kind == TokenKind::MacroIdent
                && matches!(
                    token.text(&self.source).to_ascii_lowercase().as_str(),
                    "%if" | "%then" | "%else" | "%do" | "%end"
                )
        });
        if !has_inline_macro_control {
            if let Some(token) = node.tokens[1..end]
                .iter()
                .find(|token| token.kind == TokenKind::Eq)
            {
                let token = token.clone();
                self.report_token_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "unexpected `=` in FORMAT/INFORMAT statement",
                    &token,
                );
            } else if let Some(token) = node.tokens[1..end].iter().find(|token| {
                let in_format = node.formats.iter().any(|format| {
                    format
                        .tokens
                        .iter()
                        .any(|format_token| format_token.range == token.range)
                });
                if in_format {
                    return false;
                }
                !matches!(
                    token.kind,
                    TokenKind::Ident
                        | TokenKind::MacroAmp
                        | TokenKind::Dollar
                        | TokenKind::Number
                        | TokenKind::Dot
                )
            }) {
                let token = token.clone();
                self.report_token_error(
                    codes::SYN_UNEXPECTED_TOKEN,
                    "unexpected token in FORMAT/INFORMAT statement",
                    &token,
                );
            }
        }
        if keyword.text(&self.source).eq_ignore_ascii_case("format") {
            StmtCst::Format(node)
        } else {
            StmtCst::Informat(node)
        }
    }

    fn try_parse_format_literal_in_stmt(&mut self) -> Option<crate::cst::FormatLiteralCst> {
        let mut cursor = self.pos;
        let mut count = 0usize;
        let mut previous_index = cursor;
        if self.tokens.get(cursor)?.kind == TokenKind::Dollar {
            cursor += 1;
            count = 1;
            previous_index = self.pos;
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
            if count > 5 {
                return None;
            }
        }
        if count == 0 {
            return None;
        }
        let last = &self.tokens[cursor - 1];
        if last.kind != TokenKind::Dot && !last.text(&self.source).ends_with('.') {
            return None;
        }

        let mut tokens = Vec::new();
        while self.pos < cursor {
            tokens.push(self.bump());
        }
        Some(crate::cst::FormatLiteralCst { tokens })
    }

    fn parse_datalines_stmt(&mut self) -> StmtCst {
        let mark = self.mark();
        let keyword = self.bump();
        let header_semi = self.eat(TokenKind::Semi);
        let payload = self.eat(TokenKind::DatalinesPayload);
        let mut terminator_semis = Vec::new();
        let needed = if keyword.text(&self.source).eq_ignore_ascii_case("cards4")
            || keyword
                .text(&self.source)
                .eq_ignore_ascii_case("datalines4")
        {
            4
        } else {
            1
        };
        while terminator_semis.len() < needed && self.at(TokenKind::Semi) {
            terminator_semis.push(self.bump());
        }
        StmtCst::Datalines(DatalinesStmtCst {
            keyword,
            header_semi,
            payload,
            terminator_semis,
            tokens: self.tokens_since(mark),
        })
    }
}

pub(crate) fn strip_outer_parens(tokens: &[crate::token::Token]) -> &[crate::token::Token] {
    if tokens.len() >= 2
        && tokens
            .first()
            .is_some_and(|token| token.kind == TokenKind::LParen)
        && tokens
            .last()
            .is_some_and(|token| token.kind == TokenKind::RParen)
    {
        &tokens[1..tokens.len() - 1]
    } else {
        tokens
    }
}

fn matching_close_kind(open: TokenKind) -> TokenKind {
    match open {
        TokenKind::LParen => TokenKind::RParen,
        TokenKind::LBracket => TokenKind::RBracket,
        _ => TokenKind::RBrace,
    }
}

fn find_matching_close(
    tokens: &[crate::token::Token],
    start: usize,
    close: TokenKind,
) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        if token.kind == tokens[start].kind {
            depth += 1;
        } else if token.kind == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

fn object_name_end_tokens(tokens: &[crate::token::Token], start: usize) -> Option<usize> {
    if start >= tokens.len() {
        return None;
    }
    let mut end = match tokens[start].kind {
        TokenKind::Ident => start + 1,
        TokenKind::MacroAmp => var_name_end_tokens(tokens, start)?,
        _ => return None,
    };
    loop {
        if end >= tokens.len() || !tokens[end - 1].is_adjacent_to(&tokens[end]) {
            break;
        }
        if tokens[end].kind == TokenKind::MacroAmp {
            end = var_name_end_tokens(tokens, end)?;
            continue;
        }
        if tokens[end].kind == TokenKind::Dot
            && tokens
                .get(end + 1)
                .is_some_and(|token| matches!(token.kind, TokenKind::Ident | TokenKind::MacroAmp))
            && tokens[end].is_adjacent_to(&tokens[end + 1])
        {
            end += 1;
            if tokens[end].kind == TokenKind::MacroAmp {
                end = var_name_end_tokens(tokens, end)?;
            } else {
                end += 1;
            }
            continue;
        }
        break;
    }
    Some(end)
}

#[derive(Clone, Copy)]
pub(crate) struct RenameSpecTokens {
    pub(crate) start: usize,
    pub(crate) first_end: usize,
    pub(crate) second_start: Option<usize>,
    pub(crate) end: usize,
    pub(crate) is_range: bool,
}

pub(crate) fn rename_spec_end_tokens(
    tokens: &[crate::token::Token],
    start: usize,
) -> Option<RenameSpecTokens> {
    let first_end = var_name_end_tokens(tokens, start)?;
    let mut spec = RenameSpecTokens {
        start,
        first_end,
        second_start: None,
        end: first_end,
        is_range: false,
    };
    if tokens
        .get(first_end)
        .is_some_and(|token| token.kind == TokenKind::Minus)
    {
        let second_start = first_end + 1;
        let second_end = var_name_end_tokens(tokens, second_start)?;
        spec.second_start = Some(second_start);
        spec.end = second_end;
        spec.is_range = true;
    }
    Some(spec)
}

fn var_name_end_tokens(tokens: &[crate::token::Token], start: usize) -> Option<usize> {
    if start >= tokens.len() {
        return None;
    }
    if tokens[start].kind == TokenKind::Ident {
        let mut end = start + 1;
        loop {
            if end >= tokens.len() || !tokens[end - 1].is_adjacent_to(&tokens[end]) {
                break;
            }
            if tokens[end].kind == TokenKind::MacroAmp {
                end = var_name_end_tokens(tokens, end)?;
                continue;
            }
            if tokens[end].kind == TokenKind::Dot
                && tokens.get(end + 1).is_some_and(|token| {
                    matches!(token.kind, TokenKind::Ident | TokenKind::MacroAmp)
                })
                && tokens[end].is_adjacent_to(&tokens[end + 1])
            {
                end += 1;
                if tokens[end].kind == TokenKind::MacroAmp {
                    end = var_name_end_tokens(tokens, end)?;
                } else {
                    end += 1;
                }
                continue;
            }
            if tokens[end].kind == TokenKind::Ident && tokens[end - 1].kind == TokenKind::Dot {
                end += 1;
                continue;
            }
            break;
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

fn array_var_list_start(tokens: &[crate::token::Token]) -> usize {
    let mut index = usize::from(
        tokens
            .first()
            .is_some_and(|token| token.kind == TokenKind::Ident),
    );
    if tokens.get(index).is_some_and(|token| {
        matches!(
            token.kind,
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace
        )
    }) {
        let close = matching_close_kind(tokens[index].kind);
        if let Some(end) = find_matching_close(tokens, index, close) {
            index = end + 1;
        } else {
            return tokens.len();
        }
    } else if tokens
        .get(index)
        .is_some_and(|token| matches!(token.kind, TokenKind::Number | TokenKind::Star))
    {
        index += 1;
    }
    if tokens
        .get(index)
        .is_some_and(|token| token.kind == TokenKind::Dollar)
    {
        index += 1;
    }
    if tokens
        .get(index)
        .is_some_and(|token| token.kind == TokenKind::Number)
    {
        index += 1;
    }
    index
}

fn analyze_var_list_tokens(
    source: &str,
    tokens: &[crate::token::Token],
) -> Vec<crate::cst::VarListItemCst> {
    use crate::cst::VarListItemCst;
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
            let close = matching_close_kind(tokens[index].kind);
            index = find_matching_close(tokens, index, close)
                .map(|end| end + 1)
                .unwrap_or(tokens.len());
            continue;
        }
        let Some(name_end) = var_name_end_tokens(tokens, index) else {
            index += 1;
            continue;
        };
        let start_name = name_cst_from_slice(&tokens[index..name_end]);
        if tokens.get(name_end).is_some_and(|token| {
            token.kind == TokenKind::Colon && tokens[name_end - 1].is_adjacent_to(token)
        }) {
            let colon = tokens[name_end].clone();
            items.push(VarListItemCst::Prefix {
                prefix: start_name,
                colon,
                tokens: tokens[index..name_end + 1].to_vec(),
            });
            index = name_end + 1;
            continue;
        }
        if tokens
            .get(name_end)
            .is_some_and(|token| token.kind == TokenKind::Minus)
        {
            let first_minus = tokens[name_end].clone();
            let mut cursor = name_end + 1;
            let mut type_filter = None;
            let mut second_minus = None;
            let mut name_range = false;
            if tokens
                .get(cursor)
                .is_some_and(|token| token.kind == TokenKind::Minus)
            {
                name_range = true;
                second_minus = Some(tokens[cursor].clone());
                cursor += 1;
            }
            if !name_range
                && tokens
                    .get(cursor)
                    .is_some_and(|token| token.kind == TokenKind::Ident)
                && tokens
                    .get(cursor + 1)
                    .is_some_and(|token| token.kind == TokenKind::Minus)
            {
                name_range = true;
                type_filter = Some(tokens[cursor].clone());
                second_minus = Some(tokens[cursor + 1].clone());
                cursor += 2;
            }
            let end_name = var_name_end_tokens(tokens, cursor).map(|end| {
                let name = name_cst_from_slice(&tokens[cursor..end]);
                cursor = end;
                name
            });
            let end_pos = cursor.max(name_end + 1);
            if name_range {
                items.push(VarListItemCst::NameRange {
                    start: start_name,
                    first_minus,
                    type_filter,
                    second_minus,
                    end: end_name,
                    tokens: tokens[index..end_pos].to_vec(),
                });
            } else {
                items.push(VarListItemCst::NumberedRange {
                    start: start_name,
                    minus: first_minus,
                    end: end_name,
                    tokens: tokens[index..end_pos].to_vec(),
                });
            }
            index = end_pos;
            continue;
        }
        if tokens[index].kind == TokenKind::Ident
            && matches!(
                tokens[index].text(source).to_ascii_lowercase().as_str(),
                "_all_" | "_numeric_" | "_character_"
            )
        {
            items.push(VarListItemCst::Special(tokens[index].clone()));
        } else {
            items.push(VarListItemCst::Single(start_name));
        }
        index = name_end;
    }
    items
}

fn name_cst_from_slice(tokens: &[crate::token::Token]) -> NameCst {
    use crate::cst::{MacroVarRefCst, NamePartCst};
    if tokens.len() == 1 && tokens[0].kind == TokenKind::Ident {
        return NameCst {
            parts: vec![NamePartCst::Ident(tokens[0].clone())],
        };
    }
    if tokens
        .first()
        .is_some_and(|token| token.kind == TokenKind::MacroAmp)
    {
        return NameCst {
            parts: vec![NamePartCst::MacroVar(MacroVarRefCst {
                tokens: tokens.to_vec(),
            })],
        };
    }
    NameCst {
        parts: tokens
            .iter()
            .filter_map(|token| match token.kind {
                TokenKind::Ident => Some(NamePartCst::Ident(token.clone())),
                TokenKind::Dot => Some(NamePartCst::Dot(token.clone())),
                _ => None,
            })
            .collect(),
    }
}

fn separator_none(conditions: &[SeparatedItem<ExprCst>]) -> bool {
    conditions
        .last()
        .is_some_and(|item| item.separator.is_none())
}
