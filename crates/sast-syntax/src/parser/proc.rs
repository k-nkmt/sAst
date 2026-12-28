use crate::codes;
use crate::cst::{GenericStmtCst, ProcBodyCst, ProcStepCst, ProcTerminatorCst};
use crate::token::TokenKind;

use super::Parser;

impl Parser<'_> {
    pub(crate) fn parse_proc_step(&mut self) -> ProcStepCst {
        let mark = self.mark();
        let proc_kw = self.bump();
        let name = if matches!(
            self.current().kind,
            TokenKind::Ident | TokenKind::MacroIdent | TokenKind::MacroAmp
        ) {
            Some(self.bump())
        } else {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected procedure name after PROC",
            );
            None
        };

        let mut header_tokens = Vec::new();
        while !self.at(TokenKind::Semi) && !self.at_eof() {
            if self.consume_inline_macro_control_tokens(&mut header_tokens) {
                continue;
            }
            if self.at_proc_boundary(true)
                && !Self::proc_boundary_is_identifier_position(
                    &header_tokens,
                    self.current(),
                    &self.source,
                )
            {
                break;
            }
            header_tokens.push(self.bump());
        }
        let header_semi = self.eat(TokenKind::Semi);
        if header_semi.is_none() {
            self.report_statement_error(
                codes::SYN_EXPECTED_TOKEN,
                "expected `;` after PROC header",
            );
        }

        let is_sql = name
            .as_ref()
            .is_some_and(|token| token.text(&self.source).eq_ignore_ascii_case("sql"));
        let mut generic_body = Vec::new();
        let mut sql_body = Vec::new();
        let mut terminator = None;
        while !self.at_eof() {
            if self.at_keyword("run") || self.at_keyword("quit") {
                let keyword = self.bump();
                let semi = self.eat(TokenKind::Semi);
                if semi.is_none() {
                    self.in_stmt_recovery = false;
                    self.report_statement_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "expected `;` after RUN/QUIT",
                    );
                }
                terminator = Some(ProcTerminatorCst { keyword, semi });
                break;
            }
            if self.at_proc_boundary(false) {
                break;
            }
            let before = self.pos;
            self.in_stmt_recovery = false;
            if is_sql {
                sql_body.push(self.parse_sql_stmt());
            } else {
                let tokens = self.consume_proc_statement_tokens();
                let has_semi = tokens
                    .last()
                    .is_some_and(|token| token.kind == TokenKind::Semi);
                generic_body.push(GenericStmtCst { tokens });
                if !has_semi {
                    self.report_statement_error(
                        codes::SYN_EXPECTED_TOKEN,
                        "expected `;` after PROC statement",
                    );
                }
            }
            if self.pos == before {
                break;
            }
        }

        ProcStepCst {
            proc_kw,
            name,
            header_tokens,
            header_semi,
            body: if is_sql {
                ProcBodyCst::Sql(sql_body)
            } else {
                ProcBodyCst::Generic(generic_body)
            },
            terminator,
            tokens: self.tokens_since(mark),
        }
    }

    fn at_proc_boundary(&self, include_terminator: bool) -> bool {
        let boundary_keyword = |keyword: &str| {
            self.at_keyword(keyword) && !matches!(self.nth(1).kind, TokenKind::Eq | TokenKind::Plus)
        };
        boundary_keyword("data")
            || boundary_keyword("proc")
            || self.at_macro("%macro")
            || self.at_macro("%mend")
            || (include_terminator && (boundary_keyword("run") || boundary_keyword("quit")))
    }

    fn consume_proc_statement_tokens(&mut self) -> Vec<crate::token::Token> {
        let mut tokens = Vec::new();
        let mut depth = 0usize;
        while !self.at_eof() {
            if self.consume_inline_macro_control_tokens(&mut tokens) {
                continue;
            }
            if depth == 0
                && !tokens.is_empty()
                && self.at_proc_boundary(true)
                && !Self::proc_boundary_is_identifier_position(
                    &tokens,
                    self.current(),
                    &self.source,
                )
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

    fn proc_boundary_is_identifier_position(
        tokens: &[crate::token::Token],
        current: &crate::token::Token,
        source: &str,
    ) -> bool {
        if !matches!(current.kind, TokenKind::Ident)
            || !matches!(
                current.text(source).to_ascii_lowercase().as_str(),
                "data" | "proc"
            )
        {
            return false;
        }
        let Some(previous) = tokens.last() else {
            return false;
        };
        if matches!(previous.kind, TokenKind::Eq | TokenKind::Comma) {
            return true;
        }
        if matches!(previous.kind, TokenKind::MacroAmp | TokenKind::Dot)
            && previous.is_adjacent_to(current)
        {
            return true;
        }
        previous.kind == TokenKind::Ident
            && matches!(
                previous.text(source).to_ascii_lowercase().as_str(),
                "by" | "var"
                    | "class"
                    | "id"
                    | "tables"
                    | "model"
                    | "output"
                    | "from"
                    | "join"
                    | "into"
                    | "table"
                    | "view"
                    | "weight"
                    | "freq"
                    | "with"
            )
    }
}
