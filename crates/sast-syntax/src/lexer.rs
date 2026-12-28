use sast_source::{Diagnostic, DiagnosticCategory, FileId, TextRange, TextSpan};

use crate::codes;
use crate::token::{Token, TokenKind, Trivia, TriviaKind};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum LexerMode {
    Program,
    Expression,
}

#[derive(Clone, Debug)]
pub struct LexResult {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn lex(file_id: FileId, source: &str, mode: LexerMode) -> LexResult {
    let mut scanner = Scanner::new(file_id, source, mode);
    scanner.run();
    scanner.finish()
}

#[derive(Clone, Debug)]
enum Lexeme {
    Trivia(Trivia),
    Token { kind: TokenKind, range: TextRange },
}

struct Scanner<'a> {
    file_id: FileId,
    source: &'a str,
    mode: LexerMode,
    pos: usize,
    lexemes: Vec<Lexeme>,
    diagnostics: Vec<Diagnostic>,
    paren_depth: usize,
    at_stmt_start: bool,
    pending_datalines: Option<bool>,
    in_macro_raw_stmt: bool,
    pending_macro_call_paren: bool,
    macro_arg_depth: usize,
    pending_macro_quoting_paren: bool,
    macro_quoting_depths: Vec<usize>,
}

impl<'a> Scanner<'a> {
    fn new(file_id: FileId, source: &'a str, mode: LexerMode) -> Self {
        Self {
            file_id,
            source,
            mode,
            pos: 0,
            lexemes: Vec::new(),
            diagnostics: Vec::new(),
            paren_depth: 0,
            at_stmt_start: true,
            pending_datalines: None,
            in_macro_raw_stmt: false,
            pending_macro_call_paren: false,
            macro_arg_depth: 0,
            pending_macro_quoting_paren: false,
            macro_quoting_depths: Vec::new(),
        }
    }

    fn run(&mut self) {
        while self.pos < self.source.len() {
            if self.scan_trivia() {
                continue;
            }
            self.scan_token();
        }
    }

    fn finish(mut self) -> LexResult {
        let len = self.source.len() as u32;
        self.lexemes.push(Lexeme::Token {
            kind: TokenKind::Eof,
            range: TextRange::empty(len),
        });

        let mut tokens = Vec::new();
        let mut pending_leading = Vec::new();
        let mut index = 0;
        while index < self.lexemes.len() {
            match &self.lexemes[index] {
                Lexeme::Trivia(trivia) => pending_leading.push(trivia.clone()),
                Lexeme::Token { kind, range } => {
                    let mut token = Token {
                        kind: *kind,
                        range: *range,
                        leading_trivia: std::mem::take(&mut pending_leading),
                        trailing_trivia: Vec::new(),
                    };
                    index += 1;

                    while index < self.lexemes.len() {
                        let Lexeme::Trivia(trivia) = &self.lexemes[index] else {
                            break;
                        };
                        let can_be_trailing = matches!(
                            trivia.kind,
                            TriviaKind::Whitespace | TriviaKind::BlockComment | TriviaKind::Newline
                        );
                        if !can_be_trailing {
                            break;
                        }
                        let is_newline = trivia.kind == TriviaKind::Newline;
                        token.trailing_trivia.push(trivia.clone());
                        index += 1;
                        if is_newline {
                            break;
                        }
                    }

                    while index < self.lexemes.len() {
                        if let Lexeme::Trivia(trivia) = &self.lexemes[index] {
                            pending_leading.push(trivia.clone());
                            index += 1;
                        } else {
                            break;
                        }
                    }

                    tokens.push(token);
                    continue;
                }
            }
            index += 1;
        }

        LexResult {
            tokens,
            diagnostics: self.diagnostics,
        }
    }

    fn scan_trivia(&mut self) -> bool {
        let start = self.pos;
        let bytes = self.source.as_bytes();

        if self.starts_with("\r\n") || bytes[self.pos] == b'\n' || bytes[self.pos] == b'\r' {
            if self.starts_with("\r\n") {
                self.pos += 2;
            } else {
                self.pos += 1;
            }
            self.push_trivia(TriviaKind::Newline, start, self.pos);
            return true;
        }

        if self.current_char().is_some_and(is_horizontal_ws) {
            while let Some(ch) = self.current_char() {
                if !is_horizontal_ws(ch) {
                    break;
                }
                self.pos += ch.len_utf8();
            }
            self.push_trivia(TriviaKind::Whitespace, start, self.pos);
            return true;
        }

        if self.starts_with("/*") {
            self.pos += 2;
            let mut closed = false;
            while self.pos < self.source.len() {
                if self.starts_with("*/") {
                    self.pos += 2;
                    closed = true;
                    break;
                }
                self.advance_char();
            }
            self.push_trivia(TriviaKind::BlockComment, start, self.pos);
            if !closed {
                self.unclosed_comment(start);
            }
            return true;
        }

        if self.starts_with("%*") {
            self.pos += 2;
            let closed = self.consume_until_semicolon();
            self.push_trivia(TriviaKind::MacroComment, start, self.pos);
            if !closed {
                self.unclosed_comment(start);
            }
            return true;
        }

        if bytes[self.pos] == b'*'
            && self.mode == LexerMode::Program
            && self.paren_depth == 0
            && self.at_stmt_start
        {
            self.pos += 1;
            let closed = self.consume_until_semicolon();
            self.push_trivia(TriviaKind::LineStmtComment, start, self.pos);
            if !closed {
                self.unclosed_comment(start);
            }
            return true;
        }

        false
    }

    fn scan_token(&mut self) {
        let start = self.pos;
        let start_u32 = start as u32;
        let at_stmt_start = self.at_stmt_start;
        let pending_datalines = self.pending_datalines;
        let bytes = self.source.as_bytes();
        let byte = bytes[self.pos];

        let kind = match byte {
            b'(' => self.simple_token(TokenKind::LParen, 1),
            b')' => self.simple_token(TokenKind::RParen, 1),
            b'[' => self.simple_token(TokenKind::LBracket, 1),
            b']' => self.simple_token(TokenKind::RBracket, 1),
            b'{' => self.simple_token(TokenKind::LBrace, 1),
            b'}' => self.simple_token(TokenKind::RBrace, 1),
            b',' => self.simple_token(TokenKind::Comma, 1),
            b';' => self.simple_token(TokenKind::Semi, 1),
            b':' => self.simple_token(TokenKind::Colon, 1),
            b'$' => self.simple_token(TokenKind::Dollar, 1),
            b'@' => self.simple_token(TokenKind::At, 1),
            b'#' => self.simple_token(TokenKind::Hash, 1),
            b'+' => self.simple_token(TokenKind::Plus, 1),
            b'-' => self.simple_token(TokenKind::Minus, 1),
            b'/' => self.simple_token(TokenKind::Slash, 1),
            b'<' => {
                if self.starts_with("<=") {
                    self.simple_token(TokenKind::Le, 2)
                } else if self.starts_with("<>") {
                    self.simple_token(TokenKind::NotEq, 2)
                } else {
                    self.simple_token(TokenKind::Lt, 1)
                }
            }
            b'>' => {
                if self.starts_with(">=") {
                    self.simple_token(TokenKind::Ge, 2)
                } else {
                    self.simple_token(TokenKind::Gt, 1)
                }
            }
            b'=' => {
                if self.starts_with("==") {
                    self.simple_token(TokenKind::EqEq, 2)
                } else {
                    self.simple_token(TokenKind::Eq, 1)
                }
            }
            b'!' => {
                if self.starts_with("!=") {
                    self.simple_token(TokenKind::BangEq, 2)
                } else if self.starts_with("!!") {
                    self.simple_token(TokenKind::BangBang, 2)
                } else {
                    self.simple_token(TokenKind::Bang, 1)
                }
            }
            b'?' => {
                if self.starts_with("??") {
                    self.simple_token(TokenKind::QuestionQuestion, 2)
                } else {
                    self.simple_token(TokenKind::Question, 1)
                }
            }
            b'^' => {
                if self.starts_with("^=") {
                    self.simple_token(TokenKind::CaretEq, 2)
                } else {
                    self.simple_token(TokenKind::Caret, 1)
                }
            }
            b'~' => {
                if self.starts_with("~=") {
                    self.simple_token(TokenKind::TildeEq, 2)
                } else {
                    self.simple_token(TokenKind::Tilde, 1)
                }
            }
            b'|' => {
                if self.starts_with("||") {
                    self.simple_token(TokenKind::PipePipe, 2)
                } else {
                    self.simple_token(TokenKind::Pipe, 1)
                }
            }
            b'*' => {
                if self.starts_with("**") {
                    self.simple_token(TokenKind::StarStar, 2)
                } else {
                    self.simple_token(TokenKind::Star, 1)
                }
            }
            b'%' => {
                if !self.macro_quoting_depths.is_empty()
                    && matches!(
                        bytes.get(self.pos + 1),
                        Some(b'\'' | b'"' | b'(' | b')' | b'%' | b'&')
                    )
                {
                    self.simple_token(TokenKind::Percent, 2)
                } else if self.peek_char_after(1).is_some_and(is_ident_start) {
                    self.pos += 1;
                    while self.current_char().is_some_and(is_ident_continue) {
                        self.advance_char();
                    }
                    TokenKind::MacroIdent
                } else {
                    self.simple_token(TokenKind::Percent, 1)
                }
            }
            b'&' => {
                if matches!(bytes.get(self.pos + 1), Some(b'&'))
                    || self.peek_char_after(1).is_some_and(is_ident_start)
                {
                    self.simple_token(TokenKind::MacroAmp, 1)
                } else {
                    self.simple_token(TokenKind::Ampersand, 1)
                }
            }
            b'\'' | b'"' => self.scan_string(byte, start),
            b'.' if bytes.get(self.pos + 1).is_some_and(u8::is_ascii_digit) => self.scan_number(),
            b'.' => self.simple_token(TokenKind::Dot, 1),
            b'0'..=b'9' => self.scan_number(),
            _ if is_ident_start(byte as char) && byte.is_ascii() => {
                while self.current_char().is_some_and(is_ident_continue) {
                    self.advance_char();
                }
                TokenKind::Ident
            }
            _ if byte == 0xc2 && bytes.get(self.pos + 1) == Some(&b'\xac') => {
                if self.starts_with("¬=") {
                    self.simple_token(TokenKind::NotEq, "¬=".len())
                } else {
                    self.simple_token(TokenKind::NotSign, "¬".len())
                }
            }
            _ => {
                self.advance_char();
                if !self.in_macro_raw_stmt && self.macro_arg_depth == 0 {
                    let range = TextRange::new(start_u32, self.pos as u32);
                    let span = TextSpan::raw(self.file_id, range);
                    self.diagnostics.push(
                        Diagnostic::error(
                            codes::LEX_UNEXPECTED_CHAR,
                            DiagnosticCategory::Lex,
                            "unexpected character",
                        )
                        .with_primary_label(span, "unexpected character"),
                    );
                }
                TokenKind::Unknown
            }
        };

        if kind == TokenKind::Ident && self.pos == start {
            self.advance_char();
        }

        let end = self.pos;
        let range = TextRange::new(start_u32, end as u32);
        self.lexemes.push(Lexeme::Token { kind, range });

        if let Some(is_cards4) = pending_datalines {
            self.pending_datalines = None;
            if kind == TokenKind::Semi {
                self.scan_datalines_payload(is_cards4);
            }
        } else if kind == TokenKind::Ident
            && self.mode == LexerMode::Program
            && at_stmt_start
            && self.paren_depth == 0
        {
            let text = range.slice(self.source);
            if text.eq_ignore_ascii_case("datalines") || text.eq_ignore_ascii_case("cards") {
                self.pending_datalines = Some(false);
            } else if text.eq_ignore_ascii_case("cards4") || text.eq_ignore_ascii_case("datalines4")
            {
                self.pending_datalines = Some(true);
            }
        }

        self.update_context(kind, range);
    }

    fn simple_token(&mut self, kind: TokenKind, byte_len: usize) -> TokenKind {
        self.pos += byte_len;
        kind
    }

    fn scan_number(&mut self) -> TokenKind {
        let bytes = self.source.as_bytes();
        while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
        if bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
        }
        if matches!(bytes.get(self.pos), Some(b'e' | b'E')) {
            let exponent_start = self.pos;
            let mut cursor = self.pos + 1;
            if matches!(bytes.get(cursor), Some(b'+' | b'-')) {
                cursor += 1;
            }
            if bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
                self.pos = cursor;
                while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    self.pos += 1;
                }
            } else {
                self.pos = exponent_start;
            }
        }
        TokenKind::Number
    }

    fn scan_string(&mut self, quote: u8, start: usize) -> TokenKind {
        self.pos += 1;
        let mut closed = false;
        let mut macro_quote_depths: Vec<usize> = Vec::new();
        while self.pos < self.source.len() {
            let bytes = self.source.as_bytes();
            let byte = bytes[self.pos];
            if quote == b'"' && byte == b'%' {
                let mut open_len = None;
                for name in [b"%nrstr".as_slice(), b"%str".as_slice()] {
                    if bytes
                        .get(self.pos..self.pos + name.len())
                        .is_some_and(|part| part.eq_ignore_ascii_case(name))
                    {
                        let mut cursor = self.pos + name.len();
                        while matches!(bytes.get(cursor), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                            cursor += 1;
                        }
                        if bytes.get(cursor) == Some(&b'(') {
                            open_len = Some(cursor + 1 - self.pos);
                            break;
                        }
                    }
                }
                if let Some(len) = open_len {
                    macro_quote_depths.push(1);
                    self.pos += len;
                    continue;
                }
                if !macro_quote_depths.is_empty()
                    && matches!(
                        bytes.get(self.pos + 1),
                        Some(b'\'' | b'"' | b'(' | b')' | b'%')
                    )
                {
                    self.pos += 2;
                    continue;
                }
            }
            if quote == b'"' && !macro_quote_depths.is_empty() {
                if byte == b'(' {
                    if let Some(depth) = macro_quote_depths.last_mut() {
                        *depth += 1;
                    }
                } else if byte == b')' && !macro_quote_depths.is_empty() {
                    let index = macro_quote_depths.len() - 1;
                    macro_quote_depths[index] = macro_quote_depths[index].saturating_sub(1);
                    if macro_quote_depths[index] == 0 {
                        macro_quote_depths.pop();
                    }
                }
            }
            if byte == quote {
                if bytes.get(self.pos + 1) == Some(&quote) {
                    self.pos += 2;
                } else {
                    self.pos += 1;
                    closed = true;
                    break;
                }
            } else {
                self.advance_char();
            }
        }

        if !closed {
            let eof = TextSpan::raw(self.file_id, TextRange::empty(self.source.len() as u32));
            let open = TextSpan::raw(
                self.file_id,
                TextRange::new(start as u32, (start + 1).min(self.source.len()) as u32),
            );
            self.diagnostics.push(
                Diagnostic::error(
                    codes::LEX_UNCLOSED_STRING,
                    DiagnosticCategory::Lex,
                    "unclosed string literal",
                )
                .with_primary_label(eof, "end of file reached")
                .with_secondary_label(open, "string literal starts here"),
            );
            return TokenKind::UnclosedString;
        }

        let bytes = self.source.as_bytes();
        let suffix_start = self.pos;
        let suffix_len = if bytes
            .get(suffix_start..suffix_start + 2)
            .is_some_and(|part| part.eq_ignore_ascii_case(b"dt"))
        {
            2
        } else if bytes
            .get(suffix_start..suffix_start + 1)
            .is_some_and(|part| {
                part.eq_ignore_ascii_case(b"d")
                    || part.eq_ignore_ascii_case(b"t")
                    || part.eq_ignore_ascii_case(b"x")
                    || part.eq_ignore_ascii_case(b"n")
            })
        {
            1
        } else {
            0
        };

        if suffix_len > 0 {
            let after = suffix_start + suffix_len;
            let continues = bytes
                .get(after)
                .is_some_and(|byte| is_ident_continue(*byte as char));
            if !continues {
                self.pos = after;
                return match (suffix_len, bytes[suffix_start].to_ascii_lowercase()) {
                    (2, _) => TokenKind::DatetimeLiteral,
                    (1, b'd') => TokenKind::DateLiteral,
                    (1, b't') => TokenKind::TimeLiteral,
                    (1, b'n') => TokenKind::Ident,
                    _ => TokenKind::String,
                };
            }
        }

        TokenKind::String
    }

    fn scan_datalines_payload(&mut self, is_cards4: bool) {
        let start = self.pos;
        let terminator = if is_cards4 { ";;;;" } else { ";" };
        let mut payload_end = self.source.len();
        let mut terminator_start = None;
        let mut line_start = self.pos;

        while line_start < self.source.len() {
            let line_end = self.find_line_end(line_start);
            let content = &self.source[line_start..line_end];
            let leading = content
                .bytes()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count();
            let line_content = &content[leading..];
            if line_content.starts_with(terminator)
                && line_content[terminator.len()..]
                    .bytes()
                    .all(|byte| matches!(byte, b' ' | b'\t'))
            {
                payload_end = line_start + leading;
                terminator_start = Some(payload_end);
                break;
            }
            line_start = self.after_line_ending(line_end);
        }

        let end = terminator_start.unwrap_or(payload_end);
        if end > start {
            self.lexemes.push(Lexeme::Token {
                kind: TokenKind::DatalinesPayload,
                range: TextRange::new(start as u32, end as u32),
            });
        }
        self.pos = end;
    }

    fn update_context(&mut self, kind: TokenKind, range: TextRange) {
        match kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => self.paren_depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                self.paren_depth = self.paren_depth.saturating_sub(1)
            }
            _ => {}
        }

        let text = range.slice(self.source);
        match kind {
            TokenKind::MacroIdent => {
                if text.eq_ignore_ascii_case("%put") || text.eq_ignore_ascii_case("%let") {
                    self.in_macro_raw_stmt = true;
                }
                self.pending_macro_call_paren = true;
                self.pending_macro_quoting_paren =
                    text.eq_ignore_ascii_case("%str") || text.eq_ignore_ascii_case("%nrstr");
            }
            TokenKind::LParen => {
                if self.macro_arg_depth > 0 {
                    self.macro_arg_depth += 1;
                } else if self.pending_macro_call_paren {
                    self.macro_arg_depth = 1;
                }
                if self.pending_macro_quoting_paren && self.macro_arg_depth > 0 {
                    self.macro_quoting_depths.push(self.macro_arg_depth);
                }
                self.pending_macro_call_paren = false;
                self.pending_macro_quoting_paren = false;
            }
            TokenKind::RParen => {
                self.macro_arg_depth = self.macro_arg_depth.saturating_sub(1);
                self.macro_quoting_depths
                    .retain(|depth| *depth <= self.macro_arg_depth);
                self.pending_macro_call_paren = false;
                self.pending_macro_quoting_paren = false;
            }
            TokenKind::Semi => {
                if self.macro_arg_depth == 0 {
                    self.in_macro_raw_stmt = false;
                }
                self.pending_macro_call_paren = false;
                self.pending_macro_quoting_paren = false;
            }
            _ => {
                self.pending_macro_call_paren = false;
                self.pending_macro_quoting_paren = false;
            }
        }

        self.at_stmt_start = kind == TokenKind::Semi
            || (kind == TokenKind::Ident
                && (text.eq_ignore_ascii_case("then")
                    || text.eq_ignore_ascii_case("else")
                    || text.eq_ignore_ascii_case("otherwise")));
    }

    fn consume_until_semicolon(&mut self) -> bool {
        while self.pos < self.source.len() {
            if self.source.as_bytes()[self.pos] == b';' {
                self.pos += 1;
                return true;
            }
            self.advance_char();
        }
        false
    }

    fn unclosed_comment(&mut self, open_start: usize) {
        let eof = TextSpan::raw(self.file_id, TextRange::empty(self.source.len() as u32));
        let open_len = if self.source[open_start..].starts_with("/*")
            || self.source[open_start..].starts_with("%*")
        {
            2
        } else {
            1
        };
        let open = TextSpan::raw(
            self.file_id,
            TextRange::new(
                open_start as u32,
                (open_start + open_len).min(self.source.len()) as u32,
            ),
        );
        self.diagnostics.push(
            Diagnostic::error(
                codes::LEX_UNCLOSED_COMMENT,
                DiagnosticCategory::Lex,
                "unclosed comment",
            )
            .with_primary_label(eof, "end of file reached")
            .with_secondary_label(open, "comment starts here"),
        );
    }

    fn push_trivia(&mut self, kind: TriviaKind, start: usize, end: usize) {
        self.lexemes.push(Lexeme::Trivia(Trivia {
            kind,
            range: TextRange::new(start as u32, end as u32),
        }));
    }

    fn starts_with(&self, text: &str) -> bool {
        self.source[self.pos..].starts_with(text)
    }

    fn current_char(&self) -> Option<char> {
        self.source.get(self.pos..)?.chars().next()
    }

    fn peek_char_after(&self, bytes: usize) -> Option<char> {
        self.source.get(self.pos + bytes..)?.chars().next()
    }

    fn advance_char(&mut self) {
        if let Some(ch) = self.current_char() {
            self.pos += ch.len_utf8();
        } else {
            self.pos = self.source.len();
        }
    }

    fn find_line_end(&self, line_start: usize) -> usize {
        let bytes = self.source.as_bytes();
        let mut pos = line_start;
        while pos < self.source.len() && !matches!(bytes[pos], b'\n' | b'\r') {
            pos += 1;
        }
        pos
    }

    fn after_line_ending(&self, line_end: usize) -> usize {
        let bytes = self.source.as_bytes();
        if bytes.get(line_end) == Some(&b'\r') && bytes.get(line_end + 1) == Some(&b'\n') {
            line_end + 2
        } else if matches!(bytes.get(line_end), Some(b'\r' | b'\n')) {
            line_end + 1
        } else {
            line_end
        }
    }
}

fn is_horizontal_ws(ch: char) -> bool {
    (ch.is_whitespace() && !matches!(ch, '\n' | '\r')) || ch == '\u{FEFF}'
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}
