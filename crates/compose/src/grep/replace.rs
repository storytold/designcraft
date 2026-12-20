//! Change to: the replacement template of both Find/Change tabs.
//!
//! [`Replacement::grep`] reads the GREP tab's form (`$0`–`$9` found text, `\u` `\l` `\U` `\L`
//! `\E` case modifiers, `\r` `\n` `\t`, `~` codes), [`Replacement::text`] the Text tab's (`^`
//! codes). Both take the clipboard codes (`~c` `~C`, `^c` `^C`). [`Replacement::expand`] makes
//! the text for one match under a byte budget.

use designcraft_doc::story;

use super::codes::{self, Meaning};
use super::{GrepError, err};

/// A case modifier of Change to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseOp {
    /// `\u`: the next character in uppercase.
    UpperNext,
    /// `\l`: the next character in lowercase.
    LowerNext,
    /// `\U`: uppercase until `\E`, `\L` or the end.
    UpperOn,
    /// `\L`: lowercase until `\E`, `\U` or the end.
    LowerOn,
    /// `\E`: ends `\U` or `\L`.
    End,
}

/// One piece of a replacement template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Lit(String),
    /// Found text `$0`…`$9`; a group that did not take part inserts nothing.
    Group(u8),
    Case(CaseOp),
    /// The clipboard's contents (`~c`/`^c` formatted, `~C`/`^C` unformatted).
    Clipboard {
        formatted: bool,
    },
}

/// A parsed Change to string.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replacement {
    pieces: Vec<Piece>,
}

/// The clipboard a replacement inserts.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClipText<'a> {
    /// The unformatted text (`~C`, and `~c` when there is no formatted copy).
    pub plain: &'a str,
    /// The byte length of the formatted copy `~c` inserts, when there is one: each `~c` then
    /// becomes an offset in [`Expanded::clip_at`] instead of text.
    pub formatted_len: Option<usize>,
}

/// The replacement for one match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expanded {
    pub text: String,
    /// Byte offsets in `text`, in increasing order, where a formatted clipboard copy goes.
    pub clip_at: Vec<usize>,
}

impl Expanded {
    /// The bytes this replacement puts in: its text and each formatted copy of `formatted_len`.
    pub fn bytes(&self, formatted_len: Option<usize>) -> usize {
        self.text.len().saturating_add(self.clip_at.len().saturating_mul(formatted_len.unwrap_or(0)))
    }
}

fn find_only(lead: char, letter: char) -> GrepError {
    err(format!("{lead}{letter} can only be used in Find what"))
}

impl Replacement {
    /// The GREP tab's Change to, for a search with a pattern.
    pub fn grep(s: &str) -> Result<Replacement, GrepError> {
        Replacement::parse_grep(s, true)
    }

    /// The GREP tab's Change to for a search with only a Find Format: there is no found text, so
    /// `$1` is literal and case modifiers are dropped.
    pub fn grep_literal(s: &str) -> Result<Replacement, GrepError> {
        Replacement::parse_grep(s, false)
    }

    /// The Text tab's Change to: literal text with `^` codes.
    pub fn text(s: &str) -> Result<Replacement, GrepError> {
        let mut r = Replacement::default();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c != '^' {
                r.push_char(c);
                continue;
            }
            let Some(n) = chars.next() else {
                r.push_char('^');
                break;
            };
            match n {
                '^' => r.push_char('^'),
                'p' => r.push_char('\n'),
                't' => r.push_char('\t'),
                // The Text tab's wildcards find classes of characters: nothing to insert.
                '9' | '$' | '?' | 'w' => return Err(find_only('^', n)),
                _ => match codes::code(n) {
                    Some(k) => r.push_code('^', k)?,
                    // An unknown code is the two characters as typed.
                    None => {
                        r.push_char('^');
                        r.push_char(n);
                    }
                },
            }
        }
        Ok(r)
    }

    fn parse_grep(s: &str, groups: bool) -> Result<Replacement, GrepError> {
        let mut r = Replacement::default();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '\\' => match it.next() {
                    Some('r') => r.push_char('\n'),
                    Some('n') => r.push_char(story::FORCED_LINE_BREAK),
                    Some('t') => r.push_char('\t'),
                    Some(n @ ('u' | 'l' | 'U' | 'L' | 'E')) => {
                        if groups {
                            r.pieces.push(Piece::Case(match n {
                                'u' => CaseOp::UpperNext,
                                'l' => CaseOp::LowerNext,
                                'U' => CaseOp::UpperOn,
                                'L' => CaseOp::LowerOn,
                                _ => CaseOp::End,
                            }));
                        }
                    }
                    Some(n) => r.push_char(n),
                    None => r.push_char('\\'),
                },
                '~' => match it.peek().and_then(|&n| codes::code(n)) {
                    Some(k) => {
                        it.next();
                        r.push_code('~', k)?;
                    }
                    None => r.push_char('~'),
                },
                // `$1abc` is group 1 then "abc"; a `$` before anything but a digit is literal.
                '$' if groups => match it.peek().and_then(|d| d.to_digit(10)) {
                    Some(d) => {
                        it.next();
                        r.pieces.push(Piece::Group(d as u8));
                    }
                    None => r.push_char('$'),
                },
                _ => r.push_char(c),
            }
        }
        Ok(r)
    }

    fn push_char(&mut self, c: char) {
        match self.pieces.last_mut() {
            Some(Piece::Lit(s)) => s.push(c),
            _ => self.pieces.push(Piece::Lit(c.to_string())),
        }
    }

    /// A code of the shared table: the character it inserts, or the clipboard.
    fn push_code(&mut self, lead: char, k: &codes::Code) -> Result<(), GrepError> {
        if let Meaning::Refused(msg) = k.meaning {
            return Err(err(msg));
        }
        if k.find_only {
            return Err(find_only(lead, k.letter));
        }
        match k.meaning {
            Meaning::Char(c) => self.push_char(c),
            Meaning::AnyOf(set) => {
                if let Some(&c) = set.first() {
                    self.push_char(c);
                }
            }
            Meaning::Clipboard { formatted } => self.pieces.push(Piece::Clipboard { formatted }),
            Meaning::Class(_) | Meaning::Variable(_) | Meaning::Refused(_) => return Err(find_only(lead, k.letter)),
        }
        Ok(())
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// True when the template inserts the clipboard with (`formatted`) or without formatting.
    pub fn uses_clipboard(&self, formatted: bool) -> bool {
        self.pieces.contains(&Piece::Clipboard { formatted })
    }

    /// The replacement for one match with captures `caps` (None: no found text, so groups insert
    /// nothing), refused before it passes `room` bytes, formatted clipboard copies included.
    /// Case modifiers leave a formatted clipboard copy as it is: a pending `\u` or `\l` ends
    /// there, and `\U` / `\L` go on with the text after it.
    pub fn expand(&self, caps: Option<&fancy_regex::Captures<'_, str>>, clip: ClipText<'_>, room: usize) -> Result<Expanded, GrepError> {
        let mut w = Writer { out: Expanded::default(), room, clip_bytes: 0, mode: None, next: None };
        for p in &self.pieces {
            match p {
                Piece::Lit(s) => w.push(s)?,
                Piece::Group(n) => {
                    if let Some(m) = caps.and_then(|c| c.get(usize::from(*n))) {
                        w.push(m.as_str())?;
                    }
                }
                Piece::Case(op) => match op {
                    CaseOp::UpperNext => w.next = Some(Mode::Upper),
                    CaseOp::LowerNext => w.next = Some(Mode::Lower),
                    CaseOp::UpperOn => w.mode = Some(Mode::Upper),
                    CaseOp::LowerOn => w.mode = Some(Mode::Lower),
                    CaseOp::End => w.mode = None,
                },
                Piece::Clipboard { formatted } => match clip.formatted_len.filter(|_| *formatted) {
                    Some(len) => {
                        w.next = None;
                        w.push_clip(len)?;
                    }
                    None => w.push(clip.plain)?,
                },
            }
        }
        Ok(w.out)
    }
}

#[derive(Debug, Clone, Copy)]
enum Mode {
    Upper,
    Lower,
}

/// Builds an [`Expanded`] within a byte budget, applying the case modifiers.
struct Writer {
    out: Expanded,
    room: usize,
    /// Bytes the formatted clipboard copies will put in.
    clip_bytes: usize,
    /// `\U` / `\L` until `\E`.
    mode: Option<Mode>,
    /// `\u` / `\l`: the next character only.
    next: Option<Mode>,
}

fn over(room: usize) -> GrepError {
    GrepError(format!("the replacements would put more than {room} bytes in"), true)
}

impl Writer {
    fn used(&self) -> usize {
        self.out.text.len().saturating_add(self.clip_bytes)
    }

    fn fits(&self, n: usize) -> Result<(), GrepError> {
        if self.used().saturating_add(n) > self.room { Err(over(self.room)) } else { Ok(()) }
    }

    fn push(&mut self, s: &str) -> Result<(), GrepError> {
        if self.mode.is_none() && self.next.is_none() {
            self.fits(s.len())?;
            self.out.text.push_str(s);
            return Ok(());
        }
        for c in s.chars() {
            let mapped: Vec<char> = match self.next.take().or(self.mode) {
                Some(Mode::Upper) => c.to_uppercase().collect(),
                Some(Mode::Lower) => c.to_lowercase().collect(),
                None => vec![c],
            };
            self.fits(mapped.iter().map(|m| m.len_utf8()).sum())?;
            self.out.text.extend(mapped);
        }
        Ok(())
    }

    fn push_clip(&mut self, len: usize) -> Result<(), GrepError> {
        self.fits(len)?;
        self.clip_bytes += len;
        self.out.clip_at.push(self.out.text.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Grep, GrepOptions};
    use super::*;

    fn change(pattern: &str, text: &str, template: &str) -> String {
        let g = Grep::new(pattern, GrepOptions::default()).unwrap();
        let rep = Replacement::grep(template).unwrap();
        let out = g.replacements(text, &rep, ClipText::default(), false, usize::MAX, |_| true).unwrap();
        out.into_iter().map(|(_, e)| e.text).collect()
    }

    #[test]
    fn case_modifiers_follow_perl_rules() {
        let out = change(r"(\w+) (\w+)", "smith jones", r"\u$1 \U$2\E!");
        let first: String = "smith".chars().take(1).flat_map(char::to_uppercase).chain("smith".chars().skip(1)).collect();
        assert_eq!(out, format!("{first} {}!", "jones".to_uppercase()), "\\E ends \\U before the literal");
        // `\l` overrides an active `\U` for one character, which the mode then follows again.
        let out = change(r"(\w+)", "abc", r"\U\l$1");
        let mut c = out.chars();
        assert!(c.next().is_some_and(char::is_lowercase));
        assert_eq!(c.as_str(), "abc"[1..].to_uppercase());
        // A character that maps to several inserts them all.
        assert_eq!(change("(ß)", "ß", r"\U$1"), "ß".to_uppercase());
    }

    #[test]
    fn clipboard_and_find_only_codes() {
        let rep = Replacement::grep(r"a~cb~C").unwrap();
        let e = rep.expand(None, ClipText { plain: "xy", formatted_len: Some(5) }, usize::MAX).unwrap();
        assert_eq!((e.text.as_str(), e.clip_at.as_slice()), ("abxy", &[1][..]));
        assert_eq!(e.bytes(Some(5)), e.text.len() + 5);
        // Without a formatted copy, `~c` is the plain text, and case modifiers reach it.
        let e = Replacement::grep(r"\U~c").unwrap().expand(None, ClipText { plain: "xy", formatted_len: None }, usize::MAX).unwrap();
        assert_eq!((e.text.as_str(), e.clip_at.len()), ("XY", 0));
        let e = Replacement::text("^c^^").unwrap().expand(None, ClipText { plain: "q", formatted_len: Some(3) }, usize::MAX).unwrap();
        assert_eq!((e.text.as_str(), e.clip_at.as_slice()), ("^", &[0][..]));
        for (lead, letter) in [('~', 'v'), ('~', 'a'), ('~', 'K'), ('^', 'u'), ('^', 'F'), ('^', '9')] {
            let s = format!("x{lead}{letter}");
            let r = if lead == '~' { Replacement::grep(&s) } else { Replacement::text(&s) };
            assert!(r.is_err_and(|e| e.0.contains("can only be used in Find what")), "{s}");
        }
        // With only a Find Format there is no found text: `$1` is literal, case modifiers go.
        let e = Replacement::grep_literal(r"$1\U~s").unwrap().expand(None, ClipText::default(), usize::MAX).unwrap();
        assert_eq!(e.text, "$1\u{A0}");
    }

    #[test]
    fn hostile_replacements_never_panic() {
        for s in [r"\u", r"\U", r"\", "~", "^", "$", r"$9", r"\E\E\l", "~c~C"] {
            for r in [Replacement::grep(s), Replacement::grep_literal(s), Replacement::text(s)].into_iter().flatten() {
                let _ = r.expand(None, ClipText::default(), 16);
            }
        }
        // A 1 MB group under a small budget is refused, with nothing written past the budget.
        let big = "a".repeat(1 << 20);
        let g = Grep::new("(a+)", GrepOptions::default()).unwrap();
        for t in [r"\U$1", "$1"] {
            let e = g.replacements(&big, &Replacement::grep(t).unwrap(), ClipText::default(), false, 64, |_| true).unwrap_err();
            assert!(e.is_over_budget(), "{t}: {e}");
            let e = g.replacement_at(&big, 0, &Replacement::grep(t).unwrap(), ClipText::default(), 64).unwrap_err();
            assert!(e.is_over_budget(), "{t}: {e}");
        }
    }
}
