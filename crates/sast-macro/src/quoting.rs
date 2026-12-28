pub(crate) fn is_masked(ch: char) -> bool {
    ('\u{E000}'..='\u{E07F}').contains(&ch)
}

pub(crate) fn mask_ascii(byte: u8) -> char {
    char::from_u32(0xE000 + u32::from(byte)).expect("ASCII mask character")
}

pub(crate) fn unmask_char(ch: char) -> Option<char> {
    if !is_masked(ch) {
        return None;
    }
    char::from_u32(ch as u32 - 0xE000)
}

pub(crate) fn has_masks(text: &str) -> bool {
    text.chars().any(is_masked)
}

pub(crate) fn unmask(text: &str) -> String {
    if !has_masks(text) {
        return text.to_string();
    }
    text.chars()
        .map(|ch| unmask_char(ch).unwrap_or(ch))
        .collect()
}

pub(crate) fn mask_superq(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii() {
            output.push(mask_ascii(ch as u8));
        } else {
            output.push(ch);
        }
    }
    output
}

pub(crate) fn mask_str_chars(text: &str) -> String {
    mask_selected(text, false)
}

pub(crate) fn mask_nr_chars(text: &str) -> String {
    mask_selected(text, true)
}

pub(crate) fn mask_bquote_chars(text: &str) -> String {
    mask_selected(text, false)
}

pub(crate) fn mask_nrbquote_chars(text: &str) -> String {
    mask_selected(text, true)
}

fn mask_selected(text: &str, include_macro_triggers: bool) -> String {
    let mut output = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii()
            && (matches!(
                ch,
                ';' | ','
                    | '('
                    | ')'
                    | '\''
                    | '"'
                    | '+'
                    | '-'
                    | '*'
                    | '/'
                    | '<'
                    | '>'
                    | '='
                    | '^'
                    | '~'
                    | '|'
            ) || (include_macro_triggers && matches!(ch, '&' | '%')))
        {
            output.push(mask_ascii(ch as u8));
        } else {
            output.push(ch);
        }
    }
    output
}

pub(crate) fn unescape_str_escapes(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            let Some(next) = chars.next() else {
                output.push(ch);
                break;
            };
            if matches!(next, '\'' | '"' | '(' | ')' | '%' | '&') {
                output.push(mask_ascii(next as u8));
            } else {
                output.push(ch);
                output.push(next);
            }
        } else {
            output.push(ch);
        }
    }
    output
}
