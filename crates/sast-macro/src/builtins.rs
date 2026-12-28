use crate::{eval, quoting};

pub(crate) fn eval_string_builtin(name: &str, args: &[String]) -> Result<String, String> {
    let quoted = matches!(name, "qscan" | "qsubstr" | "qupcase" | "qlowcase");
    let base_name = if quoted {
        name.strip_prefix('q').unwrap_or(name)
    } else {
        name
    };
    let cleaned_args = args
        .iter()
        .map(|arg| quoting::unmask(arg))
        .collect::<Vec<_>>();
    let value = eval_string_builtin_inner(base_name, &cleaned_args)?;
    if quoted {
        Ok(quoting::mask_nrbquote_chars(&value))
    } else {
        Ok(value)
    }
}

fn eval_string_builtin_inner(name: &str, args: &[String]) -> Result<String, String> {
    match name {
        "upcase" => {
            expect_args(name, args, 1, 1)?;
            Ok(trim_ascii(&args[0]).to_uppercase())
        }
        "lowcase" => {
            expect_args(name, args, 1, 1)?;
            Ok(trim_ascii(&args[0]).to_lowercase())
        }
        "length" => {
            expect_args(name, args, 1, 1)?;
            Ok(trim_ascii(&args[0]).chars().count().to_string())
        }
        "index" => {
            expect_args(name, args, 2, 2)?;
            let source = trim_ascii(&args[0]);
            let excerpt = trim_ascii(&args[1]);
            if excerpt.is_empty() {
                return Ok("0".to_string());
            }
            Ok(source
                .find(excerpt)
                .map(|byte_index| (source[..byte_index].chars().count() + 1).to_string())
                .unwrap_or_else(|| "0".to_string()))
        }
        "substr" => eval_substr(args),
        "scan" => eval_scan(args),
        _ => Err(format!("unknown string macro function `%{name}`")),
    }
}

fn expect_args(name: &str, args: &[String], min: usize, max: usize) -> Result<(), String> {
    if args.len() < min || args.len() > max {
        return Err(format!(
            "`%{name}` expects {expected}, got {}",
            args.len(),
            expected = if min == max {
                format!("{min} argument{}", if min == 1 { "" } else { "s" })
            } else {
                format!("{min} to {max} arguments")
            }
        ));
    }
    Ok(())
}

fn eval_substr(args: &[String]) -> Result<String, String> {
    expect_args("substr", args, 2, 3)?;
    let text = trim_ascii(&args[0]);
    let chars = text.chars().collect::<Vec<_>>();
    let pos = eval::eval_int(&args[1])?;
    if pos < 1 || pos > chars.len() as i64 {
        return Err("position out of range in %substr".to_string());
    }
    let start = (pos - 1) as usize;
    if args.len() == 2 {
        return Ok(chars[start..].iter().collect());
    }

    let len = eval::eval_int(&args[2])?;
    if len < 0 {
        return Err("negative length in %substr".to_string());
    }
    if len == 0 {
        return Ok(String::new());
    }
    let len = usize::try_from(len).map_err(|_| "length out of range in %substr".to_string())?;
    if len > chars.len() - start {
        return Err("length out of range in %substr".to_string());
    }
    Ok(chars[start..start + len].iter().collect())
}

fn eval_scan(args: &[String]) -> Result<String, String> {
    expect_args("scan", args, 2, 3)?;
    let text = trim_ascii(&args[0]);
    let count = eval::eval_int(&args[1])?;
    if count == 0 {
        return Ok(String::new());
    }

    let explicit_delimiters = args.get(2).map(String::as_str).and_then(|raw| {
        if !raw.is_empty() && raw.chars().all(|ch| ch == ' ') {
            Some(" ".to_string())
        } else {
            let trimmed = trim_ascii(raw);
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    });
    let is_delimiter = |ch: char| {
        if let Some(delimiters) = &explicit_delimiters {
            delimiters.chars().any(|delimiter| delimiter == ch)
        } else {
            is_default_scan_delimiter(ch)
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

    let magnitude = count.unsigned_abs() as usize;
    let word = if count > 0 {
        words.get(magnitude.saturating_sub(1))
    } else if magnitude <= words.len() {
        words.get(words.len() - magnitude)
    } else {
        None
    };
    Ok(word.cloned().unwrap_or_default())
}

fn is_default_scan_delimiter(ch: char) -> bool {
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

fn trim_ascii(value: &str) -> &str {
    value.trim_matches(|ch: char| ch.is_ascii_whitespace())
}
