use std::sync::Arc;

use sast_source::{FileId, TextRange};

use crate::token::Token;

#[cfg(feature = "serde")]
fn serialize_arc_str<S: serde::Serializer>(
    value: &Arc<str>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(value)
}

#[derive(Clone, Debug)]
pub struct ParseResult<T> {
    pub cst: T,
    pub diagnostics: Vec<sast_source::Diagnostic>,
}

impl<T> ParseResult<T> {
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(sast_source::Diagnostic::is_error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &sast_source::Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is_error())
    }

    pub fn into_ok_or_errors(self) -> Result<T, Vec<sast_source::Diagnostic>> {
        if self.has_errors() {
            Err(self.diagnostics)
        } else {
            Ok(self.cst)
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ExprRootCst {
    pub file_id: FileId,
    #[cfg_attr(feature = "serde", serde(serialize_with = "serialize_arc_str"))]
    pub source: Arc<str>,
    pub expr: ExprCst,
    pub trailing_tokens: Vec<Token>,
    pub eof: Token,
}

impl ExprRootCst {
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.expr.write_lossless(&self.source, &mut out);
        for token in &self.trailing_tokens {
            token.write_lossless(&self.source, &mut out);
        }
        self.eof.write_lossless(&self.source, &mut out);
        out
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct NameCst {
    pub parts: Vec<NamePartCst>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum NamePartCst {
    Ident(Token),
    Dot(Token),
    MacroVar(MacroVarRefCst),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MacroVarRefCst {
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MacroCallCst {
    pub name: Token,
    pub lparen: Option<Token>,
    pub raw_tokens: Vec<Token>,
    pub rparen: Option<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct FormatLiteralCst {
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SeparatedItem<T> {
    pub item: T,
    pub separator: Option<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct WhenExprClauseCst {
    pub when_kw: Token,
    pub condition: ExprCst,
    pub then_kw: Option<Token>,
    pub value: ExprCst,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ElseExprClauseCst {
    pub else_kw: Token,
    pub value: Box<ExprCst>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ExprCst {
    Omitted(TextRange),
    Literal(Token),
    FormatLiteral(FormatLiteralCst),
    Name(NameCst),
    MacroCall(MacroCallCst),
    Paren {
        lparen: Token,
        expr: Box<ExprCst>,
        rparen: Option<Token>,
    },
    Unary {
        op: Token,
        operand: Box<ExprCst>,
    },
    Binary {
        lhs: Box<ExprCst>,
        not_kw: Option<Token>,
        op: Token,
        colon: Option<Token>,
        rhs: Box<ExprCst>,
    },
    Between {
        lhs: Box<ExprCst>,
        not_kw: Option<Token>,
        between_kw: Token,
        low: Box<ExprCst>,
        and_kw: Option<Token>,
        high: Box<ExprCst>,
    },
    Calculated {
        calculated_kw: Token,
        name: NameCst,
    },
    Wildcard(Token),
    Distinct {
        distinct_kw: Token,
        expr: Box<ExprCst>,
    },
    In {
        lhs: Box<ExprCst>,
        not_kw: Option<Token>,
        in_kw: Token,
        colon: Option<Token>,
        lparen: Token,
        items: Vec<SeparatedItem<ExprCst>>,
        rparen: Option<Token>,
    },
    IsNull {
        lhs: Box<ExprCst>,
        is_kw: Token,
        not_kw: Option<Token>,
        target_kw: Token,
    },
    Case {
        case_kw: Token,
        operand: Option<Box<ExprCst>>,
        when_clauses: Vec<WhenExprClauseCst>,
        else_clause: Option<ElseExprClauseCst>,
        end_kw: Option<Token>,
    },
    Call {
        callee: NameCst,
        lparen: Token,
        args: Vec<SeparatedItem<ExprCst>>,
        rparen: Option<Token>,
    },
    Subscript {
        target: NameCst,
        open: Token,
        indices: Vec<SeparatedItem<ExprCst>>,
        close: Option<Token>,
    },
    Subquery {
        query: Box<SqlQueryCst>,
        tokens: Vec<Token>,
    },
    Exists {
        negated: bool,
        query: Box<SqlQueryCst>,
        tokens: Vec<Token>,
    },
    NamedArg {
        name: Token,
        colon: Token,
        value: Box<ExprCst>,
    },
    OfVarList {
        tokens: Vec<Token>,
    },
    Error {
        tokens: Vec<Token>,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlStmtCst {
    CreateTable {
        target: DatasetRefCst,
        kind: SqlCreateKindCst,
        tokens: Vec<Token>,
    },
    CreateView {
        target: DatasetRefCst,
        query: SqlQueryCst,
        tokens: Vec<Token>,
    },
    CreateIndex {
        unique: bool,
        name: Token,
        table: DatasetRefCst,
        columns: Vec<Token>,
        tokens: Vec<Token>,
    },
    Select {
        query: SqlQueryCst,
        tokens: Vec<Token>,
    },
    Insert {
        target: DatasetRefCst,
        columns: Vec<Token>,
        source: SqlInsertSourceCst,
        tokens: Vec<Token>,
    },
    Update {
        target: DatasetRefCst,
        alias: Option<Token>,
        assignments: Vec<SqlAssignmentCst>,
        where_clause: Option<ExprCst>,
        tokens: Vec<Token>,
    },
    Delete {
        target: DatasetRefCst,
        alias: Option<Token>,
        where_clause: Option<ExprCst>,
        tokens: Vec<Token>,
    },
    Drop {
        object_kind: Token,
        targets: Vec<NameCst>,
        tokens: Vec<Token>,
    },
    AlterTable {
        target: DatasetRefCst,
        tokens: Vec<Token>,
    },
    Reset {
        tokens: Vec<Token>,
    },
    Describe {
        tokens: Vec<Token>,
    },
    Validate {
        query: Option<SqlQueryCst>,
        tokens: Vec<Token>,
    },
    Connect {
        dbms: Option<Token>,
        alias: Option<Token>,
        tokens: Vec<Token>,
    },
    Execute {
        by_alias: Option<Token>,
        tokens: Vec<Token>,
    },
    Disconnect {
        alias: Option<Token>,
        tokens: Vec<Token>,
    },
    Macro {
        stmt: MacroStmtCst,
        tokens: Vec<Token>,
    },
    Empty {
        tokens: Vec<Token>,
    },
    Generic {
        keyword: Option<Token>,
        tokens: Vec<Token>,
    },
    Error {
        tokens: Vec<Token>,
    },
}

impl SqlStmtCst {
    pub fn tokens(&self) -> &[Token] {
        match self {
            Self::CreateTable { tokens, .. }
            | Self::CreateView { tokens, .. }
            | Self::CreateIndex { tokens, .. }
            | Self::Select { tokens, .. }
            | Self::Insert { tokens, .. }
            | Self::Update { tokens, .. }
            | Self::Delete { tokens, .. }
            | Self::Drop { tokens, .. }
            | Self::AlterTable { tokens, .. }
            | Self::Reset { tokens }
            | Self::Describe { tokens }
            | Self::Validate { tokens, .. }
            | Self::Connect { tokens, .. }
            | Self::Execute { tokens, .. }
            | Self::Disconnect { tokens, .. }
            | Self::Macro { tokens, .. }
            | Self::Empty { tokens }
            | Self::Generic { tokens, .. }
            | Self::Error { tokens } => tokens,
        }
    }

    pub fn text(&self, source: &str) -> String {
        let mut out = String::new();
        self.write_lossless(source, &mut out);
        out
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum SqlCreateKindCst {
    AsQuery {
        query: SqlQueryCst,
        tokens: Vec<Token>,
    },
    Columns {
        columns: Vec<SqlColumnDefCst>,
        tokens: Vec<Token>,
    },
    Like {
        dataset: DatasetRefCst,
        tokens: Vec<Token>,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlColumnDefCst {
    pub name: Token,
    pub type_tokens: Vec<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum SqlInsertSourceCst {
    Query {
        query: SqlQueryCst,
        tokens: Vec<Token>,
    },
    Values {
        rows: Vec<Vec<ExprCst>>,
        tokens: Vec<Token>,
    },
    SetClauses {
        assignments: Vec<SqlAssignmentCst>,
        tokens: Vec<Token>,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlAssignmentCst {
    pub target: NameCst,
    pub value: ExprCst,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlQueryCst {
    pub body: SqlQueryBodyCst,
    pub order_by: Vec<SqlOrderByItemCst>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum SqlQueryBodyCst {
    Select(SqlSelectCst),
    SetOp {
        op: Token,
        outer_kw: Option<Token>,
        all_kw: Option<Token>,
        corr_kw: Option<Token>,
        left: Box<SqlQueryBodyCst>,
        right: Box<SqlQueryBodyCst>,
        tokens: Vec<Token>,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlSelectCst {
    pub distinct_kw: Option<Token>,
    pub items: Vec<SqlSelectItemCst>,
    pub into: Vec<SqlIntoTargetCst>,
    pub from: Vec<SqlTableRefCst>,
    pub where_clause: Option<ExprCst>,
    pub group_by: Vec<ExprCst>,
    pub having: Option<ExprCst>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum SqlSelectItemCst {
    Wildcard {
        qualifier: Option<NameCst>,
        tokens: Vec<Token>,
    },
    Expr {
        expr: ExprCst,
        alias: Option<Token>,
        modifiers: Vec<Vec<Token>>,
        tokens: Vec<Token>,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlIntoTargetCst {
    pub name: Token,
    pub range_end: Option<Token>,
    pub separated_by_tokens: Vec<Token>,
    pub trimmed: bool,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlTableRefCst {
    Table {
        dataset: DatasetRefCst,
        alias: Option<Token>,
        tokens: Vec<Token>,
    },
    Subquery {
        query: Box<SqlQueryCst>,
        alias: Option<Token>,
        tokens: Vec<Token>,
    },
    Connection {
        dbms_or_alias: Option<Token>,
        alias: Option<Token>,
        tokens: Vec<Token>,
    },
    Join {
        left: Box<SqlTableRefCst>,
        kind: SqlJoinKindCst,
        right: Box<SqlTableRefCst>,
        on: Option<ExprCst>,
        tokens: Vec<Token>,
    },
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlJoinKindCst {
    Inner,
    Left,
    Right,
    Full,
    Cross,
    Natural,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlOrderByItemCst {
    pub expr: ExprCst,
    pub descending: bool,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ProgramCst {
    pub file_id: FileId,
    #[cfg_attr(feature = "serde", serde(serialize_with = "serialize_arc_str"))]
    pub source: Arc<str>,
    pub items: Vec<ProgramItemCst>,
    pub eof: Token,
}

impl ProgramCst {
    pub fn text(&self) -> String {
        let mut out = String::new();
        for item in &self.items {
            item.write_lossless(&self.source, &mut out);
        }
        self.eof.write_lossless(&self.source, &mut out);
        out
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ProgramItemCst {
    DataStep(DataStepCst),
    ProcStep(ProcStepCst),
    MacroDef(MacroDefCst),
    MacroStmt(MacroStmtCst),
    GlobalStmt(GenericStmtCst),
    Empty(Token),
    Error(ErrorNodeCst),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DataStepCst {
    pub data_kw: Token,
    pub datasets: Vec<DatasetRefCst>,
    pub header_semi: Option<Token>,
    pub body: Vec<StmtCst>,
    pub run_kw: Option<Token>,
    pub run_semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DatasetRefCst {
    pub name: NameCst,
    pub options: Option<DatasetOptionsCst>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum DatasetListItemCst {
    Ref(DatasetRefCst),
    NumberedRange {
        start: DatasetRefCst,
        minus: Token,
        end: Option<DatasetRefCst>,
        tokens: Vec<Token>,
    },
    Prefix {
        dataset: DatasetRefCst,
        colon: Token,
        tokens: Vec<Token>,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum VarListItemCst {
    Single(NameCst),
    NumberedRange {
        start: NameCst,
        minus: Token,
        end: Option<NameCst>,
        tokens: Vec<Token>,
    },
    NameRange {
        start: NameCst,
        first_minus: Token,
        type_filter: Option<Token>,
        second_minus: Option<Token>,
        end: Option<NameCst>,
        tokens: Vec<Token>,
    },
    Prefix {
        prefix: NameCst,
        colon: Token,
        tokens: Vec<Token>,
    },
    Special(Token),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DatasetOptionsCst {
    pub lparen: Token,
    pub options: Vec<DatasetOptionCst>,
    pub rparen: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DatasetOptionCst {
    pub name: Token,
    pub eq: Option<Token>,
    pub where_expr: Option<ExprCst>,
    pub value_tokens: Vec<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum StmtCst {
    Assign(AssignStmtCst),
    Sum(SumStmtCst),
    SubsettingIf(SubsettingIfStmtCst),
    If(IfStmtCst),
    Do(DoStmtCst),
    Select(SelectStmtCst),
    Leave(SimpleStmtCst),
    Continue(SimpleStmtCst),
    Set(DatasetIoStmtCst),
    Merge(DatasetIoStmtCst),
    Modify(DatasetIoStmtCst),
    Where(WhereStmtCst),
    By(SimpleStmtCst),
    Output(OutputStmtCst),
    Delete(SimpleStmtCst),
    Stop(SimpleStmtCst),
    Abort(SimpleStmtCst),
    Goto(SimpleStmtCst),
    Link(SimpleStmtCst),
    Return(SimpleStmtCst),
    Replace(SimpleStmtCst),
    Remove(SimpleStmtCst),
    ErrorStmt(SimpleStmtCst),
    List(SimpleStmtCst),
    Lostcard(SimpleStmtCst),
    Run(SimpleStmtCst),
    Keep(SimpleStmtCst),
    Drop(SimpleStmtCst),
    Rename(SimpleStmtCst),
    Retain(RetainStmtCst),
    Array(SimpleStmtCst),
    Label(SimpleStmtCst),
    Format(FormatStmtCst),
    Informat(FormatStmtCst),
    Length(SimpleStmtCst),
    Attrib(SimpleStmtCst),
    Call(CallStmtCst),
    Input(SimpleStmtCst),
    Put(SimpleStmtCst),
    File(SimpleStmtCst),
    Infile(SimpleStmtCst),
    Datalines(DatalinesStmtCst),
    Macro(MacroStmtCst),
    MacroDef(MacroDefCst),
    Empty(Token),
    Generic(GenericStmtCst),
    Error(ErrorNodeCst),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct AssignStmtCst {
    pub target: ExprCst,
    pub eq: Token,
    pub value: ExprCst,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SumStmtCst {
    pub target: ExprCst,
    pub plus: Token,
    pub value: ExprCst,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SubsettingIfStmtCst {
    pub if_kw: Token,
    pub condition: ExprCst,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct IfStmtCst {
    pub if_kw: Token,
    pub condition: ExprCst,
    pub then_kw: Option<Token>,
    pub then_branch: Option<Box<StmtCst>>,
    pub else_kw: Option<Token>,
    pub else_branch: Option<Box<StmtCst>>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DoStmtCst {
    pub do_kw: Token,
    pub kind: DoKindCst,
    pub header_semi: Option<Token>,
    pub body: Vec<StmtCst>,
    pub end_kw: Option<Token>,
    pub end_semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum DoKindCst {
    Block,
    Iterative {
        var: NameCst,
        eq: Token,
        start: ExprCst,
        to_kw: Option<Token>,
        stop: Option<ExprCst>,
        by_kw: Option<Token>,
        step: Option<ExprCst>,
        loop_cond: Option<DoLoopConditionCst>,
    },
    ValueList {
        var: NameCst,
        eq: Token,
        items: Vec<DoValueItemCst>,
    },
    Over {
        over_kw: Token,
        array: NameCst,
    },
    While {
        while_kw: Token,
        condition: ExprCst,
    },
    Until {
        until_kw: Token,
        condition: ExprCst,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DoValueItemCst {
    pub start: ExprCst,
    pub to_kw: Option<Token>,
    pub stop: Option<ExprCst>,
    pub by_kw: Option<Token>,
    pub step: Option<ExprCst>,
    pub loop_cond: Option<DoLoopConditionCst>,
    pub separator: Option<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DoLoopConditionCst {
    pub kw: Token,
    pub condition: ExprCst,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SelectStmtCst {
    pub select_kw: Token,
    pub expr: Option<ExprCst>,
    pub header_semi: Option<Token>,
    pub when_clauses: Vec<WhenStmtClauseCst>,
    pub otherwise: Option<OtherwiseStmtClauseCst>,
    pub end_kw: Option<Token>,
    pub end_semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct WhenStmtClauseCst {
    pub when_kw: Token,
    pub lparen: Option<Token>,
    pub conditions: Vec<SeparatedItem<ExprCst>>,
    pub rparen: Option<Token>,
    pub stmt: Option<Box<StmtCst>>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct OtherwiseStmtClauseCst {
    pub otherwise_kw: Token,
    pub stmt: Option<Box<StmtCst>>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SimpleStmtCst {
    pub keyword: Token,
    pub semi: Option<Token>,
    pub var_items: Vec<VarListItemCst>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct OutputStmtCst {
    pub keyword: Token,
    pub targets: Vec<DatasetRefCst>,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DatasetIoStmtCst {
    pub keyword: Token,
    pub datasets: Vec<DatasetListItemCst>,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct WhereStmtCst {
    pub where_kw: Token,
    pub condition: ExprCst,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct CallStmtCst {
    pub call_kw: Token,
    pub routine: NameCst,
    pub lparen: Option<Token>,
    pub args: Vec<SeparatedItem<ExprCst>>,
    pub rparen: Option<Token>,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum RetainElementCst {
    Var(NameCst),
    VarListItem(VarListItemCst),
    InitValue(Token),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct RetainStmtCst {
    pub retain_kw: Token,
    pub elements: Vec<RetainElementCst>,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct FormatStmtCst {
    pub keyword: Token,
    pub formats: Vec<FormatLiteralCst>,
    pub semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DatalinesStmtCst {
    pub keyword: Token,
    pub header_semi: Option<Token>,
    pub payload: Option<Token>,
    pub terminator_semis: Vec<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ProcStepCst {
    pub proc_kw: Token,
    pub name: Option<Token>,
    pub header_tokens: Vec<Token>,
    pub header_semi: Option<Token>,
    pub body: ProcBodyCst,
    pub terminator: Option<ProcTerminatorCst>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ProcBodyCst {
    Generic(Vec<GenericStmtCst>),
    Sql(Vec<SqlStmtCst>),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ProcTerminatorCst {
    pub keyword: Token,
    pub semi: Option<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MacroDefCst {
    pub macro_kw: Token,
    pub name: Option<Token>,
    pub header_tokens: Vec<Token>,
    pub header_semi: Option<Token>,
    pub body: Vec<ProgramItemCst>,
    pub mend_kw: Option<Token>,
    pub mend_name: Option<Token>,
    pub mend_semi: Option<Token>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum MacroStmtCst {
    Let(MacroDirectiveCst),
    Put(MacroDirectiveCst),
    Local(MacroDirectiveCst),
    Global(MacroDirectiveCst),
    Call(MacroDirectiveCst),
    Directive(MacroDirectiveCst),
    Generic(MacroDirectiveCst),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MacroDirectiveCst {
    pub macro_token: Token,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct GenericStmtCst {
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ErrorNodeCst {
    pub tokens: Vec<Token>,
}

pub(crate) trait WriteLossless {
    fn write_lossless(&self, source: &str, out: &mut String);
}

impl WriteLossless for Token {
    fn write_lossless(&self, source: &str, out: &mut String) {
        Token::write_lossless(self, source, out);
    }
}

impl WriteLossless for NameCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        for part in &self.parts {
            part.write_lossless(source, out);
        }
    }
}

impl WriteLossless for NamePartCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Ident(token) | Self::Dot(token) => token.write_lossless(source, out),
            Self::MacroVar(macro_var) => macro_var.write_lossless(source, out),
        }
    }
}

impl WriteLossless for MacroVarRefCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        for token in &self.tokens {
            token.write_lossless(source, out);
        }
    }
}

impl WriteLossless for MacroCallCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        self.name.write_lossless(source, out);
        if let Some(lparen) = &self.lparen {
            lparen.write_lossless(source, out);
        }
        for token in &self.raw_tokens {
            token.write_lossless(source, out);
        }
        if let Some(rparen) = &self.rparen {
            rparen.write_lossless(source, out);
        }
    }
}

impl WriteLossless for FormatLiteralCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        for token in &self.tokens {
            token.write_lossless(source, out);
        }
    }
}

impl<T: WriteLossless> WriteLossless for SeparatedItem<T> {
    fn write_lossless(&self, source: &str, out: &mut String) {
        self.item.write_lossless(source, out);
        if let Some(separator) = &self.separator {
            separator.write_lossless(source, out);
        }
    }
}

impl WriteLossless for WhenExprClauseCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        self.when_kw.write_lossless(source, out);
        self.condition.write_lossless(source, out);
        if let Some(then_kw) = &self.then_kw {
            then_kw.write_lossless(source, out);
        }
        self.value.write_lossless(source, out);
    }
}

impl WriteLossless for ElseExprClauseCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        self.else_kw.write_lossless(source, out);
        self.value.write_lossless(source, out);
    }
}

impl WriteLossless for ExprCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Omitted(_) => {}
            Self::Literal(token) => token.write_lossless(source, out),
            Self::FormatLiteral(format) => format.write_lossless(source, out),
            Self::Name(name) => name.write_lossless(source, out),
            Self::MacroCall(call) => call.write_lossless(source, out),
            Self::Paren {
                lparen,
                expr,
                rparen,
            } => {
                lparen.write_lossless(source, out);
                expr.write_lossless(source, out);
                if let Some(rparen) = rparen {
                    rparen.write_lossless(source, out);
                }
            }
            Self::Unary { op, operand } => {
                op.write_lossless(source, out);
                operand.write_lossless(source, out);
            }
            Self::Binary {
                lhs,
                not_kw,
                op,
                colon,
                rhs,
            } => {
                lhs.write_lossless(source, out);
                if let Some(not_kw) = not_kw {
                    not_kw.write_lossless(source, out);
                }
                op.write_lossless(source, out);
                if let Some(colon) = colon {
                    colon.write_lossless(source, out);
                }
                rhs.write_lossless(source, out);
            }
            Self::Between {
                lhs,
                not_kw,
                between_kw,
                low,
                and_kw,
                high,
            } => {
                lhs.write_lossless(source, out);
                if let Some(not_kw) = not_kw {
                    not_kw.write_lossless(source, out);
                }
                between_kw.write_lossless(source, out);
                low.write_lossless(source, out);
                if let Some(and_kw) = and_kw {
                    and_kw.write_lossless(source, out);
                }
                high.write_lossless(source, out);
            }
            Self::Calculated {
                calculated_kw,
                name,
            } => {
                calculated_kw.write_lossless(source, out);
                name.write_lossless(source, out);
            }
            Self::Wildcard(token) => token.write_lossless(source, out),
            Self::Distinct { distinct_kw, expr } => {
                distinct_kw.write_lossless(source, out);
                expr.write_lossless(source, out);
            }
            Self::Subquery { tokens, .. } | Self::Exists { tokens, .. } => {
                write_tokens(tokens, source, out);
            }
            Self::NamedArg { name, colon, value } => {
                name.write_lossless(source, out);
                colon.write_lossless(source, out);
                value.write_lossless(source, out);
            }
            Self::OfVarList { tokens } => {
                write_tokens(tokens, source, out);
            }
            Self::In {
                lhs,
                not_kw,
                in_kw,
                colon,
                lparen,
                items,
                rparen,
            } => {
                lhs.write_lossless(source, out);
                if let Some(not_kw) = not_kw {
                    not_kw.write_lossless(source, out);
                }
                in_kw.write_lossless(source, out);
                if let Some(colon) = colon {
                    colon.write_lossless(source, out);
                }
                lparen.write_lossless(source, out);
                for item in items {
                    item.write_lossless(source, out);
                }
                if let Some(rparen) = rparen {
                    rparen.write_lossless(source, out);
                }
            }
            Self::IsNull {
                lhs,
                is_kw,
                not_kw,
                target_kw,
            } => {
                lhs.write_lossless(source, out);
                is_kw.write_lossless(source, out);
                if let Some(not_kw) = not_kw {
                    not_kw.write_lossless(source, out);
                }
                target_kw.write_lossless(source, out);
            }
            Self::Case {
                case_kw,
                operand,
                when_clauses,
                else_clause,
                end_kw,
            } => {
                case_kw.write_lossless(source, out);
                if let Some(operand) = operand {
                    operand.write_lossless(source, out);
                }
                for clause in when_clauses {
                    clause.write_lossless(source, out);
                }
                if let Some(else_clause) = else_clause {
                    else_clause.write_lossless(source, out);
                }
                if let Some(end_kw) = end_kw {
                    end_kw.write_lossless(source, out);
                }
            }
            Self::Call {
                callee,
                lparen,
                args,
                rparen,
            } => {
                callee.write_lossless(source, out);
                lparen.write_lossless(source, out);
                for arg in args {
                    arg.write_lossless(source, out);
                }
                if let Some(rparen) = rparen {
                    rparen.write_lossless(source, out);
                }
            }
            Self::Subscript {
                target,
                open,
                indices,
                close,
            } => {
                target.write_lossless(source, out);
                open.write_lossless(source, out);
                for index in indices {
                    index.write_lossless(source, out);
                }
                if let Some(close) = close {
                    close.write_lossless(source, out);
                }
            }
            Self::Error { tokens } => {
                for token in tokens {
                    token.write_lossless(source, out);
                }
            }
        }
    }
}

impl WriteLossless for SqlStmtCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        write_tokens(self.tokens(), source, out);
    }
}

macro_rules! sql_token_list_write {
    ($($ty:ty),* $(,)?) => {
        $(impl WriteLossless for $ty {
            fn write_lossless(&self, source: &str, out: &mut String) {
                write_tokens(&self.tokens, source, out);
            }
        })*
    };
}

sql_token_list_write!(
    SqlColumnDefCst,
    SqlAssignmentCst,
    SqlQueryCst,
    SqlSelectCst,
    SqlIntoTargetCst,
    SqlOrderByItemCst,
);

impl WriteLossless for SqlCreateKindCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::AsQuery { tokens, .. }
            | Self::Columns { tokens, .. }
            | Self::Like { tokens, .. } => write_tokens(tokens, source, out),
        }
    }
}

impl WriteLossless for SqlInsertSourceCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Query { tokens, .. }
            | Self::Values { tokens, .. }
            | Self::SetClauses { tokens, .. } => write_tokens(tokens, source, out),
        }
    }
}

impl WriteLossless for SqlQueryBodyCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Select(select) => select.write_lossless(source, out),
            Self::SetOp { tokens, .. } => write_tokens(tokens, source, out),
        }
    }
}

impl WriteLossless for SqlSelectItemCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Wildcard { tokens, .. } | Self::Expr { tokens, .. } => {
                write_tokens(tokens, source, out);
            }
        }
    }
}

impl WriteLossless for SqlTableRefCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Table { tokens, .. }
            | Self::Subquery { tokens, .. }
            | Self::Connection { tokens, .. }
            | Self::Join { tokens, .. } => write_tokens(tokens, source, out),
        }
    }
}

fn write_tokens(tokens: &[Token], source: &str, out: &mut String) {
    for token in tokens {
        token.write_lossless(source, out);
    }
}

impl WriteLossless for ProgramItemCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::DataStep(node) => node.write_lossless(source, out),
            Self::ProcStep(node) => node.write_lossless(source, out),
            Self::MacroDef(node) => node.write_lossless(source, out),
            Self::MacroStmt(node) => node.write_lossless(source, out),
            Self::GlobalStmt(node) => node.write_lossless(source, out),
            Self::Empty(token) => token.write_lossless(source, out),
            Self::Error(node) => node.write_lossless(source, out),
        }
    }
}

impl WriteLossless for StmtCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Assign(node) => node.write_lossless(source, out),
            Self::Sum(node) => node.write_lossless(source, out),
            Self::SubsettingIf(node) => node.write_lossless(source, out),
            Self::If(node) => node.write_lossless(source, out),
            Self::Do(node) => node.write_lossless(source, out),
            Self::Select(node) => node.write_lossless(source, out),
            Self::Leave(node)
            | Self::Continue(node)
            | Self::By(node)
            | Self::Delete(node)
            | Self::Stop(node)
            | Self::Abort(node)
            | Self::Goto(node)
            | Self::Link(node)
            | Self::Return(node)
            | Self::Replace(node)
            | Self::Remove(node)
            | Self::ErrorStmt(node)
            | Self::List(node)
            | Self::Lostcard(node)
            | Self::Run(node)
            | Self::Keep(node)
            | Self::Drop(node)
            | Self::Rename(node)
            | Self::Array(node)
            | Self::Label(node)
            | Self::Length(node)
            | Self::Attrib(node)
            | Self::Input(node)
            | Self::Put(node)
            | Self::File(node)
            | Self::Infile(node) => node.write_lossless(source, out),
            Self::Output(node) => node.write_lossless(source, out),
            Self::Call(node) => node.write_lossless(source, out),
            Self::Set(node) | Self::Merge(node) | Self::Modify(node) => {
                node.write_lossless(source, out)
            }
            Self::Where(node) => node.write_lossless(source, out),
            Self::Retain(node) => node.write_lossless(source, out),
            Self::Format(node) | Self::Informat(node) => node.write_lossless(source, out),
            Self::Datalines(node) => node.write_lossless(source, out),
            Self::Macro(node) => node.write_lossless(source, out),
            Self::MacroDef(node) => node.write_lossless(source, out),
            Self::Empty(token) => token.write_lossless(source, out),
            Self::Generic(node) => node.write_lossless(source, out),
            Self::Error(node) => node.write_lossless(source, out),
        }
    }
}

impl WriteLossless for MacroStmtCst {
    fn write_lossless(&self, source: &str, out: &mut String) {
        match self {
            Self::Let(node)
            | Self::Put(node)
            | Self::Local(node)
            | Self::Global(node)
            | Self::Call(node)
            | Self::Directive(node)
            | Self::Generic(node) => node.write_lossless(source, out),
        }
    }
}

macro_rules! token_list_write {
    ($($ty:ty),* $(,)?) => {
        $(impl WriteLossless for $ty {
            fn write_lossless(&self, source: &str, out: &mut String) {
                write_tokens(&self.tokens, source, out);
            }
        })*
    };
}

token_list_write!(
    DataStepCst,
    DatasetRefCst,
    DatasetOptionsCst,
    DatasetOptionCst,
    AssignStmtCst,
    SumStmtCst,
    SubsettingIfStmtCst,
    IfStmtCst,
    DoStmtCst,
    SelectStmtCst,
    WhenStmtClauseCst,
    OtherwiseStmtClauseCst,
    SimpleStmtCst,
    OutputStmtCst,
    DatasetIoStmtCst,
    WhereStmtCst,
    CallStmtCst,
    RetainStmtCst,
    FormatStmtCst,
    DatalinesStmtCst,
    ProcStepCst,
    MacroDefCst,
    MacroDirectiveCst,
    GenericStmtCst,
    ErrorNodeCst,
);
