//! Presentation MathML as the LaTeX subset of [`crate::math`], so an equation read from a file can
//! be edited. The conversion is all or nothing: markup the typesetter has no counterpart for is an
//! error that names it, and the caller keeps the equation's drawing (or its text) instead.
//!
//! Attributes that only style the equation (`mathcolor`, `mathsize`, column alignment, spacing) are
//! not carried over.

use std::fmt::Write as _;

use craft_xml::El;

use super::{BIG_OPS, FUNCTIONS, Fonts, command_for};

/// Elements inside one another. Each can cost the LaTeX parser a few levels of its own
/// ([`super::MAX_NESTING`]), which leaves out what is nested deeper.
const MAX_DEPTH: usize = 48;
/// Longest MathML converted.
const MAX_BYTES: usize = 1 << 20;

type Latex = Result<String, String>;

/// The `<math>` element `mathml` as LaTeX, or why it can't be.
pub fn to_latex(mathml: &str) -> Latex {
    let limits = craft_xml::Limits { max_input: MAX_BYTES, ..craft_xml::Limits::DEFAULT };
    // Repairs and dropped entities would change the equation unseen.
    let options = craft_xml::Options { strict: true, unknown_entity: craft_xml::UnknownEntity::Error, ..Default::default() };
    let root = options.with_limits(limits).parse(mathml.as_bytes()).map_err(|e| e.to_string())?;
    if root.local() != "math" {
        return Err(format!("{} is not a math element", root.local()));
    }
    let latex = Converter { fonts: Fonts::load() }.element(&root, 0)?;
    if latex.is_empty() { Err("the equation is empty".into()) } else { Ok(latex) }
}

struct Converter {
    fonts: Fonts,
}

impl Converter {
    fn element(&self, e: &El, depth: usize) -> Latex {
        let name = e.local();
        if depth > MAX_DEPTH {
            return Err("it is nested too deeply".into());
        }
        if !matches!(name, "mi" | "mo" | "mn" | "mtext" | "annotation") && !e.text().trim().is_empty() {
            return Err(format!("text directly in {name}"));
        }
        if let Some(variant) = e.attr("mathvariant")
            && !matches!((name, variant), ("mi", "normal" | "italic") | ("mo" | "mn" | "mtext", "normal"))
        {
            return Err(format!("mathvariant {variant}"));
        }
        let kids: Vec<&El> = e.elements().collect();
        let arg = |k: &El| self.element(k, depth + 1).map(|s| format!("{{{s}}}"));
        match (name, kids.as_slice()) {
            ("math" | "mrow" | "mstyle", _) => self.row(&kids, depth),
            ("semantics", [first, ..]) => self.element(first, depth + 1),
            ("mi", []) => self.identifier(e),
            ("mo", []) => self.operator(&token(e)),
            ("mn", []) => self.number(&token(e)),
            ("mtext", []) => text(e),
            ("mfrac", [a, b]) if !e.attr("linethickness").is_some_and(is_zero) && e.attr("bevelled") != Some("true") => {
                Ok(format!("\\frac{}{}", arg(a)?, arg(b)?))
            }
            ("msqrt", _) => Ok(format!("\\sqrt{{{}}}", self.row(&kids, depth)?)),
            ("mroot", [body, index]) => {
                let index = self.element(index, depth + 1)?;
                // The parser ends the index at its first `]`.
                if index.contains(']') {
                    return Err("a root index with a bracket".into());
                }
                Ok(format!("\\sqrt[{index}]{}", arg(body)?))
            }
            ("msub", [base, sub]) => Ok(format!("{}_{}", self.side_base(base, depth)?, arg(sub)?)),
            ("msup", [base, sup]) => Ok(format!("{}^{}", self.side_base(base, depth)?, arg(sup)?)),
            ("msubsup", [base, sub, sup]) => Ok(format!("{}_{}^{}", self.side_base(base, depth)?, arg(sub)?, arg(sup)?)),
            ("munder", [base, sub]) if takes_limits(base) => Ok(format!("{}_{}", self.limits_base(base, depth)?, arg(sub)?)),
            ("mover", [base, sup]) if takes_limits(base) => Ok(format!("{}^{}", self.limits_base(base, depth)?, arg(sup)?)),
            ("munderover", [base, sub, sup]) if takes_limits(base) => Ok(format!("{}_{}^{}", self.limits_base(base, depth)?, arg(sub)?, arg(sup)?)),
            ("mfenced", _) => self.fenced(e, &kids, depth),
            ("mtable", _) => self.table(&kids, depth),
            _ => Err(format!("the element {name}")),
        }
    }

    /// Elements side by side. Operators that fence the whole row stretch around tall content.
    fn row(&self, kids: &[&El], depth: usize) -> Latex {
        let (inner, fence) = match fence_of(kids) {
            Some((inner, open, close)) => (inner, Some((open, close))),
            None => (kids, None),
        };
        let mut out = String::new();
        for k in inner {
            join(&mut out, &self.element(k, depth + 1)?);
        }
        match fence {
            Some((open, close)) => self.fence(&open, &out, &close),
            None => Ok(out),
        }
    }

    /// What a script hangs on: one atom as it is, more in braces.
    fn base(&self, e: &El, depth: usize) -> Latex {
        let s = self.element(e, depth + 1)?;
        let command = s.strip_prefix('\\').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphabetic()));
        let atom = command || s.chars().count() == 1 || (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.'));
        Ok(if atom { s } else { format!("{{{s}}}") })
    }

    /// [`Self::base`] with its scripts beside it, where the typesetter puts them for anything but a
    /// big operator.
    fn side_base(&self, e: &El, depth: usize) -> Latex {
        let base = self.base(e, depth)?;
        Ok(if is_big_op(&base) { base + "\\nolimits" } else { base })
    }

    /// [`Self::base`] with its scripts above and below it, where the typesetter puts them only for
    /// a big operator.
    fn limits_base(&self, e: &El, depth: usize) -> Latex {
        let base = self.base(e, depth)?;
        Ok(if is_big_op(&base) { base } else { base + "\\limits" })
    }

    fn identifier(&self, e: &El) -> Latex {
        let s = token(e);
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_alphabetic() && e.attr("mathvariant") == Some("normal") => {
                self.char(c)?;
                Ok(format!("\\mathrm{{{c}}}"))
            }
            (Some(_), Some(_)) => self.word(&s),
            _ => self.operator(&s),
        }
    }

    /// A name of several letters is set upright.
    fn word(&self, s: &str) -> Latex {
        if FUNCTIONS.contains(&s) {
            return Ok(format!("\\{s}"));
        }
        if !s.chars().all(char::is_alphanumeric) {
            return Err(format!("the identifier {s:?}"));
        }
        for c in s.chars() {
            self.char(c)?;
        }
        Ok(format!("\\mathrm{{{s}}}"))
    }

    fn operator(&self, s: &str) -> Latex {
        if s.chars().count() > 1 && s.chars().all(char::is_alphabetic) {
            return self.word(s);
        }
        let mut out = String::new();
        for c in s.chars() {
            join(&mut out, &self.char(c)?);
        }
        Ok(out)
    }

    fn number(&self, s: &str) -> Latex {
        let mut out = String::new();
        for c in s.chars() {
            match c {
                '0'..='9' | '.' => out.push(c),
                // A comma inside a number is not punctuation: braces keep the space after it away.
                ',' => out.push_str("{,}"),
                c => join(&mut out, &self.char(c)?),
            }
        }
        Ok(out)
    }

    /// One character of a token, as the parser reads it back.
    fn char(&self, c: char) -> Latex {
        Ok(match c {
            // Invisible: function application, times, separator, plus.
            '\u{2061}'..='\u{2064}' => String::new(),
            c if c.is_whitespace() => String::new(),
            '\u{2212}' => "-".into(),
            '\u{2217}' => "*".into(),
            '\u{22C5}' => "\\cdot".into(),
            '\u{2223}' => "|".into(),
            'ϕ' => "\\phi".into(),
            'ϵ' => "\\epsilon".into(),
            '{' | '}' | '%' | '$' | '#' | '&' | '_' => format!("\\{c}"),
            '\\' | '^' | '~' => return Err(format!("the character {c}")),
            c if c.is_ascii() && !c.is_ascii_control() => c.into(),
            c => match command_for(c) {
                Some(name) => format!("\\{name}"),
                None if self.fonts.draws(c) => c.into(),
                None => return Err(format!("the character U+{:04X}", u32::from(c))),
            },
        })
    }

    fn fenced(&self, e: &El, kids: &[&El], depth: usize) -> Latex {
        let separators: Vec<char> = e.attr("separators").unwrap_or(",").chars().filter(|c| !c.is_whitespace()).collect();
        let mut out = String::new();
        for (i, k) in kids.iter().enumerate() {
            if i > 0
                && let Some(&c) = separators.get(i - 1).or(separators.last())
            {
                join(&mut out, &self.char(c)?);
            }
            join(&mut out, &self.element(k, depth + 1)?);
        }
        self.fence(e.attr("open").unwrap_or("(").trim(), &out, e.attr("close").unwrap_or(")").trim())
    }

    fn fence(&self, open: &str, body: &str, close: &str) -> Latex {
        let mut out = format!("\\left{}", self.delimiter(open)?);
        join(&mut out, body);
        let _ = write!(out, "\\right{}", self.delimiter(close)?);
        Ok(out)
    }

    fn delimiter(&self, s: &str) -> Latex {
        let mut chars = s.chars();
        Ok(match (chars.next(), chars.next()) {
            (None, _) => ".".into(),
            (Some(c @ ('{' | '}')), None) => format!("\\{c}"),
            (Some('‖' | '∥'), None) => "\\|".into(),
            (Some('⟨'), None) => "\\langle".into(),
            (Some('⟩'), None) => "\\rangle".into(),
            (Some('∣'), None) => "|".into(),
            (Some(c), None) if !c.is_alphanumeric() && !matches!(c, '.' | '\\') && self.fonts.draws(c) => c.into(),
            _ => return Err(format!("the fence {s:?}")),
        })
    }

    fn table(&self, rows: &[&El], depth: usize) -> Latex {
        let mut lines = Vec::new();
        for row in rows {
            if row.local() != "mtr" {
                return Err(format!("the element {} in a table", row.local()));
            }
            let mut cells = Vec::new();
            for cell in row.elements() {
                if cell.local() != "mtd" {
                    return Err(format!("the element {} in a table row", cell.local()));
                }
                if let Some(span) = ["rowspan", "columnspan"].into_iter().find(|a| cell.attr(a).is_some_and(|n| n.trim() != "1")) {
                    return Err(format!("a table cell with {span}"));
                }
                let content = self.row(&cell.elements().collect::<Vec<_>>(), depth + 1)?;
                // The parser drops a last row with nothing in it, as a `\\` may end the table.
                cells.push(if content.is_empty() { "{}".into() } else { content });
            }
            if cells.is_empty() {
                cells.push("{}".into());
            }
            lines.push(cells.join("&"));
        }
        Ok(format!("\\begin{{matrix}}{}\\end{{matrix}}", lines.join("\\\\")))
    }
}

/// A token's text, white space collapsed as MathML does.
fn token(e: &El) -> String {
    e.text().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text(e: &El) -> Latex {
    let s = token(e);
    // The parser takes `\text{…}` up to its closing brace, as it is.
    if s.contains(['{', '}', '\\', '$', '%', '#', '&', '_', '^', '~']) {
        return Err(format!("the characters of an mtext, {s:?}"));
    }
    Ok(if s.is_empty() { s } else { format!("\\text{{{s}}}") })
}

/// Whether a length is zero, in any unit.
fn is_zero(length: &str) -> bool {
    let length = length.trim();
    let number = length.find(|c: char| !matches!(c, '0'..='9' | '.' | '+' | '-')).map_or(length, |end| &length[..end]);
    number.parse::<f64>() == Ok(0.0)
}

/// Whether `latex` is the command of a big operator.
fn is_big_op(latex: &str) -> bool {
    latex.strip_prefix('\\').is_some_and(|name| BIG_OPS.iter().any(|(n, _)| *n == name))
}

/// Whether `e` is what limits go above and below of: a big operator, or a function name that takes
/// limits.
fn takes_limits(e: &El) -> bool {
    let mut e = e;
    // A lone element in rows stands for itself; the depth of `element` bounds what is accepted.
    for _ in 0..MAX_DEPTH {
        let mut kids = e.elements();
        match (e.local(), kids.next(), kids.next()) {
            ("mrow" | "mstyle", Some(only), None) => e = only,
            _ => break,
        }
    }
    let s = token(e);
    matches!(e.local(), "mo" | "mi") && (matches!(s.as_str(), "lim" | "max" | "min") || matches!(s.as_str(), "∑" | "∏" | "∫" | "∮"))
}

/// The row without the operators that fence all of it, and those, when what they hold is tall
/// enough for them to stretch. A `{` with a table and no `}` (cases) fences too.
fn fence_of<'a, 'b>(kids: &'a [&'b El]) -> Option<(&'a [&'b El], String, String)> {
    const PAIRS: [(&str, &str); 6] = [("(", ")"), ("[", "]"), ("{", "}"), ("⟨", "⟩"), ("|", "|"), ("‖", "‖")];
    let stretchy = |e: &El| e.local() == "mo" && e.attr("stretchy") != Some("false");
    let (first, rest) = kids.split_first()?;
    let open = token(first);
    let (_, close) = PAIRS.iter().find(|(o, _)| stretchy(first) && *o == open)?;
    let is = |e: &El, s: &str| e.local() == "mo" && token(e) == s;
    if open == "{" && matches!(rest, [table] if table.local() == "mtable") {
        return Some((rest, open, String::new()));
    }
    let (last, inner) = rest.split_last()?;
    if !stretchy(last) || !is(last, close) || !inner.iter().any(|e| is_tall(e)) {
        return None;
    }
    // The first bracket's partner is the last one: nothing inside closes it earlier.
    let mut level = 0usize;
    for e in inner {
        if is(e, close) {
            level = level.checked_sub(1)?;
        } else if is(e, &open) {
            level += 1;
        }
    }
    (level == 0).then(|| (inner, open, (*close).to_string()))
}

/// Whether `e` holds something taller than a line.
fn is_tall(e: &El) -> bool {
    let mut stack = vec![e];
    while let Some(e) = stack.pop() {
        if matches!(e.local(), "mfrac" | "mtable" | "munder" | "mover" | "munderover") {
            return true;
        }
        stack.extend(e.elements());
    }
    false
}

/// Append `next`, with a space where the two would otherwise read as one token: a command name and
/// a letter, or two numbers.
fn join(out: &mut String, next: &str) {
    // No command name is longer; a run of plain letters is not searched to its start.
    let letters = out.chars().rev().take(16).take_while(char::is_ascii_alphabetic).count();
    let in_command = letters > 0 && out.chars().rev().nth(letters) == Some('\\');
    let digit = |c: char| c.is_ascii_digit() || c == '.';
    let glued = match next.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => in_command,
        Some(c) if digit(c) => out.chars().next_back().is_some_and(digit),
        _ => false,
    };
    if glued {
        out.push(' ');
    }
    out.push_str(next);
}

#[cfg(test)]
mod tests;
