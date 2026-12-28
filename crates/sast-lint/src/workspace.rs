use std::collections::{BTreeMap, BTreeSet};

use sast_source::{FileId, TextSpan};
use sast_syntax::{
    LexResult, LexerMode, MacroDefCst, ProgramCst, ProgramItemCst, Token, TokenKind, lex,
};

use crate::rules::helpers::unquote_sas_string;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FileRole {
    Context,
    Target,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacroParamInfo {
    pub name: String,
    pub raw_name: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug)]
pub struct MacroDefSummary {
    pub name: String,
    pub raw_name: String,
    pub file_id: FileId,
    pub role: FileRole,
    pub def_span: TextSpan,
    pub params: Vec<MacroParamInfo>,
    pub local_vars: BTreeSet<String>,
    pub used_vars: BTreeSet<String>,
    pub free_vars: BTreeSet<String>,
    pub called_macros: BTreeSet<String>,
    pub has_dynamic_escape: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TransitiveReadResult {
    pub implicit_reads: BTreeSet<String>,
    pub has_opaque_call: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceMacroIndex {
    defs_by_name: BTreeMap<String, Vec<MacroDefSummary>>,
}

impl WorkspaceMacroIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_single_file(file_id: FileId, source: &str, cst: &ProgramCst) -> Self {
        let mut index = Self::new();
        index.index_file(file_id, FileRole::Target, source, cst);
        index
    }

    pub fn from_single_file_with_tokens(
        file_id: FileId,
        source: &str,
        cst: &ProgramCst,
        lexed: &LexResult,
    ) -> Self {
        let mut index = Self::new();
        index.index_file_with_tokens(file_id, FileRole::Target, source, cst, lexed);
        index
    }

    pub fn index_file(&mut self, file_id: FileId, role: FileRole, source: &str, cst: &ProgramCst) {
        let lexed = lex(file_id, source, LexerMode::Program);
        self.index_file_with_tokens(file_id, role, source, cst, &lexed);
    }

    pub fn index_file_with_tokens(
        &mut self,
        file_id: FileId,
        role: FileRole,
        source: &str,
        cst: &ProgramCst,
        lexed: &LexResult,
    ) {
        for item in &cst.items {
            let ProgramItemCst::MacroDef(def) = item else {
                continue;
            };
            if def.name.is_none() {
                continue;
            }
            let summary = analyze_macro_def(file_id, role, source, def, lexed);
            self.defs_by_name
                .entry(summary.name.clone())
                .or_default()
                .push(summary);
        }
    }

    pub fn remove_file(&mut self, file_id: FileId) {
        self.defs_by_name.retain(|_, defs| {
            defs.retain(|def| def.file_id != file_id);
            !defs.is_empty()
        });
    }

    pub fn defs_for_file(&self, file_id: FileId) -> Vec<&MacroDefSummary> {
        self.defs_by_name
            .values()
            .flatten()
            .filter(|def| def.file_id == file_id)
            .collect()
    }

    pub fn all_defs(&self) -> impl Iterator<Item = &MacroDefSummary> {
        self.defs_by_name.values().flatten()
    }

    pub fn duplicates_in_file(&self, file_id: FileId) -> Vec<(&MacroDefSummary, &MacroDefSummary)> {
        let mut duplicates = Vec::new();
        for defs in self.defs_by_name.values() {
            if defs.len() < 2 {
                continue;
            }
            for dup in &defs[1..] {
                if dup.file_id == file_id && dup.role == FileRole::Target {
                    duplicates.push((dup, &defs[0]));
                }
            }
        }
        duplicates.sort_by_key(|(dup, _)| dup.def_span.range.start);
        duplicates
    }

    pub fn is_ambiguous(&self, name: &str) -> bool {
        self.defs_by_name
            .get(&name.to_ascii_lowercase())
            .is_some_and(|defs| defs.len() > 1)
    }

    pub fn unique_def(&self, name: &str) -> Option<&MacroDefSummary> {
        self.defs_by_name
            .get(&name.to_ascii_lowercase())
            .and_then(|defs| (defs.len() == 1).then_some(&defs[0]))
    }

    pub fn resolve_transitive_reads(
        &self,
        called_macros: &BTreeSet<String>,
    ) -> TransitiveReadResult {
        let mut visiting = BTreeSet::new();
        self.resolve_many(called_macros, &mut visiting)
    }

    fn resolve_many(
        &self,
        called_macros: &BTreeSet<String>,
        visiting: &mut BTreeSet<String>,
    ) -> TransitiveReadResult {
        let mut result = TransitiveReadResult::default();
        for callee in called_macros {
            let child = self.resolve_one(callee, visiting);
            result.implicit_reads.extend(child.implicit_reads);
            result.has_opaque_call |= child.has_opaque_call;
        }
        result
    }

    fn resolve_one(&self, name: &str, visiting: &mut BTreeSet<String>) -> TransitiveReadResult {
        let key = name.to_ascii_lowercase();
        if !visiting.insert(key.clone()) {
            return TransitiveReadResult::default();
        }
        let Some(def) = self.unique_def(name) else {
            visiting.remove(&key);
            return TransitiveReadResult {
                implicit_reads: BTreeSet::new(),
                has_opaque_call: true,
            };
        };

        let child = self.resolve_many(&def.called_macros, visiting);
        let locals = def
            .local_vars
            .iter()
            .chain(def.params.iter().map(|param| &param.name))
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut implicit_reads = def.used_vars.clone();
        implicit_reads.extend(child.implicit_reads);
        implicit_reads.retain(|name| !locals.contains(name));
        visiting.remove(&key);
        TransitiveReadResult {
            implicit_reads,
            has_opaque_call: def.has_dynamic_escape || child.has_opaque_call,
        }
    }
}

#[derive(Default)]
struct ScanState {
    local_vars: BTreeSet<String>,
    used_vars: BTreeSet<String>,
    called_macros: BTreeSet<String>,
    has_dynamic_escape: bool,
}

pub fn analyze_macro_def(
    file_id: FileId,
    role: FileRole,
    source: &str,
    def: &MacroDefCst,
    lexed: &LexResult,
) -> MacroDefSummary {
    let raw_name = def
        .name
        .as_ref()
        .map(|token| token.text(source).to_string())
        .unwrap_or_default();
    let name = raw_name.to_ascii_lowercase();
    let def_span = TextSpan::raw(
        file_id,
        def.name
            .as_ref()
            .map_or(def.macro_kw.range, |token| token.range),
    );
    let mut state = ScanState::default();
    let params = extract_params(file_id, source, def, &mut state);
    state
        .local_vars
        .extend(params.iter().map(|param| param.name.clone()));

    let body_start = def.header_semi.as_ref().map_or_else(
        || {
            def.header_tokens
                .last()
                .map_or(def.macro_kw.range.end, |token| token.range.end)
        },
        |token| token.range.end,
    );
    let body_end = def.mend_kw.as_ref().map_or_else(
        || {
            def.tokens
                .last()
                .map_or(body_start, |token| token.range.end)
        },
        |token| token.range.start,
    );
    let body_start_index = lexed
        .tokens
        .partition_point(|token| token.range.start < body_start);
    let body_tokens = lexed.tokens[body_start_index..]
        .iter()
        .take_while(|token| token.range.start < body_end)
        .filter(|token| {
            token.kind != TokenKind::Eof
                && token.kind != TokenKind::DatalinesPayload
                && token.range.end <= body_end
        })
        .collect::<Vec<_>>();
    scan_tokens(&body_tokens, source, &mut state);

    let free_vars = state
        .used_vars
        .difference(&state.local_vars)
        .cloned()
        .collect();
    MacroDefSummary {
        name,
        raw_name,
        file_id,
        role,
        def_span,
        params,
        local_vars: state.local_vars,
        used_vars: state.used_vars,
        free_vars,
        called_macros: state.called_macros,
        has_dynamic_escape: state.has_dynamic_escape,
    }
}

fn extract_params(
    file_id: FileId,
    source: &str,
    def: &MacroDefCst,
    state: &mut ScanState,
) -> Vec<MacroParamInfo> {
    let mut params = Vec::new();
    let Some(open_index) = def
        .header_tokens
        .iter()
        .position(|token| token.kind == TokenKind::LParen)
    else {
        if header_has_parmbuff(&def.header_tokens, source) {
            state.has_dynamic_escape = true;
        }
        return params;
    };

    let mut close_index = def.header_tokens.len();
    let mut clauses: Vec<Vec<(&Token, usize)>> = vec![Vec::new()];
    let mut depth = 1usize;
    for (index, token) in def.header_tokens.iter().enumerate().skip(open_index + 1) {
        match token.kind {
            TokenKind::LParen => {
                clauses
                    .last_mut()
                    .expect("clause exists")
                    .push((token, depth));
                depth += 1;
            }
            TokenKind::RParen => {
                if depth == 1 {
                    close_index = index;
                    break;
                }
                depth -= 1;
                if depth > 1 {
                    clauses
                        .last_mut()
                        .expect("clause exists")
                        .push((token, depth));
                }
            }
            TokenKind::Comma if depth == 1 => clauses.push(Vec::new()),
            _ => clauses
                .last_mut()
                .expect("clause exists")
                .push((token, depth)),
        }
    }

    for clause in clauses {
        let mut after_eq = false;
        let mut param_found = false;
        let mut default_tokens = Vec::new();
        for (token, token_depth) in clause {
            if !after_eq && token.kind == TokenKind::Eq && token_depth == 1 {
                after_eq = true;
                continue;
            }
            if after_eq {
                default_tokens.push(token);
            } else if !param_found && token.kind == TokenKind::Ident {
                let raw_name = token.text(source).to_string();
                params.push(MacroParamInfo {
                    name: raw_name.to_ascii_lowercase(),
                    raw_name,
                    span: TextSpan::raw(file_id, token.range),
                });
                param_found = true;
            }
        }
        if !default_tokens.is_empty() {
            scan_default_tokens(&default_tokens, source, state);
        }
    }

    if header_has_parmbuff(
        &def.header_tokens[close_index.min(def.header_tokens.len())..],
        source,
    ) {
        state.has_dynamic_escape = true;
    }
    params
}

fn header_has_parmbuff(tokens: &[Token], source: &str) -> bool {
    let Some(slash_index) = tokens
        .iter()
        .position(|token| token.kind == TokenKind::Slash)
    else {
        return false;
    };
    tokens[slash_index + 1..].iter().any(|token| {
        token.kind == TokenKind::Ident && token.text(source).eq_ignore_ascii_case("parmbuff")
    })
}

fn scan_default_tokens(tokens: &[&Token], source: &str, state: &mut ScanState) {
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::MacroAmp => scan_amp(tokens, index, source, state),
            TokenKind::String | TokenKind::UnclosedString
                if token.text(source).starts_with('"') =>
            {
                scan_text_macro_refs(token.text(source), state);
            }
            _ => {}
        }
    }
}

fn scan_tokens(tokens: &[&Token], source: &str, state: &mut ScanState) {
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::MacroAmp => scan_amp(tokens, index, source, state),
            TokenKind::String | TokenKind::UnclosedString
                if token.text(source).starts_with('"') =>
            {
                scan_text_macro_refs(token.text(source), state);
            }
            TokenKind::MacroIdent => scan_macro_ident(tokens, index, source, state),
            TokenKind::Ident => scan_ident(tokens, index, source, state),
            _ => {}
        }
    }
}

fn scan_amp(tokens: &[&Token], index: usize, source: &str, state: &mut ScanState) {
    let mut amp_count = 1usize;
    while tokens.get(index + amp_count).is_some_and(|next| {
        next.kind == TokenKind::MacroAmp && tokens[index + amp_count - 1].is_adjacent_to(next)
    }) {
        amp_count += 1;
    }
    if amp_count >= 3 {
        state.has_dynamic_escape = true;
    }
    let amp_end = index + amp_count - 1;
    let Some(ident_index) = index.checked_add(amp_count) else {
        return;
    };
    let Some(ident) = tokens.get(ident_index) else {
        return;
    };
    if ident.kind != TokenKind::Ident || !tokens[amp_end].is_adjacent_to(ident) {
        return;
    }
    state
        .used_vars
        .insert(ident.text(source).to_ascii_lowercase());
    let mut after_ident = ident_index + 1;
    if tokens
        .get(after_ident)
        .is_some_and(|dot| dot.kind == TokenKind::Dot && ident.is_adjacent_to(dot))
    {
        after_ident += 1;
    }
    let trailing_dynamic = tokens.get(after_ident).is_some_and(|next| {
        next.kind == TokenKind::MacroAmp
            && if after_ident == ident_index + 1 {
                ident.is_adjacent_to(next)
            } else {
                tokens[after_ident - 1].is_adjacent_to(next)
            }
    });
    if amp_count >= 2 && trailing_dynamic {
        state.has_dynamic_escape = true;
    }
}

fn scan_text_macro_refs(text: &str, state: &mut ScanState) {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'&' {
            index += 1;
            continue;
        }
        let mut amp_count = 0usize;
        while index + amp_count < bytes.len() && bytes[index + amp_count] == b'&' {
            amp_count += 1;
        }
        if amp_count >= 3 {
            state.has_dynamic_escape = true;
        }
        let ident_start = index + amp_count;
        if ident_start >= bytes.len() || !is_ident_start(bytes[ident_start]) {
            index += amp_count.max(1);
            continue;
        }
        let mut end = ident_start + 1;
        while end < bytes.len() && is_ident_continue(bytes[end]) {
            end += 1;
        }
        state
            .used_vars
            .insert(text[ident_start..end].to_ascii_lowercase());
        let mut after_ident = end;
        if after_ident < bytes.len() && bytes[after_ident] == b'.' {
            after_ident += 1;
        }
        if amp_count >= 2 && after_ident < bytes.len() && bytes[after_ident] == b'&' {
            state.has_dynamic_escape = true;
        }
        index = end;
    }
}

const fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

const fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn scan_macro_ident(tokens: &[&Token], index: usize, source: &str, state: &mut ScanState) {
    let token = tokens[index];
    let name = token
        .text(source)
        .trim_start_matches('%')
        .to_ascii_lowercase();
    match name.as_str() {
        "include" | "inc" => state.has_dynamic_escape = true,
        "local" => {
            for next in tokens.iter().skip(index + 1) {
                match next.kind {
                    TokenKind::Semi => break,
                    TokenKind::Ident => {
                        state
                            .local_vars
                            .insert(next.text(source).to_ascii_lowercase());
                    }
                    _ => {}
                }
            }
        }
        "put" => {
            for next in tokens.iter().skip(index + 1) {
                if next.kind == TokenKind::Semi {
                    break;
                }
                if next.kind == TokenKind::Ident
                    && matches!(
                        next.text(source).to_ascii_lowercase().as_str(),
                        "_local_" | "_all_" | "_user_"
                    )
                {
                    state.has_dynamic_escape = true;
                }
            }
        }
        "superq" | "symexist" | "symglobl" | "symlocal" => {
            scan_parenthesized_macro_access(tokens, index, source, state);
        }
        "symdel" => {
            for next in tokens.iter().skip(index + 1) {
                match next.kind {
                    TokenKind::Semi | TokenKind::Slash => break,
                    TokenKind::MacroAmp => state.has_dynamic_escape = true,
                    TokenKind::Ident => {
                        state
                            .used_vars
                            .insert(next.text(source).to_ascii_lowercase());
                    }
                    _ => {}
                }
            }
        }
        _ => {
            if !BUILTIN_MACRO_NAMES.contains(&name.as_str()) {
                state.called_macros.insert(name);
            }
        }
    }
}

fn scan_parenthesized_macro_access(
    tokens: &[&Token],
    index: usize,
    source: &str,
    state: &mut ScanState,
) {
    let Some(lparen_index) = tokens
        .get(index + 1)
        .and_then(|next| (next.kind == TokenKind::LParen).then_some(index + 1))
    else {
        return;
    };
    let close_index = matching_rparen(tokens, lparen_index).unwrap_or(tokens.len());
    let inner = &tokens[lparen_index + 1..close_index.min(tokens.len())];
    if inner.len() == 1 && inner[0].kind == TokenKind::Ident {
        state
            .used_vars
            .insert(inner[0].text(source).to_ascii_lowercase());
    } else if !inner.is_empty() {
        state.has_dynamic_escape = true;
    }
}

fn scan_ident(tokens: &[&Token], index: usize, source: &str, state: &mut ScanState) {
    let token = tokens[index];
    if token.kind == TokenKind::Ident
        && tokens
            .get(index + 1)
            .is_some_and(|dot| dot.kind == TokenKind::Dot)
        && tokens
            .get(index + 2)
            .is_some_and(|next| next.kind == TokenKind::Ident)
    {
        let first = token.text(source).to_ascii_lowercase();
        let second = tokens[index + 2].text(source).to_ascii_lowercase();
        if (first == "sashelp" && second == "vmacro")
            || (first == "dictionary" && second == "macros")
        {
            state.has_dynamic_escape = true;
        }
    }

    let Some(lparen_index) = tokens
        .get(index + 1)
        .and_then(|next| (next.kind == TokenKind::LParen).then_some(index + 1))
    else {
        return;
    };
    let function = token.text(source).to_ascii_lowercase();
    if !matches!(
        function.as_str(),
        "symget" | "symgetn" | "symexist" | "symglobl" | "symlocal" | "resolve" | "dosubl"
    ) {
        return;
    }
    let (first_arg, _) = first_argument(tokens, lparen_index);
    match function.as_str() {
        "symget" | "symgetn" | "symexist" | "symglobl" | "symlocal" => {
            if first_arg.len() == 1
                && matches!(
                    first_arg[0].kind,
                    TokenKind::String | TokenKind::UnclosedString
                )
            {
                let raw = first_arg[0].text(source);
                if let Some(unquoted) = unquote_sas_string(raw) {
                    if raw.starts_with('"') && unquoted.contains('&') {
                        scan_text_macro_refs(&unquoted, state);
                        state.has_dynamic_escape = true;
                    } else {
                        let name = unquoted.trim().to_ascii_lowercase();
                        if is_valid_identifier(&name) {
                            state.used_vars.insert(name);
                        }
                    }
                }
            } else if first_arg.len() == 1
                && first_arg[0].kind == TokenKind::Ident
                && directly_inside_sysfunc(tokens, index, source)
            {
                state
                    .used_vars
                    .insert(first_arg[0].text(source).to_ascii_lowercase());
            } else if !first_arg.is_empty() {
                state.has_dynamic_escape = true;
            }
        }
        "resolve" | "dosubl" => {
            if first_arg.len() == 1
                && matches!(
                    first_arg[0].kind,
                    TokenKind::String | TokenKind::UnclosedString
                )
            {
                if let Some(unquoted) = unquote_sas_string(first_arg[0].text(source)) {
                    scan_text_macro_refs(&unquoted, state);
                }
            } else if !first_arg.is_empty() {
                state.has_dynamic_escape = true;
            }
        }
        _ => {}
    }
}

fn first_argument<'a>(tokens: &'a [&'a Token], lparen_index: usize) -> (&'a [&'a Token], usize) {
    let mut depth = 1usize;
    let mut end = tokens.len();
    let mut close = tokens.len();
    for (index, token) in tokens.iter().enumerate().skip(lparen_index + 1) {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                if depth == 1 {
                    end = index;
                    close = index;
                    break;
                }
                depth -= 1;
            }
            TokenKind::Comma if depth == 1 => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    (&tokens[lparen_index + 1..end], close)
}

fn matching_rparen(tokens: &[&Token], lparen_index: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (index, token) in tokens.iter().enumerate().skip(lparen_index + 1) {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn directly_inside_sysfunc(tokens: &[&Token], index: usize, source: &str) -> bool {
    let mut depth = 0usize;
    for prior in (0..index).rev() {
        match tokens[prior].kind {
            TokenKind::RParen => depth += 1,
            TokenKind::LParen => {
                if depth == 0 {
                    return prior > 0
                        && tokens[prior - 1].kind == TokenKind::MacroIdent
                        && matches!(
                            tokens[prior - 1]
                                .text(source)
                                .trim_start_matches('%')
                                .to_ascii_lowercase()
                                .as_str(),
                            "sysfunc" | "qsysfunc"
                        );
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    false
}

fn is_valid_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(is_ident_start) && bytes.all(is_ident_continue)
}

const BUILTIN_MACRO_NAMES: &[&str] = &[
    "macro",
    "mend",
    "let",
    "local",
    "global",
    "put",
    "if",
    "then",
    "else",
    "do",
    "to",
    "by",
    "while",
    "until",
    "end",
    "goto",
    "return",
    "abort",
    "include",
    "inc",
    "symdel",
    "display",
    "window",
    "copy",
    "syscall",
    "sysexec",
    "input",
    "list",
    "run",
    "eval",
    "sysevalf",
    "sysfunc",
    "qsysfunc",
    "str",
    "nrstr",
    "bquote",
    "nrbquote",
    "quote",
    "nrquote",
    "superq",
    "unquote",
    "scan",
    "qscan",
    "substr",
    "qsubstr",
    "upcase",
    "qupcase",
    "lowcase",
    "qlowcase",
    "length",
    "index",
    "trim",
    "qtrim",
    "left",
    "qleft",
    "cmpres",
    "qcmpres",
    "compbl",
    "qcompbl",
    "verify",
    "datatyp",
    "symexist",
    "symglobl",
    "symlocal",
    "sysget",
    "sysprod",
    "sysmacexist",
    "sysmexecname",
    "sysmexecdepth",
    "label",
];
