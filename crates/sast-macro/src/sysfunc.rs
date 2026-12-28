use crate::quoting;

const MAX_SYSFUNC_RESULT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SysfuncCall {
    pub name: String,
    pub args: Vec<String>,
    pub format: Option<String>,
}

pub(crate) fn parse_sysfunc_call(input: &str) -> Result<SysfuncCall, String> {
    let input = input.trim_ascii();
    let mut name_end = 0usize;
    while name_end < input.len()
        && (input.as_bytes()[name_end].is_ascii_alphanumeric()
            || input.as_bytes()[name_end] == b'_')
    {
        name_end += 1;
    }
    if name_end == 0 {
        return Err("expected function name in %sysfunc".to_string());
    }
    let name = input[..name_end].to_ascii_lowercase();
    let open = skip_ws(input, name_end);
    if input.as_bytes().get(open) != Some(&b'(') {
        return Err(format!("expected `(` after `%sysfunc` function `{name}`"));
    }
    let close = balanced_close(input, open)
        .ok_or_else(|| format!("unclosed argument list for `%sysfunc` function `{name}`"))?;
    let args = if open + 1 == close {
        Vec::new()
    } else {
        split_commas(input, open + 1, close)
            .into_iter()
            .map(|(start, end)| quoting::unmask(&input[start..end]))
            .collect::<Vec<_>>()
    };

    let mut rest = skip_ws(input, close + 1);
    let format = if rest < input.len() {
        if input.as_bytes()[rest] != b',' {
            return Err("unexpected text after %sysfunc function call".to_string());
        }
        rest = skip_ws(input, rest + 1);
        let value = input[rest..].trim_ascii();
        if value.is_empty() {
            return Err("missing format after comma in %sysfunc".to_string());
        }
        Some(quoting::unmask(value))
    } else {
        None
    };

    Ok(SysfuncCall { name, args, format })
}

pub(crate) fn eval_pure_sysfunc(name: &str, args: &[String]) -> Option<Result<String, String>> {
    if !matches!(
        name,
        "strip"
            | "trim"
            | "left"
            | "right"
            | "compbl"
            | "compress"
            | "tranwrd"
            | "translate"
            | "cat"
            | "cats"
            | "catt"
            | "catx"
            | "countw"
            | "countc"
            | "find"
            | "index"
            | "length"
            | "lengthn"
            | "upcase"
            | "lowcase"
            | "propcase"
            | "substr"
            | "scan"
            | "reverse"
            | "repeat"
            | "abs"
            | "int"
            | "ceil"
            | "floor"
            | "round"
            | "mod"
            | "min"
            | "max"
            | "sum"
            | "sqrt"
            | "log"
            | "log10"
            | "exp"
    ) {
        return None;
    }
    Some(eval_known(name, args))
}

fn eval_known(name: &str, args: &[String]) -> Result<String, String> {
    match name {
        "strip" => {
            expect_args(name, args, 1, 1)?;
            Ok(args[0].trim().to_string())
        }
        "trim" => {
            expect_args(name, args, 1, 1)?;
            Ok(args[0].trim_end().to_string())
        }
        "left" => {
            expect_args(name, args, 1, 1)?;
            Ok(args[0].trim_start().to_string())
        }
        "right" => {
            expect_args(name, args, 1, 1)?;
            Ok(args[0].trim().to_string())
        }
        "compbl" => {
            expect_args(name, args, 1, 1)?;
            Ok(compbl(&args[0]))
        }
        "compress" => eval_compress(args),
        "tranwrd" => {
            expect_args(name, args, 3, 3)?;
            let target = separator_arg(&args[1]);
            if target.is_empty() {
                return Ok(args[0].clone());
            }
            Ok(args[0].replace(&target, &separator_arg(&args[2])))
        }
        "translate" => {
            expect_args(name, args, 3, 3)?;
            let to = separator_arg(&args[1]).chars().collect::<Vec<_>>();
            let from = separator_arg(&args[2]).chars().collect::<Vec<_>>();
            Ok(args[0]
                .chars()
                .map(|ch| {
                    from.iter()
                        .position(|candidate| *candidate == ch)
                        .map_or(ch, |index| to.get(index).copied().unwrap_or(' '))
                })
                .collect())
        }
        "cat" => {
            expect_args(name, args, 1, usize::MAX)?;
            Ok(args.concat())
        }
        "cats" => {
            expect_args(name, args, 1, usize::MAX)?;
            Ok(args.iter().map(|arg| arg.trim()).collect())
        }
        "catt" => {
            expect_args(name, args, 1, usize::MAX)?;
            Ok(args.iter().map(|arg| arg.trim_end()).collect())
        }
        "catx" => {
            expect_args(name, args, 2, usize::MAX)?;
            let delimiter = separator_arg(&args[0]);
            Ok(args[1..]
                .iter()
                .map(|arg| arg.trim())
                .filter(|arg| !arg.is_empty())
                .collect::<Vec<_>>()
                .join(&delimiter))
        }
        "countw" => {
            expect_args(name, args, 1, 2)?;
            let delimiter = args.get(1).map(|value| separator_arg(value));
            Ok(scan_words(args[0].trim(), delimiter.as_deref())
                .len()
                .to_string())
        }
        "countc" => {
            expect_args(name, args, 2, 2)?;
            let chars = separator_arg(&args[1]);
            Ok(args[0]
                .chars()
                .filter(|ch| chars.chars().any(|needle| needle == *ch))
                .count()
                .to_string())
        }
        "find" => eval_find(args),
        "index" => {
            expect_args(name, args, 2, 2)?;
            Ok(find_1based(&args[0], &separator_arg(&args[1]), false, 1).to_string())
        }
        "length" => {
            expect_args(name, args, 0, 1)?;
            let len = args
                .first()
                .map_or("", String::as_str)
                .trim_end()
                .chars()
                .count();
            Ok(if len == 0 {
                "1".to_string()
            } else {
                len.to_string()
            })
        }
        "lengthn" => {
            expect_args(name, args, 0, 1)?;
            Ok(args
                .first()
                .map_or("", String::as_str)
                .trim_end()
                .chars()
                .count()
                .to_string())
        }
        "upcase" => {
            expect_args(name, args, 1, 1)?;
            Ok(args[0].trim().to_uppercase())
        }
        "lowcase" => {
            expect_args(name, args, 1, 1)?;
            Ok(args[0].trim().to_lowercase())
        }
        "propcase" => {
            expect_args(name, args, 1, 1)?;
            Ok(propcase(args[0].trim()))
        }
        "substr" => eval_substr(args),
        "scan" => {
            expect_args(name, args, 2, 3)?;
            let count = parse_integer(&args[1], name)?;
            let delimiter = args.get(2).map(|value| separator_arg(value));
            Ok(scan_word(args[0].trim(), count, delimiter.as_deref()))
        }
        "reverse" => {
            expect_args(name, args, 1, 1)?;
            Ok(args[0].chars().rev().collect())
        }
        "repeat" => {
            expect_args(name, args, 2, 2)?;
            let count = parse_integer(&args[1], name)?;
            if count < 0 {
                return Err("negative repeat count in %sysfunc repeat".to_string());
            }
            let copies = count
                .checked_add(1)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| "repeat count out of range".to_string())?;
            if copies.saturating_mul(args[0].len()) > MAX_SYSFUNC_RESULT_BYTES {
                return Err("repeat result exceeds %sysfunc safety limit".to_string());
            }
            Ok(args[0].repeat(copies))
        }
        "abs" | "int" | "ceil" | "floor" | "round" | "mod" | "min" | "max" | "sum" | "sqrt"
        | "log" | "log10" | "exp" => eval_numeric(name, args),
        _ => unreachable!("unknown pure sysfunc"),
    }
}

fn eval_compress(args: &[String]) -> Result<String, String> {
    expect_args("compress", args, 1, 3)?;
    if args.len() == 1 {
        return Ok(args[0]
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect());
    }
    let chars = separator_arg(&args[1]);
    let modifiers = args
        .get(2)
        .map(|value| separator_arg(value))
        .unwrap_or_default();
    let keep = modifiers.chars().any(|ch| matches!(ch, 'k' | 'K'));
    let insensitive = modifiers.chars().any(|ch| matches!(ch, 'i' | 'I'));
    let selected = |ch: char| {
        let explicit = chars
            .chars()
            .any(|needle| needle == ch || (insensitive && needle.eq_ignore_ascii_case(&ch)));
        explicit
            || modifiers.chars().any(|modifier| match modifier {
                'd' | 'D' => ch.is_ascii_digit(),
                'a' | 'A' => ch.is_ascii_alphabetic(),
                's' | 'S' => ch.is_ascii_whitespace(),
                'p' | 'P' => ch.is_ascii_punctuation(),
                _ => false,
            })
    };
    Ok(args[0]
        .chars()
        .filter(|ch| if keep { selected(*ch) } else { !selected(*ch) })
        .collect())
}

fn eval_find(args: &[String]) -> Result<String, String> {
    expect_args("find", args, 2, 4)?;
    let modifiers = args
        .get(2)
        .map(|value| separator_arg(value))
        .unwrap_or_default();
    let insensitive = modifiers.chars().any(|ch| matches!(ch, 'i' | 'I'));
    let start = if let Some(raw) = args.get(3) {
        parse_integer(raw, "find")?
    } else {
        1
    };
    if start < 1 {
        return Ok("0".to_string());
    }
    Ok(find_1based(&args[0], &separator_arg(&args[1]), insensitive, start).to_string())
}

fn find_1based(source: &str, needle: &str, insensitive: bool, start: i64) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let skip = usize::try_from(start - 1).unwrap_or(usize::MAX);
    let byte_start = source
        .char_indices()
        .nth(skip)
        .map_or(source.len(), |(index, _)| index);
    let haystack = &source[byte_start..];
    let (haystack, needle) = if insensitive {
        (haystack.to_lowercase(), needle.to_lowercase())
    } else {
        (haystack.to_string(), needle.to_string())
    };
    haystack
        .find(&needle)
        .map(|byte| source[..byte_start].chars().count() + haystack[..byte].chars().count() + 1)
        .unwrap_or(0)
}

fn eval_substr(args: &[String]) -> Result<String, String> {
    expect_args("substr", args, 2, 3)?;
    let chars = args[0].chars().collect::<Vec<_>>();
    let pos = parse_integer(&args[1], "substr")?;
    if pos < 1 || pos > chars.len() as i64 {
        return Err("position out of range in %sysfunc substr".to_string());
    }
    let start = (pos - 1) as usize;
    if args.len() == 2 {
        return Ok(chars[start..].iter().collect());
    }
    let len = parse_integer(&args[2], "substr")?;
    if len < 0 {
        return Err("negative length in %sysfunc substr".to_string());
    }
    let len =
        usize::try_from(len).map_err(|_| "length out of range in %sysfunc substr".to_string())?;
    if len > chars.len() - start {
        return Err("length out of range in %sysfunc substr".to_string());
    }
    Ok(chars[start..start + len].iter().collect())
}

fn eval_numeric(name: &str, args: &[String]) -> Result<String, String> {
    match name {
        "abs" | "int" | "ceil" | "floor" | "sqrt" | "log" | "log10" | "exp" => {
            expect_args(name, args, 1, 1)?;
            let x = number(&args[0], name)?;
            let value = match name {
                "abs" => x.abs(),
                "int" => x.trunc(),
                "ceil" => x.ceil(),
                "floor" => x.floor(),
                "sqrt" => {
                    if x < 0.0 {
                        return Err("negative argument in %sysfunc sqrt".to_string());
                    }
                    x.sqrt()
                }
                "log" => {
                    if x <= 0.0 {
                        return Err("non-positive argument in %sysfunc log".to_string());
                    }
                    x.ln()
                }
                "log10" => {
                    if x <= 0.0 {
                        return Err("non-positive argument in %sysfunc log10".to_string());
                    }
                    x.log10()
                }
                "exp" => x.exp(),
                _ => unreachable!(),
            };
            finite_number(value, name).map(format_number)
        }
        "round" => {
            expect_args(name, args, 1, 2)?;
            let x = number(&args[0], name)?;
            let unit = args.get(1).map_or(Ok(1.0), |raw| number(raw, name))?;
            if unit == 0.0 {
                return Err("zero rounding unit in %sysfunc round".to_string());
            }
            finite_number((x / unit).round() * unit, name).map(format_number)
        }
        "mod" => {
            expect_args(name, args, 2, 2)?;
            let x = number(&args[0], name)?;
            let y = number(&args[1], name)?;
            if y == 0.0 {
                return Err("division by zero in %sysfunc mod".to_string());
            }
            finite_number(x % y, name).map(format_number)
        }
        "min" | "max" | "sum" => {
            expect_args(name, args, 1, usize::MAX)?;
            let values = args
                .iter()
                .map(|raw| number(raw, name))
                .collect::<Result<Vec<_>, _>>()?;
            let value = match name {
                "min" => values.iter().copied().fold(f64::INFINITY, f64::min),
                "max" => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                "sum" => values.iter().sum(),
                _ => unreachable!(),
            };
            finite_number(value, name).map(format_number)
        }
        _ => unreachable!(),
    }
}

pub(crate) fn apply_format(value: &str, format: &str) -> Result<String, String> {
    let format = format.trim_ascii();
    let lower = format.to_ascii_lowercase();
    if lower == "$upcase." {
        return Ok(value.to_uppercase());
    }
    if lower.starts_with('$') && lower.ends_with('.') {
        let width = &lower[1..lower.len() - 1];
        if !width.is_empty() && width.chars().all(|ch| ch.is_ascii_digit()) {
            return Ok(value.to_string());
        }
    }
    if lower == "best."
        || lower.strip_prefix("best").is_some_and(|rest| {
            rest.ends_with('.')
                && rest[..rest.len() - 1].chars().all(|ch| ch.is_ascii_digit())
                && rest.len() > 1
        })
    {
        return number(value, "format").map(format_number);
    }
    if let Some(width) = lower
        .strip_prefix('z')
        .and_then(|rest| rest.strip_suffix('.'))
        .and_then(|rest| rest.parse::<usize>().ok())
    {
        let integer = number(value, "format")?.trunc() as i64;
        let sign = if integer < 0 { "-" } else { "" };
        let digits = integer.unsigned_abs().to_string();
        let width = width.saturating_sub(sign.len());
        if width > MAX_SYSFUNC_RESULT_BYTES {
            return Err("zero-padded format width exceeds %sysfunc safety limit".to_string());
        }
        return Ok(format!("{sign}{digits:0>width$}"));
    }

    let (kind, width_decimals) = if let Some(rest) = lower.strip_prefix("comma") {
        ("comma", rest)
    } else if let Some(rest) = lower.strip_prefix("percent") {
        ("percent", rest)
    } else {
        ("fixed", lower.as_str())
    };
    if let Some(width) = width_decimals.strip_suffix('.')
        && !width.is_empty()
        && width.chars().all(|ch| ch.is_ascii_digit())
    {
        let decimals = 0usize;
        let numeric = number(value, "format")?;
        return format_numeric_kind(numeric, kind, decimals);
    }
    if let Some((width, decimals)) = width_decimals.split_once('.')
        && !width.is_empty()
        && width.chars().all(|ch| ch.is_ascii_digit())
        && !decimals.is_empty()
        && decimals.chars().all(|ch| ch.is_ascii_digit())
    {
        let decimals = decimals
            .parse::<usize>()
            .map_err(|_| "invalid decimals".to_string())?;
        if decimals > 32 {
            return Err(format!("unsupported %sysfunc format `{format}`"));
        }
        let mut numeric = number(value, "format")?;
        if kind == "percent" {
            numeric *= 100.0;
        }
        let formatted = format!("{numeric:.decimals$}");
        let formatted = if kind == "comma" {
            add_commas(&formatted)
        } else {
            formatted
        };
        return Ok(if kind == "percent" {
            format!("{formatted}%")
        } else {
            formatted
        });
    }
    Err(format!("unsupported %sysfunc format `{format}`"))
}

fn format_numeric_kind(value: f64, kind: &str, decimals: usize) -> Result<String, String> {
    let mut value = value;
    if kind == "percent" {
        value *= 100.0;
    }
    let formatted = format!("{value:.decimals$}");
    let formatted = if kind == "comma" {
        add_commas(&formatted)
    } else {
        formatted
    };
    Ok(if kind == "percent" {
        format!("{formatted}%")
    } else {
        formatted
    })
}

fn add_commas(value: &str) -> String {
    let (integer, fraction) = value.split_once('.').unwrap_or((value, ""));
    let (sign, digits) = integer
        .strip_prefix('-')
        .map_or(("", integer), |rest| ("-", rest));
    let mut output = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            output.push(',');
        }
        output.push(ch);
    }
    if fraction.is_empty() {
        format!("{sign}{output}")
    } else {
        format!("{sign}{output}.{fraction}")
    }
}

fn scan_words(text: &str, delimiters: Option<&str>) -> Vec<String> {
    let is_delimiter = |ch: char| {
        if let Some(delimiters) = delimiters {
            delimiters.chars().any(|delimiter| delimiter == ch)
        } else {
            ch.is_ascii_whitespace()
                || matches!(
                    ch,
                    '.' | '<'
                        | '('
                        | '+'
                        | '&'
                        | '!'
                        | '$'
                        | '*'
                        | ')'
                        | ';'
                        | '^'
                        | '-'
                        | '/'
                        | ','
                        | '%'
                        | '|'
                )
        }
    };
    let mut words = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if is_delimiter(ch) {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn scan_word(text: &str, count: i64, delimiters: Option<&str>) -> String {
    if count == 0 {
        return String::new();
    }
    let words = scan_words(text, delimiters);
    let magnitude = count.unsigned_abs() as usize;
    let word = if count > 0 {
        words.get(magnitude.saturating_sub(1))
    } else if magnitude <= words.len() {
        words.get(words.len() - magnitude)
    } else {
        None
    };
    word.cloned().unwrap_or_default()
}

fn compbl(value: &str) -> String {
    let mut output = String::new();
    let mut in_blank = false;
    for ch in value.chars() {
        if ch == ' ' {
            if !in_blank {
                output.push(' ');
            }
            in_blank = true;
        } else {
            in_blank = false;
            output.push(ch);
        }
    }
    output
}

fn propcase(value: &str) -> String {
    let mut output = String::new();
    let mut word_start = true;
    for ch in value.chars() {
        if ch.is_alphanumeric() {
            if word_start {
                output.extend(ch.to_uppercase());
                word_start = false;
            } else {
                output.extend(ch.to_lowercase());
            }
        } else {
            word_start = true;
            output.push(ch);
        }
    }
    output
}

fn separator_arg(value: &str) -> String {
    if !value.is_empty() && value.chars().all(|ch| ch == ' ') {
        " ".to_string()
    } else {
        value.trim_ascii().to_string()
    }
}

fn number(raw: &str, name: &str) -> Result<f64, String> {
    let value = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("expected numeric argument in %sysfunc {name}, got `{raw}`"))?;
    if !value.is_finite() {
        return Err(format!("non-finite numeric argument in %sysfunc {name}"));
    }
    Ok(value)
}

fn finite_number(value: f64, name: &str) -> Result<f64, String> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("non-finite result in %sysfunc {name}"))
    }
}

fn parse_integer(raw: &str, name: &str) -> Result<i64, String> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| format!("expected integer argument in %sysfunc {name}, got `{raw}`"))
}

fn format_number(value: f64) -> String {
    let normalized = if value == 0.0 { 0.0 } else { value };
    if normalized.fract() == 0.0 && normalized >= i64::MIN as f64 && normalized <= i64::MAX as f64 {
        return (normalized as i64).to_string();
    }
    let mut output = format!("{normalized:.12}");
    while output.contains('.') && output.ends_with('0') {
        output.pop();
    }
    if output.ends_with('.') {
        output.pop();
    }
    output
}

fn expect_args(name: &str, args: &[String], min: usize, max: usize) -> Result<(), String> {
    if args.len() < min || args.len() > max {
        return Err(format!(
            "`%sysfunc {name}` expects {min} to {max} arguments, got {}",
            args.len()
        ));
    }
    Ok(())
}

fn skip_ws(text: &str, mut index: usize) -> usize {
    while index < text.len() && text.as_bytes()[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn balanced_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = open;
    while index < text.len() {
        match text.as_bytes()[index] {
            b'\'' => index = quoted_end(text, index, b'\''),
            b'"' => index = quoted_end(text, index, b'"'),
            b'(' => {
                depth += 1;
                index += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
                index += 1;
            }
            _ => index += char_width(text, index),
        }
    }
    None
}

fn split_commas(text: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let mut part_start = start;
    let mut depth = 0usize;
    let mut index = start;
    while index < end {
        match text.as_bytes()[index] {
            b'\'' => index = quoted_end(text, index, b'\''),
            b'"' => index = quoted_end(text, index, b'"'),
            b'(' => {
                depth += 1;
                index += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            b',' if depth == 0 => {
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

fn quoted_end(text: &str, start: usize, quote: u8) -> usize {
    let mut index = start + 1;
    while index < text.len() {
        if text.as_bytes()[index] == quote {
            if text.as_bytes().get(index + 1) == Some(&quote) {
                index += 2;
            } else {
                return index + 1;
            }
        } else {
            index += char_width(text, index);
        }
    }
    index
}

fn char_width(text: &str, index: usize) -> usize {
    text[index..].chars().next().map_or(1, char::len_utf8)
}
