pub mod ast;

pub use ast::{DatasetListItem, SpecialVarList, VarListItem, VarListTypeFilter};
pub mod codes;
mod cst;
mod lexer;
mod lower;
mod parser;
mod scope;
pub mod sql;
mod surface;
mod token;

pub use cst::{
    AssignStmtCst, CallStmtCst, DataStepCst, DatalinesStmtCst, DatasetIoStmtCst,
    DatasetListItemCst, DatasetOptionCst, DatasetOptionsCst, DatasetRefCst, DoKindCst, DoStmtCst,
    ElseExprClauseCst, ErrorNodeCst, ExprCst, ExprRootCst, FormatLiteralCst, FormatStmtCst,
    GenericStmtCst, IfStmtCst, MacroCallCst, MacroDefCst, MacroDirectiveCst, MacroStmtCst,
    MacroVarRefCst, NameCst, NamePartCst, OtherwiseStmtClauseCst, OutputStmtCst, ParseResult,
    ProcBodyCst, ProcStepCst, ProcTerminatorCst, ProgramCst, ProgramItemCst, RetainElementCst,
    RetainStmtCst, SelectStmtCst, SeparatedItem, SimpleStmtCst, SqlAssignmentCst, SqlColumnDefCst,
    SqlCreateKindCst, SqlInsertSourceCst, SqlIntoTargetCst, SqlJoinKindCst, SqlOrderByItemCst,
    SqlQueryBodyCst, SqlQueryCst, SqlSelectCst, SqlSelectItemCst, SqlStmtCst, SqlTableRefCst,
    StmtCst, SubsettingIfStmtCst, SumStmtCst, VarListItemCst, WhenExprClauseCst, WhenStmtClauseCst,
    WhereStmtCst,
};
pub use lexer::{LexResult, LexerMode, lex};
pub use lower::{lower_expression, lower_program};
pub use parser::expr::parse_expression;
pub use parser::stmt::{
    ParseOptions, parse_program, parse_program_with_lexed, parse_program_with_options,
};
pub use surface::{
    DataStepSurface, ItemSurface, MacroDefSurface, ProcStepSurface, StmtSurface,
    extract_program_surfaces,
};
pub use token::{Token, TokenKind, Trivia, TriviaKind};

pub use scope::collect_scope_spans;
