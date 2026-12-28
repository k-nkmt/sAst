use sast_source::{FileId, TextSpan};

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Ident {
    pub raw: String,
    pub normalized: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DottedName {
    pub raw: String,
    pub parts: Vec<Ident>,
    pub has_macro: bool,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Program {
    pub file_id: FileId,
    pub items: Vec<ProgramItem>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ProgramItem {
    DataStep(DataStep),
    ProcStep(ProcStep),
    MacroDef(MacroDef),
    MacroStmt(MacroStmt),
    GlobalStmt {
        keyword: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Empty {
        span: TextSpan,
    },
    Error {
        span: TextSpan,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DataStep {
    pub outputs: Vec<DatasetRef>,
    pub body: Vec<Stmt>,
    pub has_run: bool,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ProcStep {
    pub name: Option<Ident>,
    pub header_text: String,
    pub body: ProcBody,
    pub terminator: Option<Ident>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ProcBody {
    Generic(Vec<GenericStmt>),
    Sql(Vec<SqlStmt>),
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct GenericStmt {
    pub raw_text: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlStmt {
    CreateTable {
        target: DatasetRef,
        kind: SqlCreateKind,
        span: TextSpan,
    },
    CreateView {
        target: DatasetRef,
        query: Box<SqlQuery>,
        span: TextSpan,
    },
    CreateIndex {
        unique: bool,
        name: Ident,
        table: DatasetRef,
        columns: Vec<Ident>,
        span: TextSpan,
    },
    Select {
        query: Box<SqlQuery>,
        span: TextSpan,
    },
    Insert {
        target: DatasetRef,
        columns: Vec<Ident>,
        source: SqlInsertSource,
        span: TextSpan,
    },
    Update {
        target: DatasetRef,
        alias: Option<Ident>,
        assignments: Vec<SqlAssignment>,
        where_clause: Option<Expr>,
        span: TextSpan,
    },
    Delete {
        target: DatasetRef,
        alias: Option<Ident>,
        where_clause: Option<Expr>,
        span: TextSpan,
    },
    Drop {
        object_kind: SqlObjectKind,
        targets: Vec<DottedName>,
        span: TextSpan,
    },
    AlterTable {
        target: DatasetRef,
        raw_text: String,
        span: TextSpan,
    },
    Reset {
        raw_text: String,
        span: TextSpan,
    },
    Describe {
        raw_text: String,
        span: TextSpan,
    },
    Validate {
        query: Option<Box<SqlQuery>>,
        raw_text: String,
        span: TextSpan,
    },
    Connect {
        dbms: Option<Ident>,
        alias: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Execute {
        by_alias: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Disconnect {
        alias: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Macro(MacroStmt),
    Empty {
        span: TextSpan,
    },
    Generic {
        keyword: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Error {
        span: TextSpan,
    },
}

impl SqlStmt {
    pub fn span(&self) -> TextSpan {
        match self {
            Self::CreateTable { span, .. }
            | Self::CreateView { span, .. }
            | Self::CreateIndex { span, .. }
            | Self::Select { span, .. }
            | Self::Insert { span, .. }
            | Self::Update { span, .. }
            | Self::Delete { span, .. }
            | Self::Drop { span, .. }
            | Self::AlterTable { span, .. }
            | Self::Reset { span, .. }
            | Self::Describe { span, .. }
            | Self::Validate { span, .. }
            | Self::Connect { span, .. }
            | Self::Execute { span, .. }
            | Self::Disconnect { span, .. }
            | Self::Empty { span }
            | Self::Generic { span, .. }
            | Self::Error { span } => *span,
            Self::Macro(stmt) => stmt.span,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlCreateKind {
    AsQuery(Box<SqlQuery>),
    Columns(Vec<SqlColumnDef>),
    Like(DatasetRef),
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlColumnDef {
    pub name: Ident,
    pub data_type: String,
    pub raw_text: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlInsertSource {
    Query(Box<SqlQuery>),
    Values(Vec<Vec<Expr>>),
    SetClauses(Vec<SqlAssignment>),
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlAssignment {
    pub target: DottedName,
    pub value: Expr,
    pub span: TextSpan,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlObjectKind {
    Table,
    View,
    Index,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlQuery {
    pub body: SqlQueryBody,
    pub order_by: Vec<SqlOrderByItem>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum SqlQueryBody {
    Select(SqlSelect),
    SetOp {
        op: SqlSetOp,
        all: bool,
        corr: bool,
        left: Box<SqlQueryBody>,
        right: Box<SqlQueryBody>,
        span: TextSpan,
    },
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlSetOp {
    Union,
    OuterUnion,
    Intersect,
    Except,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlSelect {
    pub distinct: bool,
    pub items: Vec<SqlSelectItem>,
    pub into: Vec<SqlIntoTarget>,
    pub from: Vec<SqlTableRef>,
    pub where_clause: Option<Expr>,
    pub group_by: Vec<Expr>,
    pub having: Option<Expr>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlSelectItem {
    Wildcard {
        qualifier: Option<DottedName>,
        span: TextSpan,
    },
    Expr {
        expr: Expr,
        alias: Option<Ident>,
        modifiers: Vec<String>,
        span: TextSpan,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlIntoTarget {
    pub name: Ident,
    pub range_end: Option<Ident>,
    pub separated_by: Option<String>,
    pub trimmed: bool,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlTableRef {
    Table {
        dataset: DatasetRef,
        alias: Option<Ident>,
        span: TextSpan,
    },
    Subquery {
        query: Box<SqlQuery>,
        alias: Option<Ident>,
        span: TextSpan,
    },
    Connection {
        dbms_or_alias: Option<Ident>,
        alias: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Join {
        left: Box<SqlTableRef>,
        kind: SqlJoinKind,
        right: Box<SqlTableRef>,
        on: Option<Expr>,
        span: TextSpan,
    },
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SqlJoinKind {
    Inner,
    Left,
    Right,
    Full,
    Cross,
    Natural,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SqlOrderByItem {
    pub expr: Expr,
    pub descending: bool,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DatasetRef {
    pub name: DottedName,
    pub options: Vec<DatasetOption>,
    pub span: TextSpan,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum VarListTypeFilter {
    Numeric,
    Character,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SpecialVarList {
    All,
    Numeric,
    Character,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum VarListItem {
    Single(Ident),
    NumberedRange {
        start: Ident,
        end: Ident,
        span: TextSpan,
    },
    NameRange {
        start: Ident,
        end: Ident,
        type_filter: Option<VarListTypeFilter>,
        span: TextSpan,
    },
    Prefix {
        prefix: Ident,
        span: TextSpan,
    },
    Special {
        kind: SpecialVarList,
        raw: String,
        span: TextSpan,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum DatasetListItem {
    Ref(DatasetRef),
    NumberedRange {
        start: DottedName,
        end: DottedName,
        span: TextSpan,
    },
    Prefix {
        prefix: DottedName,
        span: TextSpan,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum DatasetOption {
    In {
        var: Ident,
        span: TextSpan,
    },
    Keep {
        items: Vec<VarListItem>,
        span: TextSpan,
    },
    Drop {
        items: Vec<VarListItem>,
        span: TextSpan,
    },
    Rename {
        pairs: Vec<RenamePair>,
        span: TextSpan,
    },
    Where {
        expr: Expr,
        span: TextSpan,
    },
    FirstObs {
        value: String,
        span: TextSpan,
    },
    Obs {
        value: String,
        span: TextSpan,
    },
    Label {
        value: String,
        span: TextSpan,
    },
    Unknown {
        name: Ident,
        raw_value: String,
        span: TextSpan,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct RenamePair {
    pub old: Ident,
    pub new: Ident,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct LabelPair {
    pub var: Ident,
    pub label: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ByItem {
    pub descending: bool,
    pub var: Ident,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct RetainItem {
    pub var: Ident,
    pub initial: Option<RetainInit>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum RetainInit {
    Number(String),
    String(String),
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ArrayDim {
    Bound { value: String, span: TextSpan },
    Asterisk { span: TextSpan },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SelectWhen {
    pub conditions: Vec<Expr>,
    pub stmt: Option<Box<Stmt>>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum AssignTarget {
    Var(DottedName),
    Call {
        target: DottedName,
        args: Vec<Expr>,
        span: TextSpan,
    },
    Subscript {
        target: DottedName,
        indices: Vec<Expr>,
        span: TextSpan,
    },
    Error {
        span: TextSpan,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DoValueItem {
    pub start: Expr,
    pub stop: Option<Expr>,
    pub step: Option<Expr>,
    pub condition: Option<DoLoopCondition>,
    pub span: TextSpan,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum DoLoopConditionKind {
    While,
    Until,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DoLoopCondition {
    pub kind: DoLoopConditionKind,
    pub condition: Expr,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[allow(clippy::large_enum_variant)]
pub enum Stmt {
    Assign {
        target: AssignTarget,
        value: Expr,
        span: TextSpan,
    },
    Sum {
        target: DottedName,
        value: Expr,
        span: TextSpan,
    },
    SubsettingIf {
        condition: Expr,
        span: TextSpan,
    },
    If {
        condition: Expr,
        then_branch: Option<Box<Stmt>>,
        else_branch: Option<Box<Stmt>>,
        span: TextSpan,
    },
    DoBlock {
        body: Vec<Stmt>,
        span: TextSpan,
    },
    DoIterative {
        var: DottedName,
        start: Expr,
        stop: Option<Expr>,
        step: Option<Expr>,
        condition: Option<DoLoopCondition>,
        body: Vec<Stmt>,
        span: TextSpan,
    },
    DoValueList {
        var: DottedName,
        items: Vec<DoValueItem>,
        body: Vec<Stmt>,
        span: TextSpan,
    },
    DoOver {
        array: DottedName,
        body: Vec<Stmt>,
        span: TextSpan,
    },
    DoWhile {
        condition: Expr,
        body: Vec<Stmt>,
        span: TextSpan,
    },
    DoUntil {
        condition: Expr,
        body: Vec<Stmt>,
        span: TextSpan,
    },
    Select {
        expr: Option<Expr>,
        when_clauses: Vec<SelectWhen>,
        otherwise: Option<Box<Stmt>>,
        span: TextSpan,
    },
    Leave {
        span: TextSpan,
    },
    Continue {
        span: TextSpan,
    },
    Set {
        datasets: Vec<DatasetListItem>,
        end_var: Option<Ident>,
        indsname_var: Option<Ident>,
        span: TextSpan,
    },
    Merge {
        datasets: Vec<DatasetListItem>,
        end_var: Option<Ident>,
        indsname_var: Option<Ident>,
        span: TextSpan,
    },
    Modify {
        datasets: Vec<DatasetListItem>,
        end_var: Option<Ident>,
        span: TextSpan,
    },
    Where {
        condition: Expr,
        span: TextSpan,
    },
    By {
        items: Vec<ByItem>,
        span: TextSpan,
    },
    Output {
        targets: Vec<DatasetRef>,
        span: TextSpan,
    },
    Delete {
        span: TextSpan,
    },
    Stop {
        span: TextSpan,
    },
    Abort {
        raw_text: String,
        span: TextSpan,
    },
    Goto {
        target: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Link {
        target: Option<Ident>,
        raw_text: String,
        span: TextSpan,
    },
    Return {
        span: TextSpan,
    },
    Replace {
        raw_text: String,
        span: TextSpan,
    },
    Remove {
        raw_text: String,
        span: TextSpan,
    },
    ErrorStmt {
        raw_text: String,
        span: TextSpan,
    },
    List {
        raw_text: String,
        span: TextSpan,
    },
    Lostcard {
        span: TextSpan,
    },
    Run {
        span: TextSpan,
    },
    Keep {
        items: Vec<VarListItem>,
        span: TextSpan,
    },
    Drop {
        items: Vec<VarListItem>,
        span: TextSpan,
    },
    Rename {
        pairs: Vec<RenamePair>,
        span: TextSpan,
    },
    Retain {
        items: Vec<RetainItem>,
        span: TextSpan,
    },
    Array {
        name: Option<Ident>,
        dim: Option<ArrayDim>,
        is_char: bool,
        length: Option<String>,
        vars: Vec<VarListItem>,
        span: TextSpan,
    },
    Label {
        pairs: Vec<LabelPair>,
        span: TextSpan,
    },
    Format {
        formats: Vec<String>,
        raw_text: String,
        span: TextSpan,
    },
    Informat {
        formats: Vec<String>,
        raw_text: String,
        span: TextSpan,
    },
    Length {
        raw_text: String,
        span: TextSpan,
    },
    Attrib {
        raw_text: String,
        span: TextSpan,
    },
    Call {
        routine: DottedName,
        args: Vec<Expr>,
        span: TextSpan,
    },
    Input {
        raw_text: String,
        span: TextSpan,
    },
    Put {
        raw_text: String,
        span: TextSpan,
    },
    File {
        raw_text: String,
        span: TextSpan,
    },
    Infile {
        raw_text: String,
        span: TextSpan,
    },
    Datalines {
        is_cards4: bool,
        payload: String,
        span: TextSpan,
    },
    Macro(MacroStmt),
    MacroDef(MacroDef),
    Empty {
        span: TextSpan,
    },
    Error {
        span: TextSpan,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MacroStmt {
    pub name: String,
    pub raw_text: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MacroDef {
    pub name: Option<Ident>,
    pub body: Vec<ProgramItem>,
    pub span: TextSpan,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum UnaryOp {
    Plus,
    Minus,
    Not,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum BinaryOp {
    Concat,
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Like,
    NotLike,
    Contains,
    NotContains,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum LiteralKind {
    Number(String),
    String(String),
    Missing,
    Date(String),
    Datetime(String),
    Time(String),
    Format(String),
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum IsNullTarget {
    Null,
    Missing,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct CaseWhen {
    pub condition: Expr,
    pub value: Expr,
    pub span: TextSpan,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum Expr {
    Omitted {
        span: TextSpan,
    },
    Literal {
        kind: LiteralKind,
        span: TextSpan,
    },
    Var(DottedName),
    MacroCall {
        name: Ident,
        args_text: String,
        span: TextSpan,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
        span: TextSpan,
    },
    Binary {
        lhs: Box<Expr>,
        op: BinaryOp,
        colon_modifier: bool,
        rhs: Box<Expr>,
        span: TextSpan,
    },
    In {
        lhs: Box<Expr>,
        negated: bool,
        colon_modifier: bool,
        items: Vec<Expr>,
        span: TextSpan,
    },
    IsNull {
        lhs: Box<Expr>,
        negated: bool,
        target: IsNullTarget,
        span: TextSpan,
    },
    Case {
        operand: Option<Box<Expr>>,
        when_clauses: Vec<CaseWhen>,
        else_expr: Option<Box<Expr>>,
        span: TextSpan,
    },
    Call {
        callee: DottedName,
        args: Vec<Expr>,
        span: TextSpan,
    },
    Subscript {
        target: DottedName,
        indices: Vec<Expr>,
        span: TextSpan,
    },
    Between {
        lhs: Box<Expr>,
        negated: bool,
        low: Box<Expr>,
        high: Box<Expr>,
        span: TextSpan,
    },
    Calculated {
        name: DottedName,
        span: TextSpan,
    },
    Wildcard {
        span: TextSpan,
    },
    Distinct {
        expr: Box<Expr>,
        span: TextSpan,
    },
    Subquery {
        query: Box<SqlQuery>,
        span: TextSpan,
    },
    Exists {
        negated: bool,
        query: Box<SqlQuery>,
        span: TextSpan,
    },
    NamedArg {
        name: Ident,
        value: Box<Expr>,
        span: TextSpan,
    },
    OfVarList {
        raw_text: String,
        span: TextSpan,
    },
    Error {
        span: TextSpan,
    },
}

impl Expr {
    pub fn span(&self) -> TextSpan {
        match self {
            Self::Omitted { span }
            | Self::Literal { span, .. }
            | Self::MacroCall { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::In { span, .. }
            | Self::IsNull { span, .. }
            | Self::Case { span, .. }
            | Self::Call { span, .. }
            | Self::Subscript { span, .. }
            | Self::Between { span, .. }
            | Self::Calculated { span, .. }
            | Self::Wildcard { span }
            | Self::Distinct { span, .. }
            | Self::Subquery { span, .. }
            | Self::Exists { span, .. }
            | Self::NamedArg { span, .. }
            | Self::OfVarList { span, .. }
            | Self::Error { span } => *span,
            Self::Var(name) => name.span,
        }
    }
}
