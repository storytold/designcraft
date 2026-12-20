//! The GREP dialect of page-layout documents (Perl-style regular expressions with letter-class
//! escapes and `~` metacharacters), compiled for our story encoding.
//!
//! [`translate`] rewrites the dialect into the syntax `fancy_regex` reads; [`Grep::new`] compiles
//! it. GREP styles, Find/Change and the style dialogs all go through here.
//!
//! - `\l` `\u` (and `\L` `\U`) are Unicode lowercase and uppercase letters, `\h` `\H` horizontal
//!   whitespace, `\v` `\V` vertical whitespace, `\R` any line break, `\N` anything but a
//!   paragraph end.
//! - `\r` is the paragraph end (`\n` in a story), `\n` the forced line break (U+2028).
//! - `~` codes name special characters, markers and variables ([`CODES`]: `~e` ellipsis, `~=` en
//!   dash, `~s` nonbreaking space, `~u` custom text…). A bare `"` or `'` finds every double or
//!   single quotation mark; `~"`, `~'`, `\"` and `\'` find only the straight one.
//! - POSIX classes (`[[:alpha:]]`) are Unicode-aware; `[[=e=]]` is every accented form of e.
//! - Lookahead, lookbehind, atomic groups, possessive quantifiers, backreferences and `\K` are
//!   supported. Backtracking is capped ([`BACKTRACK_LIMIT`]), so a pathological pattern stops
//!   with an error instead of hanging.
//! - Subroutine calls and recursion (`\g<name>`, `\g<1>`, `\g<-1>`) are not part of the dialect
//!   and are refused: the regex engine inlines each call while compiling, so a short pattern whose
//!   groups call each other more than once expands exponentially.
//!
//! [`Grep::text`] compiles a Text-tab search (literal text with `^` codes) for the same engine.

use std::fmt;
use std::ops::Range;

use designcraft_doc::story;

mod codes;

pub use codes::{CODES, Code, GrepEnv, Meaning, VarCode, code};

/// Longest pattern accepted, in bytes.
pub const MAX_PATTERN: usize = 4096;
/// Backtracking steps one search may take before it gives up.
pub const BACKTRACK_LIMIT: usize = 200_000;
/// Matches one GREP style may contribute to one paragraph.
///
/// [`BACKTRACK_LIMIT`] bounds a single search, not a scan: `find_all` pays it again for every
/// match, so a pattern tuned just under the limit cost `BACKTRACK_LIMIT × matches` per paragraph
/// on every relayout (#1598). A paragraph cannot usefully carry more styled runs than this, and
/// a scan that reaches it stops with what it has.
pub const MAX_MATCHES_PER_PARAGRAPH: usize = 4096;
/// Searches [`Grep::find_nonempty`] may run per match it is allowed to return. Empty matches
/// don't count toward that match limit, but each one is still a search (a lookaround can scan the
/// rest of the paragraph): without this a pattern that only ever matches empty searched once per
/// character, quadratic in the paragraph's length.
pub const SEARCHES_PER_MATCH: usize = 4;
/// Compiled program size cap (bytes) for the underlying regex engine.
const SIZE_LIMIT: usize = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepError(pub String, bool);

impl GrepError {
    /// True when the error is a replacement passing its byte budget (the caller's limit), not a
    /// failed search or a bad pattern.
    pub fn is_over_budget(&self) -> bool {
        self.1
    }
}

impl fmt::Display for GrepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GrepError {}

impl From<GrepError> for String {
    fn from(e: GrepError) -> String {
        e.0
    }
}

fn err(msg: impl Into<String>) -> GrepError {
    GrepError(msg.into(), false)
}

/// Characters a `~` code inserts in Change to (the first is used): none for codes that only Find
/// what takes or that stand for no character.
fn tilde(c: char) -> Option<&'static [char]> {
    let code = codes::code(c).filter(|k| !k.find_only)?;
    match &code.meaning {
        Meaning::Char(ch) => Some(std::slice::from_ref(ch)),
        Meaning::AnyOf(set) => Some(*set),
        _ => None,
    }
}

const H_SPACE: &str = r"\t\p{Zs}";
const V_SPACE: &str = r"\n\x0B\f\r\x{85}\x{2028}\x{2029}";

/// Class members as they appear inside `[...]`, or a whole class / group outside one.
enum Piece {
    /// Valid both inside and outside a class as is.
    Atom(&'static str),
    /// Class members: wrapped in `[...]` outside a class, spliced in inside one.
    Members(&'static str),
    /// Negated members: `[^...]` (nested when inside a class).
    NotMembers(&'static str),
    /// Only valid outside a class.
    Outside(&'static str),
}

/// The translation of `\c`, or None to keep the escape as is.
fn escape(c: char) -> Option<Piece> {
    Some(match c {
        'l' => Piece::Atom(r"\p{Ll}"),
        'u' => Piece::Atom(r"\p{Lu}"),
        'L' => Piece::Atom(r"\P{Ll}"),
        'U' => Piece::Atom(r"\P{Lu}"),
        'h' => Piece::Members(H_SPACE),
        'H' => Piece::NotMembers(H_SPACE),
        'v' => Piece::Members(V_SPACE),
        'V' => Piece::NotMembers(V_SPACE),
        'r' => Piece::Atom(r"\n"),
        'n' => Piece::Atom(r"\x{2028}"),
        'N' => Piece::Outside(r"[^\n]"),
        'R' => Piece::Outside(r"(?:\r\n|[\n\x0B\f\r\x{85}\x{2028}\x{2029}])"),
        // Escaped, a quotation mark is only the straight one (bare, it is any of its kind).
        '"' => Piece::Atom(r"\x{22}"),
        '\'' => Piece::Atom(r"\x{27}"),
        _ => return None,
    })
}

/// Members of a POSIX class `[:name:]` (Unicode-aware, unlike the regex crate's ASCII ones).
fn posix(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => r"\p{Alphabetic}",
        "lower" => r"\p{Ll}",
        "upper" => r"\p{Lu}",
        "digit" => r"\p{Nd}",
        "alnum" => r"\p{Alphabetic}\p{Nd}",
        "word" => r"\w",
        "space" => r"\s",
        "blank" => H_SPACE,
        "punct" => r"\p{P}",
        "cntrl" | "control" => r"\p{Cc}",
        "xdigit" => r"0-9A-Fa-f",
        "graph" => r"^\s\p{Cc}\p{Cn}",
        "print" => r"^\p{Cc}\p{Cn}",
        // A character code above 255.
        "unicode" => r"\x{100}-\x{10FFFF}",
        _ => return None,
    })
}

fn push_char(out: &mut String, c: char) {
    use std::fmt::Write as _;
    let _ = write!(out, r"\x{{{:X}}}", c as u32);
}

/// Members that never match: `[^\s\S]`, valid nested inside a class too.
const NEVER: &str = r"[^\s\S]";

/// Class members: spliced in inside a class, wrapped in `[...]` outside one. No members at all
/// matches nothing.
fn push_members(out: &mut String, members: &str, in_class: bool) {
    if members.is_empty() {
        out.push_str(NEVER);
    } else if in_class {
        out.push_str(members);
    } else {
        out.push('[');
        out.push_str(members);
        out.push(']');
    }
}

/// Every quotation mark of the kind of `q` (`"` or `'`), as class members.
fn any_quote(q: char) -> &'static str {
    if q == '\'' { r"\x{27}\x{2018}\x{2019}" } else { r"\x{22}\x{201C}\x{201D}" }
}

/// Write what code `k` finds (read after `lead`, `^` on the Text tab or `~` on the GREP tab).
fn push_code(out: &mut String, lead: char, k: &Code, env: &GrepEnv, in_class: bool) -> Result<(), GrepError> {
    let members = match k.meaning {
        Meaning::Char(c) => {
            push_char(out, c);
            return Ok(());
        }
        Meaning::AnyOf(set) => {
            let mut m = String::new();
            for &c in set {
                push_char(&mut m, c);
            }
            m
        }
        Meaning::Class(m) => m.to_string(),
        Meaning::Variable(v) => env.members(v),
        Meaning::Clipboard { .. } => return Err(err(format!("{lead}{} can only be used in Change to", k.letter))),
        Meaning::Refused(msg) => return Err(err(msg)),
    };
    push_members(out, &members, in_class);
    Ok(())
}

/// Write the translation of the escape `\n`.
fn push_escape(out: &mut String, n: char, in_class: bool) -> Result<(), GrepError> {
    match escape(n) {
        None => {
            out.push('\\');
            out.push(n);
        }
        Some(Piece::Atom(s)) => out.push_str(s),
        Some(Piece::Members(s)) => push_members(out, s, in_class),
        Some(Piece::NotMembers(s)) => {
            out.push_str("[^");
            out.push_str(s);
            out.push(']');
        }
        Some(Piece::Outside(_)) if in_class => return Err(err(format!(r"GREP: \{n} can't be used inside [...]"))),
        Some(Piece::Outside(s)) => out.push_str(s),
    }
    Ok(())
}

/// A `[` inside a class (`rest` follows it): a POSIX class `[:name:]`, an equivalence class
/// `[=x=]` or a literal `[`. Returns how many characters of `rest` it used.
fn push_nested(out: &mut String, rest: &[char]) -> Result<usize, GrepError> {
    let body = rest.get(1..).unwrap_or(&[]);
    match rest.first() {
        Some(':') => push_posix(out, body),
        Some('=') => push_equivalents(out, body),
        // A bare `[` inside a class is a literal in this dialect, a nested class in ours.
        _ => {
            out.push_str(r"\[");
            Ok(0)
        }
    }
}

/// `[:name:]`, `body` following its `[:`.
fn push_posix(out: &mut String, body: &[char]) -> Result<usize, GrepError> {
    let close = body.windows(2).position(|w| w == [':', ']']).ok_or_else(|| err("GREP: unclosed [:class:]"))?;
    let raw: String = body.get(..close).unwrap_or(&[]).iter().collect();
    let (neg, name) = match raw.strip_prefix('^') {
        Some(n) => (true, n),
        None => (false, raw.as_str()),
    };
    let members = posix(name).ok_or_else(|| err(format!("GREP: unknown class [:{raw}:]")))?;
    // Nested so negation and the `^` in graph/print stay local to this class.
    out.push('[');
    if neg {
        out.push('^');
        out.push('[');
        out.push_str(members);
        out.push(']');
    } else {
        out.push_str(members);
    }
    out.push(']');
    Ok(1 + close + 2)
}

/// `[=x=]`, `body` following its `[=`: `x` and every Latin character whose base letter has the
/// same lowercase as `x`'s (`[=a=]` is a, à…å, A, À…Å).
fn push_equivalents(out: &mut String, body: &[char]) -> Result<usize, GrepError> {
    let close = body.windows(2).position(|w| w == ['=', ']']);
    let (Some(1), Some(&x)) = (close, body.first()) else { return Err(err("GREP: [=…=] takes one character")) };
    let key = base_lower(x);
    push_char(out, x);
    for c in ('\0'..='\u{24F}').chain('\u{1E00}'..='\u{1EFF}') {
        if c != x && base_lower(c) == key {
            push_char(out, c);
        }
    }
    Ok(1 + 1 + 2)
}

/// The lowercase of the first character of `c`'s canonical decomposition.
fn base_lower(c: char) -> String {
    let mut base = None;
    unicode_normalization::char::decompose_canonical(c, |d| {
        base.get_or_insert(d);
    });
    base.unwrap_or(c).to_lowercase().collect()
}

/// Rewrite a GREP-dialect pattern into `fancy_regex` syntax for our story encoding, with no
/// document's variables (a kind-specific variable code finds nothing).
pub fn translate(pattern: &str) -> Result<String, GrepError> {
    translate_in(pattern, &GrepEnv::default())
}

/// [`translate`] for the document `env` describes.
fn translate_in(pattern: &str, env: &GrepEnv) -> Result<String, GrepError> {
    if pattern.len() > MAX_PATTERN {
        return Err(err(format!("GREP pattern longer than {MAX_PATTERN} bytes")));
    }
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut i = 0;
    let mut in_class = false;
    // The previous class member was a plain `-`: a second one would read as set difference.
    let mut dash = false;
    while let Some(&c) = chars.get(i) {
        i += 1;
        let was_dash = std::mem::take(&mut dash);
        match c {
            '\\' => {
                let Some(&n) = chars.get(i) else { return Err(err("GREP pattern ends with a backslash")) };
                i += 1;
                push_escape(&mut out, n, in_class)?;
            }
            '~' => match chars.get(i).and_then(|&n| codes::code(n)) {
                Some(k) => {
                    i += 1;
                    push_code(&mut out, '~', k, env, in_class)?;
                }
                None => out.push_str(r"\~"),
            },
            // A range endpoint (`["-x]`) stays the straight mark: three members can't be one.
            '"' | '\'' if in_class && (was_dash || chars.get(i) == Some(&'-')) => push_char(&mut out, c),
            '"' | '\'' => push_members(&mut out, any_quote(c), in_class),
            '[' if !in_class => {
                in_class = true;
                out.push('[');
                if chars.get(i) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
                // A `]` first in a class is a literal.
                if chars.get(i) == Some(&']') {
                    out.push_str(r"\]");
                    i += 1;
                }
            }
            '[' => i += push_nested(&mut out, chars.get(i..).unwrap_or(&[]))?,
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '&' if in_class => out.push_str(r"\&"),
            '-' if in_class => {
                if was_dash {
                    out.push_str(r"\-");
                } else {
                    out.push('-');
                    dash = true;
                }
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}

/// Write a character of Text-tab search text: literal, except that a typed quotation mark finds
/// every mark of its kind.
fn push_text_char(out: &mut String, c: char) {
    if c == '"' || c == '\'' {
        push_members(out, any_quote(c), false);
    } else {
        let mut buf = [0u8; 4];
        out.push_str(&regex::escape(c.encode_utf8(&mut buf)));
    }
}

/// Rewrite Text-tab search text into `fancy_regex` syntax: literal text with `^` codes.
fn translate_text(find: &str, env: &GrepEnv) -> Result<String, GrepError> {
    if find.len() > MAX_PATTERN {
        return Err(err(format!("search text longer than {MAX_PATTERN} bytes")));
    }
    let mut out = String::with_capacity(find.len() + 16);
    let mut chars = find.chars();
    while let Some(c) = chars.next() {
        if c != '^' {
            push_text_char(&mut out, c);
            continue;
        }
        let Some(n) = chars.next() else {
            out.push_str(r"\^");
            break;
        };
        match n {
            '^' => out.push_str(r"\^"),
            'p' => out.push_str(r"\n"),
            't' => out.push_str(r"\t"),
            '9' => out.push_str(r"\p{Nd}"),
            '$' => out.push_str(r"\p{L}"),
            // Any character but a paragraph end, as GREP `.`.
            '?' => out.push_str(r"[^\n]"),
            // One space or tab character.
            'w' => push_members(&mut out, H_SPACE, false),
            _ => match codes::code(n) {
                Some(k) => push_code(&mut out, '^', k, env, false)?,
                // An unknown code is the two characters as typed.
                None => {
                    out.push_str(r"\^");
                    push_text_char(&mut out, n);
                }
            },
        }
    }
    Ok(out)
}

fn translate_replacement_inner(s: &str, expand_groups: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    let lit = |out: &mut String, c: char| {
        if expand_groups && c == '$' {
            out.push_str("$$");
        } else {
            out.push(c);
        }
    };
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('r') => out.push('\n'),
                Some('n') => out.push(story::FORCED_LINE_BREAK),
                Some('t') => out.push('\t'),
                Some(n) => lit(&mut out, n),
                None => out.push('\\'),
            },
            '~' => match it.peek().and_then(|&n| tilde(n)).and_then(|set| set.first()) {
                Some(&ch) => {
                    it.next();
                    lit(&mut out, ch);
                }
                None => out.push('~'),
            },
            // `$1abc` is group 1 then "abc"; a `$` before anything but a digit is literal.
            '$' if expand_groups => match it.peek().copied().filter(char::is_ascii_digit) {
                Some(d) => {
                    it.next();
                    out.push_str("${");
                    out.push(d);
                    out.push('}');
                }
                None => out.push_str("$$"),
            },
            _ => out.push(c),
        }
    }
    out
}

/// Rewrite a GREP change-to string into an expansion template: `$0`…`$9` are groups; `\r` `\n`
/// `\t`, `~` codes, any other `$` and `\` + any other character are literal text.
pub fn translate_replacement(s: &str) -> String {
    translate_replacement_inner(s, true)
}

/// Decode a GREP change-to string directly to literal text (with no capture expansion, e.g. for
/// a format-only GREP Find/Change with no search pattern).
pub fn translate_literal_replacement(s: &str) -> String {
    translate_replacement_inner(s, false)
}

/// Matching options.
#[derive(Debug, Clone, Copy, Default)]
pub struct GrepOptions {
    pub case_insensitive: bool,
    /// `^` and `$` match at paragraph starts and ends, not only at the ends of the text.
    pub multi_line: bool,
    pub whole_word: bool,
}

/// A compiled GREP pattern.
#[derive(Debug, Clone)]
pub struct Grep {
    re: fancy_regex::Regex,
}

impl Grep {
    /// A GREP pattern with no document's variables (as GREP styles compile theirs).
    pub fn new(pattern: &str, opts: GrepOptions) -> Result<Grep, GrepError> {
        Grep::with_env(pattern, opts, &GrepEnv::default())
    }

    /// A GREP pattern for the document `env` describes (its variable codes find its variables).
    pub fn with_env(pattern: &str, opts: GrepOptions, env: &GrepEnv) -> Result<Grep, GrepError> {
        Grep::build(translate_in(pattern, env)?, opts)
    }

    /// A Text-tab search: `find` is literal text with `^` codes ([`CODES`] and the Text tab's own
    /// `^^` `^p` `^t`, `^9` digit, `^$` letter, `^?` any character, `^w` space or tab). A typed
    /// `"` or `'` finds every double or single quotation mark; `\` and `~` are plain characters.
    pub fn text(find: &str, opts: GrepOptions, env: &GrepEnv) -> Result<Grep, GrepError> {
        Grep::build(translate_text(find, env)?, opts)
    }

    /// A pattern matching `text` literally.
    pub fn literal(text: &str, opts: GrepOptions) -> Result<Grep, GrepError> {
        if text.len() > MAX_PATTERN {
            return Err(err(format!("search text longer than {MAX_PATTERN} bytes")));
        }
        Grep::build(regex::escape(text), opts)
    }

    fn build(mut pat: String, opts: GrepOptions) -> Result<Grep, GrepError> {
        if opts.whole_word {
            pat = format!(r"\b(?:{pat})\b");
        }
        let flags = match (opts.case_insensitive, opts.multi_line) {
            (true, true) => "(?im)",
            (true, false) => "(?i)",
            (false, true) => "(?m)",
            (false, false) => "",
        };
        let pat = format!("{flags}{pat}");
        // Refused before compiling: the compiler inlines every subroutine call (to a fixed depth),
        // so `(a\g<1>\g<1>)` costs time and memory exponential in that depth.
        if fancy_regex::Expr::parse_tree(&pat).is_ok_and(|t| t.contains_subroutines) {
            return Err(err("GREP: subroutine calls and recursion are not supported"));
        }
        let re = fancy_regex::RegexBuilder::new(&pat)
            .backtrack_limit(BACKTRACK_LIMIT)
            .delegate_size_limit(SIZE_LIMIT)
            .delegate_dfa_size_limit(SIZE_LIMIT)
            .build()
            .map_err(|e| err(format!("bad GREP: {e}")))?;
        Ok(Grep { re })
    }

    /// The first match starting at or after byte `start`.
    pub fn find_at(&self, text: &str, start: usize) -> Result<Option<Range<usize>>, GrepError> {
        if start > text.len() || !text.is_char_boundary(start) {
            return Ok(None);
        }
        self.re.find_from_pos(text, start).map(|m| m.map(|m| m.range())).map_err(run_err)
    }

    /// The first `limit` non-overlapping matches in `text`.
    pub fn find_all(&self, text: &str, limit: usize) -> Result<Vec<Range<usize>>, GrepError> {
        self.re.find_iter(text).take(limit).map(|m| m.map(|m| m.range()).map_err(run_err)).collect()
    }

    /// The first match starting at or after byte `start`, with its replacement: `template`
    /// expanded as [`Self::replacements`] does, refused if it would pass `max_bytes`.
    pub fn replacement_at(&self, text: &str, start: usize, template: &str, max_bytes: usize) -> Result<Option<(Range<usize>, String)>, GrepError> {
        if start > text.len() || !text.is_char_boundary(start) {
            return Ok(None);
        }
        let Some(caps) = self.re.captures_from_pos(text, start).map_err(run_err)? else { return Ok(None) };
        let Some(m) = caps.get(0) else { return Ok(None) };
        let expanded = expand_within(&fancy_regex::Expander::default(), template, &caps, max_bytes, max_bytes)?;
        Ok(Some((m.range(), expanded)))
    }

    /// Non-empty matches in `text`, at most `limit` of them: an empty match styles nothing, so it
    /// doesn't count toward a GREP style's cap. Empty matches still cost a search each, so the
    /// scan stops after `limit` × [`SEARCHES_PER_MATCH`] searches in all.
    ///
    /// The flag is true when the search budget ran out with text left to scan, so the matches may
    /// be incomplete (reaching `limit` is not flagged: the caller sees the full vector).
    pub fn find_nonempty(&self, text: &str, limit: usize) -> Result<(Vec<Range<usize>>, bool), GrepError> {
        let mut it = self.re.find_iter(text);
        let mut out = Vec::new();
        for _ in 0..limit.saturating_mul(SEARCHES_PER_MATCH) {
            if out.len() >= limit {
                return Ok((out, false));
            }
            let Some(m) = it.next() else { return Ok((out, false)) };
            let r = m.map_err(run_err)?.range();
            if !r.is_empty() {
                out.push(r);
            }
        }
        let more = out.len() < limit && it.next().transpose().map_err(run_err)?.is_some();
        Ok((out, more))
    }

    /// Matches in `text` that `keep` accepts and their replacements, `template` expanded per match
    /// (`$1`…; see [`translate_replacement`]). Stops after the first kept match when `first_only`,
    /// and with an error once the expanded replacements pass `max_bytes` in all (before any more
    /// are made).
    pub fn replacements(
        &self,
        text: &str,
        template: &str,
        first_only: bool,
        max_bytes: usize,
        keep: impl Fn(&Range<usize>) -> bool,
    ) -> Result<Vec<(Range<usize>, String)>, GrepError> {
        let exp = fancy_regex::Expander::default();
        let mut out = Vec::new();
        let mut bytes = 0usize;
        for caps in self.re.captures_iter(text) {
            let caps = caps.map_err(run_err)?;
            let Some(m) = caps.get(0) else { continue };
            if !keep(&m.range()) {
                continue;
            }
            // Written into a buffer that refuses bytes past the budget, so an oversized
            // expansion is rejected before it is allocated.
            let expanded = expand_within(&exp, template, &caps, max_bytes.saturating_sub(bytes), max_bytes)?;
            bytes += expanded.len();
            out.push((m.range(), expanded));
            if first_only {
                break;
            }
        }
        Ok(out)
    }
}

/// `template` expanded for `caps`, refused as soon as it would pass `room` bytes so an oversized
/// expansion is rejected before it is allocated.
fn expand_within(
    exp: &fancy_regex::Expander,
    template: &str,
    caps: &fancy_regex::Captures<'_, str>,
    room: usize,
    max_bytes: usize,
) -> Result<String, GrepError> {
    let mut w = BoundedBuf { buf: Vec::new(), left: room };
    if exp.write_expansion(&mut w, template, caps).is_err() {
        return Err(GrepError(format!("the replacements would put more than {max_bytes} bytes in"), true));
    }
    String::from_utf8(w.buf).map_err(|_| err("the replacement is not valid UTF-8".to_string()))
}

/// A byte sink that fails a write that would pass its remaining budget (nothing is copied then).
struct BoundedBuf {
    buf: Vec<u8>,
    left: usize,
}

impl std::io::Write for BoundedBuf {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > self.left {
            return Err(std::io::ErrorKind::OutOfMemory.into());
        }
        self.left -= data.len();
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run_err(e: fancy_regex::Error) -> GrepError {
    err(format!("GREP search stopped: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grep(p: &str) -> Grep {
        Grep::new(p, GrepOptions::default()).unwrap()
    }

    fn found<'a>(p: &str, text: &'a str) -> Vec<&'a str> {
        grep(p).find_all(text, usize::MAX).unwrap().into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn translates_dialect_tokens() {
        let t = |p: &str| translate(p).unwrap();
        assert_eq!(t(r"\l\u\L\U"), r"\p{Ll}\p{Lu}\P{Ll}\P{Lu}");
        assert_eq!(t(r"\h"), r"[\t\p{Zs}]");
        assert_eq!(t(r"[\h,]"), r"[\t\p{Zs},]");
        assert_eq!(t(r"\H"), r"[^\t\p{Zs}]");
        assert_eq!(t(r"\v"), r"[\n\x0B\f\r\x{85}\x{2028}\x{2029}]");
        assert_eq!(t(r"\r\n"), r"\n\x{2028}");
        assert_eq!(t(r"~e~=~_~s~<~>~m~%~/"), r"\x{2026}\x{2013}\x{2014}\x{A0}\x{2009}\x{2002}\x{2003}\x{2006}\x{2007}");
        assert_eq!(t(r#"""#), r"[\x{22}\x{201C}\x{201D}]");
        assert_eq!(t("a~q"), r"a\~q", "an unknown ~ code is a literal tilde");
        // Escaped backslashes and other escapes stay put.
        assert_eq!(t(r"\\l\\h"), r"\\l\\h");
        assert_eq!(t(r"\d\w\s\b\<\>\x{41}\p{Lu}"), r"\d\w\s\b\<\>\x{41}\p{Lu}");
        // Character classes: leading `]`, bare `[`, `&&`, `--`, POSIX classes.
        assert_eq!(t(r"[]a]"), r"[\]a]");
        assert_eq!(t(r"[^]a]"), r"[^\]a]");
        assert_eq!(t(r"[a[b]"), r"[a\[b]");
        assert_eq!(t(r"[a&&b]"), r"[a\&\&b]");
        assert_eq!(t(r"[+--]"), r"[+-\-]");
        assert_eq!(t(r"[[:alpha:]]"), r"[[\p{Alphabetic}]]");
        assert_eq!(t(r"[[:^digit:]x]"), r"[[^[\p{Nd}]]x]");
        assert!(translate(r"[[:bogus:]]").is_err());
        assert!(translate(r"[\R]").is_err());
        assert!(translate("a\\").is_err());
        assert!(translate(&"a".repeat(MAX_PATTERN + 1)).is_err());
    }

    #[test]
    fn matches_like_the_dialect() {
        // Russian one- and two-letter words followed by a space (a no-break GREP style).
        assert_eq!(found(r"\b\l{1,2}\h", "Я и он в доме"), ["и ", "он ", "в "]);
        assert_eq!(found(r"\u\l+", "Hello World ok"), ["Hello", "World"]);
        assert_eq!(found(r"[[:upper:]]+", "abc ÉTÉ"), ["ÉTÉ"]);
        assert_eq!(found(r"[]x]+", "a]x]b"), ["]x]"]);
        assert_eq!(found(r"\d~=\d", "1\u{2013}2 3-4"), ["1\u{2013}2"]);
        assert_eq!(found(r"\<\w", "ab cd"), ["a", "c"]);
        assert_eq!(found(r"\\l", r"a\lb"), [r"\l"]);
        // Lookaround, atomic groups, possessive quantifiers, \K.
        assert_eq!(found(r"(?<=\d)\h(?=\l)", "5 kg 5 K"), [" "]);
        assert_eq!(found(r"(?>a+)b", "aab"), ["aab"]);
        assert_eq!(found(r"a++b", "aab"), ["aab"]);
        assert_eq!(found(r"\d+\K%", "50% off"), ["%"]);
    }

    #[test]
    fn options_and_replacements() {
        let g = Grep::new(r"\u\l+", GrepOptions { case_insensitive: false, multi_line: true, whole_word: true }).unwrap();
        assert_eq!(g.find_at("Ab Cd", 1).unwrap(), Some(3..5));
        assert_eq!(g.find_at("Ab Cd", 99).unwrap(), None);
        let g = Grep::literal("a.b", GrepOptions { case_insensitive: true, ..Default::default() }).unwrap();
        assert_eq!(g.find_all("axb A.B a.b", 1).unwrap().first(), Some(&(4..7)));
        let g = grep(r"(\d+)\h(\l+)");
        let tpl = translate_replacement(r"$2~s$1x\r\$$");
        assert_eq!(g.replacements("5 kg", &tpl, false, usize::MAX, |_| true).unwrap(), [(0..4, "kg\u{A0}5x\n$$".to_string())]);
        // The total expanded size is bounded while the replacements are made, over the matches kept.
        let g = grep("a");
        assert!(g.replacements("aaaa", "xxxx", false, 15, |_| true).is_err());
        assert_eq!(g.replacements("aaaa", "xxxx", false, 16, |_| true).unwrap().len(), 4);
        assert_eq!(g.replacements("aaaa", "xxxx", false, 8, |m| m.start < 2).unwrap().len(), 2);
        assert_eq!(g.replacements("aaaa", "xxxx", true, 4, |m| m.start >= 2).unwrap(), [(2..3, "xxxx".to_string())]);
    }

    #[test]
    fn replacement_at_and_overlapping_captures_are_bounded() {
        let g = grep("abc");
        assert_eq!(g.replacement_at("abc", 0, "$0$0", 6).unwrap(), Some((0..3, "abcabc".to_string())));
        let e = g.replacement_at("abc", 0, "$0$0", 5).unwrap_err();
        assert!(e.is_over_budget() && e.0.contains("would put more than"), "{e}");
        assert_eq!(g.replacement_at("abc", 99, "$0", 6).unwrap(), None);

        // Every position captures the rest of the text: quadratic output without a budget.
        let g = grep(r"(?=(.*))");
        let text = "x".repeat(2_000);
        let e = g.replacements(&text, "$1", false, 100_000, |_| true).unwrap_err();
        assert!(e.0.contains("would put more than"), "{e}");
        assert_eq!(g.replacements("abc", "$1", false, 100_000, |_| true).unwrap().len(), 4);
    }

    #[test]
    fn subroutine_calls_are_refused() {
        // Each group calls itself twice: compiling inlines 2^depth copies.
        for p in [r"(a\g<1>\g<1>)", r"(?<x>a\g<x>\g<x>)", r"(?<x>a|b\g<x>)", r"(a)(b)\g<-1>", r"(a)\g<1>"] {
            let t = std::time::Instant::now();
            let e = Grep::new(p, GrepOptions::default()).unwrap_err();
            assert!(e.0.contains("subroutine"), "{p}: {e}");
            assert!(t.elapsed().as_secs() < 5, "{p}");
        }
        // Backreferences and groups are still fine.
        assert_eq!(found(r"(a)\1", "xaa"), ["aa"]);
        assert_eq!(found(r"(?<x>a)\k<x>", "xaa"), ["aa"]);
    }

    #[test]
    fn empty_matches_use_up_the_search_budget() {
        // A pattern that matches empty at every character: the non-empty match at the end is
        // found within the budget and not past it.
        let g = grep("a*");
        let near = format!("{}a", "b".repeat(10 * SEARCHES_PER_MATCH - 2));
        let (ms, exhausted) = g.find_nonempty(&near, 10).unwrap();
        assert_eq!((ms.len(), ms[0].clone(), exhausted), (1, near.len() - 1..near.len(), false));
        let far = format!("{}a", "b".repeat(10 * SEARCHES_PER_MATCH + 50));
        assert_eq!(g.find_nonempty(&far, 10).unwrap(), (vec![], true), "the scan stops at the search budget and says so");
    }

    #[test]
    fn catastrophic_backtracking_stops() {
        // Exponential in the backtracking engine (the backreference forces it): without the limit
        // this runs for hours.
        let g = grep(r"(a|aa)+\1x");
        let text = "a".repeat(64);
        let t = std::time::Instant::now();
        assert!(g.find_all(&text, usize::MAX).is_err());
        assert!(t.elapsed().as_secs() < 5);
    }

    #[test]
    fn literal_replacement_decodes_escapes_without_group_expansion() {
        assert_eq!(translate_literal_replacement(r"$0$1~s\r\n\t\$\\~q\"), format!("$0$1\u{A0}\n{}\t$\\~q\\", story::FORCED_LINE_BREAK));
    }
}
