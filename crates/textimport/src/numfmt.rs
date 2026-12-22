//! Number cells as the spreadsheet shows them: through the cell's number format code (dates as
//! dates, currency with its symbol, percentages), or in General form with at most the Decimal
//! Places of the Spreadsheet Import Options.

/// The text of a number cell whose format code is `code` (`None`: General). A code whose section
/// for the value is General or the Text format (`@`), colour and locale tags aside, shows the
/// number in General form.
pub(crate) fn shown(code: Option<&str>, value: f64, date_1904: bool, decimals: Option<u8>) -> String {
    match code.map(str::trim).filter(|c| !c.is_empty()) {
        None => general(value, decimals),
        Some(code) => general_section(code, value, decimals).unwrap_or_else(|| craft_drawingml::numfmt::format_dated(code, value, None, date_1904)),
    }
}

/// `value` in General form, with at most `decimals` fraction digits.
fn general(value: f64, decimals: Option<u8>) -> String {
    let text = crate::xlsx::general(value);
    match decimals {
        Some(d) => crate::sheet::round_decimals(&text, d),
        None => text,
    }
}

/// The text of `value` when the section of `code` it takes is General or `@`; `None` for any
/// other section, and for a code with conditions (`[>100]`), which picks sections its own way.
/// A negative or zero section shows the magnitude, after a leading `-` the section may write.
fn general_section(code: &str, value: f64, decimals: Option<u8>) -> Option<String> {
    let sections = split_sections(code);
    if sections.iter().any(|s| tags(s).any(|t| t.starts_with(['<', '>', '=']))) {
        return None;
    }
    let (section, own_sign) = match sections.as_slice() {
        [_, neg, ..] if value < 0.0 => (*neg, false),
        [_, _, zero, ..] if value == 0.0 => (*zero, false),
        [first, ..] => (*first, true),
        [] => return None,
    };
    // A currency tag (`[$€-407]`) writes its symbol; a locale tag (`[$-409]`) writes nothing.
    if tags(section).any(|t| t.strip_prefix('$').is_some_and(|rest| !rest.is_empty() && !rest.starts_with('-'))) {
        return None;
    }
    let bare = untagged(section);
    let bare = bare.trim();
    let (prefix, rest) = bare.strip_prefix('-').map_or(("", bare), |r| ("-", r.trim()));
    if !(rest.eq_ignore_ascii_case("general") || rest == "@") {
        return None;
    }
    let magnitude = if own_sign { value } else { value.abs() };
    Some(format!("{prefix}{}", general(magnitude, decimals)))
}

/// The sections of a format code, split at the `;` outside quotes, escapes and tags.
fn split_sections(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut quoted, mut tag, mut escaped) = (0, false, false, false);
    for (i, c) in code.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if !quoted => escaped = true,
            '"' => quoted = !quoted,
            '[' if !quoted => tag = true,
            ']' if !quoted => tag = false,
            ';' if !quoted && !tag => {
                out.push(code.get(start..i).unwrap_or_default());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(code.get(start..).unwrap_or_default());
    out
}

/// The contents of a section's `[...]` tags.
fn tags(section: &str) -> impl Iterator<Item = &str> {
    section.split('[').skip(1).filter_map(|s| s.split_once(']').map(|(t, _)| t))
}

/// A section without its `[...]` tags.
fn untagged(section: &str) -> String {
    let mut out = String::with_capacity(section.len());
    let mut tag = false;
    for c in section.chars() {
        match c {
            '[' => tag = true,
            ']' => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out
}
