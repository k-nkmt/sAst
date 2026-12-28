use std::collections::HashMap;

use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, DocumentSymbol,
    GotoDefinitionResponse, Hover, HoverContents, Location, MarkupContent, MarkupKind, Position,
    Range, SymbolKind, TextEdit, Uri, WorkspaceEdit,
};
use sast_analysis::{ColumnType, SymbolOrigin};
use sast_lint::{FixMode, LintInput, RuleRegistry, apply_fixes, lint};
use sast_source::{DiagnosticOrigin, FixApplicability, LabelStyle, TextRange};
use sast_syntax::ast::ProgramItem;
use sast_syntax::{
    LexerMode, MacroDefCst, ParseOptions, ProgramItemCst, Token, TokenKind, lex, lower_program,
    parse_program_with_lexed,
};

use crate::convert::text_range_to_lsp;
use crate::state::{OpenDocument, ServerState, text_range_intersects};

pub fn document_symbols(doc: &OpenDocument) -> Vec<DocumentSymbol> {
    symbols_for_items(&doc.ast.items, &doc.source_file)
}

fn symbols_for_items(items: &[ProgramItem], file: &sast_source::SourceFile) -> Vec<DocumentSymbol> {
    let mut out = Vec::new();
    for item in items {
        let (name, detail, kind, range, selection, children) = match item {
            ProgramItem::MacroDef(macro_def) => {
                let name = macro_def.name.as_ref().map_or_else(
                    || "%macro".to_string(),
                    |name| format!("%macro {}", name.raw),
                );
                let selection = macro_def
                    .name
                    .as_ref()
                    .map_or(macro_def.span.range, |name| name.span.range);
                (
                    name,
                    Some("%macro".to_string()),
                    SymbolKind::FUNCTION,
                    macro_def.span.range,
                    selection,
                    symbols_for_items(&macro_def.body, file),
                )
            }
            ProgramItem::DataStep(data_step) => {
                let name = if data_step.outputs.is_empty() {
                    "data".to_string()
                } else if data_step.outputs.len() == 1 {
                    format!("data {}", data_step.outputs[0].name.raw)
                } else {
                    format!(
                        "data {} (+{})",
                        data_step.outputs[0].name.raw,
                        data_step.outputs.len() - 1
                    )
                };
                let selection = data_step
                    .outputs
                    .first()
                    .map_or(data_step.span.range, |output| output.span.range);
                (
                    name,
                    Some("DATA step".to_string()),
                    SymbolKind::MODULE,
                    data_step.span.range,
                    selection,
                    Vec::new(),
                )
            }
            ProgramItem::ProcStep(proc_step) => {
                let name = proc_step.name.as_ref().map_or_else(
                    || "proc".to_string(),
                    |name| format!("proc {}", name.normalized),
                );
                let selection = proc_step
                    .name
                    .as_ref()
                    .map_or(proc_step.span.range, |name| name.span.range);
                (
                    name,
                    Some("PROC step".to_string()),
                    SymbolKind::NAMESPACE,
                    proc_step.span.range,
                    selection,
                    Vec::new(),
                )
            }
            _ => continue,
        };
        if range.start <= selection.start && selection.end <= range.end {
            #[allow(deprecated)]
            out.push(DocumentSymbol {
                name,
                detail,
                kind,
                tags: None,
                deprecated: None,
                range: text_range_to_lsp(file, range),
                selection_range: text_range_to_lsp(file, selection),
                children: (!children.is_empty()).then_some(children),
            });
        }
    }
    out
}

pub fn formatting_edits(doc: &OpenDocument) -> Option<Vec<TextEdit>> {
    let formatted = sast_lint::formatter::format_program(
        doc.source_file.text(),
        &doc.parsed.cst,
        &doc.parsed.diagnostics,
        &doc.config.style,
    );
    if !formatted.changed {
        return None;
    }
    let full = TextRange::new(
        0,
        doc.source_file.text().len().min(u32::MAX as usize) as u32,
    );
    Some(vec![TextEdit::new(
        text_range_to_lsp(&doc.source_file, full),
        formatted.output,
    )])
}

pub fn code_actions(
    state: &ServerState,
    doc: &OpenDocument,
    params: &CodeActionParams,
) -> Vec<CodeActionOrCommand> {
    let requested = crate::convert::lsp_range_to_text(&doc.source_file, params.range);
    let only = params.context.only.as_deref();
    let wants_quickfix = kind_allowed(only, CodeActionKind::QUICKFIX.as_str());
    let wants_source = kind_allowed(only, CodeActionKind::SOURCE_FIX_ALL.as_str());
    let mut actions = Vec::new();

    if wants_quickfix {
        for diagnostic in &doc.lint_diagnostics {
            let Some(primary) = diagnostic
                .labels
                .iter()
                .find(|label| label.style == LabelStyle::Primary)
            else {
                continue;
            };
            if primary.span.file_id != doc.file_id
                || !text_range_intersects(primary.span.range, requested)
            {
                continue;
            }
            let lsp_diag =
                crate::convert::diagnostic_to_lsp(diagnostic, &doc.source_file, |file_id| {
                    state.file_lookup(file_id)
                });
            if diagnostic.origin == DiagnosticOrigin::Raw {
                for fix in &diagnostic.fixes {
                    if fix.applicability != FixApplicability::Safe || fix.edits.is_empty() {
                        continue;
                    }
                    let mut changes: HashMap<Uri, Vec<TextEdit>> = HashMap::new();
                    let mut valid = true;
                    for edit in &fix.edits {
                        let Some((file, uri)) = (if edit.file_id == doc.file_id {
                            Some((doc.source_file.clone(), doc.uri.clone()))
                        } else {
                            state.file_lookup(edit.file_id)
                        }) else {
                            valid = false;
                            break;
                        };
                        changes.entry(uri).or_default().push(TextEdit::new(
                            text_range_to_lsp(&file, edit.range),
                            edit.replacement.clone(),
                        ));
                    }
                    if valid {
                        actions.push(
                            CodeAction {
                                title: fix.message.clone(),
                                kind: Some(CodeActionKind::QUICKFIX),
                                diagnostics: Some(vec![lsp_diag.clone()]),
                                edit: Some(WorkspaceEdit {
                                    changes: Some(changes),
                                    document_changes: None,
                                    change_annotations: None,
                                }),
                                command: None,
                                is_preferred: Some(true),
                                disabled: None,
                                data: None,
                            }
                            .into(),
                        );
                    }
                }
            }
            if suppressible_code(diagnostic.code)
                && let Some(edit) = suppression_edit(doc, primary.span.range, diagnostic.code)
            {
                let mut changes = HashMap::new();
                changes.insert(doc.uri.clone(), vec![edit]);
                actions.push(
                    CodeAction {
                        title: format!("Disable {} for this line", diagnostic.code),
                        kind: Some(CodeActionKind::QUICKFIX),
                        diagnostics: Some(vec![lsp_diag]),
                        edit: Some(WorkspaceEdit {
                            changes: Some(changes),
                            document_changes: None,
                            change_annotations: None,
                        }),
                        command: None,
                        is_preferred: Some(false),
                        disabled: None,
                        data: None,
                    }
                    .into(),
                );
            }
        }
    }

    if wants_source && let Some(edit) = fix_all_edit(state, doc) {
        let mut changes = HashMap::new();
        changes.insert(doc.uri.clone(), vec![edit]);
        actions.push(
            CodeAction {
                title: "Fix all safe sast diagnostics".to_string(),
                kind: Some(CodeActionKind::SOURCE_FIX_ALL),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some(changes),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: None,
                disabled: None,
                data: None,
            }
            .into(),
        );
    }
    actions
}

fn kind_allowed(only: Option<&[CodeActionKind]>, kind: &str) -> bool {
    match only {
        None => true,
        Some(kinds) => kinds.iter().any(|candidate| {
            candidate.as_str() == kind || kind.starts_with(&format!("{}.", candidate.as_str()))
        }),
    }
}

fn suppressible_code(code: &str) -> bool {
    !(code.starts_with("SAS-LEX-") || code.starts_with("SAS-SYN-") || code.starts_with("SAS-MAC-"))
}

fn suppression_edit(
    doc: &OpenDocument,
    diagnostic_range: TextRange,
    code: &str,
) -> Option<TextEdit> {
    let text = doc.source_file.text();
    let line_index = doc.source_file.line_index();
    let line = line_index.utf16_position(text, diagnostic_range.start).line as usize;
    let range = line_index.line_range(text, line)?;
    let line_start = range.start as usize;
    let line_end = range.end as usize;
    let line_text = text.get(line_start..line_end)?;
    let indent: String = line_text
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(TextEdit::new(
        Range::new(Position::new(line as u32, 0), Position::new(line as u32, 0)),
        format!("{indent}/* sast-disable-next-line {code} */{newline}"),
    ))
}

fn fix_all_edit(state: &ServerState, doc: &OpenDocument) -> Option<TextEdit> {
    let has_safe_fix = doc.lint_diagnostics.iter().any(|diagnostic| {
        diagnostic.origin == DiagnosticOrigin::Raw
            && diagnostic
                .fixes
                .iter()
                .any(|fix| fix.applicability == FixApplicability::Safe && !fix.edits.is_empty())
    });
    if !has_safe_fix {
        return None;
    }
    let config = doc.config.clone();
    let workspace = state.workspace_index.clone();
    let registry = RuleRegistry::with_builtin();
    let file_id = doc.file_id;
    let lint_fn = move |source: &str| {
        let lexed = lex(file_id, source, LexerMode::Program);
        let parsed = parse_program_with_lexed(
            file_id,
            source,
            &lexed,
            ParseOptions {
                strict_macro_syntax: config.strict_macro_syntax,
            },
        );
        let ast = lower_program(&parsed.cst);
        let analysis =
            sast_analysis::analyze_program(&ast, &sast_analysis::AnalysisOptions::default());
        lint(
            LintInput {
                file_id,
                source,
                cst: &parsed.cst,
                ast: &ast,
                parse_diagnostics: &parsed.diagnostics,
                analysis: &analysis.diagnostics,
                workspace: Some(&workspace),
                lexed: Some(&lexed),
            },
            &config,
            &registry,
        )
        .diagnostics
    };
    let outcome = apply_fixes(
        doc.source_file.text(),
        file_id,
        FixMode::SafeOnly,
        10,
        lint_fn,
    );
    if outcome.output == doc.source_file.text() {
        return None;
    }
    let full = TextRange::new(
        0,
        doc.source_file.text().len().min(u32::MAX as usize) as u32,
    );
    Some(TextEdit::new(
        text_range_to_lsp(&doc.source_file, full),
        outcome.output,
    ))
}

pub fn hover(state: &ServerState, doc: &OpenDocument, position: Position) -> Option<Hover> {
    let offset = doc.source_file.offset_from_utf16(sast_source::Utf16Pos {
        line: position.line,
        col_utf16: position.character,
    });
    let (token_index, token) = token_at(&doc.lexed.tokens, offset)?;
    let source = doc.source_file.text();

    if let Some(name) = macro_name_at(&doc.lexed.tokens, token_index, source) {
        let defs = state
            .workspace_index
            .all_defs()
            .filter(|def| def.name.eq_ignore_ascii_case(&name))
            .collect::<Vec<_>>();
        if !defs.is_empty() {
            let mut markdown = String::new();
            for (index, def) in defs.iter().enumerate() {
                if index > 0 {
                    markdown.push_str("\n\n---\n\n");
                }
                let params = def
                    .params
                    .iter()
                    .map(|param| param.raw_name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                markdown.push_str("```sas\n%macro ");
                markdown.push_str(&def.raw_name);
                markdown.push('(');
                markdown.push_str(&params);
                markdown.push_str(");\n```\n");
                if !def.local_vars.is_empty() {
                    markdown.push_str("\nLocal: `");
                    markdown.push_str(
                        &def.local_vars
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("`, `"),
                    );
                    markdown.push_str("`\n");
                }
                if !def.called_macros.is_empty() {
                    markdown.push_str("\nCalls: `");
                    markdown.push_str(
                        &def.called_macros
                            .iter()
                            .map(|name| format!("%{name}"))
                            .collect::<Vec<_>>()
                            .join("`, `"),
                    );
                    markdown.push_str("`\n");
                }
                if let Some(path) = state.file_path(def.file_id) {
                    markdown.push_str("\nDefined in `");
                    markdown.push_str(&path.to_string_lossy());
                    markdown.push('`');
                }
            }
            if defs.len() > 1 {
                markdown.push_str("\n\n*multiple definitions*");
            }
            return Some(markdown_hover(markdown, token.range, doc));
        }
    }

    if token.kind == TokenKind::Ident {
        let name = token.text(source);
        for step in &doc.analysis.steps {
            if step.span.file_id == doc.file_id
                && step.span.range.contains(offset)
                && let Some(symbol) = step.symbols.get(name)
            {
                let markdown = format!(
                    "```sas\n{}\n```\n\n- origin: `{}`\n- type: `{}`\n- definitions: {}\n- reads: {}",
                    symbol.name,
                    origin_name(symbol.origin),
                    column_type_name(symbol.ty),
                    symbol.defs.len(),
                    symbol.reads.len()
                );
                return Some(markdown_hover(markdown, token.range, doc));
            }
        }
        let reference_name = dotted_identifier_at(&doc.lexed.tokens, token_index, source)
            .unwrap_or_else(|| name.to_string());
        for step in &doc.analysis.lineage.steps {
            if step.span.file_id == doc.file_id && step.span.range.contains(offset) {
                let normalized = reference_name.to_ascii_lowercase();
                let input = step.inputs.iter().any(|input| {
                    input.normalized == normalized
                        || input.raw_name.eq_ignore_ascii_case(&reference_name)
                });
                let output = step.outputs.iter().any(|output| {
                    output.normalized == normalized
                        || output.raw_name.eq_ignore_ascii_case(&reference_name)
                });
                if input || output {
                    let role = match (input, output) {
                        (true, true) => "input/output",
                        (true, false) => "input",
                        (false, true) => "output",
                        _ => "reference",
                    };
                    let markdown = format!(
                        "```sas\n{}\n```\n\nDataset lineage: **{role}** in step {}.",
                        reference_name,
                        step.step_index + 1
                    );
                    return Some(markdown_hover(markdown, token.range, doc));
                }
            }
        }
    }
    None
}

fn markdown_hover(markdown: String, range: TextRange, doc: &OpenDocument) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: markdown,
        }),
        range: Some(text_range_to_lsp(&doc.source_file, range)),
    }
}

fn origin_name(origin: SymbolOrigin) -> &'static str {
    match origin {
        SymbolOrigin::InputDataset => "input dataset",
        SymbolOrigin::Automatic => "automatic",
        SymbolOrigin::InOption => "in= option",
        SymbolOrigin::EndOption => "end= option",
        SymbolOrigin::IndsnameOption => "indsname= option",
        SymbolOrigin::Array => "array",
        SymbolOrigin::FirstLast => "first/last",
        SymbolOrigin::Assigned => "assigned",
        SymbolOrigin::Retained => "retained",
        SymbolOrigin::LoopVar => "loop variable",
        SymbolOrigin::Renamed => "renamed",
        SymbolOrigin::ReferencedOnly => "referenced only",
    }
}

fn column_type_name(ty: ColumnType) -> &'static str {
    match ty {
        ColumnType::Numeric => "numeric",
        ColumnType::Character => "character",
        ColumnType::Unknown => "unknown",
    }
}

pub fn definition(
    state: &ServerState,
    doc: &OpenDocument,
    position: Position,
) -> Option<GotoDefinitionResponse> {
    let offset = doc.source_file.offset_from_utf16(sast_source::Utf16Pos {
        line: position.line,
        col_utf16: position.character,
    });
    let (token_index, _token) = token_at(&doc.lexed.tokens, offset)?;
    let source = doc.source_file.text();
    if let Some(name) = macro_name_at(&doc.lexed.tokens, token_index, source) {
        let mut locations = Vec::new();
        for def in state
            .workspace_index
            .all_defs()
            .filter(|def| def.name.eq_ignore_ascii_case(&name))
        {
            let Some((file, uri)) = state.file_lookup(def.file_id) else {
                continue;
            };
            locations.push(Location {
                uri,
                range: text_range_to_lsp(&file, def.def_span.range),
            });
        }
        return match locations.len() {
            0 => None,
            1 => locations
                .into_iter()
                .next()
                .map(GotoDefinitionResponse::Scalar),
            _ => Some(GotoDefinitionResponse::Array(locations)),
        };
    }

    let variable = macro_variable_at(&doc.lexed.tokens, token_index, source)?;
    if let Some(macro_range) = enclosing_macro_range(&doc.parsed.cst.items, offset) {
        let defs = state.workspace_index.defs_for_file(doc.file_id);
        if let Some(def) = defs.iter().find(|def| {
            def.def_span.file_id == doc.file_id
                && ranges_overlap_or_same(def.def_span.range, macro_range)
        }) && let Some(param) = def
            .params
            .iter()
            .find(|param| param.name.eq_ignore_ascii_case(&variable))
        {
            return Some(GotoDefinitionResponse::Scalar(Location {
                uri: doc.uri.clone(),
                range: text_range_to_lsp(&doc.source_file, param.span.range),
            }));
        }
        if let Some(range) = find_macro_declaration(doc, macro_range, &variable, true)
            .or_else(|| find_macro_declaration(doc, macro_range, &variable, false))
        {
            return Some(GotoDefinitionResponse::Scalar(Location {
                uri: doc.uri.clone(),
                range: text_range_to_lsp(&doc.source_file, range),
            }));
        }
    }
    if let Some(range) = find_top_level_macro_declaration(doc, &variable) {
        return Some(GotoDefinitionResponse::Scalar(Location {
            uri: doc.uri.clone(),
            range: text_range_to_lsp(&doc.source_file, range),
        }));
    }
    None
}

fn ranges_overlap_or_same(a: TextRange, b: TextRange) -> bool {
    a.start <= b.start && b.end <= a.end
        || b.start <= a.start && a.end <= b.end
        || text_range_intersects(a, b)
}

fn token_at(tokens: &[Token], offset: u32) -> Option<(usize, &Token)> {
    tokens.iter().enumerate().find_map(|(index, token)| {
        if token.kind == TokenKind::Eof {
            return None;
        }
        if token.range.start <= offset && offset < token.range.end {
            Some((index, token))
        } else {
            None
        }
    })
}

fn macro_name_at(tokens: &[Token], index: usize, source: &str) -> Option<String> {
    let token = tokens.get(index)?;
    if token.kind == TokenKind::MacroIdent {
        let text = token.text(source);
        let name = text.strip_prefix('%')?;
        if is_macro_keyword(name) {
            return None;
        }
        return Some(name.to_string());
    }
    if token.kind == TokenKind::Ident {
        let previous = previous_significant(tokens, index)?;
        if previous.kind == TokenKind::MacroIdent
            && previous.text(source).eq_ignore_ascii_case("%macro")
        {
            return Some(token.text(source).to_string());
        }
    }
    None
}

fn is_macro_keyword(name: &str) -> bool {
    name.eq_ignore_ascii_case("macro")
        || name.eq_ignore_ascii_case("mend")
        || name.eq_ignore_ascii_case("let")
        || name.eq_ignore_ascii_case("local")
        || name.eq_ignore_ascii_case("global")
        || name.eq_ignore_ascii_case("put")
        || name.eq_ignore_ascii_case("if")
        || name.eq_ignore_ascii_case("then")
        || name.eq_ignore_ascii_case("else")
        || name.eq_ignore_ascii_case("end")
        || name.eq_ignore_ascii_case("do")
        || name.eq_ignore_ascii_case("while")
        || name.eq_ignore_ascii_case("until")
        || name.eq_ignore_ascii_case("return")
        || name.eq_ignore_ascii_case("abort")
}

fn macro_variable_at(tokens: &[Token], index: usize, source: &str) -> Option<String> {
    let token = tokens.get(index)?;
    if token.kind == TokenKind::MacroAmp {
        let mut cursor = index;
        while let Some(next) = tokens.get(cursor + 1) {
            if next.kind == TokenKind::MacroAmp && tokens[cursor].range.end == next.range.start {
                cursor += 1;
            } else {
                break;
            }
        }
        let next = tokens.get(cursor + 1)?;
        if next.kind == TokenKind::Ident && tokens[cursor].range.end == next.range.start {
            return Some(next.text(source).to_string());
        }
    }
    if token.kind == TokenKind::Ident {
        let mut cursor = index;
        while cursor > 0 {
            let previous = &tokens[cursor - 1];
            if previous.kind == TokenKind::MacroAmp
                && previous.range.end == tokens[cursor].range.start
            {
                cursor -= 1;
            } else {
                break;
            }
        }
        if cursor < index && tokens[cursor].kind == TokenKind::MacroAmp {
            return Some(token.text(source).to_string());
        }
    }
    None
}

fn dotted_identifier_at(tokens: &[Token], index: usize, source: &str) -> Option<String> {
    let token = tokens.get(index)?;
    if token.kind != TokenKind::Ident {
        return None;
    }
    let mut start = index;
    while start >= 2 {
        let dot = &tokens[start - 1];
        let ident = &tokens[start - 2];
        if dot.kind == TokenKind::Dot
            && ident.kind == TokenKind::Ident
            && ident.range.end == dot.range.start
            && dot.range.end == tokens[start].range.start
        {
            start -= 2;
        } else {
            break;
        }
    }
    let mut end = index;
    while end + 2 < tokens.len() {
        let dot = &tokens[end + 1];
        let ident = &tokens[end + 2];
        if dot.kind == TokenKind::Dot
            && ident.kind == TokenKind::Ident
            && tokens[end].range.end == dot.range.start
            && dot.range.end == ident.range.start
        {
            end += 2;
        } else {
            break;
        }
    }
    if start == end {
        return None;
    }
    let range = TextRange::new(tokens[start].range.start, tokens[end].range.end);
    Some(range.slice(source).to_string())
}

fn previous_significant(tokens: &[Token], index: usize) -> Option<&Token> {
    if index == 0 {
        return None;
    }
    let token = &tokens[index - 1];
    (token.kind != TokenKind::Eof).then_some(token)
}

fn collect_macro_defs<'a>(items: &'a [ProgramItemCst], out: &mut Vec<&'a MacroDefCst>) {
    for item in items {
        if let ProgramItemCst::MacroDef(def) = item {
            out.push(def);
            collect_macro_defs(&def.body, out);
        }
    }
}

fn macro_def_range(def: &MacroDefCst) -> Option<TextRange> {
    Some(TextRange::new(
        def.tokens.first()?.full_range().start,
        def.tokens.last()?.full_range().end,
    ))
}

fn enclosing_macro_range(items: &[ProgramItemCst], offset: u32) -> Option<TextRange> {
    let mut defs = Vec::new();
    collect_macro_defs(items, &mut defs);
    defs.iter()
        .filter_map(|def| macro_def_range(def))
        .filter(|range| range.contains(offset))
        .min_by_key(|range| range.len())
}

fn find_macro_declaration(
    doc: &OpenDocument,
    macro_range: TextRange,
    variable: &str,
    locals_only: bool,
) -> Option<TextRange> {
    let source = doc.source_file.text();
    let tokens = &doc.lexed.tokens;
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::MacroIdent || !macro_range.contains(token.range.start) {
            continue;
        }
        let directive = token.text(source);
        let local = directive.eq_ignore_ascii_case("%local");
        let is_let = directive.eq_ignore_ascii_case("%let");
        let is_global = directive.eq_ignore_ascii_case("%global");
        let matches_directive = if locals_only {
            local
        } else {
            is_let || is_global
        };
        if !matches_directive {
            continue;
        }
        if is_let {
            if let Some(next) = tokens.get(index + 1)
                && next.kind == TokenKind::Ident
                && next.text(source).eq_ignore_ascii_case(variable)
                && tokens
                    .get(index + 2)
                    .is_some_and(|after| after.kind == TokenKind::Eq)
            {
                return Some(next.range);
            }
            continue;
        }
        for next in tokens.iter().skip(index + 1) {
            if next.kind == TokenKind::Semi || next.kind == TokenKind::Eof {
                break;
            }
            if next.kind == TokenKind::Ident && next.text(source).eq_ignore_ascii_case(variable) {
                return Some(next.range);
            }
        }
    }
    None
}

fn find_top_level_macro_declaration(doc: &OpenDocument, variable: &str) -> Option<TextRange> {
    let source = doc.source_file.text();
    let tokens = &doc.lexed.tokens;
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::MacroIdent {
            continue;
        }
        let directive = token.text(source);
        if !(directive.eq_ignore_ascii_case("%let") || directive.eq_ignore_ascii_case("%global")) {
            continue;
        }
        if enclosing_macro_range(&doc.parsed.cst.items, token.range.start).is_some() {
            continue;
        }
        if let Some(next) = tokens.get(index + 1)
            && next.kind == TokenKind::Ident
            && next.text(source).eq_ignore_ascii_case(variable)
        {
            return Some(next.range);
        }
    }
    None
}
