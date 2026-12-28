use sast_source::FileId;
use sast_syntax::{LexerMode, TokenKind, TriviaKind, lex};

fn lexed(source: &str, mode: LexerMode) -> sast_syntax::LexResult {
    lex(FileId(0), source, mode)
}

fn assert_lossless(source: &str, mode: LexerMode) {
    let result = lexed(source, mode);
    let mut reconstructed = String::new();
    for token in &result.tokens {
        token.write_lossless(source, &mut reconstructed);
    }
    assert_eq!(reconstructed, source);
}

fn trivia_kinds(result: &sast_syntax::LexResult) -> Vec<TriviaKind> {
    result
        .tokens
        .iter()
        .flat_map(|token| {
            token
                .leading_trivia
                .iter()
                .chain(token.trailing_trivia.iter())
        })
        .map(|trivia| trivia.kind)
        .collect()
}

#[test]
fn lexes_all_basic_token_kinds() {
    let source = "abc 123 .5 12.34 12. 1e-5 1.2E+3 's' \"d\" ( ) [ ] { } , ; : . $ @ # + - * ** / = == != ^= ~= ¬= < <= > >= | || & ! ^ ~ ¬ % ? ?? !! `";
    let result = lexed(source, LexerMode::Expression);
    let kinds = result
        .tokens
        .iter()
        .map(|token| token.kind)
        .collect::<Vec<_>>();
    for expected in [
        TokenKind::Ident,
        TokenKind::Number,
        TokenKind::String,
        TokenKind::LParen,
        TokenKind::RParen,
        TokenKind::LBracket,
        TokenKind::RBracket,
        TokenKind::LBrace,
        TokenKind::RBrace,
        TokenKind::Comma,
        TokenKind::Semi,
        TokenKind::Colon,
        TokenKind::Dot,
        TokenKind::Dollar,
        TokenKind::At,
        TokenKind::Hash,
        TokenKind::Plus,
        TokenKind::Minus,
        TokenKind::Star,
        TokenKind::StarStar,
        TokenKind::Slash,
        TokenKind::Eq,
        TokenKind::EqEq,
        TokenKind::BangEq,
        TokenKind::CaretEq,
        TokenKind::TildeEq,
        TokenKind::NotEq,
        TokenKind::Lt,
        TokenKind::Le,
        TokenKind::Gt,
        TokenKind::Ge,
        TokenKind::Pipe,
        TokenKind::PipePipe,
        TokenKind::Ampersand,
        TokenKind::Bang,
        TokenKind::Caret,
        TokenKind::Tilde,
        TokenKind::NotSign,
        TokenKind::Percent,
        TokenKind::Question,
        TokenKind::QuestionQuestion,
        TokenKind::BangBang,
        TokenKind::Unknown,
        TokenKind::Eof,
    ] {
        assert!(kinds.contains(&expected), "missing {expected:?}");
    }
    assert_lossless(source, LexerMode::Expression);
}

#[test]
fn preserves_trivia_and_reconstructs_source() {
    let source = "  a + b;  /*same line*/\n\n  next /*lead*/";
    let result = lexed(source, LexerMode::Program);
    let trivia = trivia_kinds(&result);
    assert!(trivia.contains(&TriviaKind::Whitespace));
    assert!(trivia.contains(&TriviaKind::Newline));
    assert!(trivia.contains(&TriviaKind::BlockComment));
    assert_lossless(source, LexerMode::Program);
}

#[test]
fn distinguishes_statement_comment_from_multiplication() {
    let source = "* statement comment;\nx = a * b;\n* final comment;";
    let result = lexed(source, LexerMode::Program);
    assert!(trivia_kinds(&result).contains(&TriviaKind::LineStmtComment));
    assert!(
        result
            .tokens
            .iter()
            .any(|token| token.kind == TokenKind::Star)
    );
    assert_lossless(source, LexerMode::Program);

    let expression = "a * b ** c";
    let expression_result = lexed(expression, LexerMode::Expression);
    assert!(
        expression_result
            .tokens
            .iter()
            .any(|token| token.kind == TokenKind::Star)
    );
    assert!(
        expression_result
            .tokens
            .iter()
            .any(|token| token.kind == TokenKind::StarStar)
    );
    assert_lossless(expression, LexerMode::Expression);
}

#[test]
fn lexes_nonnested_block_and_macro_comments() {
    let source = "a /* outer /* inner */ b %* macro comment; c";
    let result = lexed(source, LexerMode::Program);
    let trivia = trivia_kinds(&result);
    assert!(trivia.contains(&TriviaKind::BlockComment));
    assert!(trivia.contains(&TriviaKind::MacroComment));
    assert_lossless(source, LexerMode::Program);
}

#[test]
fn lexes_strings_escapes_multiline_and_datetime_literals() {
    let source = "'it''s' \"multi\nline\" '2024-01-01'd '2024-01-01 01:00'dt '01:00't";
    let result = lexed(source, LexerMode::Expression);
    let kinds = result
        .tokens
        .iter()
        .map(|token| token.kind)
        .collect::<Vec<_>>();
    assert!(kinds.contains(&TokenKind::String));
    assert!(kinds.contains(&TokenKind::DateLiteral));
    assert!(kinds.contains(&TokenKind::DatetimeLiteral));
    assert!(kinds.contains(&TokenKind::TimeLiteral));
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert_lossless(source, LexerMode::Expression);
}

#[test]
fn reports_unclosed_string_and_comment_with_two_labels() {
    for (source, code) in [
        ("'unclosed\nabc", "SAS-LEX-001"),
        ("a /* unclosed", "SAS-LEX-002"),
    ] {
        let result = lexed(source, LexerMode::Program);
        let diagnostic = result
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == code)
            .expect("diagnostic");
        assert_eq!(diagnostic.labels.len(), 2);
        assert_lossless(source, LexerMode::Program);
    }
}

#[test]
fn distinguishes_macro_ampersand_and_macro_ident() {
    let source = "&var. &&var&i. a & b %let %fn(x)";
    let result = lexed(source, LexerMode::Expression);
    assert_eq!(
        result
            .tokens
            .iter()
            .filter(|token| token.kind == TokenKind::MacroAmp)
            .count(),
        4
    );
    assert_eq!(
        result
            .tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Ampersand)
            .count(),
        1
    );
    assert!(
        result
            .tokens
            .iter()
            .any(|token| token.kind == TokenKind::MacroIdent)
    );
    assert_lossless(source, LexerMode::Expression);
}

#[test]
fn preserves_datalines_cards_and_cards4_payloads() {
    let cases = [
        ("data x;\ndatalines;\na 1\n b 2\n;\nrun;", "\na 1\n b 2\n"),
        ("data x;\ncards;\n1\n;\nrun;", "\n1\n"),
        ("data x;\ncards4;\na;b\n;;;;\nrun;", "\na;b\n"),
    ];
    for (source, expected_payload) in cases {
        let result = lexed(source, LexerMode::Program);
        let payload = result
            .tokens
            .iter()
            .find(|token| token.kind == TokenKind::DatalinesPayload)
            .expect("payload");
        assert_eq!(payload.range.slice(source), expected_payload);
        assert_lossless(source, LexerMode::Program);
    }
}

#[test]
fn unknown_character_has_diagnostic() {
    let source = "a ` b";
    let result = lexed(source, LexerMode::Expression);
    assert!(
        result
            .tokens
            .iter()
            .any(|token| token.kind == TokenKind::Unknown)
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-LEX-003")
    );
    assert_lossless(source, LexerMode::Expression);
}

#[test]
fn final_same_line_trivia_stays_on_last_token_not_eof() {
    use sast_syntax::{LexerMode, TriviaKind, lex};
    let src = "x=1; /*a*/\n\n*end;\n";
    let result = lex(sast_source::FileId(0), src, LexerMode::Program);
    let semi = result
        .tokens
        .iter()
        .find(|token| token.kind == sast_syntax::TokenKind::Semi)
        .expect("semi");
    assert!(
        semi.trailing_trivia
            .iter()
            .any(|trivia| trivia.kind == TriviaKind::Newline)
    );
    let eof = result.tokens.last().expect("eof");
    assert!(
        eof.leading_trivia
            .iter()
            .any(|trivia| trivia.kind == TriviaKind::LineStmtComment)
    );
    assert_eq!(
        result
            .tokens
            .iter()
            .map(|token| {
                let mut out = String::new();
                token.write_lossless(src, &mut out);
                out
            })
            .collect::<String>(),
        src
    );
}
