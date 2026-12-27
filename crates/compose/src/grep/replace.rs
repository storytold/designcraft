//! Change to: the replacement template of both Find/Change tabs.
//!
//! [`Replacement::grep`] reads the GREP tab's form (`$0`–`$9` found text, `\u` `\l` `\U` `\L`
//! `\E` case modifiers, `\r` `\n` `\t`, `~` codes), [`Replacement::text`] the Text tab's (`^`
//! codes). Both take the clipboard codes (`~c` `~C`, `^c` `^C`). [`Replacement::expand`] makes
//! the text for one match under a byte budget.
//!
//! A marker that carries an object, note, table or variable ([`designcraft_doc::is_bound_marker`])
//! goes into the replacement only from the found text, through a group: each one is then a
//! [`Kept`] marker that the edit leaves in place. Change to refuses one in its own text, one a
//! group takes from outside the match, and one put in twice or out of order.

use std::ops::Range;

use designcraft_doc::{ANCHOR_MARK, ENDNOTE_REF, FOOTNOTE_REF, INDEX_MARK, NOTE_MARK, OBJECT_MARK, XREF_MARK, is_bound_marker, story};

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

/// A marker of the found text that a replacement keeps (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    /// Its byte offset in [`Expanded::text`].
    pub at: usize,
    /// Its byte offset in the searched text, inside the match.
    pub from: usize,
}

/// The replacement for one match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expanded {
    pub text: String,
    /// Byte offsets in `text`, in increasing order, where a formatted clipboard copy goes.
    pub clip_at: Vec<usize>,
    /// Every bound marker in `text`, each taken from the match, both offsets increasing.
    pub kept: Vec<Kept>,
    /// Every unchanged, non-overlapping group in a replacement with no case modifiers or
    /// clipboard insertions: its range in the searched text and its byte offset in the
    /// replacement. Equal text need not be the same group.
    pub captures: Vec<(Range<usize>, usize)>,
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

/// What the bound marker `c` stands for, and its code point.
fn marker_name(c: char) -> String {
    let what = match c {
        FOOTNOTE_REF => "footnote reference",
        ENDNOTE_REF => "endnote reference",
        NOTE_MARK => "note",
        ANCHOR_MARK => "text anchor",
        XREF_MARK => "cross-reference",
        INDEX_MARK => "index",
        OBJECT_MARK => "anchored object",
        story::TABLE_ANCHOR => "table anchor",
        _ if u32::from(c) >= designcraft_doc::vars::VAR_BASE => "text variable",
        _ => "unassigned",
    };
    format!("{what} marker (U+{:04X})", u32::from(c))
}

/// A bound marker Change to would put in without taking it from the found text.
fn literal_marker(c: char) -> GrepError {
    err(format!(
        "Change to can't put in a {} of its own: a marker that carries an object, note, table or variable stays only where it was found, kept through a GREP group such as $0",
        marker_name(c)
    ))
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
        r.refuse_own_markers()?;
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
        r.refuse_own_markers()?;
        Ok(r)
    }

    /// Refuses a bound marker in the template's own text: only found text can bring one.
    fn refuse_own_markers(&self) -> Result<(), GrepError> {
        let own = self.pieces.iter().filter_map(|p| if let Piece::Lit(s) = p { s.chars().find(|&c| is_bound_marker(c)) } else { None }).next();
        own.map_or(Ok(()), |c| Err(literal_marker(c)))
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
    /// there, and `\U` / `\L` go on with the text after it. Refused too when it would hold a
    /// bound marker that isn't kept from the match (see the module docs).
    pub fn expand(&self, caps: Option<&fancy_regex::Captures<'_, str>>, clip: ClipText<'_>, room: usize) -> Result<Expanded, GrepError> {
        let found = caps.and_then(|c| c.get(0)).map(|m| m.range());
        let mut w = Writer { out: Expanded::default(), room, clip_bytes: 0, mode: None, next: None, found };
        let plain_groups = self.pieces.iter().all(|p| matches!(p, Piece::Lit(_) | Piece::Group(_)));
        let mut raw_captures: Vec<(Range<usize>, usize)> = Vec::new();
        for p in &self.pieces {
            match p {
                Piece::Lit(s) => w.push(s, None)?,
                Piece::Group(n) => {
                    if let Some(m) = caps.and_then(|c| c.get(usize::from(*n))) {
                        if plain_groups && !m.as_str().is_empty() && w.found.as_ref().is_some_and(|r| r.start <= m.start() && m.end() <= r.end) {
                            raw_captures.push((m.range(), w.out.text.len()));
                        }
                        w.push(m.as_str(), Some(m.start()))?;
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
                    None => w.push(clip.plain, None)?,
                },
            }
        }
        for (i, (range, at)) in raw_captures.iter().enumerate() {
            let overlaps = raw_captures.iter().enumerate().any(|(j, (other, _))| j != i && range.start < other.end && other.start < range.end);
            if !overlaps {
                w.out.captures.push((range.clone(), *at));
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
    /// The match's range in the searched text, when there is found text.
    found: Option<Range<usize>>,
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

    /// Puts in `s`, which starts at byte `from` of the searched text when a group took it from
    /// there (None: the template's own text or the clipboard's).
    fn push(&mut self, s: &str, from: Option<usize>) -> Result<(), GrepError> {
        if self.mode.is_none() && self.next.is_none() {
            self.fits(s.len())?;
            let base = self.out.text.len();
            for (i, c) in s.char_indices().filter(|&(_, c)| is_bound_marker(c)) {
                self.keep(c, base + i, from.map(|f| f + i))?;
            }
            self.out.text.push_str(s);
            return Ok(());
        }
        for (i, c) in s.char_indices() {
            let mode = self.next.take().or(self.mode);
            // Case maps leave a private-use character as it is.
            if is_bound_marker(c) {
                self.fits(c.len_utf8())?;
                self.keep(c, self.out.text.len(), from.map(|f| f + i))?;
                self.out.text.push(c);
                continue;
            }
            let mapped: Vec<char> = match mode {
                Some(Mode::Upper) => c.to_uppercase().collect(),
                Some(Mode::Lower) => c.to_lowercase().collect(),
                None => vec![c],
            };
            self.fits(mapped.iter().map(|m| m.len_utf8()).sum())?;
            self.out.text.extend(mapped);
        }
        Ok(())
    }

    /// Records the bound marker `c` going in at byte `at` of the replacement, from byte `from`
    /// of the searched text: refused unless that lies inside the match and after the last
    /// marker kept.
    fn keep(&mut self, c: char, at: usize, from: Option<usize>) -> Result<(), GrepError> {
        let Some(from) = from else { return Err(literal_marker(c)) };
        if !self.found.as_ref().is_some_and(|m| m.contains(&from)) {
            return Err(err(format!(
                "Change to can't keep the {} a group takes from outside the found text (through a lookbehind or lookahead): only markers inside the match can be kept",
                marker_name(c)
            )));
        }
        if self.out.kept.last().is_some_and(|k| k.from >= from) {
            return Err(err(format!(
                "Change to can't repeat or reorder the {} of the found text: each marker it keeps goes in once, in the order found",
                marker_name(c)
            )));
        }
        self.out.kept.push(Kept { at, from });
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

    /// Every way a bound marker can reach Change to's text: kept from the match through a group
    /// (any case mode), or refused.
    #[test]
    fn bound_markers_go_in_only_kept_from_the_match_in_order() {
        let (f, o, v) = ('\u{E00A}', '\u{E00E}', '\u{E100}');
        let text = format!("a {f}b{o} c{v}");
        let at = |c: char| text.find(c).unwrap();
        let g = |p: &str| Grep::new(p, GrepOptions::default()).unwrap();
        // (pattern, template, the source offsets of the kept markers, in order)
        let kept: &[(&str, &str, Vec<usize>)] = &[
            (r"\s(\x{E00A})", "$1", vec![at(f)]),
            (r"\s(\x{E00A})", "$0", vec![at(f)]),
            (r"(\x{E00A})b(\x{E00E})", r"\U$1x$2", vec![at(f), at(o)]),
            (r"(\x{E00A})b(\x{E00E})", r"\u$2", vec![at(o)]),
            (r"(\x{E00A})b(\x{E00E})", r"$2\l", vec![at(o)]),
            (r"c(\p{Co})", r"\L$1", vec![at(v)]),
            (r"(\x{E00A})(b)", "$2$1", vec![at(f)]),
        ];
        for (p, t, want) in kept {
            let out = g(p).replacements(&text, &Replacement::grep(t).unwrap(), ClipText::default(), false, usize::MAX, |_| true).unwrap();
            let got: Vec<usize> = out.iter().flat_map(|(_, e)| e.kept.iter().map(|k| k.from)).collect();
            assert_eq!(&got, want, "{p} → {t}");
            for (_, e) in &out {
                let marks: Vec<usize> = e.text.char_indices().filter(|&(_, c)| is_bound_marker(c)).map(|(i, _)| i).collect();
                assert_eq!(marks, e.kept.iter().map(|k| k.at).collect::<Vec<_>>(), "{p} → {t}: every marker is a kept one");
            }
        }
        // Repeated, reordered, from outside the match: refused, by `replacements` and `replacement_at` alike.
        for (p, t) in [
            (r"(\x{E00A})", "$1$1"),
            (r"(\x{E00A})", "$0$1"),
            (r"(\x{E00A})b(\x{E00E})", "$2$1"),
            (r"(?<=(\x{E00A}))b", "$1"),
            (r"b(?=(\x{E00E}))", r"\U$1"),
        ] {
            let rep = Replacement::grep(t).unwrap();
            let e = g(p).replacements(&text, &rep, ClipText::default(), false, usize::MAX, |_| true).unwrap_err();
            assert!(e.0.contains("marker"), "{p} → {t}: {e}");
            assert!(g(p).replacement_at(&text, 0, &rep, ClipText::default(), usize::MAX).is_err(), "{p} → {t}");
        }
        // A bound marker in Change to's own text, in either tab, or in the clipboard text: refused.
        for c in [f, o, v, '\u{E009}', '\u{E1FF}'] {
            let own = format!("x{c}");
            assert!(Replacement::grep(&own).is_err() && Replacement::grep_literal(&own).is_err() && Replacement::text(&own).is_err(), "{c:?}");
            let clip = ClipText { plain: &own, formatted_len: None };
            assert!(Replacement::grep("~C").unwrap().expand(None, clip, usize::MAX).is_err(), "{c:?}");
        }
        // Stand-alone markers are text like any other.
        let codes = Replacement::text("^N^x^M^y").unwrap().expand(None, ClipText::default(), usize::MAX).unwrap();
        assert_eq!(codes.text.chars().count(), 4);
        assert!(codes.kept.is_empty());
    }

    #[test]
    fn captures_record_disjoint_unchanged_groups_only() {
        let expand = |pattern: &str, text: &str, template: &str| {
            let g = Grep::new(pattern, GrepOptions::default()).unwrap();
            let rep = Replacement::grep(template).unwrap();
            let out = g.replacements(text, &rep, ClipText { plain: "X", formatted_len: None }, false, usize::MAX, |_| true).unwrap();
            out.into_iter().next().unwrap().1.captures
        };
        assert_eq!(expand("^(.*)$", "See link", "• $1"), vec![(0..8, 4)]);
        assert_eq!(expand("^(alpha) (beta)$", "alpha beta", "$2 — $1"), vec![(6..10, 0), (0..5, 9)]);
        // Repeated or nested groups overlap in the source and are excluded to avoid ambiguous remapping.
        assert_eq!(expand("(link)", "link", "$1 $1"), Vec::new());
        assert_eq!(expand("((link))", "link", "$0 $1"), Vec::new());
        // Case modifiers, clipboard insertions, and captures from outside the match (lookbehind) are excluded.
        assert_eq!(expand("^(.*)$", "link", r"• \U$1"), Vec::new());
        assert_eq!(expand("^(.*)$", "link", "~C$1"), Vec::new());
        assert_eq!(expand("(?<=(link) )now", "link now", "$1!"), Vec::new());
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
