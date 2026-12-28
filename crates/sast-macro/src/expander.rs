use std::collections::HashSet;

use sast_source::{
    Diagnostic, DiagnosticCategory, ExpansionId, ExpansionKind, FileId, Severity, SourceMap,
    TextRange, TextSpan,
};

use crate::{
    ExpandOptions, MacroChanges, MacroDef, MacroParam, MacroPutOutput, MacroResolver, MacroTable,
    ScopeError, UndefinedMacroPolicy,
};
use crate::{builtins, eval, quoting, sysfunc};

pub(crate) struct Expander<'a> {
    pub(crate) changes: MacroChanges,
    pub(crate) table: MacroTable,
    pub(crate) options: &'a ExpandOptions,
    pub(crate) resolver: Option<&'a dyn MacroResolver>,
    pub(crate) source_map: SourceMap,
    pub(crate) output: String,
    capture_output: Option<String>,
    pub(crate) put_outputs: Vec<MacroPutOutput>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) steps: usize,
    pub(crate) recursion_depth: usize,
    pub(crate) macro_call_depth: usize,
    pub(crate) include_stack: Vec<String>,
    pub(crate) limit_hit: bool,
}

struct LookupValue {
    value: String,
    def_site: Option<TextSpan>,
}

struct RefResolution {
    end: usize,
    text: String,
    call_site: TextSpan,
    expansion: Option<ExpansionId>,
    resolved: bool,
}

struct IndirectPass {
    text: String,
    any_undefined: bool,
    last_def_site: Option<TextSpan>,
    last_name: Option<String>,
}

struct StatementScan {
    content_start: usize,
    content_end: usize,
    end: usize,
    has_semicolon: bool,
}

struct MacroBodyScan {
    found_mend: bool,
    body_end: usize,
    end: usize,
    closing_name: Option<(usize, usize)>,
    has_semicolon: bool,
}

struct ParenScan {
    close: usize,
    end: usize,
}

struct CallArg {
    name: Option<String>,
    value: String,
    span: TextSpan,
}

#[derive(Clone, Copy, Debug)]
enum ScanIssueKind {
    MissingThen,
    UnclosedDo,
}

#[derive(Clone, Copy, Debug)]
struct ScanIssue {
    kind: ScanIssueKind,
    primary: usize,
    secondary: usize,
}

#[derive(Clone, Debug)]
struct ActionScan {
    start: usize,
    end: usize,
    issues: Vec<ScanIssue>,
}

#[derive(Clone, Debug)]
struct IfScan {
    cond_start: usize,
    cond_end: usize,
    then_action: ActionScan,
    else_action: Option<ActionScan>,
    end: usize,
    issues: Vec<ScanIssue>,
}

#[derive(Clone, Debug)]
struct DoScan {
    header_content_start: usize,
    header_content_end: usize,
    body_start: usize,
    body_end: usize,
    end: usize,
    found_end: bool,
    has_header_semicolon: bool,
}

#[derive(Clone, Debug)]
enum DoHeader {
    Simple,
    While {
        cond_start: usize,
        cond_end: usize,
    },
    Until {
        cond_start: usize,
        cond_end: usize,
    },
    Iterative {
        var_start: usize,
        var_end: usize,
        start_start: usize,
        start_end: usize,
        stop_start: usize,
        stop_end: usize,
        step_start: usize,
        step_end: usize,
        has_step: bool,
    },
}

impl<'a> Expander<'a> {
    pub(crate) fn new(
        table: MacroTable,
        options: &'a ExpandOptions,
        resolver: Option<&'a dyn MacroResolver>,
        root_file_id: FileId,
    ) -> Self {
        let include_stack = resolver
            .and_then(|resolver| resolver.root_canonical_key(root_file_id))
            .into_iter()
            .collect();
        Self {
            changes: MacroChanges::default(),
            table,
            options,
            resolver,
            source_map: SourceMap::empty(),
            output: String::new(),
            capture_output: None,
            put_outputs: Vec::new(),
            diagnostics: Vec::new(),
            steps: 0,
            recursion_depth: 0,
            macro_call_depth: 0,
            include_stack,
            limit_hit: false,
        }
    }

    pub(crate) fn expand_slice(
        &mut self,
        slice: &str,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) {
        let mut index = 0;
        let mut at_stmt_start = true;
        while index < slice.len() && !self.limit_hit {
            if slice[index..].starts_with("/*") {
                let end = block_comment_end(slice, index);
                self.emit_linear(
                    &slice[index..end],
                    self.origin_span(file_id, base_offset, index, end, parent_expansion),
                );
                index = end;
                continue;
            }
            if slice[index..].starts_with("%*") {
                index = macro_comment_end(slice, index);
                continue;
            }
            if slice.as_bytes()[index] == b'\'' {
                let end = single_quote_end(slice, index);
                self.emit_linear(
                    &slice[index..end],
                    self.origin_span(file_id, base_offset, index, end, parent_expansion),
                );
                index = end;
                at_stmt_start = false;
                continue;
            }
            if slice.as_bytes()[index] == b'"' {
                index =
                    self.expand_double_quote(slice, index, file_id, base_offset, parent_expansion);
                at_stmt_start = false;
                continue;
            }
            if at_stmt_start
                && let Some(end) =
                    self.try_expand_datalines(slice, index, file_id, base_offset, parent_expansion)
            {
                index = end;
                at_stmt_start = true;
                continue;
            }
            if slice.as_bytes()[index] == b'&' && is_amp_trigger(slice, index) {
                index =
                    self.emit_reference_at(slice, index, file_id, base_offset, parent_expansion);
                at_stmt_start = false;
                continue;
            }
            if slice.as_bytes()[index] == b'%'
                && slice
                    .as_bytes()
                    .get(index + 1)
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
            {
                let (end, counts_as_code) =
                    self.handle_percent(slice, index, file_id, base_offset, parent_expansion);
                index = end;
                if counts_as_code {
                    at_stmt_start = false;
                }
                continue;
            }

            let width = char_width(slice, index);
            self.emit_linear(
                &slice[index..index + width],
                self.origin_span(file_id, base_offset, index, index + width, parent_expansion),
            );
            let byte = slice.as_bytes()[index];
            if byte == b';' {
                at_stmt_start = true;
            } else if !byte.is_ascii_whitespace() {
                at_stmt_start = false;
            }
            index += width;
        }
    }

    fn emit_linear(&mut self, text: &str, origin: TextSpan) {
        self.emit(text, origin, true);
    }

    fn emit_non_linear(&mut self, text: &str, origin: TextSpan) {
        self.emit(text, origin, false);
    }

    fn emit(&mut self, text: &str, origin: TextSpan, linear: bool) {
        if text.is_empty() || self.limit_hit {
            return;
        }
        if let Some(capture) = &mut self.capture_output {
            if self.output.len() + capture.len() + text.len() > self.options.limits.max_output_bytes
            {
                self.emit_limit_error(origin);
                return;
            }
            capture.push_str(text);
            return;
        }
        let unmasked = quoting::unmask(text);
        let text = unmasked.as_str();
        if self.output.len() + text.len() > self.options.limits.max_output_bytes {
            self.emit_limit_error(origin);
            return;
        }
        let start = u32::try_from(self.output.len()).unwrap_or(u32::MAX);
        self.output.push_str(text);
        let end = u32::try_from(self.output.len()).unwrap_or(u32::MAX);
        self.source_map
            .push_segment(TextRange::new(start, end), origin, linear);
    }

    fn tick_step(&mut self, span: TextSpan) -> bool {
        if self.limit_hit {
            return false;
        }
        self.steps += 1;
        if self.steps > self.options.limits.max_steps {
            self.emit_limit_error(span);
            return false;
        }
        true
    }

    fn emit_limit_error(&mut self, span: TextSpan) {
        if self.limit_hit {
            return;
        }
        self.limit_hit = true;
        self.push_diagnostic(
            "SAS-MAC-005",
            Severity::Error,
            "macro expansion safety limit exceeded",
            span,
        );
    }

    fn push_diagnostic(
        &mut self,
        code: &'static str,
        severity: Severity,
        message: impl Into<String>,
        span: TextSpan,
    ) {
        let diagnostic = if severity == Severity::Error {
            Diagnostic::error(code, DiagnosticCategory::Macro, message)
        } else {
            Diagnostic::warning(code, DiagnosticCategory::Macro, message)
        }
        .with_primary_label(span, "macro expansion here");
        self.diagnostics.push(diagnostic);
    }

    fn origin_span(
        &self,
        file_id: FileId,
        base_offset: u32,
        start: usize,
        end: usize,
        expansion: Option<ExpansionId>,
    ) -> TextSpan {
        TextSpan {
            file_id,
            range: TextRange::new(
                base_offset.saturating_add(u32::try_from(start).unwrap_or(u32::MAX)),
                base_offset.saturating_add(u32::try_from(end).unwrap_or(u32::MAX)),
            ),
            expansion,
        }
    }

    fn expand_double_quote(
        &mut self,
        slice: &str,
        start: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> usize {
        self.emit_linear(
            &slice[start..start + 1],
            self.origin_span(file_id, base_offset, start, start + 1, parent_expansion),
        );
        let mut index = start + 1;
        let mut chunk_start = index;
        while index < slice.len() && !self.limit_hit {
            match slice.as_bytes()[index] {
                b'"' => {
                    if slice.as_bytes().get(index + 1) == Some(&b'"') {
                        index += 2;
                        continue;
                    }
                    if chunk_start < index {
                        self.emit_linear(
                            &slice[chunk_start..index],
                            self.origin_span(
                                file_id,
                                base_offset,
                                chunk_start,
                                index,
                                parent_expansion,
                            ),
                        );
                    }
                    self.emit_linear(
                        &slice[index..index + 1],
                        self.origin_span(file_id, base_offset, index, index + 1, parent_expansion),
                    );
                    return index + 1;
                }
                b'&' if is_amp_trigger(slice, index) => {
                    if chunk_start < index {
                        self.emit_linear(
                            &slice[chunk_start..index],
                            self.origin_span(
                                file_id,
                                base_offset,
                                chunk_start,
                                index,
                                parent_expansion,
                            ),
                        );
                    }
                    index = self.emit_reference_at(
                        slice,
                        index,
                        file_id,
                        base_offset,
                        parent_expansion,
                    );
                    chunk_start = index;
                }
                b'%' if slice
                    .as_bytes()
                    .get(index + 1)
                    .is_some_and(|byte| is_ident_start(*byte)) =>
                {
                    if chunk_start < index {
                        self.emit_linear(
                            &slice[chunk_start..index],
                            self.origin_span(
                                file_id,
                                base_offset,
                                chunk_start,
                                index,
                                parent_expansion,
                            ),
                        );
                    }
                    let (end, _) =
                        self.handle_percent(slice, index, file_id, base_offset, parent_expansion);
                    index = end;
                    chunk_start = index;
                }
                _ => {
                    index += char_width(slice, index);
                }
            }
        }
        if chunk_start < index {
            self.emit_linear(
                &slice[chunk_start..index],
                self.origin_span(file_id, base_offset, chunk_start, index, parent_expansion),
            );
        }
        index
    }

    fn try_expand_datalines(
        &mut self,
        slice: &str,
        start: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> Option<usize> {
        for (keyword, terminator) in [
            ("datalines4", ";;;;"),
            ("datalines", ";"),
            ("cards4", ";;;;"),
            ("cards", ";"),
        ] {
            if !keyword_at(slice, start, keyword) {
                continue;
            }
            let keyword_end = start + keyword.len();
            let lookahead = skip_ws_and_comments(slice, keyword_end);
            if slice.as_bytes().get(lookahead) != Some(&b';') {
                continue;
            }
            let header_end = lookahead + 1;
            self.emit_linear(
                &slice[start..header_end],
                self.origin_span(file_id, base_offset, start, header_end, parent_expansion),
            );

            let payload_start = header_end;
            let mut cursor = payload_start;
            while cursor < slice.len() {
                let line_end = slice[cursor..]
                    .find('\n')
                    .map(|offset| cursor + offset + 1)
                    .unwrap_or(slice.len());
                let mut content_end = line_end;
                if content_end > cursor && slice.as_bytes()[content_end - 1] == b'\n' {
                    content_end -= 1;
                }
                if content_end > cursor && slice.as_bytes()[content_end - 1] == b'\r' {
                    content_end -= 1;
                }
                let mut token_start = cursor;
                while token_start < content_end
                    && matches!(slice.as_bytes()[token_start], b' ' | b'\t')
                {
                    token_start += 1;
                }
                let mut token_end = token_start;
                while token_end < content_end && !slice.as_bytes()[token_end].is_ascii_whitespace()
                {
                    token_end += 1;
                }
                cursor = line_end;
                if &slice[token_start..token_end] == terminator {
                    break;
                }
            }
            if cursor > payload_start {
                self.emit_linear(
                    &slice[payload_start..cursor],
                    self.origin_span(
                        file_id,
                        base_offset,
                        payload_start,
                        cursor,
                        parent_expansion,
                    ),
                );
            }
            return Some(cursor);
        }
        None
    }

    fn handle_percent(
        &mut self,
        slice: &str,
        start: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let ident_start = start + 1;
        let mut ident_end = ident_start;
        while ident_end < slice.len() && is_ident_continue(slice.as_bytes()[ident_end]) {
            ident_end += 1;
        }
        let keyword = slice[ident_start..ident_end].to_ascii_lowercase();
        match keyword.as_str() {
            "if" => self.handle_if(
                slice,
                start,
                ident_end,
                file_id,
                base_offset,
                parent_expansion,
            ),
            "do" => self.handle_do(
                slice,
                start,
                ident_end,
                file_id,
                base_offset,
                parent_expansion,
            ),
            "then" | "else" | "to" | "by" | "while" | "until" | "end" => {
                let span =
                    self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
                self.push_diagnostic(
                    "SAS-MAC-011",
                    Severity::Error,
                    format!("orphan macro control directive `%{keyword}`"),
                    span,
                );
                (consume_optional_semicolon(slice, ident_end), false)
            }
            "include" | "inc" => self.handle_include_call(
                slice,
                start,
                ident_end,
                file_id,
                base_offset,
                parent_expansion,
            ),
            "str" | "nrstr" | "bquote" | "nrbquote" | "superq" | "unquote" => self
                .handle_quoting_call(
                    slice,
                    start,
                    ident_end,
                    &keyword,
                    file_id,
                    base_offset,
                    parent_expansion,
                ),
            "upcase" | "lowcase" | "length" | "index" | "substr" | "scan" | "qscan" | "qsubstr"
            | "qupcase" | "qlowcase" => self.handle_string_builtin_call(
                slice,
                start,
                ident_end,
                &keyword,
                file_id,
                base_offset,
                parent_expansion,
            ),
            "sysfunc" | "qsysfunc" => self.handle_sysfunc_call(
                slice,
                start,
                ident_end,
                &keyword,
                file_id,
                base_offset,
                parent_expansion,
            ),
            "eval" | "sysevalf" => self.handle_eval_call(
                slice,
                start,
                ident_end,
                &keyword,
                file_id,
                base_offset,
                parent_expansion,
            ),
            "let" => {
                let statement = scan_statement(slice, ident_end);
                self.handle_let(
                    slice,
                    start,
                    statement,
                    file_id,
                    base_offset,
                    parent_expansion,
                )
            }
            "put" => {
                let statement = scan_statement(slice, ident_end);
                self.handle_put(
                    slice,
                    start,
                    statement,
                    file_id,
                    base_offset,
                    parent_expansion,
                )
            }
            "local" => {
                let statement = scan_statement(slice, ident_end);
                self.handle_scope_declaration(
                    slice,
                    start,
                    statement,
                    true,
                    file_id,
                    base_offset,
                    parent_expansion,
                )
            }
            "global" => {
                let statement = scan_statement(slice, ident_end);
                self.handle_scope_declaration(
                    slice,
                    start,
                    statement,
                    false,
                    file_id,
                    base_offset,
                    parent_expansion,
                )
            }
            "macro" => self.handle_macro_def(
                slice,
                start,
                ident_end,
                file_id,
                base_offset,
                parent_expansion,
            ),
            "mend" => {
                let statement = scan_statement(slice, ident_end);
                let span =
                    self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
                self.push_diagnostic(
                    "SAS-MAC-007",
                    Severity::Error,
                    "unexpected `%mend` without matching `%macro`",
                    span,
                );
                (statement.end, false)
            }
            _ => {
                let raw_name = &slice[ident_start..ident_end];
                if let Some(def) = self.table.get_macro(raw_name).cloned() {
                    return self.handle_macro_call(
                        slice,
                        start,
                        ident_end,
                        def,
                        file_id,
                        base_offset,
                        parent_expansion,
                    );
                }
                let span =
                    self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
                let severity = match self.options.undefined_macro_policy {
                    UndefinedMacroPolicy::KeepLiteral
                    | UndefinedMacroPolicy::WarnAndKeepLiteral => Severity::Warning,
                    UndefinedMacroPolicy::Error => Severity::Error,
                };
                if is_unsupported_macro_directive(&keyword) {
                    self.push_diagnostic(
                        "SAS-MAC-009",
                        severity,
                        format!(
                            "macro directive `%{raw_name}` is not supported in Tier 1 expansion"
                        ),
                        span,
                    );
                } else if self.options.undefined_macro_policy != UndefinedMacroPolicy::KeepLiteral {
                    self.push_diagnostic(
                        "SAS-MAC-004",
                        severity,
                        format!("undefined macro `%{raw_name}`"),
                        span,
                    );
                } else if slice.as_bytes().get(ident_end) == Some(&b'(')
                    && let Some(args) = balanced_paren_end(slice, ident_end)
                {
                    // Leave arguments for the unresolved macro, including nested references.
                    self.emit_linear(
                        &slice[start..args.end],
                        self.origin_span(file_id, base_offset, start, args.end, parent_expansion),
                    );
                    return (args.end, true);
                }
                self.emit_linear(
                    &slice[start..ident_end],
                    self.origin_span(file_id, base_offset, start, ident_end, parent_expansion),
                );
                (ident_end, true)
            }
        }
    }

    fn handle_include_call(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let statement = scan_statement(slice, ident_end);
        let stmt_span =
            self.origin_span(file_id, base_offset, start, statement.end, parent_expansion);
        self.tick_step(stmt_span);
        if self.limit_hit {
            return (statement.end, true);
        }
        if !statement.has_semicolon {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "expected `;` after `%include` statement",
                stmt_span,
            );
            return (statement.end, false);
        }

        let specs = self.parse_include_specs(
            slice,
            statement.content_start,
            statement.content_end,
            file_id,
            base_offset,
            parent_expansion,
        );
        if specs.is_empty() {
            self.push_diagnostic(
                "SAS-MAC-012",
                Severity::Error,
                "expected file path in `%include` statement",
                stmt_span,
            );
            return (statement.end, false);
        }

        for spec in specs {
            self.tick_step(stmt_span);
            if self.limit_hit {
                break;
            }
            if self.recursion_depth >= self.options.limits.max_recursion_depth {
                self.push_diagnostic(
                    "SAS-MAC-005",
                    Severity::Error,
                    "macro expansion safety limit exceeded",
                    stmt_span,
                );
                self.limit_hit = true;
                break;
            }
            let Some(resolution) = self
                .resolver
                .and_then(|resolver| resolver.resolve_include(&spec, file_id))
            else {
                let severity = match self.options.undefined_macro_policy {
                    UndefinedMacroPolicy::KeepLiteral
                    | UndefinedMacroPolicy::WarnAndKeepLiteral => Severity::Warning,
                    UndefinedMacroPolicy::Error => Severity::Error,
                };
                self.push_diagnostic(
                    "SAS-MAC-009",
                    severity,
                    format!("cannot resolve `%include \"{spec}\"` without a MacroResolver"),
                    stmt_span,
                );
                continue;
            };
            let resolved = match resolution {
                Ok(resolved) => resolved,
                Err(message) => {
                    self.push_diagnostic("SAS-MAC-012", Severity::Error, message, stmt_span);
                    continue;
                }
            };
            if self.include_stack.contains(&resolved.canonical_key) {
                self.push_diagnostic(
                    "SAS-MAC-012",
                    Severity::Error,
                    format!("cyclic `%include` detected for `{spec}`"),
                    stmt_span,
                );
                continue;
            }

            let include_expansion = self.source_map.push_expansion(
                ExpansionKind::Include,
                stmt_span,
                None,
                Some(spec.clone()),
                parent_expansion,
            );
            self.include_stack.push(resolved.canonical_key);
            self.recursion_depth += 1;
            self.expand_slice(
                &resolved.source,
                resolved.file_id,
                0,
                Some(include_expansion),
            );
            self.recursion_depth -= 1;
            self.include_stack.pop();
            if self.limit_hit {
                break;
            }
        }
        (statement.end, false)
    }

    fn parse_include_specs(
        &mut self,
        slice: &str,
        content_start: usize,
        content_end: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> Vec<String> {
        let mut specs = Vec::new();
        let mut cursor = skip_ws_and_comments(slice, content_start);
        while cursor < content_end {
            if slice.as_bytes()[cursor] == b'/' {
                break;
            }
            let (raw_start, raw_end, token_end, expand) = match slice.as_bytes()[cursor] {
                b'\'' => {
                    let end = single_quote_end(slice, cursor).min(content_end);
                    (cursor + 1, end.saturating_sub(1), end, false)
                }
                b'"' => {
                    let end = double_quote_end(slice, cursor).min(content_end);
                    (cursor + 1, end.saturating_sub(1), end, true)
                }
                _ => {
                    let mut end = cursor;
                    while end < content_end
                        && !slice.as_bytes()[end].is_ascii_whitespace()
                        && !(end == cursor && slice.as_bytes()[end] == b'/')
                    {
                        end += char_width(slice, end);
                    }
                    (cursor, end, end, true)
                }
            };
            let spec = if expand {
                quoting::unmask(&self.expand_inline_text(
                    &slice[raw_start..raw_end],
                    file_id,
                    base_offset.saturating_add(raw_start as u32),
                    parent_expansion,
                ))
            } else {
                slice[raw_start..raw_end].to_string()
            };
            specs.push(spec);
            cursor = skip_ws_and_comments(slice, token_end);
        }
        specs
    }

    fn handle_if(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let scan = scan_if_construct(slice, start);
        let if_span = self.origin_span(file_id, base_offset, start, scan.end, parent_expansion);
        self.tick_step(if_span);
        if self.limit_hit {
            return (scan.end, true);
        }
        if !scan.issues.is_empty() {
            self.emit_scan_issues(&scan.issues, file_id, base_offset, parent_expansion);
            return (scan.end, true);
        }

        let (cond_start, cond_end) = trim_ascii_bounds(slice, scan.cond_start, scan.cond_end);
        let cond_span = self.origin_span(
            file_id,
            base_offset,
            cond_start.max(start),
            cond_end.max(ident_end),
            parent_expansion,
        );
        let condition_text = blank_comments(&slice[cond_start..cond_end]);
        let expanded_cond = self.expand_inline_text(
            &condition_text,
            file_id,
            base_offset.saturating_add(cond_start as u32),
            parent_expansion,
        );
        let truthy = match eval::eval_truthy(&expanded_cond) {
            Ok(value) => value,
            Err(message) => {
                self.push_diagnostic("SAS-MAC-010", Severity::Error, message, cond_span);
                return (scan.end, true);
            }
        };

        let action = if truthy {
            Some(&scan.then_action)
        } else {
            scan.else_action.as_ref()
        };
        if let Some(action) = action {
            self.expand_action(slice, action, file_id, base_offset, parent_expansion);
        }
        (scan.end, true)
    }

    fn emit_scan_issues(
        &mut self,
        issues: &[ScanIssue],
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) {
        for issue in issues {
            match issue.kind {
                ScanIssueKind::MissingThen => {
                    let span = self.origin_span(
                        file_id,
                        base_offset,
                        issue.primary,
                        issue.primary.saturating_add(3),
                        parent_expansion,
                    );
                    self.push_diagnostic(
                        "SAS-MAC-011",
                        Severity::Error,
                        "missing `%then` in `%if` statement",
                        span,
                    );
                }
                ScanIssueKind::UnclosedDo => {
                    let primary = self.origin_span(
                        file_id,
                        base_offset,
                        issue.primary,
                        issue.primary,
                        parent_expansion,
                    );
                    let secondary = self.origin_span(
                        file_id,
                        base_offset,
                        issue.secondary,
                        issue.secondary.saturating_add(3),
                        parent_expansion,
                    );
                    self.diagnostics.push(
                        Diagnostic::error(
                            "SAS-MAC-011",
                            DiagnosticCategory::Macro,
                            "unclosed `%do` block; expected `%end`",
                        )
                        .with_primary_label(primary, "`%do` block reaches end of input here")
                        .with_secondary_label(secondary, "`%do` block starts here"),
                    );
                }
            }
        }
    }

    fn expand_action(
        &mut self,
        slice: &str,
        action: &ActionScan,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) {
        let action_text = &slice[action.start..action.end];
        let trimmed = action_text.trim();
        if trimmed.is_empty() || trimmed == ";" {
            return;
        }
        self.expand_slice(
            action_text,
            file_id,
            base_offset.saturating_add(action.start as u32),
            parent_expansion,
        );
    }

    fn handle_do(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let scan = scan_do_construct(slice, start);
        let do_span = self.origin_span(file_id, base_offset, start, scan.end, parent_expansion);
        if !scan.has_header_semicolon {
            let span = self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-011",
                Severity::Error,
                "expected `;` after `%do` header",
                span,
            );
            return (scan.end, true);
        }
        if !scan.found_end {
            self.emit_scan_issues(
                &[ScanIssue {
                    kind: ScanIssueKind::UnclosedDo,
                    primary: scan.end,
                    secondary: start,
                }],
                file_id,
                base_offset,
                parent_expansion,
            );
            return (scan.end, true);
        }
        let header = match parse_do_header(slice, &scan) {
            Ok(header) => header,
            Err(message) => {
                let span = self.origin_span(
                    file_id,
                    base_offset,
                    scan.header_content_start,
                    scan.header_content_end.max(scan.header_content_start),
                    parent_expansion,
                );
                self.push_diagnostic("SAS-MAC-011", Severity::Error, message, span);
                return (scan.end, true);
            }
        };

        match header {
            DoHeader::Simple => {
                self.tick_step(do_span);
                if !self.limit_hit {
                    self.expand_slice(
                        &slice[scan.body_start..scan.body_end],
                        file_id,
                        base_offset.saturating_add(scan.body_start as u32),
                        parent_expansion,
                    );
                }
            }
            DoHeader::While {
                cond_start,
                cond_end,
            } => {
                while !self.limit_hit {
                    self.tick_step(do_span);
                    if self.limit_hit {
                        break;
                    }
                    let truthy = match self.eval_truthy_range(
                        slice,
                        cond_start,
                        cond_end,
                        file_id,
                        base_offset,
                        parent_expansion,
                    ) {
                        Ok(value) => value,
                        Err((message, span)) => {
                            self.push_diagnostic("SAS-MAC-010", Severity::Error, message, span);
                            break;
                        }
                    };
                    if !truthy {
                        break;
                    }
                    self.expand_slice(
                        &slice[scan.body_start..scan.body_end],
                        file_id,
                        base_offset.saturating_add(scan.body_start as u32),
                        parent_expansion,
                    );
                }
            }
            DoHeader::Until {
                cond_start,
                cond_end,
            } => {
                while !self.limit_hit {
                    self.tick_step(do_span);
                    if self.limit_hit {
                        break;
                    }
                    self.expand_slice(
                        &slice[scan.body_start..scan.body_end],
                        file_id,
                        base_offset.saturating_add(scan.body_start as u32),
                        parent_expansion,
                    );
                    if self.limit_hit {
                        break;
                    }
                    let truthy = match self.eval_truthy_range(
                        slice,
                        cond_start,
                        cond_end,
                        file_id,
                        base_offset,
                        parent_expansion,
                    ) {
                        Ok(value) => value,
                        Err((message, span)) => {
                            self.push_diagnostic("SAS-MAC-010", Severity::Error, message, span);
                            break;
                        }
                    };
                    if truthy {
                        break;
                    }
                }
            }
            DoHeader::Iterative {
                var_start,
                var_end,
                start_start,
                start_end,
                stop_start,
                stop_end,
                step_start,
                step_end,
                has_step,
            } => {
                self.execute_iterative_do(
                    slice,
                    &scan,
                    (var_start, var_end),
                    (start_start, start_end),
                    (stop_start, stop_end),
                    (step_start, step_end),
                    has_step,
                    file_id,
                    base_offset,
                    parent_expansion,
                );
            }
        }
        (scan.end, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_int_range(
        &mut self,
        slice: &str,
        start: usize,
        end: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> Result<i64, (String, TextSpan)> {
        let (start, end) = trim_ascii_bounds(slice, start, end);
        let span = self.origin_span(file_id, base_offset, start, end, parent_expansion);
        let expression_text = blank_comments(&slice[start..end]);
        let expanded = self.expand_inline_text(
            &expression_text,
            file_id,
            base_offset.saturating_add(start as u32),
            parent_expansion,
        );
        eval::eval_int(&expanded).map_err(|message| (message, span))
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_truthy_range(
        &mut self,
        slice: &str,
        start: usize,
        end: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> Result<bool, (String, TextSpan)> {
        let (start, end) = trim_ascii_bounds(slice, start, end);
        let span = self.origin_span(file_id, base_offset, start, end, parent_expansion);
        let expression_text = blank_comments(&slice[start..end]);
        let expanded = self.expand_inline_text(
            &expression_text,
            file_id,
            base_offset.saturating_add(start as u32),
            parent_expansion,
        );
        eval::eval_truthy(&expanded).map_err(|message| (message, span))
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_iterative_do(
        &mut self,
        slice: &str,
        scan: &DoScan,
        var_range: (usize, usize),
        start_range: (usize, usize),
        stop_range: (usize, usize),
        step_range: (usize, usize),
        has_step: bool,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) {
        let (var_start, var_end) = trim_ascii_bounds(slice, var_range.0, var_range.1);
        let var_span = self.origin_span(file_id, base_offset, var_start, var_end, parent_expansion);
        let expanded_var = self.expand_inline_text(
            &slice[var_start..var_end],
            file_id,
            base_offset.saturating_add(var_start as u32),
            parent_expansion,
        );
        let var_name = expanded_var.trim().to_string();
        if var_name.is_empty() || !is_valid_ident(&var_name) {
            self.push_diagnostic(
                "SAS-MAC-011",
                Severity::Error,
                "expected macro variable name in iterative `%do` header",
                var_span,
            );
            return;
        }

        let start = match self.eval_int_range(
            slice,
            start_range.0,
            start_range.1,
            file_id,
            base_offset,
            parent_expansion,
        ) {
            Ok(value) => value,
            Err((message, span)) => {
                self.push_diagnostic("SAS-MAC-010", Severity::Error, message, span);
                return;
            }
        };
        let stop = match self.eval_int_range(
            slice,
            stop_range.0,
            stop_range.1,
            file_id,
            base_offset,
            parent_expansion,
        ) {
            Ok(value) => value,
            Err((message, span)) => {
                self.push_diagnostic("SAS-MAC-010", Severity::Error, message, span);
                return;
            }
        };
        let step = if !has_step {
            1
        } else {
            match self.eval_int_range(
                slice,
                step_range.0,
                step_range.1,
                file_id,
                base_offset,
                parent_expansion,
            ) {
                Ok(value) => value,
                Err((message, span)) => {
                    self.push_diagnostic("SAS-MAC-010", Severity::Error, message, span);
                    return;
                }
            }
        };
        if step == 0 {
            let span = self.origin_span(
                file_id,
                base_offset,
                scan.header_content_start,
                scan.header_content_end,
                parent_expansion,
            );
            self.push_diagnostic(
                "SAS-MAC-010",
                Severity::Error,
                "`%do` loop `%by` step cannot be zero",
                span,
            );
            return;
        }

        let mut current = start;
        self.assign(&var_name, current.to_string(), var_span);
        let mut normal_exit = true;
        loop {
            let continues = if step > 0 {
                current <= stop
            } else {
                current >= stop
            };
            if !continues {
                break;
            }
            let do_span = self.origin_span(
                file_id,
                base_offset,
                scan.header_content_start,
                scan.header_content_end,
                parent_expansion,
            );
            self.tick_step(do_span);
            if self.limit_hit {
                normal_exit = false;
                break;
            }
            self.assign(&var_name, current.to_string(), var_span);
            self.expand_slice(
                &slice[scan.body_start..scan.body_end],
                file_id,
                base_offset.saturating_add(scan.body_start as u32),
                parent_expansion,
            );
            if self.limit_hit {
                normal_exit = false;
                break;
            }
            let Some(next) = current.checked_add(step) else {
                self.push_diagnostic(
                    "SAS-MAC-010",
                    Severity::Error,
                    "integer overflow in iterative `%do` loop",
                    var_span,
                );
                normal_exit = false;
                break;
            };
            current = next;
        }
        if normal_exit {
            self.assign(&var_name, current.to_string(), var_span);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_string_builtin_call(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        keyword: &str,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let open = skip_ascii_ws(slice, ident_end);
        if slice.as_bytes().get(open) != Some(&b'(') {
            let span = self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("expected `(` after `%{keyword}`"),
                span,
            );
            return (ident_end, true);
        }
        let Some(parens) = balanced_paren_end(slice, open) else {
            let span = self.origin_span(file_id, base_offset, start, slice.len(), parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("unclosed `%{keyword}` argument list"),
                span,
            );
            return (slice.len(), true);
        };

        let call_end = parens.end;
        let call_site = self.origin_span(file_id, base_offset, start, call_end, parent_expansion);
        self.tick_step(call_site);
        if self.limit_hit {
            return (call_end, true);
        }

        let mut args = Vec::new();
        for (part_start, part_end) in split_top_level_commas(slice, open + 1, parens.close) {
            args.push(self.expand_inline_text(
                &slice[part_start..part_end],
                file_id,
                base_offset.saturating_add(part_start as u32),
                parent_expansion,
            ));
        }

        match builtins::eval_string_builtin(keyword, &args) {
            Ok(value) => {
                let expansion = self.source_map.push_expansion(
                    ExpansionKind::MacroCall,
                    call_site,
                    None,
                    Some(keyword.to_string()),
                    parent_expansion,
                );
                let origin = TextSpan::expanded(call_site.file_id, call_site.range, expansion);
                self.emit_non_linear(&value, origin);
            }
            Err(message) => {
                self.push_diagnostic("SAS-MAC-010", Severity::Error, message, call_site);
            }
        }
        (call_end, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_quoting_call(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        keyword: &str,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let open = skip_ascii_ws(slice, ident_end);
        if slice.as_bytes().get(open) != Some(&b'(') {
            let span = self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("expected `(` after `%{keyword}`"),
                span,
            );
            return (ident_end, true);
        }
        let Some(parens) = scan_quoting_arg_end(slice, open, matches!(keyword, "str" | "nrstr"))
        else {
            let span = self.origin_span(file_id, base_offset, start, slice.len(), parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("unclosed `%{keyword}` argument list"),
                span,
            );
            return (slice.len(), true);
        };

        let call_end = parens.end;
        let call_site = self.origin_span(file_id, base_offset, start, call_end, parent_expansion);
        self.tick_step(call_site);
        if self.limit_hit {
            return (call_end, true);
        }

        let raw = &slice[open + 1..parens.close];
        let value = match keyword {
            "str" => {
                let escaped = quoting::unescape_str_escapes(raw);
                let expanded = self.expand_inline_text(
                    &escaped,
                    file_id,
                    base_offset.saturating_add((open + 1) as u32),
                    parent_expansion,
                );
                quoting::mask_str_chars(&expanded)
            }
            "nrstr" => {
                let escaped = quoting::unescape_str_escapes(raw);
                quoting::mask_nr_chars(&escaped)
            }
            "bquote" => {
                let expanded = self.expand_inline_text(
                    raw,
                    file_id,
                    base_offset.saturating_add((open + 1) as u32),
                    parent_expansion,
                );
                quoting::mask_bquote_chars(&expanded)
            }
            "nrbquote" => {
                let expanded = self.expand_inline_text(
                    raw,
                    file_id,
                    base_offset.saturating_add((open + 1) as u32),
                    parent_expansion,
                );
                quoting::mask_nrbquote_chars(&expanded)
            }
            "unquote" => {
                let expanded = self.expand_inline_text(
                    raw,
                    file_id,
                    base_offset.saturating_add((open + 1) as u32),
                    parent_expansion,
                );
                quoting::unmask(&expanded)
            }
            "superq" => {
                let expanded_name = self.expand_inline_text(
                    raw,
                    file_id,
                    base_offset.saturating_add((open + 1) as u32),
                    parent_expansion,
                );
                let name = expanded_name.trim_ascii().trim_start_matches('&');
                let value = self.table.get_quoted(name).map(str::to_string).or_else(|| {
                    self.resolver
                        .and_then(|resolver| resolver.resolve_var(&MacroTable::normalize_key(name)))
                });
                if let Some(value) = value {
                    quoting::mask_superq(&value)
                } else {
                    self.undefined_var_diagnostic(name, call_site);
                    if self.options.undefined_var_policy == UndefinedMacroPolicy::KeepLiteral {
                        self.emit_linear(&slice[start..call_end], call_site);
                        return (call_end, true);
                    }
                    String::new()
                }
            }
            _ => unreachable!("unknown quoting function"),
        };

        let expansion = self.source_map.push_expansion(
            ExpansionKind::MacroCall,
            call_site,
            None,
            Some(keyword.to_string()),
            parent_expansion,
        );
        let origin = TextSpan::expanded(call_site.file_id, call_site.range, expansion);
        self.emit_non_linear(&value, origin);
        (call_end, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_sysfunc_call(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        keyword: &str,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let open = skip_ascii_ws(slice, ident_end);
        if slice.as_bytes().get(open) != Some(&b'(') {
            let span = self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("expected `(` after `%{keyword}`"),
                span,
            );
            return (ident_end, true);
        }
        let Some(parens) = balanced_paren_end(slice, open) else {
            let span = self.origin_span(file_id, base_offset, start, slice.len(), parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("unclosed `%{keyword}` argument list"),
                span,
            );
            return (slice.len(), true);
        };

        let call_end = parens.end;
        let call_site = self.origin_span(file_id, base_offset, start, call_end, parent_expansion);
        self.tick_step(call_site);
        if self.limit_hit {
            return (call_end, true);
        }

        let expanded = self.expand_inline_text(
            &slice[open + 1..parens.close],
            file_id,
            base_offset.saturating_add((open + 1) as u32),
            parent_expansion,
        );
        let call = match sysfunc::parse_sysfunc_call(&expanded) {
            Ok(call) => call,
            Err(message) => {
                self.push_diagnostic("SAS-MAC-010", Severity::Error, message, call_site);
                return (call_end, true);
            }
        };

        let evaluated = sysfunc::eval_pure_sysfunc(&call.name, &call.args).or_else(|| {
            self.resolver
                .and_then(|resolver| resolver.resolve_sysfunc(&call.name, &call.args))
        });
        let Some(evaluated) = evaluated else {
            let severity = match self.options.undefined_macro_policy {
                UndefinedMacroPolicy::KeepLiteral | UndefinedMacroPolicy::WarnAndKeepLiteral => {
                    Severity::Warning
                }
                UndefinedMacroPolicy::Error => Severity::Error,
            };
            self.push_diagnostic(
                "SAS-MAC-009",
                severity,
                format!("unsupported %sysfunc function `{}`", call.name),
                call_site,
            );
            return (call_end, true);
        };

        let mut value = match evaluated {
            Ok(value) => value,
            Err(message) => {
                self.push_diagnostic("SAS-MAC-010", Severity::Error, message, call_site);
                return (call_end, true);
            }
        };
        if let Some(format) = &call.format {
            match sysfunc::apply_format(&value, format) {
                Ok(formatted) => value = formatted,
                Err(message) => {
                    self.push_diagnostic("SAS-MAC-010", Severity::Error, message, call_site);
                    return (call_end, true);
                }
            }
        }
        if keyword == "qsysfunc" {
            value = quoting::mask_nrbquote_chars(&value);
        }
        let expansion = self.source_map.push_expansion(
            ExpansionKind::MacroCall,
            call_site,
            None,
            Some(keyword.to_string()),
            parent_expansion,
        );
        let origin = TextSpan::expanded(call_site.file_id, call_site.range, expansion);
        self.emit_non_linear(&value, origin);
        (call_end, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_eval_call(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        keyword: &str,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let open = skip_ascii_ws(slice, ident_end);
        if slice.as_bytes().get(open) != Some(&b'(') {
            let span = self.origin_span(file_id, base_offset, start, ident_end, parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("expected `(` after `%{keyword}`"),
                span,
            );
            return (ident_end, true);
        }
        let Some(parens) = balanced_paren_end(slice, open) else {
            let span = self.origin_span(file_id, base_offset, start, slice.len(), parent_expansion);
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                format!("unclosed `%{keyword}` argument list"),
                span,
            );
            return (slice.len(), true);
        };

        let call_end = parens.end;
        let call_site = self.origin_span(file_id, base_offset, start, call_end, parent_expansion);
        self.tick_step(call_site);
        if self.limit_hit {
            return (call_end, true);
        }

        let result = if keyword == "eval" {
            let expanded = self.expand_inline_text(
                &slice[open + 1..parens.close],
                file_id,
                base_offset.saturating_add((open + 1) as u32),
                parent_expansion,
            );
            eval::eval_expr(&expanded)
        } else {
            let parts = split_top_level_commas(slice, open + 1, parens.close);
            if parts.len() > 2 {
                Err(format!(
                    "`%sysevalf` expects 1 or 2 arguments, got {}",
                    parts.len()
                ))
            } else {
                let mut expanded_args = Vec::new();
                for (part_start, part_end) in parts {
                    let (item_start, item_end) = trim_ascii_bounds(slice, part_start, part_end);
                    expanded_args.push(self.expand_inline_text(
                        &slice[item_start..item_end],
                        file_id,
                        base_offset.saturating_add(item_start as u32),
                        parent_expansion,
                    ));
                }
                let expression = expanded_args.first().cloned().unwrap_or_default();
                let conversion = expanded_args.get(1).map(String::as_str);
                eval::sysevalf_expr(&expression, conversion)
            }
        };

        match result {
            Ok(value) => {
                let expansion = self.source_map.push_expansion(
                    ExpansionKind::MacroCall,
                    call_site,
                    None,
                    Some(keyword.to_string()),
                    parent_expansion,
                );
                let origin = TextSpan::expanded(call_site.file_id, call_site.range, expansion);
                self.emit_non_linear(&value, origin);
            }
            Err(message) => {
                self.push_diagnostic("SAS-MAC-010", Severity::Error, message, call_site);
            }
        }
        (call_end, true)
    }

    fn push_two_label_error(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        primary: TextSpan,
        secondary: TextSpan,
    ) {
        let diagnostic = Diagnostic::error(code, DiagnosticCategory::Macro, message)
            .with_primary_label(primary, "error location")
            .with_secondary_label(secondary, "related macro definition");
        self.diagnostics.push(diagnostic);
    }

    fn push_call_argument_error(
        &mut self,
        message: impl Into<String>,
        call_site: TextSpan,
        definition: TextSpan,
    ) {
        self.push_two_label_error("SAS-MAC-007", message, call_site, definition);
    }

    fn handle_macro_def(
        &mut self,
        slice: &str,
        start: usize,
        keyword_end: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let header = scan_macro_header(slice, keyword_end);
        let header_span = self.origin_span(file_id, base_offset, start, header.end, None);
        self.tick_step(header_span);
        if !header.has_semicolon {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "expected `;` after %macro header",
                header_span,
            );
            return (header.end, false);
        }

        let mut cursor = skip_ws_and_comments(slice, header.content_start);
        let name_start = cursor;
        while cursor < header.content_end && is_ident_continue(slice.as_bytes()[cursor]) {
            cursor += 1;
        }
        let name_end = cursor;
        if name_start == name_end || !is_valid_ident(&slice[name_start..name_end]) {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "expected macro name after %macro",
                header_span,
            );
            return (header.end, false);
        }
        let name = slice[name_start..name_end].to_string();
        let name_span = self.origin_span(file_id, base_offset, name_start, name_end, None);
        cursor = skip_ws_and_comments(slice, cursor);

        let mut params = Vec::new();
        if cursor < header.content_end && slice.as_bytes()[cursor] == b'(' {
            let Some(parens) = balanced_paren_end(slice, cursor) else {
                self.push_diagnostic(
                    "SAS-MAC-007",
                    Severity::Error,
                    "unclosed parameter list in %macro header",
                    header_span,
                );
                return (header.end, false);
            };
            params = self.parse_macro_params(slice, cursor + 1, parens.close, file_id, base_offset);
            cursor = skip_ws_and_comments(slice, parens.end);
        }

        let mut options = Vec::new();
        if cursor < header.content_end && slice.as_bytes()[cursor] == b'/' {
            options = slice[cursor + 1..header.content_end]
                .split_ascii_whitespace()
                .map(str::to_string)
                .collect();
        }

        let body_start = header.end;
        let body = scan_macro_body(slice, body_start);
        let body_span = self.origin_span(
            file_id,
            base_offset,
            body_start,
            body.body_end,
            parent_expansion,
        );

        if !body.found_mend {
            let eof = self.origin_span(
                file_id,
                base_offset,
                slice.len(),
                slice.len(),
                parent_expansion,
            );
            self.push_two_label_error(
                "SAS-MAC-001",
                format!("unclosed `%macro {name}` definition"),
                eof,
                header_span,
            );
            return (body.end, false);
        }

        if !body.has_semicolon {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "expected `;` after %mend",
                self.origin_span(file_id, base_offset, body.body_end, body.end, None),
            );
        }
        if let Some((closing_start, closing_end)) = body.closing_name {
            let closing_name = &slice[closing_start..closing_end];
            if !closing_name.eq_ignore_ascii_case(&name) {
                let closing_span =
                    self.origin_span(file_id, base_offset, closing_start, closing_end, None);
                self.push_two_label_error(
                    "SAS-MAC-002",
                    format!("`%mend` name `{closing_name}` does not match `%macro {name}`"),
                    closing_span,
                    name_span,
                );
            }
        }

        let normalized_name = MacroTable::normalize_key(&name);
        self.changes.updated_macros.insert(normalized_name.clone());
        self.table.define_macro(MacroDef {
            normalized_name,
            name,
            params,
            options,
            body: slice[body_start..body.body_end].to_string(),
            body_span,
            header_span,
            name_span,
        });
        (body.end, false)
    }

    fn parse_macro_params(
        &mut self,
        slice: &str,
        start: usize,
        end: usize,
        file_id: FileId,
        base_offset: u32,
    ) -> Vec<MacroParam> {
        let mut params = Vec::new();
        let mut seen = HashSet::new();
        let mut saw_keyword = false;
        for (part_start, part_end) in split_top_level_commas(slice, start, end) {
            let (item_start, item_end) =
                trim_ascii_and_block_comment_bounds(slice, part_start, part_end);
            if item_start == item_end {
                continue;
            }
            let span = self.origin_span(file_id, base_offset, item_start, item_end, None);
            let eq = find_top_level_eq(slice, item_start, item_end);
            let (name_start, name_end, default_value, is_keyword) = if let Some(eq) = eq {
                let (name_start, name_end) =
                    trim_ascii_and_block_comment_bounds(slice, item_start, eq);
                let (default_start, default_end) =
                    trim_ascii_and_block_comment_bounds(slice, eq + 1, item_end);
                (
                    name_start,
                    name_end,
                    Some(slice[default_start..default_end].to_string()),
                    true,
                )
            } else {
                (item_start, item_end, None, false)
            };
            let name = &slice[name_start..name_end];
            if name.is_empty() || !is_valid_ident(name) {
                self.push_diagnostic(
                    "SAS-MAC-007",
                    Severity::Error,
                    "invalid macro parameter name",
                    span,
                );
                continue;
            }
            if !is_keyword && saw_keyword {
                self.push_diagnostic(
                    "SAS-MAC-007",
                    Severity::Error,
                    "positional macro parameter cannot follow a keyword parameter",
                    span,
                );
            }
            saw_keyword |= is_keyword;
            let normalized = MacroTable::normalize_key(name);
            if !seen.insert(normalized.clone()) {
                self.push_diagnostic(
                    "SAS-MAC-007",
                    Severity::Error,
                    format!("duplicate macro parameter `{name}`"),
                    span,
                );
            }
            params.push(MacroParam {
                name: name.to_string(),
                normalized_name: normalized,
                default_value,
                is_keyword,
                span,
            });
        }
        params
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_macro_call(
        &mut self,
        slice: &str,
        start: usize,
        ident_end: usize,
        def: MacroDef,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let mut call_end = ident_end;
        let mut argument_parts = Vec::new();
        let paren_open = if def.params.is_empty() {
            (slice.as_bytes().get(ident_end) == Some(&b'(')).then_some(ident_end)
        } else {
            let cursor = skip_ascii_ws(slice, ident_end);
            (slice.as_bytes().get(cursor) == Some(&b'(')).then_some(cursor)
        };
        let mut paren_range = None;
        if let Some(open) = paren_open {
            let Some(parens) = balanced_paren_end(slice, open) else {
                let span =
                    self.origin_span(file_id, base_offset, start, slice.len(), parent_expansion);
                self.push_diagnostic(
                    "SAS-MAC-007",
                    Severity::Error,
                    "unclosed macro call argument list",
                    span,
                );
                return (slice.len(), true);
            };
            argument_parts = split_top_level_commas(slice, open + 1, parens.close);
            call_end = parens.end;
            paren_range = Some((open, parens));
        }

        if let Some(max_depth) = self.options.max_expand_depth
            && self.macro_call_depth >= max_depth
        {
            if let Some((open, parens)) = paren_range {
                self.emit_linear(
                    &slice[start..open + 1],
                    self.origin_span(file_id, base_offset, start, open + 1, parent_expansion),
                );
                self.expand_slice(
                    &slice[open + 1..parens.close],
                    file_id,
                    base_offset.saturating_add((open + 1) as u32),
                    parent_expansion,
                );
                self.emit_linear(
                    &slice[parens.close..parens.end],
                    self.origin_span(
                        file_id,
                        base_offset,
                        parens.close,
                        parens.end,
                        parent_expansion,
                    ),
                );
            } else {
                self.emit_linear(
                    &slice[start..ident_end],
                    self.origin_span(file_id, base_offset, start, ident_end, parent_expansion),
                );
            }
            return (call_end, true);
        }

        let call_site = self.origin_span(file_id, base_offset, start, call_end, parent_expansion);
        self.tick_step(call_site);
        let mut args = Vec::new();
        let mut saw_keyword_arg = false;
        let mut positional_count = 0usize;
        let single_empty_argument_list = argument_parts.len() == 1 && {
            let (start, end) = trim_ascii_and_block_comment_bounds(
                slice,
                argument_parts[0].0,
                argument_parts[0].1,
            );
            start == end
        };
        for (part_start, part_end) in argument_parts {
            let (item_start, item_end) =
                trim_ascii_and_block_comment_bounds(slice, part_start, part_end);
            if item_start == item_end {
                if single_empty_argument_list {
                    continue;
                }
                positional_count += 1;
                if saw_keyword_arg {
                    self.push_call_argument_error(
                        "positional macro argument cannot follow a keyword argument",
                        call_site,
                        def.header_span,
                    );
                }
                args.push(CallArg {
                    name: None,
                    value: String::new(),
                    span: self.origin_span(
                        file_id,
                        base_offset,
                        part_start,
                        part_end,
                        parent_expansion,
                    ),
                });
                continue;
            }
            let eq = find_top_level_eq(slice, item_start, item_end);
            let mut arg_name = None;
            let mut value_start = item_start;
            let mut value_end = item_end;
            if let Some(eq) = eq {
                let (name_start, name_end) =
                    trim_ascii_and_block_comment_bounds(slice, item_start, eq);
                let candidate = &slice[name_start..name_end];
                if is_valid_ident(candidate) {
                    arg_name = Some(candidate.to_string());
                    let (rhs_start, rhs_end) =
                        trim_ascii_and_block_comment_bounds(slice, eq + 1, item_end);
                    value_start = rhs_start;
                    value_end = rhs_end;
                }
            }
            if arg_name.is_some() {
                saw_keyword_arg = true;
            } else {
                positional_count += 1;
                if saw_keyword_arg {
                    self.push_call_argument_error(
                        "positional macro argument cannot follow a keyword argument",
                        call_site,
                        def.header_span,
                    );
                }
            }
            let value_span = self.origin_span(
                file_id,
                base_offset,
                value_start,
                value_end,
                parent_expansion,
            );
            let value = self.expand_inline_text(
                &slice[value_start..value_end],
                file_id,
                base_offset.saturating_add(value_start as u32),
                parent_expansion,
            );
            args.push(CallArg {
                name: arg_name,
                value,
                span: value_span,
            });
        }

        if positional_count > def.params.len() {
            self.push_call_argument_error(
                "too many positional macro arguments",
                call_site,
                def.header_span,
            );
        }
        for arg in &args {
            if let Some(name) = &arg.name {
                let normalized = MacroTable::normalize_key(name);
                if !def
                    .params
                    .iter()
                    .any(|param| param.normalized_name == normalized)
                {
                    self.push_call_argument_error(
                        format!("unknown keyword macro parameter `{name}`"),
                        call_site,
                        def.header_span,
                    );
                }
            }
        }
        if self.limit_hit {
            return (call_end, true);
        }

        self.recursion_depth += 1;
        self.macro_call_depth += 1;
        if self.recursion_depth > self.options.limits.max_recursion_depth {
            if !self.limit_hit {
                self.limit_hit = true;
                self.push_diagnostic(
                    "SAS-MAC-005",
                    Severity::Error,
                    "maximum macro recursion depth exceeded",
                    call_site,
                );
            }
            self.recursion_depth -= 1;
            self.macro_call_depth -= 1;
            return (call_end, true);
        }

        let call_expansion = self.source_map.push_expansion(
            ExpansionKind::MacroCall,
            call_site,
            Some(def.body_span),
            Some(def.name.clone()),
            parent_expansion,
        );
        self.table.push_local_scope();
        let pre_scoped = self.table.scoped_vars_for(&def.normalized_name).cloned();
        if let Some(entries) = &pre_scoped {
            for (key, entry) in entries {
                let _ = self.table.set_local(
                    key,
                    entry.quoted_value.as_deref().unwrap_or(&entry.value),
                    entry.def_site,
                );
            }
        }

        let mut bindings: Vec<Option<(String, TextSpan)>> = vec![None; def.params.len()];
        let mut positional_index = 0usize;
        for arg in args {
            if let Some(name) = arg.name {
                let normalized = MacroTable::normalize_key(&name);
                if let Some(index) = def
                    .params
                    .iter()
                    .position(|param| param.normalized_name == normalized)
                {
                    bindings[index] = Some((arg.value, arg.span));
                }
            } else if positional_index < bindings.len() {
                bindings[positional_index] = Some((arg.value, arg.span));
                positional_index += 1;
            }
        }

        for (index, param) in def.params.iter().enumerate() {
            if let Some((value, span)) = bindings[index].take() {
                let _ = self.table.set_local(&param.name, value, Some(span));
                continue;
            }
            if pre_scoped
                .as_ref()
                .is_some_and(|entries| entries.contains_key(&param.normalized_name))
            {
                continue;
            }
            let (value, def_site) = if param.is_keyword {
                let default = param.default_value.clone().unwrap_or_default();
                let value = if default.is_empty() {
                    default
                } else {
                    self.expand_inline_text(
                        &default,
                        def.body_span.file_id,
                        param.span.range.start,
                        Some(call_expansion),
                    )
                };
                (value, param.span)
            } else {
                (String::new(), param.span)
            };
            let _ = self.table.set_local(&param.name, value, Some(def_site));
        }

        self.expand_slice(
            &def.body,
            def.body_span.file_id,
            def.body_span.range.start,
            Some(call_expansion),
        );
        self.table.pop_local_scope();
        self.recursion_depth -= 1;
        self.macro_call_depth -= 1;
        (call_end, true)
    }

    fn statement_scan_error(&mut self, statement: &StatementScan, span: TextSpan) {
        if !statement.has_semicolon {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "expected `;` after macro statement",
                span,
            );
        }
    }

    fn handle_let(
        &mut self,
        slice: &str,
        start: usize,
        statement: StatementScan,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let stmt_span =
            self.origin_span(file_id, base_offset, start, statement.end, parent_expansion);
        self.tick_step(stmt_span);
        self.statement_scan_error(&statement, stmt_span);
        let Some(eq_index) =
            find_top_level_eq(slice, statement.content_start, statement.content_end)
        else {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "expected `=` in %let statement",
                stmt_span,
            );
            return (statement.end, false);
        };

        let (lhs_start, lhs_end) = trim_ascii_bounds(slice, statement.content_start, eq_index);
        let lhs = self.expand_inline_text(
            &slice[lhs_start..lhs_end],
            file_id,
            base_offset.saturating_add(lhs_start as u32),
            parent_expansion,
        );
        let name = lhs.trim_ascii();
        if name.is_empty() || !is_valid_ident(name) {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "invalid macro variable name in %let statement",
                stmt_span,
            );
            return (statement.end, false);
        }

        let (rhs_start, rhs_end) = trim_ascii_bounds(slice, eq_index + 1, statement.content_end);
        let def_site = self.origin_span(file_id, base_offset, rhs_start, rhs_end, parent_expansion);
        let expanded_rhs = self.expand_inline_text(
            &slice[rhs_start..rhs_end],
            file_id,
            base_offset.saturating_add(rhs_start as u32),
            parent_expansion,
        );
        self.assign(name, expanded_rhs.trim_ascii().to_string(), def_site);
        (statement.end, false)
    }

    fn assign(&mut self, name: &str, value: String, span: TextSpan) {
        if self.table.assign(name, value, Some(span)) {
            self.changes
                .updated_globals
                .insert(MacroTable::normalize_key(name));
        }
    }

    fn handle_put(
        &mut self,
        slice: &str,
        start: usize,
        statement: StatementScan,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let stmt_span =
            self.origin_span(file_id, base_offset, start, statement.end, parent_expansion);
        self.tick_step(stmt_span);
        self.statement_scan_error(&statement, stmt_span);
        let (body_start, body_end) =
            trim_ascii_bounds(slice, statement.content_start, statement.content_end);
        let expanded = self.expand_inline_text(
            &slice[body_start..body_end],
            file_id,
            base_offset.saturating_add(body_start as u32),
            parent_expansion,
        );
        self.put_outputs.push(MacroPutOutput {
            text: quoting::unmask(expanded.trim_ascii()),
            span: self.origin_span(file_id, base_offset, body_start, body_end, parent_expansion),
        });
        (statement.end, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_scope_declaration(
        &mut self,
        slice: &str,
        start: usize,
        statement: StatementScan,
        local: bool,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> (usize, bool) {
        let stmt_span =
            self.origin_span(file_id, base_offset, start, statement.end, parent_expansion);
        self.tick_step(stmt_span);
        self.statement_scan_error(&statement, stmt_span);
        let (body_start, body_end) =
            trim_ascii_bounds(slice, statement.content_start, statement.content_end);
        let expanded = self.expand_inline_text(
            &slice[body_start..body_end],
            file_id,
            base_offset.saturating_add(body_start as u32),
            parent_expansion,
        );
        let names: Vec<&str> = expanded.split_ascii_whitespace().collect();
        if names.is_empty() {
            self.push_diagnostic(
                "SAS-MAC-007",
                Severity::Error,
                "expected at least one macro variable name",
                stmt_span,
            );
            return (statement.end, false);
        }
        for name in names {
            if !is_valid_ident(name) {
                self.push_diagnostic(
                    "SAS-MAC-007",
                    Severity::Error,
                    "invalid macro variable name in scope declaration",
                    stmt_span,
                );
                continue;
            }
            let result = if local {
                self.table.declare_local(name, Some(stmt_span))
            } else {
                let before = self.table.globals().len();
                let result = self.table.declare_global(name, Some(stmt_span));
                if self.table.globals().len() > before {
                    self.changes
                        .updated_globals
                        .insert(MacroTable::normalize_key(name));
                }
                result
            };
            if let Err(error) = result {
                let message = match error {
                    ScopeError::LocalOutsideMacro => "%local is only valid inside a macro",
                    ScopeError::GlobalConflictsWithLocal => {
                        "%global conflicts with an active local macro variable"
                    }
                };
                self.push_diagnostic("SAS-MAC-008", Severity::Error, message, stmt_span);
            }
        }
        (statement.end, false)
    }

    fn emit_reference_at(
        &mut self,
        slice: &str,
        start: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> usize {
        let resolved =
            self.resolve_reference_at(slice, start, file_id, base_offset, parent_expansion, true);
        if resolved.resolved
            && let Some(expansion) = resolved.expansion
        {
            let origin = TextSpan::expanded(
                resolved.call_site.file_id,
                resolved.call_site.range,
                expansion,
            );
            self.emit_non_linear(&resolved.text, origin);
        } else {
            self.emit_linear(
                &slice[start..resolved.end],
                self.origin_span(file_id, base_offset, start, resolved.end, parent_expansion),
            );
        }
        resolved.end
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_reference_at(
        &mut self,
        slice: &str,
        start: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
        record: bool,
    ) -> RefResolution {
        if slice[start..].starts_with("&&") {
            self.resolve_compound_reference(
                slice,
                start,
                file_id,
                base_offset,
                parent_expansion,
                record,
            )
        } else {
            self.resolve_single_reference(
                slice,
                start,
                file_id,
                base_offset,
                parent_expansion,
                record,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_single_reference(
        &mut self,
        slice: &str,
        start: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
        record: bool,
    ) -> RefResolution {
        let (name, end) = parse_simple_reference(slice, start);
        let call_site = self.origin_span(file_id, base_offset, start, end, parent_expansion);
        let Some(found) = self.lookup_var(&name) else {
            self.undefined_var_diagnostic(&name, call_site);
            return RefResolution {
                end,
                text: slice[start..end].to_string(),
                call_site,
                expansion: None,
                resolved: false,
            };
        };
        self.tick_step(call_site);
        let (text, _, _) = self.expand_indirect_text(found.value, call_site, &slice[start..end]);
        let expansion = record.then(|| {
            self.source_map.push_expansion(
                ExpansionKind::VarRef,
                call_site,
                found.def_site,
                Some(name),
                parent_expansion,
            )
        });
        RefResolution {
            end,
            text,
            call_site,
            expansion,
            resolved: true,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_compound_reference(
        &mut self,
        slice: &str,
        start: usize,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
        record: bool,
    ) -> RefResolution {
        let mut index = start;
        let mut next_pass = String::new();
        let mut any_undefined = false;
        let mut inner_def_site = None;
        let mut inner_name = None;
        while index < slice.len() {
            let byte = slice.as_bytes()[index];
            if byte == b'&' {
                if slice.as_bytes().get(index + 1) == Some(&b'&') {
                    next_pass.push('&');
                    index += 2;
                    continue;
                }
                if slice
                    .as_bytes()
                    .get(index + 1)
                    .is_some_and(|next| is_ident_start(*next))
                {
                    let (name, end) = parse_simple_reference(slice, index);
                    let span = self.origin_span(file_id, base_offset, index, end, parent_expansion);
                    if let Some(found) = self.lookup_var(&name) {
                        self.tick_step(span);
                        inner_def_site = found.def_site.or(inner_def_site);
                        inner_name = Some(name);
                        next_pass.push_str(&found.value);
                    } else {
                        self.undefined_var_diagnostic(&name, span);
                        any_undefined = true;
                        next_pass.push_str(&slice[index..end]);
                    }
                    index = end;
                    continue;
                }
                break;
            }
            if byte.is_ascii_alphanumeric() || byte == b'_' {
                next_pass.push(byte as char);
                index += 1;
                continue;
            }
            break;
        }
        if slice.as_bytes().get(index) == Some(&b'.')
            && next_pass.contains('&')
            && next_pass
                .as_bytes()
                .last()
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            next_pass.push('.');
            index += 1;
        }

        let end = index;
        let call_site = self.origin_span(file_id, base_offset, start, end, parent_expansion);
        self.tick_step(call_site);
        let (text, final_def_site, final_name) = if any_undefined {
            (
                if self.options.undefined_var_policy == UndefinedMacroPolicy::KeepLiteral {
                    slice[start..end].to_string()
                } else {
                    next_pass
                },
                inner_def_site,
                inner_name.clone(),
            )
        } else {
            self.expand_indirect_text(next_pass, call_site, &slice[start..end])
        };
        let macro_name = final_name.or(inner_name).unwrap_or_else(|| {
            slice[start..end]
                .trim_start_matches('&')
                .trim_end_matches('.')
                .to_string()
        });
        let expansion = record.then(|| {
            self.source_map.push_expansion(
                ExpansionKind::VarRef,
                call_site,
                final_def_site,
                Some(macro_name),
                parent_expansion,
            )
        });
        RefResolution {
            end,
            text,
            call_site,
            expansion,
            resolved: true,
        }
    }

    fn lookup_var(&self, name: &str) -> Option<LookupValue> {
        if let Some(entry) = self.table.get(name) {
            return Some(LookupValue {
                value: entry
                    .quoted_value
                    .clone()
                    .unwrap_or_else(|| entry.value.clone()),
                def_site: entry.def_site,
            });
        }
        self.resolver
            .and_then(|resolver| resolver.resolve_var(&MacroTable::normalize_key(name)))
            .map(|value| LookupValue {
                value,
                def_site: None,
            })
    }

    fn undefined_var_diagnostic(&mut self, name: &str, span: TextSpan) {
        let severity = match self.options.undefined_var_policy {
            UndefinedMacroPolicy::KeepLiteral => return,
            UndefinedMacroPolicy::WarnAndKeepLiteral => Severity::Warning,
            UndefinedMacroPolicy::Error => Severity::Error,
        };
        self.push_diagnostic(
            "SAS-MAC-003",
            severity,
            format!("undefined macro variable `{name}`"),
            span,
        );
    }

    fn expand_indirect_text(
        &mut self,
        initial: String,
        span: TextSpan,
        original: &str,
    ) -> (String, Option<TextSpan>, Option<String>) {
        let mut current = initial;
        let mut seen = HashSet::new();
        let mut passes = 0;
        let mut last_def_site = None;
        let mut last_name = None;
        while contains_amp_trigger(&current) {
            if passes >= self.options.limits.max_indirect_passes {
                self.push_diagnostic(
                    "SAS-MAC-006",
                    Severity::Error,
                    "indirect macro variable reference pass limit exceeded",
                    span,
                );
                break;
            }
            if !seen.insert(current.clone()) {
                self.push_diagnostic(
                    "SAS-MAC-006",
                    Severity::Error,
                    "cyclic indirect macro variable reference",
                    span,
                );
                break;
            }
            passes += 1;
            let pass = self.expand_generated_once(&current, span);
            if pass.last_def_site.is_some() {
                last_def_site = pass.last_def_site;
            }
            if pass.last_name.is_some() {
                last_name = pass.last_name;
            }
            current = pass.text;
            if pass.any_undefined {
                if self.options.undefined_var_policy == UndefinedMacroPolicy::KeepLiteral {
                    current = original.to_string();
                }
                break;
            }
        }
        (current, last_def_site, last_name)
    }

    fn expand_generated_once(&mut self, input: &str, span: TextSpan) -> IndirectPass {
        let mut output = String::new();
        let mut index = 0;
        let mut any_undefined = false;
        let mut last_def_site = None;
        let mut last_name = None;
        while index < input.len() {
            if input[index..].starts_with("&&") {
                output.push('&');
                index += 2;
                continue;
            }
            if input.as_bytes()[index] == b'&'
                && input
                    .as_bytes()
                    .get(index + 1)
                    .is_some_and(|byte| is_ident_start(*byte))
            {
                let (name, end) = parse_simple_reference(input, index);
                if let Some(found) = self.lookup_var(&name) {
                    self.tick_step(span);
                    output.push_str(&found.value);
                    last_def_site = found.def_site;
                    last_name = Some(name);
                } else {
                    if !any_undefined {
                        self.undefined_var_diagnostic(&name, span);
                    }
                    any_undefined = true;
                    output.push_str(&input[index..end]);
                }
                index = end;
                continue;
            }
            let width = char_width(input, index);
            output.push_str(&input[index..index + width]);
            index += width;
        }
        IndirectPass {
            text: output,
            any_undefined,
            last_def_site,
            last_name,
        }
    }

    fn expand_inline_text(
        &mut self,
        text: &str,
        file_id: FileId,
        base_offset: u32,
        parent_expansion: Option<ExpansionId>,
    ) -> String {
        let saved_capture = self.capture_output.take();
        self.capture_output = Some(String::new());
        self.expand_slice(text, file_id, base_offset, parent_expansion);
        let captured = self.capture_output.take().unwrap_or_default();
        self.capture_output = saved_capture;
        captured
    }
}

fn blank_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut blanked = bytes.to_vec();
    let mut index = 0usize;
    while index < text.len() {
        if text[index..].starts_with("/*") {
            let end = block_comment_end(text, index);
            for byte in &mut blanked[index..end] {
                *byte = b' ';
            }
            index = end;
            continue;
        }
        if text[index..].starts_with("%*") {
            let end = macro_comment_end(text, index);
            for byte in &mut blanked[index..end] {
                *byte = b' ';
            }
            index = end;
            continue;
        }
        match bytes[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            _ => index += char_width(text, index),
        }
    }
    String::from_utf8(blanked).unwrap_or_else(|_| text.to_string())
}

fn char_width(text: &str, index: usize) -> usize {
    text[index..]
        .chars()
        .next()
        .map(char::len_utf8)
        .unwrap_or(1)
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_valid_ident(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes.next().is_some_and(is_ident_start) && bytes.all(is_ident_continue)
}

fn is_amp_trigger(text: &str, index: usize) -> bool {
    matches!(
        text.as_bytes().get(index + 1),
        Some(byte) if is_ident_start(*byte) || *byte == b'&'
    )
}

fn contains_amp_trigger(text: &str) -> bool {
    text.bytes()
        .enumerate()
        .any(|(index, byte)| byte == b'&' && is_amp_trigger(text, index))
}

fn block_comment_end(text: &str, start: usize) -> usize {
    text[start + 2..]
        .find("*/")
        .map(|offset| start + 2 + offset + 2)
        .unwrap_or(text.len())
}

fn macro_comment_end(text: &str, start: usize) -> usize {
    text[start + 2..]
        .find(';')
        .map(|offset| start + 2 + offset + 1)
        .unwrap_or(text.len())
}

fn single_quote_end(text: &str, start: usize) -> usize {
    let mut index = start + 1;
    while index < text.len() {
        if text.as_bytes()[index] == b'\'' {
            if text.as_bytes().get(index + 1) == Some(&b'\'') {
                index += 2;
            } else {
                return index + 1;
            }
        } else {
            index += char_width(text, index);
        }
    }
    text.len()
}

fn double_quote_end(text: &str, start: usize) -> usize {
    let mut index = start + 1;
    while index < text.len() {
        if text.as_bytes()[index] == b'"' {
            if text.as_bytes().get(index + 1) == Some(&b'"') {
                index += 2;
            } else {
                return index + 1;
            }
        } else {
            index += char_width(text, index);
        }
    }
    text.len()
}

fn keyword_at(text: &str, start: usize, keyword: &str) -> bool {
    let Some(end) = start.checked_add(keyword.len()) else {
        return false;
    };
    if end > text.len() || !text.as_bytes()[start..end].eq_ignore_ascii_case(keyword.as_bytes()) {
        return false;
    }
    text.as_bytes()
        .get(end)
        .is_none_or(|byte| !is_ident_continue(*byte))
}

fn skip_ws_and_comments(text: &str, mut index: usize) -> usize {
    loop {
        while index < text.len() && text.as_bytes()[index].is_ascii_whitespace() {
            index += 1;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        return index;
    }
}

fn skip_ascii_ws(text: &str, mut index: usize) -> usize {
    while index < text.len() && text.as_bytes()[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn scan_macro_header(text: &str, content_start: usize) -> StatementScan {
    let mut index = content_start;
    let mut paren_depth = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            b';' if paren_depth == 0 => {
                return StatementScan {
                    content_start,
                    content_end: index,
                    end: index + 1,
                    has_semicolon: true,
                };
            }
            _ => index += char_width(text, index),
        }
    }
    StatementScan {
        content_start,
        content_end: text.len(),
        end: text.len(),
        has_semicolon: false,
    }
}

fn balanced_paren_end(text: &str, open: usize) -> Option<ParenScan> {
    let mut index = open;
    let mut depth = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                depth += 1;
                index += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(ParenScan {
                        close: index,
                        end: index + 1,
                    });
                }
                index += 1;
            }
            _ => index += char_width(text, index),
        }
    }
    None
}

fn scan_quoting_arg_end(text: &str, open: usize, allow_percent_escape: bool) -> Option<ParenScan> {
    let mut index = open;
    let mut depth = 0usize;
    while index < text.len() {
        if allow_percent_escape
            && text.as_bytes()[index] == b'%'
            && text
                .as_bytes()
                .get(index + 1)
                .is_some_and(|next| matches!(next, b'\'' | b'"' | b'(' | b')' | b'%' | b'&'))
        {
            index += 2;
            continue;
        }
        match text.as_bytes()[index] {
            b'(' => {
                depth += 1;
                index += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(ParenScan {
                        close: index,
                        end: index + 1,
                    });
                }
                index += 1;
            }
            _ => index += char_width(text, index),
        }
    }
    None
}

fn percent_quoting_call_end(text: &str, percent: usize) -> Option<usize> {
    let ident_end = percent_ident_end(text, percent)?;
    let keyword = &text[percent + 1..ident_end];
    let keyword_lower = keyword.to_ascii_lowercase();
    if !matches!(
        keyword_lower.as_str(),
        "str" | "nrstr" | "bquote" | "nrbquote"
    ) {
        return None;
    }
    let open = skip_ascii_ws(text, ident_end);
    if text.as_bytes().get(open) != Some(&b'(') {
        return None;
    }
    scan_quoting_arg_end(
        text,
        open,
        matches!(keyword_lower.as_str(), "str" | "nrstr"),
    )
    .map(|scan| scan.end)
}

fn split_top_level_commas(text: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let mut part_start = start;
    let mut index = start;
    let mut paren_depth = 0usize;
    while index < end {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            b',' if paren_depth == 0 => {
                parts.push((part_start, index));
                index += 1;
                part_start = index;
            }
            _ => index += char_width(text, index),
        }
    }
    parts.push((part_start, end));
    parts
}

fn scan_macro_body(text: &str, body_start: usize) -> MacroBodyScan {
    let mut index = body_start;
    let mut nested_depth = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => {
                index = single_quote_end(text, index);
                continue;
            }
            b'"' => {
                index = double_quote_end(text, index);
                continue;
            }
            b'%' if text
                .as_bytes()
                .get(index + 1)
                .is_some_and(|byte| is_ident_start(*byte)) =>
            {
                let ident_start = index + 1;
                let mut ident_end = ident_start;
                while ident_end < text.len() && is_ident_continue(text.as_bytes()[ident_end]) {
                    ident_end += 1;
                }
                let keyword = text[ident_start..ident_end].to_ascii_lowercase();
                if keyword == "macro" {
                    nested_depth += 1;
                    index = ident_end;
                    continue;
                }
                if keyword == "mend" {
                    if nested_depth > 0 {
                        nested_depth -= 1;
                        index = ident_end;
                        continue;
                    }
                    let closing = scan_statement(text, ident_end);
                    let (content_start, content_end) =
                        trim_ascii_bounds(text, closing.content_start, closing.content_end);
                    let closing_name = if content_start < content_end {
                        let mut name_end = content_start;
                        while name_end < content_end
                            && !text.as_bytes()[name_end].is_ascii_whitespace()
                        {
                            name_end += 1;
                        }
                        Some((content_start, name_end))
                    } else {
                        None
                    };
                    return MacroBodyScan {
                        found_mend: true,
                        body_end: index,
                        end: closing.end,
                        closing_name,
                        has_semicolon: closing.has_semicolon,
                    };
                }
                index = ident_end;
                continue;
            }
            _ => {}
        }
        index += char_width(text, index);
    }
    MacroBodyScan {
        found_mend: false,
        body_end: text.len(),
        end: text.len(),
        closing_name: None,
        has_semicolon: false,
    }
}

fn percent_ident_end(text: &str, percent: usize) -> Option<usize> {
    if text.as_bytes().get(percent) != Some(&b'%') {
        return None;
    }
    let ident_start = percent + 1;
    if text
        .as_bytes()
        .get(ident_start)
        .is_none_or(|byte| !is_ident_start(*byte))
    {
        return None;
    }
    let mut ident_end = ident_start;
    while ident_end < text.len() && is_ident_continue(text.as_bytes()[ident_end]) {
        ident_end += 1;
    }
    Some(ident_end)
}

fn percent_keyword_end(text: &str, percent: usize, keyword: &str) -> Option<usize> {
    let ident_end = percent_ident_end(text, percent)?;
    let ident_start = percent + 1;
    if text[ident_start..ident_end].eq_ignore_ascii_case(keyword) {
        Some(ident_end)
    } else {
        None
    }
}

fn consume_optional_semicolon(text: &str, ident_end: usize) -> usize {
    let mut cursor = ident_end;
    while cursor < text.len() && text.as_bytes()[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if text.as_bytes().get(cursor) == Some(&b';') {
        cursor + 1
    } else {
        ident_end
    }
}

fn scan_until_percent_keyword(text: &str, start: usize, keyword: &str) -> Option<(usize, usize)> {
    let mut index = start;
    let mut paren_depth = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            b'%' if paren_depth == 0 => {
                if let Some(ident_end) = percent_keyword_end(text, index, keyword) {
                    return Some((index, ident_end));
                }
                index += 1;
            }
            _ => index += char_width(text, index),
        }
    }
    None
}

fn scan_macro_definition_end(text: &str, percent: usize) -> usize {
    let Some(ident_end) = percent_keyword_end(text, percent, "macro") else {
        return percent + 1;
    };
    let header = scan_macro_header(text, ident_end);
    if !header.has_semicolon {
        return header.end;
    }
    scan_macro_body(text, header.end).end
}

fn scan_do_construct(text: &str, percent: usize) -> DoScan {
    let Some(ident_end) = percent_keyword_end(text, percent, "do") else {
        return DoScan {
            header_content_start: percent,
            header_content_end: percent,
            body_start: percent,
            body_end: percent,
            end: percent + 1,
            found_end: false,
            has_header_semicolon: false,
        };
    };
    let header = scan_macro_header(text, ident_end);
    if !header.has_semicolon {
        return DoScan {
            header_content_start: header.content_start,
            header_content_end: header.content_end,
            body_start: header.end,
            body_end: header.end,
            end: header.end,
            found_end: false,
            has_header_semicolon: false,
        };
    }

    let mut index = header.end;
    let mut nested_do = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => {
                index = single_quote_end(text, index);
                continue;
            }
            b'"' => {
                index = double_quote_end(text, index);
                continue;
            }
            b'%' => {
                if let Some(keyword_end) = percent_keyword_end(text, index, "macro") {
                    let _ = keyword_end;
                    index = scan_macro_definition_end(text, index);
                    continue;
                }
                if let Some(keyword_end) = percent_keyword_end(text, index, "do") {
                    nested_do += 1;
                    index = keyword_end;
                    continue;
                }
                if let Some(keyword_end) = percent_keyword_end(text, index, "end") {
                    if nested_do > 0 {
                        nested_do -= 1;
                        index = keyword_end;
                        continue;
                    }
                    return DoScan {
                        header_content_start: header.content_start,
                        header_content_end: header.content_end,
                        body_start: header.end,
                        body_end: index,
                        end: consume_optional_semicolon(text, keyword_end),
                        found_end: true,
                        has_header_semicolon: true,
                    };
                }
            }
            _ => {}
        }
        index += char_width(text, index);
    }

    DoScan {
        header_content_start: header.content_start,
        header_content_end: header.content_end,
        body_start: header.end,
        body_end: text.len(),
        end: text.len(),
        found_end: false,
        has_header_semicolon: true,
    }
}

fn scan_single_statement_action(text: &str, start: usize) -> usize {
    let mut index = start;
    let mut paren_depth = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            b';' if paren_depth == 0 => return index + 1,
            b'%' if paren_depth == 0 => {
                if percent_keyword_end(text, index, "else").is_some()
                    || percent_keyword_end(text, index, "end").is_some()
                {
                    return index;
                }
                index += 1;
            }
            _ => index += char_width(text, index),
        }
    }
    text.len()
}

fn scan_macro_action(text: &str, start: usize) -> ActionScan {
    let meaningful = skip_ws_and_comments(text, start);
    let mut issues = Vec::new();
    let end = if percent_keyword_end(text, meaningful, "do").is_some() {
        let scan = scan_do_construct(text, meaningful);
        if !scan.found_end {
            issues.push(ScanIssue {
                kind: ScanIssueKind::UnclosedDo,
                primary: scan.end,
                secondary: meaningful,
            });
        }
        scan.end
    } else if percent_keyword_end(text, meaningful, "if").is_some() {
        let scan = scan_if_construct(text, meaningful);
        issues.extend(scan.issues.clone());
        scan.end
    } else if percent_keyword_end(text, meaningful, "macro").is_some() {
        scan_macro_definition_end(text, meaningful)
    } else {
        scan_single_statement_action(text, meaningful)
    };
    ActionScan { start, end, issues }
}

fn scan_if_construct(text: &str, percent: usize) -> IfScan {
    let Some(ident_end) = percent_keyword_end(text, percent, "if") else {
        return IfScan {
            cond_start: percent,
            cond_end: percent,
            then_action: ActionScan {
                start: percent,
                end: percent + 1,
                issues: Vec::new(),
            },
            else_action: None,
            end: percent + 1,
            issues: Vec::new(),
        };
    };

    let mut issues = Vec::new();
    let Some((then_percent, then_end)) = scan_until_percent_keyword(text, ident_end, "then") else {
        let recovery = scan_macro_header(text, ident_end).end;
        issues.push(ScanIssue {
            kind: ScanIssueKind::MissingThen,
            primary: percent,
            secondary: percent,
        });
        return IfScan {
            cond_start: ident_end,
            cond_end: recovery,
            then_action: ActionScan {
                start: recovery,
                end: recovery,
                issues: Vec::new(),
            },
            else_action: None,
            end: recovery,
            issues,
        };
    };

    let then_action = scan_macro_action(text, then_end);
    issues.extend(then_action.issues.clone());
    let cursor = skip_ws_and_comments(text, then_action.end);
    let mut end = then_action.end;
    let mut else_action = None;
    if let Some(else_end) = percent_keyword_end(text, cursor, "else") {
        let action = scan_macro_action(text, else_end);
        issues.extend(action.issues.clone());
        end = action.end;
        else_action = Some(action);
    }

    IfScan {
        cond_start: ident_end,
        cond_end: then_percent,
        then_action,
        else_action,
        end,
        issues,
    }
}

fn find_percent_keyword_top_level(
    text: &str,
    start: usize,
    end: usize,
    keyword: &str,
) -> Option<(usize, usize)> {
    let mut index = start;
    let mut paren_depth = 0usize;
    while index < end {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            b'%' if paren_depth == 0 => {
                if let Some(ident_end) = percent_keyword_end(text, index, keyword)
                    && ident_end <= end
                {
                    return Some((index, ident_end));
                }
                index += 1;
            }
            _ => index += char_width(text, index),
        }
    }
    None
}

fn range_is_blank_or_comments(text: &str, start: usize, end: usize) -> bool {
    let mut index = start;
    loop {
        while index < end && text.as_bytes()[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= end {
            return true;
        }
        if text[index..].starts_with("/*") {
            let next = block_comment_end(text, index);
            if next > end {
                return false;
            }
            index = next;
            continue;
        }
        if text[index..].starts_with("%*") {
            let next = macro_comment_end(text, index);
            if next > end {
                return false;
            }
            index = next;
            continue;
        }
        return false;
    }
}

fn parse_conditional_do_header(
    text: &str,
    _content_start: usize,
    content_end: usize,
    keyword_end: usize,
) -> Result<(usize, usize), String> {
    let open = skip_ws_and_comments(text, keyword_end);
    if open >= content_end || text.as_bytes().get(open) != Some(&b'(') {
        return Err("expected parenthesized condition in `%do` header".to_string());
    }
    let Some(parens) = balanced_paren_end(text, open) else {
        return Err("unclosed condition parentheses in `%do` header".to_string());
    };
    if parens.end > content_end || !range_is_blank_or_comments(text, parens.end, content_end) {
        return Err("unexpected text after `%do` loop condition".to_string());
    }
    Ok((open + 1, parens.close))
}

fn parse_do_header(text: &str, scan: &DoScan) -> Result<DoHeader, String> {
    let (content_start, content_end) =
        trim_ascii_bounds(text, scan.header_content_start, scan.header_content_end);
    if content_start == content_end {
        return Ok(DoHeader::Simple);
    }

    let meaningful = skip_ws_and_comments(text, content_start);
    if let Some(keyword_end) = percent_keyword_end(text, meaningful, "while") {
        let (cond_start, cond_end) =
            parse_conditional_do_header(text, content_start, content_end, keyword_end)?;
        return Ok(DoHeader::While {
            cond_start,
            cond_end,
        });
    }
    if let Some(keyword_end) = percent_keyword_end(text, meaningful, "until") {
        let (cond_start, cond_end) =
            parse_conditional_do_header(text, content_start, content_end, keyword_end)?;
        return Ok(DoHeader::Until {
            cond_start,
            cond_end,
        });
    }

    let Some((to_percent, to_end)) =
        find_percent_keyword_top_level(text, content_start, content_end, "to")
    else {
        return Err("expected `%to` in iterative `%do` header".to_string());
    };
    let Some(eq) = find_top_level_eq(text, content_start, to_percent) else {
        return Err("expected `=` in iterative `%do` header".to_string());
    };
    let (var_start, var_end) = trim_ascii_bounds(text, content_start, eq);
    if var_start == var_end {
        return Err("expected macro variable name in iterative `%do` header".to_string());
    }

    let (stop_end, step_start, step_end, has_step) = if let Some((by_percent, by_end)) =
        find_percent_keyword_top_level(text, to_end, content_end, "by")
    {
        (by_percent, by_end, content_end, true)
    } else {
        (content_end, content_end, content_end, false)
    };

    Ok(DoHeader::Iterative {
        var_start,
        var_end,
        start_start: eq + 1,
        start_end: to_percent,
        stop_start: to_end,
        stop_end,
        step_start,
        step_end,
        has_step,
    })
}

fn is_unsupported_macro_directive(keyword: &str) -> bool {
    matches!(
        keyword,
        "goto" | "abort" | "return" | "symdel" | "display" | "window" | "quote" | "nrquote"
    )
}

pub fn collect_macro_definitions(file_id: FileId, source: &str) -> Vec<MacroDef> {
    let options = ExpandOptions::default();
    let mut expander = Expander::new(MacroTable::new(), &options, None, file_id);
    let mut definitions = Vec::new();
    let mut index = 0usize;
    let mut at_stmt_start = true;
    while index < source.len() {
        if source[index..].starts_with("/*") {
            index = block_comment_end(source, index);
            continue;
        }
        if source[index..].starts_with("%*") {
            index = macro_comment_end(source, index);
            continue;
        }
        match source.as_bytes()[index] {
            b'\'' => {
                index = single_quote_end(source, index);
                at_stmt_start = false;
                continue;
            }
            b'"' => {
                index = double_quote_end(source, index);
                at_stmt_start = false;
                continue;
            }
            b'*' if at_stmt_start => {
                index = scan_statement(source, index + 1).end;
                at_stmt_start = true;
                continue;
            }
            b'%' if source
                .as_bytes()
                .get(index + 1)
                .is_some_and(|byte| is_ident_start(*byte)) =>
            {
                if let Some(end) = percent_quoting_call_end(source, index) {
                    index = end;
                    at_stmt_start = false;
                    continue;
                }
                let ident_start = index + 1;
                let mut ident_end = ident_start;
                while ident_end < source.len() && is_ident_continue(source.as_bytes()[ident_end]) {
                    ident_end += 1;
                }
                if source[ident_start..ident_end].eq_ignore_ascii_case("macro") {
                    let mut cursor = skip_ws_and_comments(source, ident_end);
                    let name_start = cursor;
                    while cursor < source.len() && is_ident_continue(source.as_bytes()[cursor]) {
                        cursor += 1;
                    }
                    let name = source.get(name_start..cursor).unwrap_or("").to_string();
                    let (end, _) =
                        expander.handle_macro_def(source, index, ident_end, file_id, 0, None);
                    if let Some(def) = expander.table.get_macro(&name)
                        && def.header_span.range.start == index as u32
                    {
                        definitions.push(def.clone());
                    }
                    index = end;
                    at_stmt_start = true;
                    continue;
                }
                index = ident_end;
                at_stmt_start = false;
                continue;
            }
            _ => {}
        }
        let width = char_width(source, index);
        let byte = source.as_bytes()[index];
        if byte == b';' {
            at_stmt_start = true;
        } else if !byte.is_ascii_whitespace() {
            at_stmt_start = false;
        }
        index += width;
    }
    definitions
}

fn scan_statement(text: &str, content_start: usize) -> StatementScan {
    let mut index = content_start;
    let mut paren_depth = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] == b'%'
            && let Some(end) = percent_quoting_call_end(text, index)
        {
            index = end;
            continue;
        }
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        if text[index..].starts_with("%*") {
            index = macro_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            b';' if paren_depth == 0 => {
                return StatementScan {
                    content_start,
                    content_end: index,
                    end: index + 1,
                    has_semicolon: true,
                };
            }
            _ => index += char_width(text, index),
        }
    }
    StatementScan {
        content_start,
        content_end: text.len(),
        end: text.len(),
        has_semicolon: false,
    }
}

fn find_top_level_eq(text: &str, start: usize, end: usize) -> Option<usize> {
    let mut index = start;
    let mut paren_depth = 0usize;
    while index < end {
        if text[index..].starts_with("/*") {
            index = block_comment_end(text, index);
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index),
            b'"' => index = double_quote_end(text, index),
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            b'=' if paren_depth == 0 => return Some(index),
            _ => index += char_width(text, index),
        }
    }
    None
}

fn trim_ascii_bounds(text: &str, mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && text.as_bytes()[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && text.as_bytes()[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    (start, end)
}

fn trim_ascii_and_block_comment_bounds(
    text: &str,
    mut start: usize,
    mut end: usize,
) -> (usize, usize) {
    loop {
        let trimmed = trim_ascii_bounds(text, start, end);
        let mut changed = trimmed != (start, end);
        (start, end) = trimmed;

        if start < end && text[start..end].starts_with("/*") {
            let comment_end = block_comment_end(text, start).min(end);
            if comment_end > start {
                start = comment_end;
                changed = true;
            }
        }

        if let Some(comment_start) = trailing_block_comment_start(text, start, end) {
            end = comment_start;
            changed = true;
        }

        if !changed {
            return (start, end);
        }
    }
}

fn trailing_block_comment_start(text: &str, start: usize, end: usize) -> Option<usize> {
    if start >= end || !text[start..end].ends_with("*/") {
        return None;
    }
    let mut index = start;
    while index < end {
        if text.as_bytes()[index] == b'%'
            && let Some(quoting_end) = percent_quoting_call_end(text, index)
        {
            index = quoting_end.min(end);
            continue;
        }
        if text[index..end].starts_with("/*") {
            let comment_end = block_comment_end(text, index);
            if comment_end >= end {
                return Some(index);
            }
            index = comment_end;
            continue;
        }
        match text.as_bytes()[index] {
            b'\'' => index = single_quote_end(text, index).min(end),
            b'"' => index = double_quote_end(text, index).min(end),
            _ => index += char_width(text, index),
        }
    }
    None
}

fn parse_simple_reference(text: &str, start: usize) -> (String, usize) {
    let mut end = start + 1;
    while end < text.len() && is_ident_continue(text.as_bytes()[end]) {
        end += 1;
    }
    let name = text[start + 1..end].to_string();
    if text.as_bytes().get(end) == Some(&b'.') {
        end += 1;
    }
    (name, end)
}
