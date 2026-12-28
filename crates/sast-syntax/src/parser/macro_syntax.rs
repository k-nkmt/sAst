use sast_source::{Diagnostic, DiagnosticCategory, TextRange, TextSpan};

use crate::codes;
use crate::cst::{MacroDefCst, MacroDirectiveCst, MacroStmtCst};
use crate::token::TokenKind;

use super::Parser;

impl Parser<'_> {
    pub(crate) fn at_inline_macro_control(&self) -> bool {
        self.at_macro("%if") || self.at_macro("%else") || self.at_macro("%do")
    }

    pub(crate) fn is_semicolon_macro_directive(&self) -> bool {
        if self.current().kind != TokenKind::MacroIdent {
            return false;
        }
        matches!(
            self.current()
                .text(&self.source)
                .to_ascii_lowercase()
                .as_str(),
            "%let"
                | "%put"
                | "%local"
                | "%global"
                | "%abort"
                | "%return"
                | "%goto"
                | "%symdel"
                | "%sysexec"
                | "%include"
                | "%inc"
                | "%display"
                | "%window"
                | "%input"
                | "%copy"
                | "%list"
        )
    }

    pub(crate) fn consume_inline_macro_control_tokens(
        &mut self,
        tokens: &mut Vec<crate::token::Token>,
    ) -> bool {
        if !self.at_inline_macro_control() {
            return false;
        }
        let mark = self.mark();
        self.try_parse_inline_macro_control(&mut |parser| {
            parser.bump();
            true
        });
        tokens.extend(self.tokens_since(mark));
        true
    }

    pub(crate) fn try_parse_inline_macro_control(
        &mut self,
        parse_item: &mut impl FnMut(&mut Self) -> bool,
    ) -> bool {
        if !self.at_inline_macro_control() {
            return false;
        }
        self.parse_inline_macro_control_node(parse_item);
        true
    }

    fn parse_inline_macro_control_node(&mut self, parse_item: &mut impl FnMut(&mut Self) -> bool) {
        if self.at_macro("%if") {
            self.consume_macro_if_header();
            self.parse_inline_macro_branch(parse_item);
            if self.at_macro("%else") {
                self.bump();
                if self.at_macro("%if") {
                    self.parse_inline_macro_control_node(parse_item);
                } else {
                    self.parse_inline_macro_branch(parse_item);
                }
            }
        } else if self.at_macro("%else") {
            self.bump();
            if self.at_macro("%if") {
                self.parse_inline_macro_control_node(parse_item);
            } else {
                self.parse_inline_macro_branch(parse_item);
            }
        } else if self.at_macro("%do") {
            self.parse_inline_macro_do_block(parse_item);
        }
    }

    fn consume_macro_if_header(&mut self) {
        self.bump();
        let mut paren_depth = 0usize;
        while !self.at_eof() {
            if paren_depth == 0 && self.at_macro("%then") {
                self.bump();
                break;
            }
            if paren_depth == 0 && self.at_macro("%mend") {
                break;
            }
            let token = self.bump();
            match token.kind {
                TokenKind::LParen => paren_depth += 1,
                TokenKind::RParen => paren_depth = paren_depth.saturating_sub(1),
                _ => {}
            }
        }
    }

    fn parse_inline_macro_branch(&mut self, parse_item: &mut impl FnMut(&mut Self) -> bool) {
        if self.at_macro("%do") {
            self.parse_inline_macro_do_block(parse_item);
        } else if self.at_macro("%if") {
            self.parse_inline_macro_control_node(parse_item);
        } else if self.is_semicolon_macro_directive() {
            self.parse_macro_stmt();
        } else {
            let before = self.pos;
            if !parse_item(self) || self.pos == before {
                self.bump();
            }
        }
    }

    fn parse_inline_macro_do_block(&mut self, parse_item: &mut impl FnMut(&mut Self) -> bool) {
        if self.at_macro("%do") {
            self.parse_macro_stmt();
        }
        while !self.at_eof() && !self.at_macro("%mend") {
            if self.at_macro("%end") {
                self.parse_macro_stmt();
                return;
            }
            let before = self.pos;
            if self.at_inline_macro_control() {
                self.parse_inline_macro_control_node(parse_item);
            } else if self.is_semicolon_macro_directive() {
                self.parse_macro_stmt();
            } else if !parse_item(self) || self.pos == before {
                self.bump();
            }
            if self.pos == before {
                self.bump();
            }
        }
    }
    pub(crate) fn parse_macro_stmt(&mut self) -> MacroStmtCst {
        let macro_token = self.bump();
        let mut tokens = vec![macro_token.clone()];
        let text = macro_token.text(&self.source).to_ascii_lowercase();
        let consumes_statement = matches!(
            text.as_str(),
            "%let"
                | "%put"
                | "%local"
                | "%global"
                | "%if"
                | "%then"
                | "%else"
                | "%do"
                | "%end"
                | "%mend"
                | "%sysexec"
                | "%abort"
                | "%return"
                | "%goto"
                | "%include"
                | "%inc"
                | "%symdel"
                | "%display"
                | "%window"
                | "%input"
                | "%copy"
                | "%list"
        );

        if consumes_statement {
            tokens.extend(self.consume_macro_stmt_through_semicolon());
        } else {
            if text == "%call" && self.at(TokenKind::Ident) {
                tokens.push(self.bump());
            }
            if self.at(TokenKind::Colon) {
                tokens.push(self.bump());
            } else if self.at(TokenKind::LParen) {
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
            }
            if self.at(TokenKind::Semi) {
                tokens.push(self.bump());
            }
        }

        self.in_stmt_recovery = false;
        let node = MacroDirectiveCst {
            macro_token,
            tokens,
        };
        match text.as_str() {
            "%let" => MacroStmtCst::Let(node),
            "%put" => MacroStmtCst::Put(node),
            "%local" => MacroStmtCst::Local(node),
            "%global" => MacroStmtCst::Global(node),
            "%call" => MacroStmtCst::Call(node),
            "%if" | "%then" | "%else" | "%do" | "%end" | "%mend" => MacroStmtCst::Directive(node),
            _ => MacroStmtCst::Generic(node),
        }
    }

    pub(crate) fn parse_macro_def(&mut self) -> MacroDefCst {
        let mark = self.mark();
        let macro_kw = self.bump();
        let name = if self.at(TokenKind::Ident) {
            Some(self.bump())
        } else {
            None
        };
        let mut header_tokens = Vec::new();
        let mut depth = 0usize;
        while !self.at_eof() {
            if self.at(TokenKind::Semi) && depth == 0 {
                break;
            }
            let token = self.bump();
            match token.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => depth = depth.saturating_sub(1),
                _ => {}
            }
            header_tokens.push(token);
        }
        let header_semi = self.eat(TokenKind::Semi);

        self.macro_def_depth += 1;
        let mut body = Vec::new();
        let mut mend_kw = None;
        let mut mend_name = None;
        let mut mend_semi = None;
        while !self.at_eof() {
            if self.at_macro("%mend") {
                mend_kw = Some(self.bump());
                mend_name = if self.at(TokenKind::Ident) {
                    Some(self.bump())
                } else {
                    None
                };
                mend_semi = self.eat(TokenKind::Semi);
                break;
            }
            let before = self.pos;
            body.push(self.parse_program_item());
            if self.pos == before {
                break;
            }
        }

        self.macro_def_depth -= 1;

        if let Some(mend_kw_token) = &mend_kw {
            if let (Some(open_name), Some(close_name)) = (&name, &mend_name)
                && !open_name
                    .text(&self.source)
                    .eq_ignore_ascii_case(close_name.text(&self.source))
            {
                let open_span = TextSpan::raw(
                    self.file_id,
                    TextRange::new(macro_kw.range.start, open_name.range.end),
                );
                let close_span = TextSpan::raw(
                    self.file_id,
                    TextRange::new(mend_kw_token.range.start, close_name.range.end),
                );
                self.diagnostics.push(
                    Diagnostic::error(
                        codes::MAC_MEND_NAME_MISMATCH,
                        DiagnosticCategory::Macro,
                        "%mend name does not match %macro name",
                    )
                    .with_primary_label(close_span, "mismatched %mend name here")
                    .with_secondary_label(open_span, "macro name defined here"),
                );
            }
        } else {
            let eof = TextSpan::raw(self.file_id, TextRange::empty(self.current().range.start));
            self.diagnostics.push(
                Diagnostic::error(
                    codes::MAC_UNCLOSED_MACRO,
                    DiagnosticCategory::Macro,
                    "unclosed %macro definition",
                )
                .with_primary_label(eof, "end of file reached")
                .with_secondary_label(self.span(&macro_kw), "%macro starts here"),
            );
        }

        MacroDefCst {
            macro_kw,
            name,
            header_tokens,
            header_semi,
            body,
            mend_kw,
            mend_name,
            mend_semi,
            tokens: self.tokens_since(mark),
        }
    }

    pub(crate) fn consume_macro_stmt_through_semicolon(&mut self) -> Vec<crate::token::Token> {
        let mut tokens = Vec::new();
        let mut paren_depth = 0usize;
        while !self.at_eof() {
            if paren_depth == 0 && self.at_macro("%mend") {
                break;
            }
            let token = self.bump();
            let is_terminal = token.kind == TokenKind::Semi && paren_depth == 0;
            match token.kind {
                TokenKind::LParen => paren_depth += 1,
                TokenKind::RParen => paren_depth = paren_depth.saturating_sub(1),
                _ => {}
            }
            tokens.push(token);
            if is_terminal {
                break;
            }
        }
        tokens
    }
}
