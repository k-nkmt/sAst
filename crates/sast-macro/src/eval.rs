use crate::quoting;

#[derive(Clone, Debug, Eq, PartialEq)]
enum TokenKind {
    LParen,
    RParen,
    Comma,
    Op(Op),
    Number(String),
    Atom(String),
    Eof,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Op {
    Or,
    Xor,
    And,
    Not,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
}

#[derive(Clone, Debug)]
enum ExprAst {
    Number(String),
    Text(String),
    Unary(Op, Box<ExprAst>),
    Binary(Op, Box<ExprAst>, Box<ExprAst>),
    In(Box<ExprAst>, Vec<ExprAst>),
}

pub(crate) fn eval_expr(input: &str) -> Result<String, String> {
    if input.trim().is_empty() {
        return Ok(String::new());
    }
    let ast = Parser::new(input)?.parse_all()?;
    let value = eval_integer_ast(&ast)?;
    Ok(match value {
        EvalValue::Int(value) => value.to_string(),
        EvalValue::Text(value) => value,
    })
}

pub(crate) fn eval_int(input: &str) -> Result<i64, String> {
    let value = eval_expr(input)?;
    value
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("expected integer result in %eval, got `{value}`"))
}

pub(crate) fn eval_truthy(input: &str) -> Result<bool, String> {
    let value = eval_expr(input)?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let integer = trimmed
        .parse::<i64>()
        .map_err(|_| format!("non-numeric value `{value}` cannot be used as a boolean"))?;
    Ok(integer != 0)
}

pub(crate) fn sysevalf_expr(input: &str, conversion: Option<&str>) -> Result<String, String> {
    let ast = Parser::new(input)?.parse_all()?;
    let value = eval_float_ast(&ast)?;
    let number = match value {
        FloatValue::Number(value) => value,
        FloatValue::Text(text) => text
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("non-numeric value `{text}` in %sysevalf"))?,
    };
    if !number.is_finite() {
        return Err("non-finite result in %sysevalf".to_string());
    }

    match conversion.map(str::trim).filter(|value| !value.is_empty()) {
        None => {
            let normalized = if number == 0.0 { 0.0 } else { number };
            Ok(format!("{normalized}"))
        }
        Some(conversion) if conversion.eq_ignore_ascii_case("boolean") => {
            Ok(if number != 0.0 { "1" } else { "0" }.to_string())
        }
        Some(conversion) if conversion.eq_ignore_ascii_case("ceil") => {
            integer_conversion(number.ceil(), "ceil")
        }
        Some(conversion) if conversion.eq_ignore_ascii_case("floor") => {
            integer_conversion(number.floor(), "floor")
        }
        Some(conversion) if conversion.eq_ignore_ascii_case("integer") => {
            integer_conversion(number.trunc(), "integer")
        }
        Some(conversion) => Err(format!(
            "unknown %sysevalf conversion type `{}`",
            strip_quotes(conversion)
        )),
    }
}

fn integer_conversion(value: f64, conversion: &str) -> Result<String, String> {
    if !value.is_finite() || value < i64::MIN as f64 || value > i64::MAX as f64 {
        return Err(format!("{conversion} conversion overflow in %sysevalf"));
    }
    Ok(format!("{}", value as i64))
}

fn strip_quotes(value: &str) -> &str {
    let bytes = value.as_bytes();
    if value.len() >= 2
        && ((bytes[0] == b'\'' && bytes[value.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[value.len() - 1] == b'"'))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    in_list_depth: usize,
}

impl Parser {
    fn new(input: &str) -> Result<Self, String> {
        Ok(Self {
            tokens: tokenize(input)?,
            pos: 0,
            in_list_depth: 0,
        })
    }

    fn parse_all(mut self) -> Result<ExprAst, String> {
        let expr = self.parse_or()?;
        if !matches!(self.current(), TokenKind::Eof) {
            return Err(format!(
                "unexpected token {:?} in macro expression",
                self.current()
            ));
        }
        Ok(expr)
    }

    fn current(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    fn advance(&mut self) -> TokenKind {
        let token = self.tokens[self.pos].kind.clone();
        if !matches!(token, TokenKind::Eof) {
            self.pos += 1;
        }
        token
    }

    fn eat_op(&mut self, op: Op) -> bool {
        if matches!(self.current(), TokenKind::Op(current) if *current == op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if std::mem::discriminant(self.current()) == std::mem::discriminant(kind) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, message: &str) -> Result<(), String> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(format!("{message} in macro expression"))
        }
    }

    fn parse_or(&mut self) -> Result<ExprAst, String> {
        let mut lhs = self.parse_and()?;
        loop {
            let op = if self.eat_op(Op::Or) {
                Op::Or
            } else if self.eat_op(Op::Xor) {
                Op::Xor
            } else {
                break;
            };
            let rhs = self.parse_and()?;
            lhs = ExprAst::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<ExprAst, String> {
        let mut lhs = self.parse_comparison()?;
        while self.eat_op(Op::And) {
            let rhs = self.parse_comparison()?;
            lhs = ExprAst::Binary(Op::And, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_comparison(&mut self) -> Result<ExprAst, String> {
        let mut lhs = if self.at_comparison_op() {
            ExprAst::Text(String::new())
        } else {
            self.parse_additive()?
        };
        loop {
            let op = match self.current() {
                TokenKind::Op(op @ (Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge)) => *op,
                TokenKind::Op(Op::In) => {
                    self.pos += 1;
                    lhs = self.parse_in_list(lhs)?;
                    continue;
                }
                _ => break,
            };
            self.pos += 1;
            let rhs = if self.at_empty_comparison_rhs() {
                ExprAst::Text(String::new())
            } else {
                self.parse_additive()?
            };
            lhs = ExprAst::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn at_comparison_op(&self) -> bool {
        matches!(
            self.current(),
            TokenKind::Op(Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge)
        )
    }

    fn at_empty_comparison_rhs(&self) -> bool {
        matches!(
            self.current(),
            TokenKind::Eof
                | TokenKind::RParen
                | TokenKind::Comma
                | TokenKind::Op(Op::Or | Op::And | Op::Xor)
        )
    }

    fn parse_in_list(&mut self, lhs: ExprAst) -> Result<ExprAst, String> {
        self.expect(&TokenKind::LParen, "expected `(` after IN")?;
        let mut items = Vec::new();
        while !matches!(self.current(), TokenKind::RParen | TokenKind::Eof) {
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            self.in_list_depth += 1;
            let item = self.parse_or();
            self.in_list_depth -= 1;
            items.push(item?);
            self.eat(&TokenKind::Comma);
        }
        self.expect(&TokenKind::RParen, "expected `)` after IN list")?;
        if items.is_empty() {
            return Err("empty IN list in macro expression".to_string());
        }
        Ok(ExprAst::In(Box::new(lhs), items))
    }

    fn parse_additive(&mut self) -> Result<ExprAst, String> {
        let mut lhs = self.parse_multiplicative()?;
        loop {
            let op = if self.eat_op(Op::Add) {
                Op::Add
            } else if self.eat_op(Op::Sub) {
                Op::Sub
            } else {
                break;
            };
            let rhs = self.parse_multiplicative()?;
            lhs = ExprAst::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> Result<ExprAst, String> {
        let mut lhs = self.parse_power()?;
        loop {
            let op = if self.eat_op(Op::Mul) {
                Op::Mul
            } else if self.eat_op(Op::Div) {
                Op::Div
            } else {
                break;
            };
            let rhs = self.parse_power()?;
            lhs = ExprAst::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_power(&mut self) -> Result<ExprAst, String> {
        let lhs = self.parse_unary()?;
        if self.eat_op(Op::Pow) {
            let rhs = self.parse_power()?;
            return Ok(ExprAst::Binary(Op::Pow, Box::new(lhs), Box::new(rhs)));
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<ExprAst, String> {
        if self.eat_op(Op::Not) {
            return Ok(ExprAst::Unary(Op::Not, Box::new(self.parse_unary()?)));
        }
        if self.eat_op(Op::Add) {
            return Ok(ExprAst::Unary(Op::Add, Box::new(self.parse_unary()?)));
        }
        if self.eat_op(Op::Sub) {
            return Ok(ExprAst::Unary(Op::Sub, Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<ExprAst, String> {
        match self.advance() {
            TokenKind::Number(value) => {
                if matches!(self.current(), TokenKind::Atom(_)) {
                    let mut text = value;
                    self.concat_following_text_atoms(&mut text);
                    Ok(ExprAst::Text(text))
                } else {
                    Ok(ExprAst::Number(value))
                }
            }
            TokenKind::Atom(value) => {
                let mut text = value;
                self.concat_following_text_atoms(&mut text);
                Ok(ExprAst::Text(text))
            }
            TokenKind::LParen => {
                let expr = self.parse_or()?;
                self.expect(&TokenKind::RParen, "expected closing `)`")?;
                Ok(expr)
            }
            TokenKind::Eof => Err("unexpected end of macro expression".to_string()),
            other => Err(format!("unexpected token {other:?} in macro expression")),
        }
    }

    fn concat_following_text_atoms(&mut self, text: &mut String) {
        if self.in_list_depth > 0 {
            return;
        }
        while matches!(self.current(), TokenKind::Atom(_) | TokenKind::Number(_)) {
            match self.advance() {
                TokenKind::Atom(part) | TokenKind::Number(part) => {
                    text.push(' ');
                    text.push_str(&part);
                }
                _ => unreachable!(),
            }
        }
    }
}

#[derive(Clone, Debug)]
enum EvalValue {
    Int(i64),
    Text(String),
}

fn eval_integer_ast(expr: &ExprAst) -> Result<EvalValue, String> {
    match expr {
        ExprAst::Number(value) => Ok(value
            .parse::<i64>()
            .map(EvalValue::Int)
            .unwrap_or_else(|_| EvalValue::Text(value.clone()))),
        ExprAst::Text(value) => Ok(EvalValue::Text(value.clone())),
        ExprAst::Unary(Op::Not, operand) => {
            let value = eval_integer_ast(operand)?;
            Ok(EvalValue::Int(i64::from(!eval_truthiness(&value)?)))
        }
        ExprAst::Unary(Op::Add, operand) => {
            integer_operand(&eval_integer_ast(operand)?).map(EvalValue::Int)
        }
        ExprAst::Unary(Op::Sub, operand) => {
            let value = integer_operand(&eval_integer_ast(operand)?)?;
            value
                .checked_neg()
                .map(EvalValue::Int)
                .ok_or_else(|| "integer overflow in %eval".to_string())
        }
        ExprAst::Unary(_, _) => unreachable!(),
        ExprAst::Binary(op, lhs, rhs) => {
            if matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge) {
                let lhs = eval_integer_ast(lhs)?;
                let rhs = eval_integer_ast(rhs)?;
                return Ok(EvalValue::Int(i64::from(compare_integer_values(
                    &lhs, &rhs, *op,
                ))));
            }
            if matches!(op, Op::And | Op::Or | Op::Xor) {
                let lhs = eval_integer_ast(lhs)?;
                let lhs_bool = eval_truthiness(&lhs)?;
                if *op == Op::And && !lhs_bool {
                    return Ok(EvalValue::Int(0));
                }
                if *op == Op::Or && lhs_bool {
                    return Ok(EvalValue::Int(1));
                }
                let rhs = eval_integer_ast(rhs)?;
                let rhs_bool = eval_truthiness(&rhs)?;
                let result = match op {
                    Op::And => lhs_bool && rhs_bool,
                    Op::Or => lhs_bool || rhs_bool,
                    Op::Xor => lhs_bool != rhs_bool,
                    _ => unreachable!(),
                };
                return Ok(EvalValue::Int(i64::from(result)));
            }
            if *op == Op::Pow {
                return Err("operator `**` is not supported in %eval; use %sysevalf".to_string());
            }
            let lhs = integer_operand(&eval_integer_ast(lhs)?)?;
            let rhs = integer_operand(&eval_integer_ast(rhs)?)?;
            let result = match op {
                Op::Add => lhs.checked_add(rhs),
                Op::Sub => lhs.checked_sub(rhs),
                Op::Mul => lhs.checked_mul(rhs),
                Op::Div => {
                    if rhs == 0 {
                        return Err("division by zero in %eval".to_string());
                    }
                    lhs.checked_div(rhs)
                }
                _ => unreachable!(),
            };
            result
                .map(EvalValue::Int)
                .ok_or_else(|| "integer overflow in %eval".to_string())
        }
        ExprAst::In(lhs, items) => {
            let lhs = eval_integer_ast(lhs)?;
            for item in items {
                let item = eval_integer_ast(item)?;
                if compare_integer_values(&lhs, &item, Op::Eq) {
                    return Ok(EvalValue::Int(1));
                }
            }
            Ok(EvalValue::Int(0))
        }
    }
}

fn integer_operand(value: &EvalValue) -> Result<i64, String> {
    match value {
        EvalValue::Int(value) => Ok(*value),
        EvalValue::Text(_) => Err("non-integer operand in %eval; use %sysevalf".to_string()),
    }
}

fn eval_truthiness(value: &EvalValue) -> Result<bool, String> {
    match value {
        EvalValue::Int(value) => Ok(*value != 0),
        EvalValue::Text(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Ok(false);
            }
            let integer = trimmed
                .parse::<i64>()
                .map_err(|_| format!("non-numeric value `{value}` cannot be used as a boolean"))?;
            Ok(integer != 0)
        }
    }
}

fn compare_integer_values(lhs: &EvalValue, rhs: &EvalValue, op: Op) -> bool {
    match (integer_comparison_value(lhs), integer_comparison_value(rhs)) {
        (Some(lhs), Some(rhs)) => compare_ordered(lhs, rhs, op),
        _ => {
            let lhs = eval_text(lhs);
            let rhs = eval_text(rhs);
            compare_ordered(lhs.trim(), rhs.trim(), op)
        }
    }
}

fn integer_comparison_value(value: &EvalValue) -> Option<i64> {
    match value {
        EvalValue::Int(value) => Some(*value),
        EvalValue::Text(value) => value.trim().parse().ok(),
    }
}

fn eval_text(value: &EvalValue) -> String {
    match value {
        EvalValue::Int(value) => value.to_string(),
        EvalValue::Text(value) => value.clone(),
    }
}

#[derive(Clone, Debug)]
enum FloatValue {
    Number(f64),
    Text(String),
}

fn eval_float_ast(expr: &ExprAst) -> Result<FloatValue, String> {
    match expr {
        ExprAst::Number(value) => {
            let number = value
                .parse::<f64>()
                .map_err(|_| format!("invalid numeric literal `{value}` in %sysevalf"))?;
            if !number.is_finite() {
                return Err("non-finite numeric literal in %sysevalf".to_string());
            }
            Ok(FloatValue::Number(number))
        }
        ExprAst::Text(value) => Ok(FloatValue::Text(value.clone())),
        ExprAst::Unary(Op::Not, operand) => {
            let value = eval_float_ast(operand)?;
            Ok(FloatValue::Number(if float_truthiness(&value)? {
                0.0
            } else {
                1.0
            }))
        }
        ExprAst::Unary(Op::Add, operand) => {
            let value = float_operand(&eval_float_ast(operand)?)?;
            Ok(FloatValue::Number(value))
        }
        ExprAst::Unary(Op::Sub, operand) => {
            let value = float_operand(&eval_float_ast(operand)?)?;
            check_finite(-value)
        }
        ExprAst::Unary(_, _) => unreachable!(),
        ExprAst::Binary(op, lhs, rhs) => {
            if matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge) {
                let lhs = eval_float_ast(lhs)?;
                let rhs = eval_float_ast(rhs)?;
                return Ok(FloatValue::Number(
                    if compare_float_values(&lhs, &rhs, *op) {
                        1.0
                    } else {
                        0.0
                    },
                ));
            }
            if matches!(op, Op::And | Op::Or | Op::Xor) {
                let lhs = eval_float_ast(lhs)?;
                let lhs_bool = float_truthiness(&lhs)?;
                if *op == Op::And && !lhs_bool {
                    return Ok(FloatValue::Number(0.0));
                }
                if *op == Op::Or && lhs_bool {
                    return Ok(FloatValue::Number(1.0));
                }
                let rhs = eval_float_ast(rhs)?;
                let rhs_bool = float_truthiness(&rhs)?;
                let result = match op {
                    Op::And => lhs_bool && rhs_bool,
                    Op::Or => lhs_bool || rhs_bool,
                    Op::Xor => lhs_bool != rhs_bool,
                    _ => unreachable!(),
                };
                return Ok(FloatValue::Number(if result { 1.0 } else { 0.0 }));
            }
            let lhs = float_operand(&eval_float_ast(lhs)?)?;
            let rhs = float_operand(&eval_float_ast(rhs)?)?;
            let result = match op {
                Op::Add => lhs + rhs,
                Op::Sub => lhs - rhs,
                Op::Mul => lhs * rhs,
                Op::Div => {
                    if rhs == 0.0 {
                        return Err("division by zero in %sysevalf".to_string());
                    }
                    lhs / rhs
                }
                Op::Pow => lhs.powf(rhs),
                _ => unreachable!(),
            };
            check_finite(result)
        }
        ExprAst::In(lhs, items) => {
            let lhs = eval_float_ast(lhs)?;
            for item in items {
                let item = eval_float_ast(item)?;
                if compare_float_values(&lhs, &item, Op::Eq) {
                    return Ok(FloatValue::Number(1.0));
                }
            }
            Ok(FloatValue::Number(0.0))
        }
    }
}

fn check_finite(value: f64) -> Result<FloatValue, String> {
    if value.is_finite() {
        Ok(FloatValue::Number(value))
    } else {
        Err("non-finite result in %sysevalf".to_string())
    }
}

fn float_operand(value: &FloatValue) -> Result<f64, String> {
    match value {
        FloatValue::Number(value) => Ok(*value),
        FloatValue::Text(value) => value
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("non-numeric operand `{value}` in %sysevalf")),
    }
}

fn float_truthiness(value: &FloatValue) -> Result<bool, String> {
    match value {
        FloatValue::Number(value) => Ok(*value != 0.0),
        FloatValue::Text(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Ok(false);
            }
            trimmed
                .parse::<f64>()
                .map(|value| value != 0.0)
                .map_err(|_| format!("non-numeric value `{value}` cannot be used as a boolean"))
        }
    }
}

fn compare_float_values(lhs: &FloatValue, rhs: &FloatValue, op: Op) -> bool {
    match (float_comparison_value(lhs), float_comparison_value(rhs)) {
        (Some(lhs), Some(rhs)) => compare_ordered(lhs, rhs, op),
        _ => {
            let lhs = float_text(lhs);
            let rhs = float_text(rhs);
            compare_ordered(lhs.trim(), rhs.trim(), op)
        }
    }
}

fn float_comparison_value(value: &FloatValue) -> Option<f64> {
    match value {
        FloatValue::Number(value) => Some(*value),
        FloatValue::Text(value) => value.trim().parse().ok(),
    }
}

fn float_text(value: &FloatValue) -> String {
    match value {
        FloatValue::Number(value) => format!("{value}"),
        FloatValue::Text(value) => value.clone(),
    }
}

fn compare_ordered<T: PartialOrd + PartialEq>(lhs: T, rhs: T, op: Op) -> bool {
    match op {
        Op::Eq => lhs == rhs,
        Op::Ne => lhs != rhs,
        Op::Lt => lhs < rhs,
        Op::Le => lhs <= rhs,
        Op::Gt => lhs > rhs,
        Op::Ge => lhs >= rhs,
        _ => unreachable!(),
    }
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < input.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        let push_op = |tokens: &mut Vec<Token>, op, len| {
            tokens.push(Token {
                kind: TokenKind::Op(op),
            });
            len
        };
        if input[index..].starts_with("**") {
            index += push_op(&mut tokens, Op::Pow, 2);
            continue;
        }
        let mut matched_multi_operator = false;
        for (text, op) in [
            ("!=", Op::Ne),
            ("^=", Op::Ne),
            ("~=", Op::Ne),
            ("¬=", Op::Ne),
            ("<=", Op::Le),
            (">=", Op::Ge),
        ] {
            if input[index..].starts_with(text) {
                tokens.push(Token {
                    kind: TokenKind::Op(op),
                });
                index += text.len();
                matched_multi_operator = true;
                break;
            }
        }
        if matched_multi_operator {
            continue;
        }
        let single = match byte {
            b'(' => Some((TokenKind::LParen, 1)),
            b')' => Some((TokenKind::RParen, 1)),
            b',' => Some((TokenKind::Comma, 1)),
            b'+' => Some((TokenKind::Op(Op::Add), 1)),
            b'-' => Some((TokenKind::Op(Op::Sub), 1)),
            b'*' => Some((TokenKind::Op(Op::Mul), 1)),
            b'/' => Some((TokenKind::Op(Op::Div), 1)),
            b'=' => Some((TokenKind::Op(Op::Eq), 1)),
            b'<' => Some((TokenKind::Op(Op::Lt), 1)),
            b'>' => Some((TokenKind::Op(Op::Gt), 1)),
            b'&' => Some((TokenKind::Op(Op::And), 1)),
            b'|' => Some((TokenKind::Op(Op::Or), 1)),
            b'^' => Some((TokenKind::Op(Op::Not), 1)),
            b'~' => Some((TokenKind::Op(Op::Not), 1)),
            b'#' => Some((TokenKind::Op(Op::Xor), 1)),
            0xC2 if input[index..].starts_with("¬") => Some((TokenKind::Op(Op::Not), "¬".len())),
            _ => None,
        };
        if let Some((kind, len)) = single {
            tokens.push(Token { kind });
            index += len;
            continue;
        }
        if let Some(atom_end) = masked_atom_end(input, index) {
            tokens.push(Token {
                kind: TokenKind::Atom(quoting::unmask(&input[index..atom_end])),
            });
            index = atom_end;
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            let quote = byte;
            let start = index;
            index += 1;
            while index < input.len() {
                if bytes[index] == quote {
                    if bytes.get(index + 1) == Some(&quote) {
                        index += 2;
                    } else {
                        index += 1;
                        break;
                    }
                } else {
                    index += char_width_eval(input, index);
                }
            }
            if index > input.len() || !input[..index].ends_with(char::from(quote)) {
                return Err("unterminated quoted string in macro expression".to_string());
            }
            tokens.push(Token {
                kind: TokenKind::Atom(input[start..index].to_string()),
            });
            continue;
        }
        if byte.is_ascii_digit()
            || (byte == b'.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = index;
            if byte == b'.' {
                index += 1;
            }
            while index < input.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
            if byte != b'.'
                && bytes.get(index) == Some(&b'.')
                && bytes
                    .get(index + 1)
                    .is_none_or(|next| next.is_ascii_digit())
            {
                index += 1;
                while index < input.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
            }
            if matches!(bytes.get(index), Some(b'e' | b'E')) {
                let exponent_start = index;
                index += 1;
                if matches!(bytes.get(index), Some(b'+' | b'-')) {
                    index += 1;
                }
                let digits_start = index;
                while index < input.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                if digits_start == index {
                    index = exponent_start;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Number(input[start..index].to_string()),
            });
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while index < input.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            let word = &input[start..index];
            let op = match word.to_ascii_lowercase().as_str() {
                "and" => Some(Op::And),
                "or" => Some(Op::Or),
                "not" => Some(Op::Not),
                "in" => Some(Op::In),
                "eq" => Some(Op::Eq),
                "ne" => Some(Op::Ne),
                "lt" => Some(Op::Lt),
                "le" => Some(Op::Le),
                "gt" => Some(Op::Gt),
                "ge" => Some(Op::Ge),
                _ => None,
            };
            tokens.push(Token {
                kind: op.map_or(TokenKind::Atom(word.to_string()), TokenKind::Op),
            });
            continue;
        }
        return Err(format!(
            "unexpected character `{}` in macro expression",
            input[index..].chars().next().unwrap_or('\0')
        ));
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
    });
    Ok(tokens)
}

fn masked_atom_end(input: &str, start: usize) -> Option<usize> {
    let mut index = start;
    let mut masked = false;
    while index < input.len() {
        let ch = input[index..].chars().next()?;
        if ch.is_ascii_whitespace()
            || (ch.is_ascii()
                && matches!(
                    ch,
                    '(' | ')'
                        | ','
                        | '+'
                        | '-'
                        | '*'
                        | '/'
                        | '='
                        | '<'
                        | '>'
                        | '&'
                        | '|'
                        | '^'
                        | '~'
                        | '#'
                        | '\''
                        | '"'
                ))
        {
            break;
        }
        masked |= quoting::is_masked(ch);
        index += ch.len_utf8();
    }
    (masked && index > start).then_some(index)
}

fn char_width_eval(text: &str, index: usize) -> usize {
    text[index..]
        .chars()
        .next()
        .map(char::len_utf8)
        .unwrap_or(1)
}
