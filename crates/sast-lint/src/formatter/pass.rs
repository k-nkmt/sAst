use sast_source::{Diagnostic, FileId, LineIndex, Severity, TextEdit, TextRange, TextSpan};
use sast_syntax::{
    DatasetRefCst, DoKindCst, ExprCst, LexResult, LexerMode, MacroStmtCst, ParseOptions,
    ProcBodyCst, ProgramCst, ProgramItemCst, SqlQueryBodyCst, SqlQueryCst, SqlSelectItemCst,
    SqlStmtCst, SqlTableRefCst, StmtCst, Token, TokenKind, lex, parse_program,
    parse_program_with_lexed,
};

use super::aligned::line_in_blocks;
use super::directives::{collect_fmt_off_ranges_lexed, range_contains};
use super::{
    CaseStyle, IfThenNewline, NeStyle, OperatorStyle, SqlClauseLayout, SqlNeStyle, StyleConfig,
    collect_fmt_off_ranges, collect_role_confirmed_keywords, detect_aligned_blocks,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormatResult {
    pub output: String,
    pub changed: bool,
    pub skipped_regions: usize,
}

struct FormatPassInput<'a> {
    file_id: FileId,
    source: &'a str,
    cst: &'a ProgramCst,
    parse_diagnostics: &'a [Diagnostic],
}

struct FormatPassConfig {
    style: StyleConfig,
}

struct FormatPassContext<'a> {
    input: FormatPassInput<'a>,
    config: FormatPassConfig,
    edits: Vec<TextEdit>,
}

struct FormatRuleMeta;

static FORMAT_META: FormatRuleMeta = FormatRuleMeta;

use crate::engine::{ExcludedRanges, collect_excluded_ranges_with_tokens};

fn macro_quoting_ranges(source: &str, lexed: &LexResult) -> Vec<TextRange> {
    const QUOTING: &[&str] = &[
        "%str",
        "%nrstr",
        "%bquote",
        "%nrbquote",
        "%superq",
        "%quote",
        "%nrquote",
        "%unquote",
    ];
    let tokens = lexed
        .tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::MacroIdent
            || !QUOTING.contains(&token.text(source).to_ascii_lowercase().as_str())
        {
            continue;
        }
        let Some(lparen_index) = tokens.get(index + 1).map(|_| index + 1) else {
            continue;
        };
        if tokens[lparen_index].kind != TokenKind::LParen {
            continue;
        }
        let mut depth = 0usize;
        let mut end = source.len() as u32;
        for nested in &tokens[lparen_index..] {
            match nested.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = nested.range.end;
                        break;
                    }
                }
                _ => {}
            }
        }
        out.push(TextRange::new(token.range.start, end));
    }
    out
}

fn sorted_ranges_contain(ranges: &[TextRange], offset: u32) -> bool {
    let index = ranges.partition_point(|range| range.end <= offset);
    ranges.get(index).is_some_and(|range| range.start <= offset)
}

pub(crate) struct Guards {
    fmt_off: Vec<super::FmtOffRange>,
    excluded: ExcludedRanges,
    aligned: Vec<super::AlignedBlock>,
    error_ranges: Vec<TextRange>,
    macro_quoting: Vec<TextRange>,
}

impl Guards {
    pub(crate) fn new(
        source: &str,
        cst: &ProgramCst,
        parse_diagnostics: &[Diagnostic],
        style: &StyleConfig,
        lexed: &LexResult,
    ) -> Self {
        let excluded = collect_excluded_ranges_with_tokens(&lexed.tokens);
        Self {
            fmt_off: collect_fmt_off_ranges_lexed(source, lexed),
            excluded,
            aligned: if style.preserve_aligned_blocks {
                detect_aligned_blocks(source, cst)
            } else {
                Vec::new()
            },
            error_ranges: merged_ranges(error_item_ranges(cst, parse_diagnostics)),
            macro_quoting: merged_ranges(macro_quoting_ranges(source, lexed)),
        }
    }
    pub(crate) fn off_at(&self, offset: u32) -> bool {
        self.fmt_off
            .iter()
            .any(|range| range.start <= offset && offset < range.end)
    }
    fn off_range(&self, range: TextRange) -> bool {
        range_contains(&self.fmt_off, range)
    }
    pub(crate) fn excluded_at(&self, offset: u32) -> bool {
        sorted_ranges_contain(&self.excluded.datalines, offset)
            || sorted_ranges_contain(&self.excluded.strings, offset)
    }
    fn skip_offset(&self, offset: u32) -> bool {
        self.off_at(offset)
            || self.excluded_at(offset)
            || sorted_ranges_contain(&self.macro_quoting, offset)
            || sorted_ranges_contain(&self.error_ranges, offset)
    }
}

fn ranges_overlap(a: TextRange, b: TextRange) -> bool {
    a.start < b.end && b.start < a.end
}

fn error_item_ranges(cst: &ProgramCst, diagnostics: &[Diagnostic]) -> Vec<TextRange> {
    let source = cst.source.as_ref();
    cst.items
        .iter()
        .filter(|item| {
            matches!(item, ProgramItemCst::Error(_))
                || item_range(item).is_some_and(|range| {
                    diagnostics.iter().any(|diagnostic| {
                        diagnostic.severity == Severity::Error
                            && diagnostic.labels.iter().any(|label| {
                                label.span.file_id == cst.file_id
                                    && ranges_overlap(label.span.range, range)
                            })
                    })
                })
        })
        .filter_map(item_range)
        .map(|range| {
            let start = source[..range.start as usize]
                .rfind('\n')
                .map_or(0, |index| index + 1);
            let end = source[range.end as usize..]
                .find('\n')
                .map_or(source.len(), |index| range.end as usize + index + 1);
            TextRange::new(start as u32, end as u32)
        })
        .collect()
}

fn span(ctx: &FormatPassContext<'_>, start: usize, end: usize) -> TextSpan {
    TextSpan::raw(ctx.input.file_id, TextRange::new(start as u32, end as u32))
}

fn report_fix(
    ctx: &mut FormatPassContext<'_>,
    _meta: &'static FormatRuleMeta,
    _sp: TextSpan,
    range: TextRange,
    replacement: String,
    _message: &str,
) {
    ctx.edits.push(TextEdit {
        file_id: ctx.input.file_id,
        range,
        replacement,
    });
}

pub(crate) fn lines(source: &str) -> Vec<(usize, &str, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            out.push((start, &source[start..index], index + 1));
            start = index + 1;
        }
    }
    if start < source.len() {
        out.push((start, &source[start..], source.len()));
    }
    out
}

fn line_of(line_index: &LineIndex, source: &str, offset: u32) -> usize {
    line_index.line_col(source, offset).line as usize
}

fn has_parse_error_on_line(
    ctx: &FormatPassContext<'_>,
    line_index: &LineIndex,
    line: usize,
) -> bool {
    ctx.input.parse_diagnostics.iter().any(|diagnostic| {
        diagnostic.labels.iter().any(|label| {
            label.span.file_id == ctx.input.file_id
                && line_of(line_index, ctx.input.source, label.span.range.start) == line
        })
    })
}

fn if_branch_indent_overrides(
    source: &str,
    cst: &ProgramCst,
    width: usize,
    line_index: &LineIndex,
) -> std::collections::BTreeMap<usize, usize> {
    let mut ifs = Vec::new();
    collect_program_ifs(&cst.items, &mut ifs);
    let source_lines = lines(source);
    let mut out = std::collections::BTreeMap::new();
    for node in ifs {
        for (keyword, branch) in [
            (node.then_kw.as_ref(), node.then_branch.as_deref()),
            (node.else_kw.as_ref(), node.else_branch.as_deref()),
        ] {
            let (Some(keyword), Some(branch)) = (keyword, branch) else {
                continue;
            };
            let Some(first) = stmt_tokens(branch).first() else {
                continue;
            };
            let keyword_line = line_of(line_index, source, keyword.range.start);
            let branch_line = line_of(line_index, source, first.range.start);
            if keyword_line == branch_line {
                continue;
            }
            let Some((_, line, _)) = source_lines.get(keyword_line - 1) else {
                continue;
            };
            let base = line.len() - line.trim_start_matches(' ').len();
            out.insert(branch_line, base + width);
        }
    }
    out
}

fn fmt501(
    meta: &'static FormatRuleMeta,
    ctx: &mut FormatPassContext<'_>,
    guards: &Guards,
    line_index: &LineIndex,
    lexed: &LexResult,
) {
    let width = ctx.config.style.indent_width;
    let branch_overrides =
        if_branch_indent_overrides(ctx.input.source, ctx.input.cst, width, line_index);
    let mut tokens_by_line: std::collections::BTreeMap<usize, Vec<&Token>> =
        std::collections::BTreeMap::new();
    for token in &lexed.tokens {
        if token.kind != TokenKind::Eof {
            tokens_by_line
                .entry(line_of(line_index, ctx.input.source, token.range.start))
                .or_default()
                .push(token);
        }
    }

    let mut sql_ranges = Vec::new();
    for item in &ctx.input.cst.items {
        if let ProgramItemCst::ProcStep(step) = item
            && matches!(step.body, ProcBodyCst::Sql(_))
            && let Some(range) = item_range(item)
        {
            sql_ranges.push(range);
        }
    }
    let multiline_strings = guards
        .excluded
        .strings
        .iter()
        .copied()
        .filter(|range| {
            line_of(line_index, ctx.input.source, range.start)
                != line_of(line_index, ctx.input.source, range.end)
        })
        .collect::<Vec<_>>();
    let mut depth = 0usize;
    let mut sql_continuation = false;
    let mut continuation_depth = 0usize;
    for (line_zero, (start, line, end)) in lines(ctx.input.source).iter().enumerate() {
        let line_no = line_zero + 1;
        let line_tokens = tokens_by_line.get(&line_no).cloned().unwrap_or_default();
        let first_text = line_tokens
            .first()
            .map(|token| token.text(ctx.input.source).to_ascii_lowercase());
        let leading_close = first_text
            .is_some_and(|text| matches!(text.as_str(), "run" | "quit" | "end" | "%end" | "%mend"));
        let effective_depth = depth.saturating_sub(usize::from(leading_close));
        let trimmed = line.trim_end_matches('\r');
        let first_nonspace = start + trimmed.len().saturating_sub(trimmed.trim_start().len());
        let in_excluded_line = guards
            .excluded
            .datalines
            .iter()
            .any(|range| range.start < *end as u32 && (*start as u32) < range.end)
            || multiline_strings
                .iter()
                .any(|range| range.start < *end as u32 && (*start as u32) < range.end);
        let datalines_terminator = matches!(trimmed.trim(), ";" | ";;;;")
            && guards
                .excluded
                .datalines
                .iter()
                .any(|range| range.end == first_nonspace as u32);
        if continuation_depth == 0
            && !trimmed.trim().is_empty()
            && !datalines_terminator
            && !guards.skip_offset(first_nonspace as u32)
            && !in_excluded_line
            && !line_in_blocks(&guards.aligned, line_no)
            && !has_parse_error_on_line(ctx, line_index, line_no)
        {
            let leading_len = trimmed.len() - trimmed.trim_start_matches(' ').len();
            let expected = branch_overrides
                .get(&line_no)
                .copied()
                .unwrap_or(effective_depth * width);
            let sql_indent = sql_continuation
                && leading_len >= expected
                && (leading_len - expected).is_multiple_of(width.max(1));
            if leading_len != expected && !sql_indent {
                let sp = span(ctx, *start, start + leading_len);
                report_fix(
                    ctx,
                    meta,
                    sp,
                    TextRange::new(*start as u32, (start + leading_len) as u32),
                    " ".repeat(expected),
                    "normalize indentation",
                );
            }
        }

        let mut opens = 0usize;
        let mut closes = 0usize;
        let mut after_semi = true;
        for token in line_tokens {
            let text = token.text(ctx.input.source).to_ascii_lowercase();
            let in_sql = sql_ranges
                .iter()
                .any(|range| range.contains(token.range.start));
            sql_continuation = in_sql && token.kind != TokenKind::Semi;
            if matches!(text.as_str(), "do" | "%do") {
                opens += 1;
            } else if after_semi {
                match text.as_str() {
                    "data" | "proc" | "%macro" => opens += 1,
                    "select" if !in_sql => opens += 1,
                    "run" | "quit" | "%end" | "%mend" => closes += 1,
                    "end" if !in_sql => closes += 1,
                    _ => {}
                }
            }
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket => continuation_depth += 1,
                TokenKind::RParen | TokenKind::RBracket => {
                    continuation_depth = continuation_depth.saturating_sub(1)
                }
                _ => {}
            }
            after_semi = token.kind == TokenKind::Semi;
        }
        depth = depth.saturating_add(opens).saturating_sub(closes);
        if *end >= ctx.input.source.len() {
            break;
        }
    }
}

fn fmt503(meta: &'static FormatRuleMeta, ctx: &mut FormatPassContext<'_>, guards: &Guards) {
    let desired = ctx.config.style.keyword_case;
    if desired == CaseStyle::Preserve {
        return;
    }
    for keyword in collect_role_confirmed_keywords(ctx.input.source, ctx.input.cst) {
        let range = keyword.span.range;
        if guards.off_range(range) || guards.skip_offset(range.start) {
            continue;
        }
        let replacement = match desired {
            CaseStyle::Lower => keyword.text.to_ascii_lowercase(),
            CaseStyle::Upper => keyword.text.to_ascii_uppercase(),
            CaseStyle::Preserve => continue,
        };
        if replacement != keyword.text {
            report_fix(
                ctx,
                meta,
                keyword.span,
                range,
                replacement,
                "normalize keyword case",
            );
        }
    }
}

fn horizontal_whitespace_only(text: &str) -> bool {
    text.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

fn space_fix_range(
    line_index: &LineIndex,
    source: &str,
    token: &Token,
    spaces: usize,
) -> Option<(TextRange, String)> {
    let spaces = if token.kind == TokenKind::Ident
        && matches!(
            token.text(source).to_ascii_lowercase().as_str(),
            "and" | "or" | "eq" | "ne" | "lt" | "le" | "gt" | "ge"
        ) {
        spaces.max(1)
    } else {
        spaces
    };
    let start = token.range.start as usize;
    let end = token.range.end as usize;
    if line_of(line_index, source, token.range.start)
        != line_of(line_index, source, token.range.end.saturating_sub(1))
    {
        return None;
    }
    let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = source[end..]
        .find('\n')
        .map_or(source.len(), |index| end + index);
    let mut a = start;
    while a > line_start && matches!(source.as_bytes()[a - 1], b' ' | b'\t') {
        a -= 1;
    }
    let mut b = end;
    while b < line_end && matches!(source.as_bytes()[b], b' ' | b'\t') {
        b += 1;
    }
    let replacement = format!(
        "{}{}{}",
        " ".repeat(spaces),
        token.text(source),
        " ".repeat(spaces)
    );
    if source[a..b] == replacement {
        None
    } else {
        Some((TextRange::new(a as u32, b as u32), replacement))
    }
}

fn expr_ops<'a>(expr: &'a ExprCst, out: &mut Vec<&'a Token>) {
    match expr {
        ExprCst::Binary { lhs, op, rhs, .. } => {
            expr_ops(lhs, out);
            out.push(op);
            expr_ops(rhs, out);
        }
        ExprCst::Paren { expr, .. } => expr_ops(expr, out),
        ExprCst::Unary { operand, .. } => expr_ops(operand, out),
        ExprCst::Between { lhs, low, high, .. } => {
            expr_ops(lhs, out);
            expr_ops(low, out);
            expr_ops(high, out);
        }
        ExprCst::Distinct { expr, .. } => expr_ops(expr, out),
        ExprCst::In { lhs, items, .. } => {
            expr_ops(lhs, out);
            for item in items {
                expr_ops(&item.item, out);
            }
        }
        ExprCst::IsNull { lhs, .. } => expr_ops(lhs, out),
        ExprCst::Case {
            operand,
            when_clauses,
            else_clause,
            ..
        } => {
            if let Some(operand) = operand {
                expr_ops(operand, out);
            }
            for when in when_clauses {
                expr_ops(&when.condition, out);
                expr_ops(&when.value, out);
            }
            if let Some(else_clause) = else_clause {
                expr_ops(&else_clause.value, out);
            }
        }
        ExprCst::Call { args, .. } => {
            for arg in args {
                expr_ops(&arg.item, out);
            }
        }
        ExprCst::Subscript { indices, .. } => {
            for index in indices {
                expr_ops(&index.item, out);
            }
        }
        ExprCst::Subquery { query, .. } | ExprCst::Exists { query, .. } => {
            sql_query_ops(query, out)
        }
        ExprCst::NamedArg { value, .. } => expr_ops(value, out),
        ExprCst::Literal(_)
        | ExprCst::FormatLiteral(_)
        | ExprCst::Name(_)
        | ExprCst::MacroCall(_)
        | ExprCst::Wildcard(_)
        | ExprCst::Calculated { .. }
        | ExprCst::OfVarList { .. }
        | ExprCst::Omitted(_)
        | ExprCst::Error { .. } => {}
    }
}

fn stmt_ops<'a>(stmt: &'a StmtCst, out: &mut Vec<&'a Token>) {
    stmt_ops_mode(stmt, out, true)
}

fn stmt_compare_ops<'a>(stmt: &'a StmtCst, out: &mut Vec<&'a Token>) {
    stmt_ops_mode(stmt, out, false)
}

fn stmt_ops_mode<'a>(stmt: &'a StmtCst, out: &mut Vec<&'a Token>, include_assignment: bool) {
    match stmt {
        StmtCst::Assign(node) => {
            if include_assignment {
                out.push(&node.eq);
            }
            expr_ops(&node.value, out);
        }
        StmtCst::Sum(node) => {
            out.push(&node.plus);
            expr_ops(&node.value, out);
        }
        StmtCst::SubsettingIf(node) => expr_ops(&node.condition, out),
        StmtCst::If(node) => {
            expr_ops(&node.condition, out);
            if let Some(stmt) = &node.then_branch {
                stmt_ops_mode(stmt, out, include_assignment);
            }
            if let Some(stmt) = &node.else_branch {
                stmt_ops_mode(stmt, out, include_assignment);
            }
        }
        StmtCst::Do(node) => {
            match &node.kind {
                DoKindCst::Iterative {
                    eq,
                    start,
                    stop,
                    step,
                    loop_cond,
                    ..
                } => {
                    if include_assignment {
                        out.push(eq);
                    }
                    expr_ops(start, out);
                    if let Some(stop) = stop {
                        expr_ops(stop, out);
                    }
                    if let Some(step) = step {
                        expr_ops(step, out);
                    }
                    if let Some(condition) = loop_cond {
                        expr_ops(&condition.condition, out);
                    }
                }
                DoKindCst::ValueList { eq, items, .. } => {
                    if include_assignment {
                        out.push(eq);
                    }
                    for item in items {
                        expr_ops(&item.start, out);
                        if let Some(stop) = &item.stop {
                            expr_ops(stop, out);
                        }
                        if let Some(step) = &item.step {
                            expr_ops(step, out);
                        }
                        if let Some(condition) = &item.loop_cond {
                            expr_ops(&condition.condition, out);
                        }
                    }
                }
                DoKindCst::While { condition, .. } | DoKindCst::Until { condition, .. } => {
                    expr_ops(condition, out)
                }
                DoKindCst::Block | DoKindCst::Over { .. } => {}
            }
            for stmt in &node.body {
                stmt_ops_mode(stmt, out, include_assignment);
            }
        }
        StmtCst::Select(node) => {
            if let Some(expr) = &node.expr {
                expr_ops(expr, out);
            }
            for when in &node.when_clauses {
                for condition in &when.conditions {
                    expr_ops(&condition.item, out);
                }
                if let Some(stmt) = &when.stmt {
                    stmt_ops_mode(stmt, out, include_assignment);
                }
            }
            if let Some(otherwise) = &node.otherwise
                && let Some(stmt) = &otherwise.stmt
            {
                stmt_ops_mode(stmt, out, include_assignment);
            }
        }
        StmtCst::Where(node) => expr_ops(&node.condition, out),
        StmtCst::Call(node) => {
            for arg in &node.args {
                expr_ops(&arg.item, out);
            }
        }
        _ => {}
    }
}

fn sql_query_ops<'a>(query: &'a SqlQueryCst, out: &mut Vec<&'a Token>) {
    sql_body_ops(&query.body, out);
    for item in &query.order_by {
        expr_ops(&item.expr, out);
    }
}

fn sql_body_ops<'a>(body: &'a SqlQueryBodyCst, out: &mut Vec<&'a Token>) {
    match body {
        SqlQueryBodyCst::Select(select) => {
            for item in &select.items {
                if let SqlSelectItemCst::Expr { expr, .. } = item {
                    expr_ops(expr, out);
                }
            }
            if let Some(expr) = &select.where_clause {
                expr_ops(expr, out);
            }
            for expr in &select.group_by {
                expr_ops(expr, out);
            }
            if let Some(expr) = &select.having {
                expr_ops(expr, out);
            }
            for table in &select.from {
                sql_table_ops(table, out);
            }
        }
        SqlQueryBodyCst::SetOp { left, right, .. } => {
            sql_body_ops(left, out);
            sql_body_ops(right, out);
        }
    }
}

fn sql_table_ops<'a>(table: &'a SqlTableRefCst, out: &mut Vec<&'a Token>) {
    if let SqlTableRefCst::Join {
        left, right, on, ..
    } = table
    {
        sql_table_ops(left, out);
        sql_table_ops(right, out);
        if let Some(on) = on {
            expr_ops(on, out);
        }
    }
}

fn collect_expression_ops(cst: &sast_syntax::ProgramCst) -> Vec<Token> {
    collect_ops(cst, true)
}

fn collect_comparison_ops(cst: &sast_syntax::ProgramCst) -> Vec<Token> {
    collect_ops(cst, false)
}

fn collect_ops(cst: &sast_syntax::ProgramCst, include_assignment: bool) -> Vec<Token> {
    let mut refs = Vec::new();
    for item in &cst.items {
        match item {
            ProgramItemCst::DataStep(step) => {
                for stmt in &step.body {
                    if include_assignment {
                        stmt_ops(stmt, &mut refs);
                    } else {
                        stmt_compare_ops(stmt, &mut refs);
                    }
                }
            }
            ProgramItemCst::ProcStep(step) => {
                if let ProcBodyCst::Sql(stmts) = &step.body {
                    for stmt in stmts {
                        match stmt {
                            SqlStmtCst::Select { query, .. } => sql_query_ops(query, &mut refs),
                            SqlStmtCst::CreateTable {
                                kind: sast_syntax::SqlCreateKindCst::AsQuery { query, .. },
                                ..
                            }
                            | SqlStmtCst::CreateView { query, .. } => {
                                sql_query_ops(query, &mut refs)
                            }
                            SqlStmtCst::Insert {
                                source: sast_syntax::SqlInsertSourceCst::Query { query, .. },
                                ..
                            } => sql_query_ops(query, &mut refs),
                            SqlStmtCst::Update {
                                assignments,
                                where_clause,
                                ..
                            } => {
                                for assignment in assignments {
                                    expr_ops(&assignment.value, &mut refs);
                                }
                                if let Some(expr) = where_clause {
                                    expr_ops(expr, &mut refs);
                                }
                            }
                            SqlStmtCst::Delete {
                                where_clause: Some(expr),
                                ..
                            } => expr_ops(expr, &mut refs),
                            SqlStmtCst::Delete { .. } => {}
                            _ => {}
                        }
                    }
                }
            }
            ProgramItemCst::MacroDef(def) => {
                // Nested DATA/PROC items are covered by a small recursive helper below.
                collect_nested_item_ops(&def.body, &mut refs);
            }
            _ => {}
        }
    }
    refs.into_iter().cloned().collect()
}

fn collect_nested_item_ops<'a>(items: &'a [ProgramItemCst], out: &mut Vec<&'a Token>) {
    for item in items {
        match item {
            ProgramItemCst::DataStep(step) => {
                for stmt in &step.body {
                    stmt_ops(stmt, out);
                }
            }
            ProgramItemCst::MacroDef(def) => collect_nested_item_ops(&def.body, out),
            _ => {}
        }
    }
}

fn lexical_macro_ranges(source: &str, lexed: &LexResult) -> Vec<TextRange> {
    let mut ranges = Vec::new();
    let mut start = None;
    for token in &lexed.tokens {
        if token.kind == TokenKind::MacroIdent && start.is_none() {
            start = Some(token.range.start);
        }
        if token.kind == TokenKind::Semi
            && let Some(open) = start.take()
        {
            ranges.push(TextRange::new(open, token.range.end));
        }
    }
    if let Some(open) = start {
        ranges.push(TextRange::new(open, source.len() as u32));
    }
    ranges
}

fn is_macro_spacing_operator(token: &Token, source: &str) -> bool {
    matches!(
        token.kind,
        TokenKind::Eq
            | TokenKind::EqEq
            | TokenKind::BangEq
            | TokenKind::CaretEq
            | TokenKind::TildeEq
            | TokenKind::NotEq
            | TokenKind::Lt
            | TokenKind::Le
            | TokenKind::Gt
            | TokenKind::Ge
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::PipePipe
            | TokenKind::BangBang
    ) || (token.kind == TokenKind::Ident
        && matches!(
            token.text(source).to_ascii_lowercase().as_str(),
            "and" | "or" | "eq" | "ne" | "lt" | "le" | "gt" | "ge"
        ))
}

fn fmt504(
    meta: &'static FormatRuleMeta,
    ctx: &mut FormatPassContext<'_>,
    guards: &Guards,
    line_index: &LineIndex,
    lexed: &LexResult,
) {
    let spaces = ctx.config.style.binary_op_spaces as usize;
    let mut operator_tokens = collect_expression_ops(ctx.input.cst);
    let structural_starts = operator_tokens
        .iter()
        .map(|token| token.range.start)
        .collect::<std::collections::BTreeSet<_>>();
    let macro_ranges = merged_ranges(lexical_macro_ranges(ctx.input.source, lexed));
    for token in lexed
        .tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof)
    {
        if !structural_starts.contains(&token.range.start)
            && sorted_ranges_contain(&macro_ranges, token.range.start)
            && is_macro_spacing_operator(token, ctx.input.source)
        {
            operator_tokens.push(token.clone());
        }
    }
    for token in operator_tokens {
        if guards.skip_offset(token.range.start)
            || line_in_blocks(
                &guards.aligned,
                line_of(line_index, ctx.input.source, token.range.start),
            )
        {
            continue;
        }
        if !matches!(
            token.kind,
            TokenKind::Eq
                | TokenKind::EqEq
                | TokenKind::BangEq
                | TokenKind::CaretEq
                | TokenKind::TildeEq
                | TokenKind::NotEq
                | TokenKind::Lt
                | TokenKind::Le
                | TokenKind::Gt
                | TokenKind::Ge
                | TokenKind::Plus
                | TokenKind::Minus
                | TokenKind::Star
                | TokenKind::Slash
                | TokenKind::PipePipe
                | TokenKind::BangBang
                | TokenKind::Ident
        ) {
            continue;
        }
        if let Some((range, replacement)) =
            space_fix_range(line_index, ctx.input.source, &token, spaces)
        {
            report_fix(
                ctx,
                meta,
                TextSpan::raw(ctx.input.file_id, token.range),
                range,
                replacement,
                "normalize binary operator spacing",
            );
        }
    }
}

fn dataset_refs_in_stmt<'a>(stmt: &'a StmtCst, out: &mut Vec<&'a DatasetRefCst>) {
    match stmt {
        StmtCst::Set(node) | StmtCst::Merge(node) | StmtCst::Modify(node) => {
            for item in &node.datasets {
                if let sast_syntax::DatasetListItemCst::Ref(dataset) = item {
                    out.push(dataset);
                }
            }
        }
        StmtCst::Output(node) => out.extend(node.targets.iter()),
        StmtCst::If(node) => {
            if let Some(stmt) = &node.then_branch {
                dataset_refs_in_stmt(stmt, out);
            }
            if let Some(stmt) = &node.else_branch {
                dataset_refs_in_stmt(stmt, out);
            }
        }
        StmtCst::Do(node) => {
            for stmt in &node.body {
                dataset_refs_in_stmt(stmt, out);
            }
        }
        StmtCst::Select(node) => {
            for when in &node.when_clauses {
                if let Some(stmt) = &when.stmt {
                    dataset_refs_in_stmt(stmt, out);
                }
            }
        }
        _ => {}
    }
}

fn fmt505(
    meta: &'static FormatRuleMeta,
    ctx: &mut FormatPassContext<'_>,
    guards: &Guards,
    line_index: &LineIndex,
) {
    let spaces = ctx.config.style.option_eq_spaces as usize;
    let mut eq_tokens = Vec::new();
    for item in &ctx.input.cst.items {
        match item {
            ProgramItemCst::DataStep(step) => {
                for dataset in &step.datasets {
                    if let Some(options) = &dataset.options {
                        for option in &options.options {
                            if let Some(eq) = &option.eq {
                                eq_tokens.push(eq.clone());
                            }
                        }
                    }
                }
                let mut refs = Vec::new();
                for stmt in &step.body {
                    dataset_refs_in_stmt(stmt, &mut refs);
                }
                for dataset in refs {
                    if let Some(options) = &dataset.options {
                        for option in &options.options {
                            if let Some(eq) = &option.eq {
                                eq_tokens.push(eq.clone());
                            }
                        }
                    }
                }
            }
            ProgramItemCst::ProcStep(step) => {
                for pair in step.header_tokens.windows(3) {
                    if pair[0].kind == TokenKind::Ident
                        && pair[1].kind == TokenKind::Eq
                        && matches!(
                            pair[2].kind,
                            TokenKind::Ident | TokenKind::Number | TokenKind::String
                        )
                    {
                        eq_tokens.push(pair[1].clone());
                    }
                }
            }
            _ => {}
        }
    }
    for token in eq_tokens {
        if guards.skip_offset(token.range.start) {
            continue;
        }
        if let Some((range, replacement)) =
            space_fix_range(line_index, ctx.input.source, &token, spaces)
        {
            report_fix(
                ctx,
                meta,
                TextSpan::raw(ctx.input.file_id, token.range),
                range,
                replacement,
                "normalize option equals spacing",
            );
        }
    }
}

fn fmt506(
    meta: &'static FormatRuleMeta,
    ctx: &mut FormatPassContext<'_>,
    guards: &Guards,
    line_index: &LineIndex,
    lexed: &LexResult,
) {
    let source = ctx.input.source;
    let tokens = lexed
        .tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .collect::<Vec<_>>();
    let comma_spaces = ctx.config.style.comma_after_spaces as usize;
    let paren_spaces = ctx.config.style.paren_inner_spaces as usize;

    for (index, token) in tokens.iter().enumerate() {
        if guards.skip_offset(token.range.start) {
            continue;
        }
        if token.kind == TokenKind::Comma && index + 1 < tokens.len() {
            let next = tokens[index + 1];
            if next.kind != TokenKind::Comma
                && line_of(line_index, source, token.range.end)
                    == line_of(line_index, source, next.range.start)
            {
                let range = TextRange::new(token.range.end, next.range.start);
                let replacement = " ".repeat(comma_spaces);
                if horizontal_whitespace_only(range.slice(source))
                    && range.slice(source) != replacement
                {
                    report_fix(
                        ctx,
                        meta,
                        TextSpan::raw(ctx.input.file_id, token.range),
                        range,
                        replacement,
                        "normalize comma spacing",
                    );
                }
            }
        }
    }

    for (index, token) in tokens.iter().enumerate() {
        if guards.skip_offset(token.range.start) {
            continue;
        }
        if token.kind == TokenKind::LParen && index + 1 < tokens.len() {
            let next = tokens[index + 1];
            if next.kind != TokenKind::RParen
                && line_of(line_index, source, token.range.end)
                    == line_of(line_index, source, next.range.start)
            {
                let range = TextRange::new(token.range.end, next.range.start);
                let replacement = " ".repeat(paren_spaces);
                if horizontal_whitespace_only(range.slice(source))
                    && range.slice(source) != replacement
                {
                    report_fix(
                        ctx,
                        meta,
                        TextSpan::raw(ctx.input.file_id, token.range),
                        range,
                        replacement,
                        "normalize parenthesis inner spacing",
                    );
                }
            }
        }
        if token.kind == TokenKind::RParen && index > 0 {
            let prev = tokens[index - 1];
            if prev.kind != TokenKind::LParen
                && line_of(line_index, source, prev.range.end)
                    == line_of(line_index, source, token.range.start)
            {
                let range = TextRange::new(prev.range.end, token.range.start);
                let replacement = " ".repeat(paren_spaces);
                if horizontal_whitespace_only(range.slice(source))
                    && range.slice(source) != replacement
                {
                    report_fix(
                        ctx,
                        meta,
                        TextSpan::raw(ctx.input.file_id, token.range),
                        range,
                        replacement,
                        "normalize parenthesis inner spacing",
                    );
                }
            }
        }
    }
}

fn item_range(item: &ProgramItemCst) -> Option<TextRange> {
    let tokens: &[Token] = match item {
        ProgramItemCst::DataStep(node) => &node.tokens,
        ProgramItemCst::ProcStep(node) => &node.tokens,
        ProgramItemCst::MacroDef(node) => &node.tokens,
        ProgramItemCst::MacroStmt(MacroStmtCst::Let(node))
        | ProgramItemCst::MacroStmt(MacroStmtCst::Put(node))
        | ProgramItemCst::MacroStmt(MacroStmtCst::Local(node))
        | ProgramItemCst::MacroStmt(MacroStmtCst::Global(node))
        | ProgramItemCst::MacroStmt(MacroStmtCst::Call(node))
        | ProgramItemCst::MacroStmt(MacroStmtCst::Directive(node))
        | ProgramItemCst::MacroStmt(MacroStmtCst::Generic(node)) => &node.tokens,
        ProgramItemCst::GlobalStmt(node) => &node.tokens,
        ProgramItemCst::Error(node) => &node.tokens,
        ProgramItemCst::Empty(_) => return None,
    };
    Some(TextRange::new(
        tokens.first()?.range.start,
        tokens.last()?.range.end,
    ))
}

fn fmt507(
    items: &[ProgramItemCst],
    source: &str,
    file_id: FileId,
    guards: &Guards,
    edits: &mut Vec<TextEdit>,
) {
    for item in items {
        if let ProgramItemCst::MacroDef(def) = item {
            fmt507(&def.body, source, file_id, guards, edits);
        }
    }
    use ProgramItemCst::{DataStep, GlobalStmt, MacroDef, ProcStep};
    for pair in items.windows(2) {
        match (&pair[0], &pair[1]) {
            (DataStep(_) | ProcStep(_), GlobalStmt(_)) => {}
            (DataStep(_) | ProcStep(_) | MacroDef(_), DataStep(_) | ProcStep(_) | MacroDef(_)) => {}
            _ => continue,
        }
        let (Some(previous), Some(step)) = (item_range(&pair[0]), item_range(&pair[1])) else {
            continue;
        };
        let end = previous.end;
        if end > step.start || guards.skip_offset(end) || guards.skip_offset(step.start) {
            continue;
        }
        let gap = TextRange::new(end, step.start);
        if guards
            .fmt_off
            .iter()
            .any(|off| off.start < gap.end && gap.start < off.end)
        {
            continue;
        }
        let Some(range) = step_separator(source, gap, &guards.excluded.comments) else {
            continue;
        };
        let whitespace = range.slice(source);
        if whitespace.bytes().filter(|&b| b == b'\n').count() != 2 {
            let indent = whitespace
                .rsplit_once('\n')
                .map_or("", |(_, indent)| indent);
            edits.push(TextEdit {
                file_id,
                range,
                replacement: format!("\n\n{indent}"),
            });
        }
    }
}

// Keep trailing comments on their line. Prefer an existing blank line, otherwise
// separate the steps before the first standalone comment.
fn step_separator(source: &str, gap: TextRange, comments: &[TextRange]) -> Option<TextRange> {
    let first = comments.partition_point(|c| c.end <= gap.start);
    let mut start = gap.start;
    let mut separator = None;
    for comment in comments[first..]
        .iter()
        .take_while(|c| c.start < gap.end)
        .copied()
        .chain(std::iter::once(TextRange::empty(gap.end)))
    {
        if comment.start < start || comment.end > gap.end {
            return None;
        }
        let range = TextRange::new(start, comment.start);
        let text = range.slice(source);
        if !text.trim().is_empty() {
            return None;
        }
        let lines = text.bytes().filter(|&b| b == b'\n').count();
        if lines > 2 {
            return Some(range);
        }
        if lines == 2 || (separator.is_none() && (lines == 1 || comment.start == gap.end)) {
            separator = Some(range);
        }
        start = comment.end;
    }
    separator
}

fn macro_directive(stmt: &MacroStmtCst) -> &sast_syntax::MacroDirectiveCst {
    match stmt {
        MacroStmtCst::Let(node)
        | MacroStmtCst::Put(node)
        | MacroStmtCst::Local(node)
        | MacroStmtCst::Global(node)
        | MacroStmtCst::Call(node)
        | MacroStmtCst::Directive(node)
        | MacroStmtCst::Generic(node) => node,
    }
}

fn macro_stmt_range(stmt: &MacroStmtCst) -> Option<TextRange> {
    let directive = macro_directive(stmt);
    let start = directive.macro_token.range.start;
    let end = directive
        .tokens
        .last()
        .map_or(directive.macro_token.range.end, |token| token.range.end);
    Some(TextRange::new(start, end))
}

fn is_macro_conditional(stmt: &MacroStmtCst, source: &str) -> bool {
    let directive = macro_directive(stmt);
    let first = directive.macro_token.text(source).to_ascii_lowercase();
    if first == "%if"
        || directive
            .tokens
            .iter()
            .any(|token| token.text(source).eq_ignore_ascii_case("%if"))
    {
        return true;
    }
    first == "%do"
        && directive.tokens.iter().any(|token| {
            matches!(
                token.text(source).to_ascii_lowercase().as_str(),
                "%while" | "%until"
            )
        })
}

fn macro_ranges(cst: &sast_syntax::ProgramCst) -> Vec<TextRange> {
    fn collect_stmt(stmt: &StmtCst, source: &str, out: &mut Vec<TextRange>) {
        match stmt {
            StmtCst::Macro(macro_stmt) => {
                if is_macro_conditional(macro_stmt, source)
                    && let Some(range) = macro_stmt_range(macro_stmt)
                {
                    out.push(range);
                }
            }
            StmtCst::If(node) => {
                if let Some(stmt) = &node.then_branch {
                    collect_stmt(stmt, source, out);
                }
                if let Some(stmt) = &node.else_branch {
                    collect_stmt(stmt, source, out);
                }
            }
            StmtCst::Do(node) => {
                for stmt in &node.body {
                    collect_stmt(stmt, source, out);
                }
            }
            StmtCst::Select(node) => {
                for when in &node.when_clauses {
                    if let Some(stmt) = &when.stmt {
                        collect_stmt(stmt, source, out);
                    }
                }
            }
            StmtCst::MacroDef(def) => collect_items(&def.body, source, out),
            _ => {}
        }
    }
    fn collect_items(items: &[ProgramItemCst], source: &str, out: &mut Vec<TextRange>) {
        for item in items {
            match item {
                ProgramItemCst::MacroStmt(macro_stmt) => {
                    if is_macro_conditional(macro_stmt, source)
                        && let Some(range) = macro_stmt_range(macro_stmt)
                    {
                        out.push(range);
                    }
                }
                ProgramItemCst::MacroDef(def) => collect_items(&def.body, source, out),
                ProgramItemCst::DataStep(step) => {
                    for stmt in &step.body {
                        collect_stmt(stmt, source, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    collect_items(&cst.items, &cst.source, &mut out);
    out
}

fn replacement_with_spaces(source: &str, token: &Token, replacement: &str) -> (TextRange, String) {
    let start = token.range.start as usize;
    let end = token.range.end as usize;
    let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = source[end..]
        .find('\n')
        .map_or(source.len(), |index| end + index);
    let mut a = start;
    while a > line_start && matches!(source.as_bytes()[a - 1], b' ' | b'\t') {
        a -= 1;
    }
    let mut b = end;
    while b < line_end && matches!(source.as_bytes()[b], b' ' | b'\t') {
        b += 1;
    }
    (
        TextRange::new(a as u32, b as u32),
        format!(" {replacement} "),
    )
}

fn is_logical_ampersand(source: &str, token: &Token) -> bool {
    if token.kind != TokenKind::Ampersand {
        return false;
    }
    match source.as_bytes().get(token.range.end as usize) {
        None => true,
        Some(byte) if byte.is_ascii_whitespace() || *byte == b'(' => true,
        Some(byte) => !matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'&'
        ),
    }
}

fn fmt508(
    meta: &'static FormatRuleMeta,
    ctx: &mut FormatPassContext<'_>,
    guards: &Guards,
    lexed: &LexResult,
) {
    let source = ctx.input.source;
    let macros = merged_ranges(macro_ranges(ctx.input.cst));
    let mut sql_ranges = Vec::new();
    for item in &ctx.input.cst.items {
        if let ProgramItemCst::ProcStep(step) = item
            && matches!(step.body, ProcBodyCst::Sql(_))
            && let Some(range) = item_range(item)
        {
            sql_ranges.push(range);
        }
    }
    let sql_ranges = merged_ranges(sql_ranges);
    let structural_operator_starts = collect_comparison_ops(ctx.input.cst)
        .iter()
        .map(|token| token.range.start)
        .collect::<std::collections::BTreeSet<_>>();
    let meaningful = lexed
        .tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .collect::<Vec<_>>();
    let mut angle_pair_starts = std::collections::BTreeSet::new();
    let mut angle_pair_ends = std::collections::BTreeSet::new();
    for pair in meaningful.windows(2) {
        if pair[0].kind == TokenKind::Lt
            && pair[1].kind == TokenKind::Gt
            && pair[0].is_adjacent_to(pair[1])
        {
            angle_pair_starts.insert(pair[0].range.start);
            angle_pair_ends.insert(pair[1].range.start);
        }
    }
    for original_token in &lexed.tokens {
        if angle_pair_ends.contains(&original_token.range.start) {
            continue;
        }
        let is_angle_pair = angle_pair_starts.contains(&original_token.range.start);
        let mut token = original_token.clone();
        if is_angle_pair {
            token.range.end = token.range.end.saturating_add(1);
        }
        if guards.skip_offset(token.range.start) {
            continue;
        }
        let in_macro = sorted_ranges_contain(&macros, token.range.start);
        let in_sql = sorted_ranges_contain(&sql_ranges, token.range.start);
        let text = token.text(source).to_ascii_lowercase();
        let unary_not_candidate = text == "not" || token.kind == TokenKind::Caret;
        if !in_macro
            && !unary_not_candidate
            && !structural_operator_starts.contains(&token.range.start)
        {
            continue;
        }
        let replacement = if in_macro {
            if matches!(token.kind, TokenKind::Pipe | TokenKind::Caret)
                || (token.kind == TokenKind::Ampersand && is_logical_ampersand(source, &token))
                || matches!(text.as_str(), "and" | "or" | "not")
            {
                match ctx.config.style.logical_style {
                    OperatorStyle::Preserve => None,
                    OperatorStyle::Mnemonic => match token.kind {
                        TokenKind::Ampersand => Some("and"),
                        TokenKind::Pipe => Some("or"),
                        TokenKind::Caret => Some("not"),
                        _ => None,
                    },
                    OperatorStyle::Symbol => match text.as_str() {
                        "and" => Some("&"),
                        "or" => Some("|"),
                        "not" => Some("^"),
                        _ => None,
                    },
                }
            } else {
                match ctx.config.style.macro_comparison_style {
                    OperatorStyle::Preserve => None,
                    OperatorStyle::Mnemonic => match token.kind {
                        TokenKind::Eq => Some("eq"),
                        TokenKind::Lt => Some("lt"),
                        TokenKind::Le => Some("le"),
                        TokenKind::Gt => Some("gt"),
                        TokenKind::Ge => Some("ge"),
                        TokenKind::CaretEq
                        | TokenKind::TildeEq
                        | TokenKind::BangEq
                        | TokenKind::NotEq => Some("ne"),
                        _ => None,
                    },
                    OperatorStyle::Symbol => match text.as_str() {
                        "eq" => Some("="),
                        "lt" => Some("<"),
                        "le" => Some("<="),
                        "gt" => Some(">"),
                        "ge" => Some(">="),
                        "ne" => Some("^="),
                        _ => None,
                    },
                }
            }
        } else if matches!(
            token.kind,
            TokenKind::Ampersand | TokenKind::Pipe | TokenKind::Caret
        ) || matches!(text.as_str(), "and" | "or" | "not")
        {
            match ctx.config.style.logical_style {
                OperatorStyle::Preserve => None,
                OperatorStyle::Mnemonic => match token.kind {
                    TokenKind::Ampersand => Some("and"),
                    TokenKind::Pipe => Some("or"),
                    TokenKind::Caret => Some("not"),
                    _ => None,
                },
                OperatorStyle::Symbol => match text.as_str() {
                    "and" => Some("&"),
                    "or" => Some("|"),
                    "not" => Some("^"),
                    _ => None,
                },
            }
        } else if is_angle_pair
            || matches!(text.as_str(), "ne")
            || matches!(
                token.kind,
                TokenKind::CaretEq | TokenKind::TildeEq | TokenKind::BangEq | TokenKind::NotEq
            )
        {
            if in_sql {
                match ctx.config.style.sql_ne {
                    SqlNeStyle::Preserve => None,
                    SqlNeStyle::Ne if text == "ne" => None,
                    SqlNeStyle::Ne => Some("ne"),
                    SqlNeStyle::AngleNe if is_angle_pair => None,
                    SqlNeStyle::AngleNe => Some("<>"),
                }
            } else if is_angle_pair {
                None
            } else {
                match ctx.config.style.data_step_ne {
                    NeStyle::Preserve => None,
                    NeStyle::Ne if text == "ne" => None,
                    NeStyle::Ne => Some("ne"),
                    NeStyle::TildeEq if token.kind == TokenKind::TildeEq => None,
                    NeStyle::TildeEq => Some("~="),
                    NeStyle::NotEq if text == "¬=" => None,
                    NeStyle::NotEq => Some("¬="),
                    NeStyle::CaretEq if token.kind == TokenKind::CaretEq => None,
                    NeStyle::CaretEq => Some("^="),
                }
            }
        } else {
            match ctx.config.style.comparison_style {
                OperatorStyle::Preserve => None,
                OperatorStyle::Mnemonic => match token.kind {
                    TokenKind::Eq => Some("eq"),
                    TokenKind::Lt => Some("lt"),
                    TokenKind::Le => Some("le"),
                    TokenKind::Gt => Some("gt"),
                    TokenKind::Ge => Some("ge"),
                    _ => None,
                },
                OperatorStyle::Symbol => match text.as_str() {
                    "eq" => Some("="),
                    "lt" => Some("<"),
                    "le" => Some("<="),
                    "gt" => Some(">"),
                    "ge" => Some(">="),
                    _ => None,
                },
            }
        };
        if let Some(replacement) = replacement
            && replacement != token.text(source)
        {
            let (range, edit) = replacement_with_spaces(source, &token, replacement);
            report_fix(
                ctx,
                meta,
                TextSpan::raw(ctx.input.file_id, token.range),
                range,
                edit,
                "normalize operator notation",
            );
        }
    }
}

fn statement_newline_edits(
    source: &str,
    file_id: FileId,
    protected: &[TextRange],
    line_index: &LineIndex,
    lexed: &LexResult,
) -> Vec<TextEdit> {
    let tokens = lexed
        .tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .collect::<Vec<_>>();
    let mut edits = Vec::new();
    for pair in tokens.windows(2) {
        let semi = pair[0];
        let next = pair[1];
        if semi.kind != TokenKind::Semi
            || next.kind == TokenKind::DatalinesPayload
            || line_of(line_index, source, semi.range.end)
                != line_of(line_index, source, next.range.start)
        {
            continue;
        }
        if protected_overlap(protected, semi.range) {
            continue;
        }
        let gap = TextRange::new(semi.range.end, next.range.start);
        if protected.iter().any(|range| ranges_overlap(*range, gap)) {
            continue;
        }
        edits.push(TextEdit {
            file_id,
            range: TextRange::empty(semi.range.end),
            replacement: "\n".to_string(),
        });
    }
    edits
}

fn stmt_tokens(stmt: &StmtCst) -> &[Token] {
    match stmt {
        StmtCst::Assign(node) => &node.tokens,
        StmtCst::Sum(node) => &node.tokens,
        StmtCst::SubsettingIf(node) => &node.tokens,
        StmtCst::If(node) => &node.tokens,
        StmtCst::Do(node) => &node.tokens,
        StmtCst::Select(node) => &node.tokens,
        StmtCst::Leave(node)
        | StmtCst::Continue(node)
        | StmtCst::By(node)
        | StmtCst::Delete(node)
        | StmtCst::Stop(node)
        | StmtCst::Abort(node)
        | StmtCst::Goto(node)
        | StmtCst::Link(node)
        | StmtCst::Return(node)
        | StmtCst::Replace(node)
        | StmtCst::Remove(node)
        | StmtCst::ErrorStmt(node)
        | StmtCst::List(node)
        | StmtCst::Lostcard(node)
        | StmtCst::Run(node)
        | StmtCst::Keep(node)
        | StmtCst::Drop(node)
        | StmtCst::Rename(node)
        | StmtCst::Array(node)
        | StmtCst::Label(node)
        | StmtCst::Length(node)
        | StmtCst::Attrib(node)
        | StmtCst::Input(node)
        | StmtCst::Put(node)
        | StmtCst::File(node)
        | StmtCst::Infile(node) => &node.tokens,
        StmtCst::Set(node) | StmtCst::Merge(node) | StmtCst::Modify(node) => &node.tokens,
        StmtCst::Where(node) => &node.tokens,
        StmtCst::Output(node) => &node.tokens,
        StmtCst::Retain(node) => &node.tokens,
        StmtCst::Format(node) | StmtCst::Informat(node) => &node.tokens,
        StmtCst::Call(node) => &node.tokens,
        StmtCst::Datalines(node) => &node.tokens,
        StmtCst::Macro(_) => &[],
        StmtCst::MacroDef(node) => &node.tokens,
        StmtCst::Empty(_) => &[],
        StmtCst::Generic(node) => &node.tokens,
        StmtCst::Error(node) => &node.tokens,
    }
}

fn collect_ifs<'a>(stmt: &'a StmtCst, out: &mut Vec<&'a sast_syntax::IfStmtCst>) {
    match stmt {
        StmtCst::If(node) => {
            out.push(node);
            if let Some(stmt) = &node.then_branch {
                collect_ifs(stmt, out);
            }
            if let Some(stmt) = &node.else_branch {
                collect_ifs(stmt, out);
            }
        }
        StmtCst::Do(node) => {
            for stmt in &node.body {
                collect_ifs(stmt, out);
            }
        }
        StmtCst::Select(node) => {
            for when in &node.when_clauses {
                if let Some(stmt) = &when.stmt {
                    collect_ifs(stmt, out);
                }
            }
            if let Some(otherwise) = &node.otherwise
                && let Some(stmt) = &otherwise.stmt
            {
                collect_ifs(stmt, out);
            }
        }
        _ => {}
    }
}

fn collect_program_ifs<'a>(items: &'a [ProgramItemCst], out: &mut Vec<&'a sast_syntax::IfStmtCst>) {
    for item in items {
        match item {
            ProgramItemCst::DataStep(step) => {
                for stmt in &step.body {
                    collect_ifs(stmt, out);
                }
            }
            ProgramItemCst::MacroDef(def) => collect_program_ifs(&def.body, out),
            _ => {}
        }
    }
}

fn if_then_newline_edits(
    source: &str,
    cst: &ProgramCst,
    file_id: FileId,
    protected: &[TextRange],
    style: &StyleConfig,
    line_index: &LineIndex,
) -> Vec<TextEdit> {
    if style.if_then_newline == IfThenNewline::Preserve {
        return Vec::new();
    }
    let mut ifs = Vec::new();
    collect_program_ifs(&cst.items, &mut ifs);
    let mut edits = Vec::new();
    for node in ifs {
        let Some(then_kw) = &node.then_kw else {
            continue;
        };
        let Some(branch) = &node.then_branch else {
            continue;
        };
        let Some(first) = stmt_tokens(branch).first() else {
            continue;
        };
        if line_of(line_index, source, then_kw.range.end)
            != line_of(line_index, source, first.range.start)
        {
            continue;
        }
        let line_start = source[..then_kw.range.start as usize]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = source[then_kw.range.end as usize..]
            .find('\n')
            .map_or(source.len(), |index| then_kw.range.end as usize + index);
        if style.if_then_newline == IfThenNewline::Auto
            && source[line_start..line_end].chars().count() <= style.line_length
        {
            continue;
        }
        if protected_overlap(protected, then_kw.range) {
            continue;
        }
        let gap = TextRange::new(then_kw.range.end, first.range.start);
        if protected.iter().any(|range| ranges_overlap(*range, gap)) {
            continue;
        }
        edits.push(TextEdit {
            file_id,
            range: gap,
            replacement: format!(
                "\n{}",
                " ".repeat(
                    source[line_start..]
                        .bytes()
                        .take_while(|b| *b == b' ')
                        .count()
                        + style.indent_width
                )
            ),
        });
    }
    edits
}

fn collect_sql_selects_in_query<'a>(
    query: &'a SqlQueryCst,
    out: &mut Vec<&'a sast_syntax::SqlSelectCst>,
) {
    collect_sql_selects_in_body(&query.body, out);
}

fn collect_sql_selects_in_body<'a>(
    body: &'a SqlQueryBodyCst,
    out: &mut Vec<&'a sast_syntax::SqlSelectCst>,
) {
    match body {
        SqlQueryBodyCst::Select(select) => {
            out.push(select);
            for table in &select.from {
                collect_sql_selects_in_table(table, out);
            }
        }
        SqlQueryBodyCst::SetOp { left, right, .. } => {
            collect_sql_selects_in_body(left, out);
            collect_sql_selects_in_body(right, out);
        }
    }
}

fn collect_sql_selects_in_table<'a>(
    table: &'a SqlTableRefCst,
    out: &mut Vec<&'a sast_syntax::SqlSelectCst>,
) {
    match table {
        SqlTableRefCst::Subquery { query, .. } => collect_sql_selects_in_query(query, out),
        SqlTableRefCst::Join { left, right, .. } => {
            collect_sql_selects_in_table(left, out);
            collect_sql_selects_in_table(right, out);
        }
        _ => {}
    }
}

fn collect_sql_selects<'a>(
    items: &'a [ProgramItemCst],
    out: &mut Vec<&'a sast_syntax::SqlSelectCst>,
) {
    for item in items {
        match item {
            ProgramItemCst::ProcStep(step) => {
                if let ProcBodyCst::Sql(stmts) = &step.body {
                    for stmt in stmts {
                        match stmt {
                            SqlStmtCst::Select { query, .. }
                            | SqlStmtCst::CreateView { query, .. } => {
                                collect_sql_selects_in_query(query, out)
                            }
                            SqlStmtCst::CreateTable {
                                kind: sast_syntax::SqlCreateKindCst::AsQuery { query, .. },
                                ..
                            }
                            | SqlStmtCst::Insert {
                                source: sast_syntax::SqlInsertSourceCst::Query { query, .. },
                                ..
                            } => collect_sql_selects_in_query(query, out),
                            _ => {}
                        }
                    }
                }
            }
            ProgramItemCst::MacroDef(def) => collect_sql_selects(&def.body, out),
            _ => {}
        }
    }
}

fn sql_item_tokens(item: &SqlSelectItemCst) -> &[Token] {
    match item {
        SqlSelectItemCst::Wildcard { tokens, .. } | SqlSelectItemCst::Expr { tokens, .. } => tokens,
    }
}

fn sql_layout_edits(
    source: &str,
    cst: &ProgramCst,
    file_id: FileId,
    protected: &[TextRange],
    style: &StyleConfig,
    line_index: &LineIndex,
) -> Vec<TextEdit> {
    if style.sql_clause_layout == SqlClauseLayout::Preserve {
        return Vec::new();
    }
    let mut selects = Vec::new();
    collect_sql_selects(&cst.items, &mut selects);
    let threshold = match style.sql_clause_layout {
        SqlClauseLayout::OneColPerLine => 2,
        SqlClauseLayout::Compact => 4,
        SqlClauseLayout::Preserve => usize::MAX,
    };
    let mut edits = Vec::new();
    for select in selects {
        let mut by_line: std::collections::BTreeMap<usize, usize> =
            std::collections::BTreeMap::new();
        for item in &select.items {
            if let Some(first) = sql_item_tokens(item).first() {
                *by_line
                    .entry(line_of(line_index, source, first.range.start))
                    .or_default() += 1;
            }
        }
        let too_many = by_line.values().any(|count| *count >= threshold);
        let too_long = style.sql_clause_layout == SqlClauseLayout::Compact
            && by_line.keys().any(|line| {
                lines(source).get(*line - 1).is_some_and(|(_, text, _)| {
                    text.trim_end_matches('\r').chars().count() > style.line_length
                })
            });
        if !too_many && !too_long {
            continue;
        }
        for pair in select.items.windows(2) {
            let Some(first_end) = sql_item_tokens(&pair[0])
                .last()
                .map(|token| token.range.end)
            else {
                continue;
            };
            let Some(next_start) = sql_item_tokens(&pair[1])
                .first()
                .map(|token| token.range.start)
            else {
                continue;
            };
            if line_of(line_index, source, first_end) != line_of(line_index, source, next_start) {
                continue;
            }
            let Some(comma) = select.tokens.iter().find(|token| {
                token.kind == TokenKind::Comma
                    && token.range.start >= first_end
                    && token.range.end <= next_start
            }) else {
                continue;
            };
            if protected_overlap(protected, comma.range) {
                continue;
            }
            edits.push(TextEdit {
                file_id,
                range: TextRange::empty(comma.range.end),
                replacement: "\n".to_string(),
            });
        }
    }
    edits
}

pub(crate) fn rule_edits(lint: &crate::engine::LintContext<'_>, id: &str) -> Vec<TextEdit> {
    let source = lint.input.source;
    let cst = lint.input.cst;
    let file_id = lint.input.file_id;
    let style = &lint.config.style;
    let guards = lint.format_guards();
    let line_index = lint.line_index();
    let lexed = lint.lexed();
    let protected = protected_ranges(source, style, guards);
    let mut edits = match id {
        "FMT509" => statement_newline_edits(source, file_id, &protected, line_index, lexed),
        "FMT510" => if_then_newline_edits(source, cst, file_id, &protected, style, line_index),
        "FMT511" => sql_layout_edits(source, cst, file_id, &protected, style, line_index),
        _ => collect_style_edits(
            FormatPassInput {
                source,
                cst,
                file_id,
                parse_diagnostics: lint.input.parse_diagnostics,
            },
            style,
            line_index,
            lexed,
            guards,
            Some(id),
        ),
    };
    edits.retain(|e| !protected_overlap(&protected, e.range));
    if source.contains("\r\n") {
        for edit in &mut edits {
            edit.replacement = edit.replacement.replace("\r\n", "\n").replace('\n', "\r\n");
        }
    }
    edits
}

fn collect_style_edits(
    input: FormatPassInput<'_>,
    style: &StyleConfig,
    line_index: &LineIndex,
    lexed: &LexResult,
    guards: &Guards,
    rule: Option<&str>,
) -> Vec<TextEdit> {
    let mut ctx = FormatPassContext {
        input,
        config: FormatPassConfig {
            style: style.clone(),
        },
        edits: Vec::new(),
    };
    if rule.is_none_or(|id| id == "FMT508") {
        fmt508(&FORMAT_META, &mut ctx, guards, lexed);
    }
    if rule.is_none_or(|id| id == "FMT503") {
        fmt503(&FORMAT_META, &mut ctx, guards);
    }
    if rule.is_none_or(|id| id == "FMT504") {
        fmt504(&FORMAT_META, &mut ctx, guards, line_index, lexed);
    }
    if rule.map_or(style.format_option_eq_spaces, |id| id == "FMT505") {
        fmt505(&FORMAT_META, &mut ctx, guards, line_index);
    }
    if rule.is_none_or(|id| id == "FMT506") {
        fmt506(&FORMAT_META, &mut ctx, guards, line_index, lexed);
    }
    if rule.is_none_or(|id| id == "FMT501") {
        fmt501(&FORMAT_META, &mut ctx, guards, line_index, lexed);
    }
    if rule.is_none_or(|id| id == "FMT507") {
        fmt507(
            ctx.input.cst.items.as_slice(),
            ctx.input.source,
            ctx.input.file_id,
            guards,
            &mut ctx.edits,
        );
    }
    ctx.edits
}

fn merged_ranges(mut ranges: Vec<TextRange>) -> Vec<TextRange> {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut out: Vec<TextRange> = Vec::new();
    for range in ranges {
        if let Some(last) = out.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
            continue;
        }
        out.push(range);
    }
    out
}

fn protected_ranges(source: &str, style: &StyleConfig, guards: &Guards) -> Vec<TextRange> {
    let mut ranges = Vec::new();
    ranges.extend(guards.excluded.strings.iter().copied());
    ranges.extend(guards.excluded.comments.iter().copied());
    ranges.extend(guards.excluded.datalines.iter().copied());
    ranges.extend(guards.macro_quoting.iter().copied());
    ranges.extend(
        guards
            .fmt_off
            .iter()
            .map(|range| TextRange::new(range.start, range.end)),
    );
    ranges.extend(guards.error_ranges.iter().copied());
    if style.preserve_aligned_blocks {
        for (line_index, (start, _line, end)) in lines(source).iter().enumerate() {
            let line_no = line_index + 1;
            if line_in_blocks(&guards.aligned, line_no) {
                ranges.push(TextRange::new(*start as u32, *end as u32));
            }
        }
    }
    merged_ranges(ranges)
}

fn protected_overlap(protected: &[TextRange], range: TextRange) -> bool {
    let index = protected.partition_point(|candidate| candidate.end <= range.start);
    protected
        .get(index)
        .is_some_and(|candidate| candidate.start < range.end)
}

pub(crate) fn macro_var_dot_edits(
    source: &str,
    file_id: FileId,
    lexed: &LexResult,
    guards: &Guards,
    style: &StyleConfig,
) -> Vec<TextEdit> {
    if !style.macro_var_trailing_dot {
        return Vec::new();
    }
    let mut edits = Vec::new();
    for (index, token) in lexed.tokens.iter().enumerate() {
        if token.kind != TokenKind::MacroAmp {
            continue;
        }
        if guards.excluded_at(token.range.start)
            || sorted_ranges_contain(&guards.excluded.comments, token.range.start)
            || guards.off_at(token.range.start)
            || sorted_ranges_contain(&guards.macro_quoting, token.range.start)
        {
            continue;
        }
        let prev_double = index > 0
            && lexed.tokens[index - 1].kind == TokenKind::MacroAmp
            && lexed.tokens[index - 1].is_adjacent_to(token);
        let next_double = lexed
            .tokens
            .get(index + 1)
            .is_some_and(|next| next.kind == TokenKind::MacroAmp && token.is_adjacent_to(next));
        if prev_double || next_double {
            continue;
        }
        let Some(ident) = lexed.tokens.get(index + 1) else {
            continue;
        };
        if ident.kind != TokenKind::Ident || !token.is_adjacent_to(ident) {
            continue;
        }
        if source.as_bytes().get(ident.range.end as usize) == Some(&b'.') {
            continue;
        }
        edits.push(TextEdit {
            file_id,
            range: TextRange::new(ident.range.end, ident.range.end),
            replacement: ".".to_string(),
        });
    }
    edits
}

fn hygiene_edits(
    source: &str,
    protected: &[TextRange],
    style: &StyleConfig,
    file_id: FileId,
) -> Vec<TextEdit> {
    let mut edits = Vec::new();
    let bytes = source.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\r' {
            continue;
        }
        let range = TextRange::new(index as u32, (index + 1) as u32);
        if protected_overlap(protected, range) {
            continue;
        }
        let replacement = if bytes.get(index + 1) == Some(&b'\n') {
            String::new()
        } else {
            "\n".to_string()
        };
        edits.push(TextEdit {
            file_id,
            range,
            replacement,
        });
    }

    for (start, line, end) in lines(source) {
        let content_end = if line.ends_with('\r') {
            end.saturating_sub(2)
        } else if end > start && source.as_bytes().get(end - 1) == Some(&b'\n') {
            end.saturating_sub(1)
        } else {
            end
        };
        let mut trim_start = content_end;
        while trim_start > start && matches!(source.as_bytes()[trim_start - 1], b' ' | b'\t') {
            trim_start -= 1;
        }
        if trim_start < content_end {
            let range = TextRange::new(trim_start as u32, content_end as u32);
            if !protected_overlap(protected, range) {
                edits.push(TextEdit {
                    file_id,
                    range,
                    replacement: String::new(),
                });
            }
        }

        let mut offset = start;
        while offset < end && matches!(source.as_bytes()[offset], b' ' | b'\t') {
            if source.as_bytes()[offset] == b'\t' {
                let range = TextRange::new(offset as u32, (offset + 1) as u32);
                if !protected_overlap(protected, range) {
                    edits.push(TextEdit {
                        file_id,
                        range,
                        replacement: " ".repeat(style.indent_width),
                    });
                }
            }
            offset += 1;
        }
    }
    edits
}

fn valid_edit(source: &str, edit: &TextEdit, file_id: FileId) -> bool {
    edit.file_id == file_id
        && edit.range.start <= edit.range.end
        && edit.range.end as usize <= source.len()
        && source.is_char_boundary(edit.range.start as usize)
        && source.is_char_boundary(edit.range.end as usize)
}

fn non_empty_edit_conflict(
    accepted: &std::collections::BTreeMap<u32, u32>,
    range: TextRange,
) -> bool {
    if range.start == range.end {
        return accepted
            .range(..range.start)
            .next_back()
            .is_some_and(|(_, end)| *end > range.start);
    }
    accepted
        .range(..=range.start)
        .next_back()
        .is_some_and(|(_, end)| *end > range.start)
        || accepted
            .range(range.start..)
            .next()
            .is_some_and(|(start, _)| *start < range.end)
}

fn apply_text_edits(
    source: &str,
    file_id: FileId,
    protected: &[TextRange],
    edits: Vec<TextEdit>,
) -> (String, usize) {
    let mut accepted = Vec::new();
    let mut accepted_non_empty = std::collections::BTreeMap::new();
    let mut accepted_empty = std::collections::BTreeSet::new();
    for edit in edits {
        if !valid_edit(source, &edit, file_id)
            || protected_overlap(protected, edit.range)
            || source[edit.range.start as usize..edit.range.end as usize] == edit.replacement
        {
            continue;
        }
        let conflict = if edit.range.start == edit.range.end {
            accepted_empty.contains(&edit.range.start)
                || non_empty_edit_conflict(&accepted_non_empty, edit.range)
        } else {
            non_empty_edit_conflict(&accepted_non_empty, edit.range)
                || accepted_empty
                    .range((
                        std::ops::Bound::Excluded(edit.range.start),
                        std::ops::Bound::Excluded(edit.range.end),
                    ))
                    .next()
                    .is_some()
        };
        if conflict {
            continue;
        }
        if edit.range.start == edit.range.end {
            accepted_empty.insert(edit.range.start);
        } else {
            accepted_non_empty.insert(edit.range.start, edit.range.end);
        }
        accepted.push(edit);
    }
    accepted.sort_by_key(|edit| std::cmp::Reverse((edit.range.start, edit.range.end)));
    let mut output = source.to_string();
    let applied = accepted.len();
    for edit in accepted {
        output.replace_range(
            edit.range.start as usize..edit.range.end as usize,
            &edit.replacement,
        );
    }
    (output, applied)
}

fn initial_skipped_regions(
    source: &str,
    cst: &ProgramCst,
    diagnostics: &[Diagnostic],
    style: &StyleConfig,
) -> usize {
    let error_count = error_item_ranges(cst, diagnostics).len();
    let off_count = collect_fmt_off_ranges(source, cst).len();
    let aligned_count = if style.preserve_aligned_blocks {
        detect_aligned_blocks(source, cst).len()
    } else {
        0
    };
    error_count + off_count + aligned_count
}

pub fn format_program(
    source: &str,
    cst: &ProgramCst,
    parse_diagnostics: &[Diagnostic],
    style: &StyleConfig,
) -> FormatResult {
    let file_id = cst.file_id;
    let skipped_regions = initial_skipped_regions(source, cst, parse_diagnostics, style);
    let mut current = source.to_string();
    for _pass in 0..10 {
        let lexed = lex(file_id, &current, LexerMode::Program);
        let parsed = parse_program_with_lexed(file_id, &current, &lexed, ParseOptions::default());
        let guards = Guards::new(&current, &parsed.cst, &parsed.diagnostics, style, &lexed);
        let line_index = LineIndex::new(&current);
        let protected = protected_ranges(&current, style, &guards);
        let mut edits = hygiene_edits(&current, &protected, style, file_id);
        edits.extend(macro_var_dot_edits(
            &current, file_id, &lexed, &guards, style,
        ));
        edits.extend(statement_newline_edits(
            &current,
            file_id,
            &protected,
            &line_index,
            &lexed,
        ));
        edits.extend(if_then_newline_edits(
            &current,
            &parsed.cst,
            file_id,
            &protected,
            style,
            &line_index,
        ));
        edits.extend(sql_layout_edits(
            &current,
            &parsed.cst,
            file_id,
            &protected,
            style,
            &line_index,
        ));
        edits.extend(collect_style_edits(
            FormatPassInput {
                file_id,
                source: &current,
                cst: &parsed.cst,
                parse_diagnostics: &parsed.diagnostics,
            },
            style,
            &line_index,
            &lexed,
            &guards,
            None,
        ));
        if edits.is_empty() {
            break;
        }
        let (next, applied) = apply_text_edits(&current, file_id, &protected, edits);
        if applied == 0 || next == current {
            break;
        }
        current = next;
    }
    if !current.is_empty() && !current.ends_with('\n') {
        current.push('\n');
    }
    let initial_errors = parse_diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .count();
    let reparsed = parse_program(file_id, current.clone());
    let formatted_errors = reparsed
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .count();
    if formatted_errors > initial_errors {
        return FormatResult {
            output: source.to_string(),
            changed: false,
            skipped_regions,
        };
    }
    FormatResult {
        changed: current != source,
        output: current,
        skipped_regions,
    }
}
