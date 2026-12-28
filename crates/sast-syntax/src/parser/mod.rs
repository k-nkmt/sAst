pub(crate) mod expr;
pub(crate) mod macro_syntax;
pub(crate) mod proc;
pub(crate) mod sql;
pub(crate) mod stmt;

use std::sync::Arc;

use sast_source::{Diagnostic, DiagnosticCategory, TextRange, TextSpan};

use crate::codes;
use crate::token::{Token, TokenKind};

pub(crate) struct Parser<'a> {
    pub(crate) file_id: sast_source::FileId,
    pub(crate) source: Arc<str>,
    pub(crate) tokens: &'a [Token],
    pub(crate) pos: usize,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) in_stmt_recovery: bool,
    pub(crate) sql_tail_had_semi: bool,
    pub(crate) macro_def_depth: usize,
    pub(crate) strict_macro_syntax: bool,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(
        file_id: sast_source::FileId,
        source: Arc<str>,
        tokens: &'a [Token],
        diagnostics: Vec<Diagnostic>,
        strict_macro_syntax: bool,
    ) -> Self {
        Self {
            file_id,
            source,
            tokens,
            pos: 0,
            diagnostics,
            in_stmt_recovery: false,
            sql_tail_had_semi: false,
            macro_def_depth: 0,
            strict_macro_syntax,
        }
    }

    pub(crate) fn push_syntax_diagnostic(&mut self, diagnostic: Diagnostic) {
        if self.macro_def_depth == 0 || self.strict_macro_syntax {
            self.diagnostics.push(diagnostic);
        }
    }

    pub(crate) fn current(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("lexer always emits eof"))
    }

    pub(crate) fn nth(&self, n: usize) -> &Token {
        self.tokens
            .get(self.pos + n)
            .unwrap_or_else(|| self.tokens.last().expect("lexer always emits eof"))
    }

    pub(crate) fn bump(&mut self) -> Token {
        let token = self.current().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        token
    }

    pub(crate) fn at(&self, kind: TokenKind) -> bool {
        self.current().kind == kind
    }

    pub(crate) fn at_eof(&self) -> bool {
        self.at(TokenKind::Eof)
    }

    pub(crate) fn eat(&mut self, kind: TokenKind) -> Option<Token> {
        self.at(kind).then(|| self.bump())
    }

    pub(crate) fn at_keyword(&self, keyword: &str) -> bool {
        self.current().is_keyword(&self.source, keyword)
    }

    pub(crate) fn nth_keyword(&self, n: usize, keyword: &str) -> bool {
        self.nth(n).is_keyword(&self.source, keyword)
    }

    pub(crate) fn eat_keyword(&mut self, keyword: &str) -> Option<Token> {
        self.at_keyword(keyword).then(|| self.bump())
    }

    pub(crate) fn span(&self, token: &Token) -> TextSpan {
        TextSpan::raw(self.file_id, token.range)
    }

    pub(crate) fn expected_close(&mut self, kind: TokenKind, open: &Token) -> Option<Token> {
        if self.at(kind) {
            return Some(self.bump());
        }

        let primary = if self.at_eof() {
            TextSpan::raw(self.file_id, TextRange::empty(self.current().range.start))
        } else {
            self.span(self.current())
        };
        if self.in_stmt_recovery {
            return None;
        }
        let secondary = self.span(open);
        self.in_stmt_recovery = true;
        self.push_syntax_diagnostic(
            Diagnostic::error(
                codes::SYN_EXPECTED_TOKEN,
                DiagnosticCategory::Syntax,
                format!("expected closing delimiter {:?}", kind),
            )
            .with_primary_label(primary, "closing delimiter is missing here")
            .with_secondary_label(secondary, "opening delimiter starts here"),
        );
        None
    }

    pub(crate) fn unexpected_current(&mut self, message: &'static str) {
        let span = if self.at_eof() {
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
                codes::SYN_UNEXPECTED_TOKEN,
                DiagnosticCategory::Syntax,
                message,
            )
            .with_primary_label(span, message),
        );
    }

    pub(crate) fn synthetic_token(&self, kind: TokenKind) -> Token {
        Token {
            kind,
            range: TextRange::empty(self.current().range.start),
            leading_trivia: Vec::new(),
            trailing_trivia: Vec::new(),
        }
    }

    pub(crate) fn is_sync_token(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::RBrace
                | TokenKind::Comma
                | TokenKind::Semi
                | TokenKind::Eof
        ) || self.at_keyword("then")
            || self.at_keyword("when")
            || self.at_keyword("else")
            || self.at_keyword("end")
    }

    pub(crate) fn mark(&self) -> usize {
        self.pos
    }

    pub(crate) fn tokens_since(&self, mark: usize) -> Vec<Token> {
        self.tokens[mark..self.pos].to_vec()
    }

    pub(crate) fn at_macro(&self, name: &str) -> bool {
        self.current().kind == TokenKind::MacroIdent
            && self.current().text(&self.source).eq_ignore_ascii_case(name)
    }

    pub(crate) fn report_token_error(
        &mut self,
        code: &'static str,
        message: &'static str,
        token: &Token,
    ) {
        if self.in_stmt_recovery {
            return;
        }
        self.in_stmt_recovery = true;
        let span = self.span(token);
        self.push_syntax_diagnostic(
            Diagnostic::error(code, DiagnosticCategory::Syntax, message)
                .with_primary_label(span, message),
        );
    }

    pub(crate) fn report_unclosed_delimiter_token(&mut self, open: &Token, near: &Token) {
        if self.in_stmt_recovery {
            return;
        }
        self.in_stmt_recovery = true;
        let primary = self.span(near);
        let secondary = self.span(open);
        self.push_syntax_diagnostic(
            Diagnostic::error(
                codes::SYN_EXPECTED_TOKEN,
                DiagnosticCategory::Syntax,
                "expected closing delimiter",
            )
            .with_primary_label(primary, "closing delimiter is missing here")
            .with_secondary_label(secondary, "opening delimiter starts here"),
        );
    }

    pub(crate) fn report_statement_error(&mut self, code: &'static str, message: &'static str) {
        if self.in_stmt_recovery {
            return;
        }
        let span = if self.at_eof() {
            TextSpan::raw(self.file_id, TextRange::empty(self.current().range.start))
        } else {
            self.span(self.current())
        };
        self.push_syntax_diagnostic(
            Diagnostic::error(code, DiagnosticCategory::Syntax, message)
                .with_primary_label(span, message),
        );
        self.in_stmt_recovery = true;
    }

    pub(crate) fn report_unclosed_block(&mut self, open: &Token, message: &'static str) {
        let primary = if self.at_eof() {
            TextSpan::raw(self.file_id, TextRange::empty(self.current().range.start))
        } else {
            self.span(self.current())
        };
        self.push_syntax_diagnostic(
            Diagnostic::error(
                codes::SYN_UNCLOSED_BLOCK,
                DiagnosticCategory::Syntax,
                message,
            )
            .with_primary_label(primary, "block is unclosed here")
            .with_secondary_label(self.span(open), "block starts here"),
        );
    }

    pub(crate) fn at_step_boundary(&self) -> bool {
        self.at_eof()
            || self.at_keyword("data")
            || self.at_keyword("proc")
            || self.at_keyword("run")
            || self.at_keyword("quit")
            || self.at_macro("%mend")
            || self.at_macro("%macro")
    }

    pub(crate) fn consume_through_semicolon(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        let mut depth = 0usize;
        while !self.at_eof() {
            if depth == 0 && !tokens.is_empty() && self.at_macro("%mend") {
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
}
