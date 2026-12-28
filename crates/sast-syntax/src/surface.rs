use crate::cst::{
    DataStepCst, MacroDefCst, MacroDirectiveCst, MacroStmtCst, ProcStepCst, ProgramCst,
    ProgramItemCst, StmtCst,
};
use crate::token::{Token, TokenKind};

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DataStepSurface {
    pub keyword: String,
    pub header: String,
    pub terminator: Option<String>,
    pub body: Vec<StmtSurface>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ProcStepSurface {
    pub keyword: String,
    pub header: String,
    pub terminator: Option<String>,
    pub body: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MacroDefSurface {
    pub keyword: String,
    pub header: String,
    pub terminator: Option<String>,
    pub body: Vec<ItemSurface>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ItemSurface {
    DataStep(DataStepSurface),
    ProcStep(ProcStepSurface),
    MacroDef(MacroDefSurface),
    Other {
        keyword: Option<String>,
        text: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct StmtSurface {
    pub keyword: Option<String>,
    pub text: String,
    pub header: Option<String>,
    pub terminator: Option<String>,
    pub then_branch: Option<Box<StmtSurface>>,
    pub else_branch: Option<Box<StmtSurface>>,
    pub body: Vec<StmtSurface>,
    pub when_branches: Vec<Option<StmtSurface>>,
    pub otherwise_branch: Option<Box<StmtSurface>>,
}

pub fn extract_program_surfaces(cst: &ProgramCst) -> Vec<ItemSurface> {
    cst.items
        .iter()
        .map(|item| extract_item_surface(item, &cst.source))
        .collect()
}

fn extract_item_surface(item: &ProgramItemCst, source: &str) -> ItemSurface {
    match item {
        ProgramItemCst::DataStep(node) => ItemSurface::DataStep(extract_data_step(node, source)),
        ProgramItemCst::ProcStep(node) => ItemSurface::ProcStep(extract_proc_step(node, source)),
        ProgramItemCst::MacroDef(node) => ItemSurface::MacroDef(extract_macro_def(node, source)),
        ProgramItemCst::MacroStmt(node) => {
            let directive = macro_directive(node);
            ItemSurface::Other {
                keyword: Some(token_text(&directive.macro_token, source)),
                text: slice_tokens(&directive.tokens, source),
            }
        }
        ProgramItemCst::GlobalStmt(node) => ItemSurface::Other {
            keyword: first_ident_text(&node.tokens, source),
            text: slice_tokens(&node.tokens, source),
        },
        ProgramItemCst::Empty(token) => ItemSurface::Other {
            keyword: None,
            text: token_text(token, source),
        },
        ProgramItemCst::Error(node) => ItemSurface::Other {
            keyword: None,
            text: slice_tokens(&node.tokens, source),
        },
    }
}

fn extract_data_step(node: &DataStepCst, source: &str) -> DataStepSurface {
    let header_end = node
        .header_semi
        .as_ref()
        .map(|token| token.range.end)
        .or_else(|| {
            node.datasets
                .last()
                .and_then(|dataset| dataset.tokens.last())
                .map(|token| token.range.end)
        });
    let header_end = header_end.unwrap_or(node.data_kw.range.end);
    let terminator = node.run_kw.as_ref().map(|run_kw| {
        let end = node
            .run_semi
            .as_ref()
            .map_or(run_kw.range.end, |token| token.range.end);
        slice_source(source, run_kw.range.start, end)
    });
    DataStepSurface {
        keyword: token_text(&node.data_kw, source),
        header: slice_source(source, node.data_kw.range.start, header_end),
        terminator,
        body: node
            .body
            .iter()
            .map(|stmt| extract_stmt_surface(stmt, source))
            .collect(),
    }
}

fn extract_proc_step(node: &ProcStepCst, source: &str) -> ProcStepSurface {
    let header_end = node
        .header_semi
        .as_ref()
        .map(|token| token.range.end)
        .or_else(|| node.header_tokens.last().map(|token| token.range.end))
        .or_else(|| node.name.as_ref().map(|token| token.range.end))
        .unwrap_or(node.proc_kw.range.end);
    let terminator = node.terminator.as_ref().map(|terminator| {
        let end = terminator
            .semi
            .as_ref()
            .map_or(terminator.keyword.range.end, |token| token.range.end);
        slice_source(source, terminator.keyword.range.start, end)
    });
    let body = match &node.body {
        crate::cst::ProcBodyCst::Generic(stmts) => stmts
            .iter()
            .map(|stmt| slice_tokens(&stmt.tokens, source))
            .collect(),
        crate::cst::ProcBodyCst::Sql(stmts) => stmts
            .iter()
            .map(|stmt| slice_tokens(stmt.tokens(), source))
            .collect(),
    };
    ProcStepSurface {
        keyword: token_text(&node.proc_kw, source),
        header: slice_source(source, node.proc_kw.range.start, header_end),
        terminator,
        body,
    }
}

fn extract_macro_def(node: &MacroDefCst, source: &str) -> MacroDefSurface {
    let header_end = node
        .header_semi
        .as_ref()
        .map(|token| token.range.end)
        .or_else(|| node.header_tokens.last().map(|token| token.range.end))
        .or_else(|| node.name.as_ref().map(|token| token.range.end))
        .unwrap_or(node.macro_kw.range.end);
    let terminator = node.mend_kw.as_ref().map(|mend_kw| {
        let end = node
            .mend_semi
            .as_ref()
            .map(|token| token.range.end)
            .or_else(|| node.mend_name.as_ref().map(|token| token.range.end))
            .unwrap_or(mend_kw.range.end);
        slice_source(source, mend_kw.range.start, end)
    });
    MacroDefSurface {
        keyword: token_text(&node.macro_kw, source),
        header: slice_source(source, node.macro_kw.range.start, header_end),
        terminator,
        body: node
            .body
            .iter()
            .map(|item| extract_item_surface(item, source))
            .collect(),
    }
}

fn extract_stmt_surface(stmt: &StmtCst, source: &str) -> StmtSurface {
    let mut surface = StmtSurface {
        keyword: stmt_keyword(stmt, source),
        text: slice_tokens(stmt_tokens(stmt), source),
        header: None,
        terminator: None,
        then_branch: None,
        else_branch: None,
        body: Vec::new(),
        when_branches: Vec::new(),
        otherwise_branch: None,
    };

    match stmt {
        StmtCst::If(node) => {
            surface.then_branch = node
                .then_branch
                .as_ref()
                .map(|branch| Box::new(extract_stmt_surface(branch, source)));
            surface.else_branch = node
                .else_branch
                .as_ref()
                .map(|branch| Box::new(extract_stmt_surface(branch, source)));
        }
        StmtCst::Do(node) => {
            let header_end = node
                .header_semi
                .as_ref()
                .map(|token| token.range.end)
                .unwrap_or_else(|| fallback_do_header_end(node));
            surface.header = Some(slice_source(source, node.do_kw.range.start, header_end));
            surface.terminator = node.end_kw.as_ref().map(|end_kw| {
                let end = node
                    .end_semi
                    .as_ref()
                    .map_or(end_kw.range.end, |token| token.range.end);
                slice_source(source, end_kw.range.start, end)
            });
            surface.body = node
                .body
                .iter()
                .map(|stmt| extract_stmt_surface(stmt, source))
                .collect();
        }
        StmtCst::Select(node) => {
            surface.header = node
                .header_semi
                .as_ref()
                .map(|semi| slice_source(source, node.select_kw.range.start, semi.range.end));
            surface.terminator = node.end_kw.as_ref().map(|end_kw| {
                let end = node
                    .end_semi
                    .as_ref()
                    .map_or(end_kw.range.end, |token| token.range.end);
                slice_source(source, end_kw.range.start, end)
            });
            surface.when_branches = node
                .when_clauses
                .iter()
                .map(|clause| {
                    clause
                        .stmt
                        .as_ref()
                        .map(|stmt| extract_stmt_surface(stmt, source))
                })
                .collect();
            surface.otherwise_branch = node.otherwise.as_ref().and_then(|otherwise| {
                otherwise
                    .stmt
                    .as_ref()
                    .map(|stmt| Box::new(extract_stmt_surface(stmt, source)))
            });
        }
        _ => {}
    }
    surface
}

fn fallback_do_header_end(node: &crate::cst::DoStmtCst) -> u32 {
    let boundary = node
        .body
        .first()
        .and_then(|stmt| stmt_tokens(stmt).first())
        .map(|token| token.range.start)
        .or_else(|| node.end_kw.as_ref().map(|token| token.range.start))
        .unwrap_or_else(|| {
            node.tokens
                .last()
                .map_or(node.do_kw.range.end, |token| token.range.end)
        });
    node.tokens
        .iter()
        .rfind(|token| token.range.start >= node.do_kw.range.end && token.range.end <= boundary)
        .map_or(node.do_kw.range.end, |token| token.range.end)
}

fn stmt_keyword(stmt: &StmtCst, source: &str) -> Option<String> {
    match stmt {
        StmtCst::Assign(_) | StmtCst::Sum(_) | StmtCst::Empty(_) | StmtCst::Error(_) => None,
        StmtCst::SubsettingIf(node) => Some(token_text(&node.if_kw, source)),
        StmtCst::If(node) => Some(token_text(&node.if_kw, source)),
        StmtCst::Do(node) => Some(token_text(&node.do_kw, source)),
        StmtCst::Select(node) => Some(token_text(&node.select_kw, source)),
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
        | StmtCst::Infile(node) => Some(token_text(&node.keyword, source)),
        StmtCst::Set(node) | StmtCst::Merge(node) | StmtCst::Modify(node) => {
            Some(token_text(&node.keyword, source))
        }
        StmtCst::Where(node) => Some(token_text(&node.where_kw, source)),
        StmtCst::Output(node) => Some(token_text(&node.keyword, source)),
        StmtCst::Retain(node) => Some(token_text(&node.retain_kw, source)),
        StmtCst::Format(node) | StmtCst::Informat(node) => Some(token_text(&node.keyword, source)),
        StmtCst::Call(node) => Some(token_text(&node.call_kw, source)),
        StmtCst::Datalines(node) => Some(token_text(&node.keyword, source)),
        StmtCst::Macro(node) => Some(token_text(&macro_directive(node).macro_token, source)),
        StmtCst::MacroDef(node) => Some(token_text(&node.macro_kw, source)),
        StmtCst::Generic(node) => first_ident_text(&node.tokens, source),
    }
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
        StmtCst::Macro(node) => &macro_directive(node).tokens,
        StmtCst::MacroDef(node) => &node.tokens,
        StmtCst::Empty(token) => std::slice::from_ref(token),
        StmtCst::Generic(node) => &node.tokens,
        StmtCst::Error(node) => &node.tokens,
    }
}

fn macro_directive(stmt: &MacroStmtCst) -> &MacroDirectiveCst {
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

fn first_ident_text(tokens: &[Token], source: &str) -> Option<String> {
    tokens
        .first()
        .filter(|token| token.kind == TokenKind::Ident)
        .map(|token| token_text(token, source))
}

fn slice_tokens(tokens: &[Token], source: &str) -> String {
    let Some(first) = tokens.first() else {
        return String::new();
    };
    let Some(last) = tokens.last() else {
        return String::new();
    };
    slice_source(source, first.range.start, last.range.end)
}

fn token_text(token: &Token, source: &str) -> String {
    slice_source(source, token.range.start, token.range.end)
}

fn slice_source(source: &str, start: u32, end: u32) -> String {
    source
        .get(start as usize..end as usize)
        .unwrap_or_default()
        .to_string()
}
