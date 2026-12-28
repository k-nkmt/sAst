#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CaseStyle {
    Lower,
    Upper,
    Preserve,
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum OperatorStyle {
    Symbol,
    Mnemonic,
    Preserve,
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum NeStyle {
    CaretEq,
    TildeEq,
    NotEq,
    Ne,
    Preserve,
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SqlNeStyle {
    AngleNe,
    Ne,
    Preserve,
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum IfThenNewline {
    Always,
    Auto,
    Preserve,
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SqlClauseLayout {
    OneColPerLine,
    Compact,
    Preserve,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleConfig {
    pub indent_width: usize,
    pub line_length: usize,
    pub keyword_case: CaseStyle,
    pub binary_op_spaces: u8,
    pub option_eq_spaces: u8,
    pub format_option_eq_spaces: bool,
    pub comma_after_spaces: u8,
    pub paren_inner_spaces: u8,
    pub comparison_style: OperatorStyle,
    pub data_step_ne: NeStyle,
    pub sql_ne: SqlNeStyle,
    pub macro_comparison_style: OperatorStyle,
    pub logical_style: OperatorStyle,
    pub if_then_newline: IfThenNewline,
    pub sql_clause_layout: SqlClauseLayout,
    pub preserve_aligned_blocks: bool,
    pub macro_var_trailing_dot: bool,
}

impl Default for StyleConfig {
    fn default() -> Self {
        Self {
            indent_width: 2,
            line_length: 88,
            keyword_case: CaseStyle::Lower,
            binary_op_spaces: 1,
            option_eq_spaces: 0,
            format_option_eq_spaces: false,
            comma_after_spaces: 1,
            paren_inner_spaces: 0,
            comparison_style: OperatorStyle::Symbol,
            data_step_ne: NeStyle::CaretEq,
            sql_ne: SqlNeStyle::AngleNe,
            macro_comparison_style: OperatorStyle::Mnemonic,
            logical_style: OperatorStyle::Mnemonic,
            if_then_newline: IfThenNewline::Auto,
            sql_clause_layout: SqlClauseLayout::Preserve,
            preserve_aligned_blocks: true,
            macro_var_trailing_dot: true,
        }
    }
}
