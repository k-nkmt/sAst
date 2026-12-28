use sast_source::TextRange;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum TriviaKind {
    Whitespace,
    Newline,
    BlockComment,
    LineStmtComment,
    MacroComment,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Trivia {
    pub kind: TriviaKind,
    pub range: TextRange,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum TokenKind {
    Ident,
    Number,
    String,
    UnclosedString,
    DateLiteral,
    DatetimeLiteral,
    TimeLiteral,
    DatalinesPayload,
    MacroIdent,
    MacroAmp,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Colon,
    Dot,
    Dollar,
    At,
    Hash,
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    Eq,
    EqEq,
    BangEq,
    CaretEq,
    TildeEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    Pipe,
    PipePipe,
    BangBang,
    Question,
    QuestionQuestion,
    Ampersand,
    Bang,
    Caret,
    Tilde,
    NotSign,
    Percent,
    Unknown,
    Eof,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Token {
    pub kind: TokenKind,
    pub range: TextRange,
    pub leading_trivia: Vec<Trivia>,
    pub trailing_trivia: Vec<Trivia>,
}

impl Token {
    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        self.range.slice(source)
    }

    pub fn is_keyword(&self, source: &str, kw: &str) -> bool {
        self.kind == TokenKind::Ident && self.text(source).eq_ignore_ascii_case(kw)
    }

    pub fn full_range(&self) -> TextRange {
        let start = self
            .leading_trivia
            .first()
            .map_or(self.range.start, |trivia| trivia.range.start);
        let end = self
            .trailing_trivia
            .last()
            .map_or(self.range.end, |trivia| trivia.range.end);
        TextRange::new(start, end)
    }

    pub fn is_adjacent_to(&self, next: &Token) -> bool {
        self.trailing_trivia.is_empty()
            && next.leading_trivia.is_empty()
            && self.range.end == next.range.start
    }

    pub fn write_lossless(&self, source: &str, out: &mut String) {
        for trivia in &self.leading_trivia {
            out.push_str(trivia.range.slice(source));
        }
        out.push_str(self.range.slice(source));
        for trivia in &self.trailing_trivia {
            out.push_str(trivia.range.slice(source));
        }
    }
}
