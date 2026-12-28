use sast_source::LineIndex;
use sast_syntax::{LexerMode, ProgramCst, Token, TriviaKind, lex};

#[derive(Clone, Debug)]
struct Directive {
    line: usize,
    kind: String,
    targets: Vec<String>,
}
#[derive(Clone, Debug, Default)]
pub struct SuppressionMap {
    directives: Vec<Directive>,
}

impl SuppressionMap {
    pub fn collect(source: &str, cst: &ProgramCst) -> Self {
        let lexed = lex(cst.file_id, source, LexerMode::Program);
        Self::collect_with_tokens(source, &lexed.tokens)
    }

    pub fn collect_with_tokens(source: &str, tokens: &[Token]) -> Self {
        let line_index = LineIndex::new(source);
        Self::collect_with_line_index(source, tokens, &line_index)
    }

    pub(crate) fn collect_with_line_index(
        source: &str,
        tokens: &[Token],
        line_index: &LineIndex,
    ) -> Self {
        let mut out = Self::default();
        for token in tokens {
            for trivia in token.leading_trivia.iter().chain(&token.trailing_trivia) {
                if trivia.kind != TriviaKind::BlockComment {
                    continue;
                }
                let raw = trivia.range.slice(source);
                let inner = raw.trim_start_matches("/*").trim_end_matches("*/").trim();
                let inner = inner.split("--").next().unwrap_or(inner).trim();
                let lower = inner.to_ascii_lowercase();
                let line = line_index.line_col(source, trivia.range.start).line as usize;
                let mut parts = lower.split_whitespace();
                let Some(cmd) = parts.next() else { continue };
                let kind = match cmd {
                    "sast-disable-next-line"
                    | "sast-disable"
                    | "sast-enable"
                    | "sast-disable-file"
                    | "sast-fmt-off"
                    | "sast-fmt-on" => cmd,
                    _ => continue,
                };
                let targets = parts
                    .flat_map(|p| p.split(','))
                    .filter(|s| !s.is_empty())
                    .map(str::to_ascii_uppercase)
                    .collect();
                out.directives.push(Directive {
                    line,
                    kind: kind.to_string(),
                    targets,
                });
            }
        }
        out
    }
    pub fn is_suppressed(&self, line: usize, code: &str, prefix: &str) -> bool {
        let target = |targets: &[String]| {
            targets.is_empty()
                || targets.iter().any(|t| {
                    t.eq_ignore_ascii_case(code)
                        || t.eq_ignore_ascii_case(prefix)
                        || (prefix == "FMT" && t == "FMT")
                })
        };
        let mut disabled: Vec<bool> = Vec::new();
        let mut fmt_off = false;
        let formatting =
            prefix == "FMT" || matches!(code, "HYG501" | "HYG502" | "HYG503" | "MCR303");
        for d in &self.directives {
            let fmt_directive = d.kind == "sast-fmt-off" || d.kind == "sast-fmt-on";
            if fmt_directive && !formatting {
                continue;
            }
            let hit = target(&d.targets) || fmt_directive;
            if !hit {
                continue;
            }
            match d.kind.as_str() {
                "sast-disable-next-line" if line == d.line + 1 => return true,
                "sast-disable-file" => disabled.push(true),
                "sast-disable" if d.line <= line => disabled.push(true),
                "sast-enable" if d.line <= line => disabled.push(false),
                "sast-fmt-off" if d.line <= line => fmt_off = true,
                "sast-fmt-on" if d.line <= line => fmt_off = false,
                _ => {}
            }
        }
        if formatting && fmt_off {
            return true;
        }
        disabled.last().copied().unwrap_or(false)
    }
}
