//! Line breaking: the paragraph composer (Knuth–Plass total fit), the single-line composer
//! (greedy first fit) and balanced ragged lines. All work on a paragraph's glyphs and a per-line
//! measure function. Where a breaker needs source text, pass the full story because glyph byte
//! offsets are story-relative.
//!
//! Justification uses *prioritised* elastic material (plan: typography §5.2): word spaces first,
//! then letter spacing (every glyph gets elastic width from the paragraph's letter-spacing range),
//! then glyph scaling. The adjustment ratio charges letter and glyph adjustments extra
//! ([`TIER_COST`]), so the composer prefers word-space changes, then hyphenation, then letter
//! spacing, then glyph scaling.

use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

use crate::shape::{Glyph, SOFT_HYPHEN};

/// One line chosen by a breaker: glyphs `start..end` are visible; `next` is where the next line starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Break {
    pub start: usize,
    pub end: usize,
    pub next: usize,
    /// Broken at a hyphenation point (a hyphen glyph must be added).
    pub hyphen: bool,
    /// Ended by a forced break (paragraph end, forced line break, column/frame/page break).
    pub forced: bool,
}

/// Spacing parameters (from the paragraph's Justification and Hyphenation settings), as fractions.
#[derive(Clone, Copy, Debug)]
pub struct Spacing {
    pub justify: bool,
    /// The last line of the paragraph is justified too (Fully Justified).
    pub justify_last: bool,
    pub word_min: f64,
    pub word_desired: f64,
    pub word_max: f64,
    /// Letter spacing, as fractions of the space width added between glyphs.
    pub letter_min: f64,
    pub letter_desired: f64,
    pub letter_max: f64,
    /// Horizontal glyph scaling (1 = 100%).
    pub glyph_min: f64,
    pub glyph_desired: f64,
    pub glyph_max: f64,
    /// Penalty for a hyphenated break (0 = free, larger = fewer hyphens).
    pub hyphen_penalty: f64,
    /// Maximum consecutive hyphenated lines (0 = unlimited) — a hard constraint.
    pub hyphen_limit: u32,
    /// Ragged-right stretchability (points) for unjustified paragraphs.
    pub ragged_stretch: f64,
    /// Hyphenation zone (points, unjustified text only): a word is not hyphenated when breaking
    /// before it would leave less than this much space at the end of the line.
    pub hyph_zone: f64,
    /// Optical margin alignment: punctuation hangs outside the measure (counted as extra width).
    pub optical: bool,
    /// The type size the hang amounts are set for (Story ▸ Optical Margin Alignment's size);
    /// `None`: each glyph's own size, so the hang is [`hang`]'s proportion of its advance.
    pub optical_size: Option<f64>,
    /// Korean text breaks between syllables instead of at spaces.
    pub korean_char_breaks: bool,
    /// JIS X 4051 禁則処理 type: 0: minimum adjustment (調整量優先); 1: push in first (追い込み
    /// 優先, the default); 2: push out first (追い出し優先); 3: push out only (追い出しのみ).
    pub kinsoku_priority: u8,
    /// The paragraph has CJK text, so the 禁則 priority biases its breaks. A Latin paragraph's
    /// breaks are left alone by the (default) push-in-first policy.
    pub kinsoku_cjk: bool,
}

impl Default for Spacing {
    fn default() -> Self {
        Spacing {
            justify: false,
            justify_last: false,
            word_min: 0.8,
            word_desired: 1.0,
            word_max: 1.33,
            letter_min: 0.0,
            letter_desired: 0.0,
            letter_max: 0.0,
            glyph_min: 1.0,
            glyph_desired: 1.0,
            glyph_max: 1.0,
            hyphen_penalty: 275.0,
            hyphen_limit: 3,
            ragged_stretch: 24.0,
            hyph_zone: 0.0,
            optical: false,
            optical_size: None,
            korean_char_breaks: false,
            kinsoku_priority: 1,
            kinsoku_cjk: false,
        }
    }
}

impl Spacing {
    /// Push out only: the 追い込み (compression that would pull the next character in) is
    /// unavailable, so every line end is pushed out (and no line is compressed at its end).
    pub(crate) fn push_out_only(&self) -> bool {
        self.kinsoku_cjk && self.kinsoku_priority == 3
    }
    /// Per-tier (word, letter, glyph) stretch and shrink of glyph `g` as a box, `next` being the
    /// glyph after it. As the line is set (`distribute`): a tate-chu-yoko glyph isn't scaled, and
    /// the gap after it takes letter spacing only at the end of its group.
    fn box_elastic(&self, g: &Glyph, next: Option<&Glyph>) -> ([f64; 3], [f64; 3]) {
        if g.locked_advance {
            return ([0.0; 3], [0.0; 3]);
        }
        let moji_stretch = if self.justify { g.moji.stretch } else { 0.0 };
        let moji_shrink = if self.push_out_only() { 0.0 } else { g.moji.shrink };
        if !self.justify {
            return ([0.0; 3], [moji_shrink, 0.0, 0.0]);
        }
        // A space that is no break opportunity (No Break, U+00A0) is a box with word-space elasticity.
        if g.is_justify_space() {
            let (st, sh) = self.space_elastic(g);
            return ([moji_stretch + st, 0.0, 0.0], [moji_shrink + sh, 0.0, 0.0]);
        }
        let natural = if g.tcy.is_some() { 0.0 } else { g.adv / self.glyph_desired.max(0.01) };
        let gap = if g.tcy.is_some() && next.is_some_and(|n| n.tcy.is_some()) { 0.0 } else { g.space };
        (
            [moji_stretch, gap * (self.letter_max - self.letter_desired).max(0.0), natural * (self.glyph_max - self.glyph_desired).max(0.0)],
            [moji_shrink, gap * (self.letter_desired - self.letter_min).max(0.0), natural * (self.glyph_desired - self.glyph_min).max(0.0)],
        )
    }
    /// Word-space stretch and shrink of space glyph `g` (see [`Glyph::is_word_space`]); none
    /// inside a jidori run, whose width is fitted.
    fn space_elastic(&self, g: &Glyph) -> (f64, f64) {
        if !g.is_word_space() || g.locked_advance {
            return (0.0, 0.0);
        }
        (g.space * (self.word_max - self.word_desired).max(0.0), g.space * (self.word_desired - self.word_min).max(0.0))
    }
    /// The unit in which stretch past the maximum word spacing is rated (see [`tiered_ratio`]): the
    /// word space's own stretch, but at least [`OVERFLOW_STRETCH`] of its width, so a tight
    /// spacing range doesn't make a loose line with several word spaces look worse than a line
    /// letter-spaced across the measure.
    fn space_overflow(&self, g: &Glyph) -> f64 {
        if !g.is_word_space() {
            return 0.0;
        }
        g.space * (self.word_max - self.word_desired).max(OVERFLOW_STRETCH)
    }
    /// The unit in which a justified line without word spaces rates stretch past every tier, for
    /// its CJK character `g`. Such a line is set by opening its characters evenly (追い出し), so a
    /// line a little short of its measure is far better than one a few characters long; without a
    /// unit both rated [`INF`], and the paragraph broke wherever its last line happened to fit.
    fn cjk_overflow(&self, g: &Glyph) -> f64 {
        if self.justify && !g.locked_advance && is_cjk(g.ch) { g.adv.max(0.0) * CJK_OVERFLOW } else { 0.0 }
    }
}

/// Room a CJK character gives a justified line that has stretched past every tier and has no
/// word space to take the rest, as a fraction of its width: the line's characters open evenly, and
/// a quarter em each rates like word spaces at their maximum.
const CJK_OVERFLOW: f64 = 0.25;

/// Minimum stretch of a word space, as a fraction of its width, for rating lines that stretch
/// past the maximum word spacing (the default range's 133% − 100%).
const OVERFLOW_STRETCH: f64 = 0.33;

/// Relative cost of using each tier of elastic material (word, letter, glyph).
pub const TIER_COST: [f64; 3] = [1.0, 0.75, 1.0];

/// Effective adjustment ratio for `d` points of stretch (`d > 0`) or shrink (`d < 0`), consuming
/// the tiers in priority order. Returns `(r, feasible)`; shrinking beyond all tiers is infeasible.
/// Stretch past every tier goes into the word spaces and is rated in units of `over` (their
/// overflow stretch, see [`Spacing::space_overflow`]); a line without word spaces rates it
/// against its letter and glyph stretch.
pub fn tiered_ratio(d: f64, y: [f64; 3], z: [f64; 3], over: f64) -> (f64, bool) {
    const EPS: f64 = 1e-9;
    if d.abs() < EPS {
        return (0.0, true);
    }
    let (mut rem, cap) = if d > 0.0 { (d, y) } else { (-d, z) };
    let mut r = 0.0;
    for t in 0..3 {
        if cap[t] > EPS && rem > EPS {
            let take = rem.min(cap[t]);
            r += TIER_COST[t] * take / cap[t];
            rem -= take;
        }
    }
    if d < 0.0 {
        return (-r, rem <= 1e-6);
    }
    if rem > 1e-6 {
        // Beyond every maximum: word spaces grow without bound (an H&J violation).
        let unit = if over > EPS { over } else { cap.iter().sum::<f64>() };
        r = if unit > EPS { r + rem / unit } else { INF };
    }
    (r, true)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Box,
    Glue,
    Penalty,
}

#[derive(Clone, Copy, Debug)]
struct Item {
    kind: Kind,
    w: f64,
    st: [f64; 3],
    sh: [f64; 3],
    /// Penalty value (penalties only).
    p: f64,
    flagged: bool,
    /// An automatic/discretionary hyphenation point (subject to the hyphenation zone).
    auto: bool,
    /// Breaks: optical hang of the glyph ending the line. Boxes: hang of the glyph starting one.
    hang: f64,
    edge_elastic: [f64; 2],
    start_elastic: [f64; 2],
    /// Auto hyphenation points: index of the break opportunity before the word (or `NONE`).
    zone_from: usize,
    /// An emergency break inside a word wider than the measure.
    emergency: bool,
    /// Glue: stretch past the maximum word spacing ([`Spacing::space_overflow`]).
    over: f64,
    /// Boxes: a CJK character's room to open on a line with no word space
    /// ([`Spacing::cjk_overflow`]).
    cjk: f64,
    /// A word space set as a box (a no-break space): its line has a word space.
    space_box: bool,
}

const NONE: usize = usize::MAX;

impl Item {
    fn boxed(w: f64, st: [f64; 3], sh: [f64; 3]) -> Item {
        Item {
            kind: Kind::Box,
            w,
            st,
            sh,
            p: 0.0,
            flagged: false,
            auto: false,
            hang: 0.0,
            edge_elastic: [0.0; 2],
            start_elastic: [0.0; 2],
            zone_from: NONE,
            emergency: false,
            over: 0.0,
            cjk: 0.0,
            space_box: false,
        }
    }
    fn glue(w: f64, st: f64, sh: f64) -> Item {
        Item {
            kind: Kind::Glue,
            w,
            st: [st, 0.0, 0.0],
            sh: [sh, 0.0, 0.0],
            p: 0.0,
            flagged: false,
            auto: false,
            hang: 0.0,
            edge_elastic: [0.0; 2],
            start_elastic: [0.0; 2],
            zone_from: NONE,
            emergency: false,
            over: 0.0,
            cjk: 0.0,
            space_box: false,
        }
    }
    fn penalty(w: f64, p: f64, flagged: bool) -> Item {
        Item {
            kind: Kind::Penalty,
            w,
            st: [0.0; 3],
            sh: [0.0; 3],
            p,
            flagged,
            auto: false,
            hang: 0.0,
            edge_elastic: [0.0; 2],
            start_elastic: [0.0; 2],
            zone_from: NONE,
            emergency: false,
            over: 0.0,
            cjk: 0.0,
            space_box: false,
        }
    }
}

const INF: f64 = 10000.0;

/// A line whose natural width exceeds its measure by no more than this (points) still fits: frame
/// widths and glyph advances are rounded, so a line that exactly fills the measure can come out a
/// hair too wide.
const FIT_EPS: f64 = 0.01;

/// The same for a tab. InDesign kept a tab on the line when its stop lay 0.07 pt past the edge (a
/// label frame made to end at its tab stop, its width stored with rounding). 0.1 pt is that
/// measurement rounded up; other glyphs at the edge were not measured and keep `FIT_EPS`.
const TAB_FIT_EPS: f64 = 0.1;

/// The fit tolerance at the edge for a glyph: `TAB_FIT_EPS` for a tab, else `FIT_EPS`. `None`
/// (no glyph on the line yet) takes `FIT_EPS`.
fn glyph_fit_eps(g: Option<&Glyph>) -> f64 {
    if g.is_some_and(|g| g.ch == '\t') { TAB_FIT_EPS } else { FIT_EPS }
}

/// Penalty for an emergency break inside a word wider than the measure: high, so a paragraph
/// takes no more of them than it must, but below [`INF`] so they are legal.
const EMERGENCY_PENALTY: f64 = 5000.0;

/// The penalty of a hyphenation point of `rank` (1 best, 3 poorest): `base` doubled per rank
/// below the best, and kept under [`EMERGENCY_PENALTY`] so even a poor point beats an emergency
/// break.
fn ranked_hyphen_penalty(base: f64, rank: u8) -> f64 {
    match rank {
        0 | 1 => base,
        2 => (base * 2.0).min(EMERGENCY_PENALTY - 1.0).max(base),
        _ => (base * 4.0).min(EMERGENCY_PENALTY - 1.0).max(base),
    }
}

/// Does the glyph force a line end after it?
/// A line may break between `a` and `b` in CJK text (any break next to an ideograph, kana or
/// hangul), except where kinsoku forbids it: no line starts with closing punctuation, small
/// kana or the prolonged sound mark, and none ends with opening brackets.
pub fn cjk_break_between(a: char, b: char) -> bool {
    (is_cjk(a) || is_cjk(b)) && kinsoku_allows(a, b)
}

fn is_cjk(c: char) -> bool {
    crate::upright_in_vertical(c) || matches!(c as u32, 0x3000..=0x303F)
}

pub(crate) fn kinsoku_allows(a: char, b: char) -> bool {
    const NO_START: &str = "、。，．・：；？！ー）」』】〕〉》｝］〙〗ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ々〻ゝゞヽヾ!),.:;?]}";
    const NO_END: &str = "（「『【〔〈《｛［〘〖([{";
    !NO_START.contains(b) && !NO_END.contains(a)
}

/// Hangul: Jamo, compatibility Jamo, the syllables, and Jamo Extended-A/B. Shared with the
/// paragraph's CJK gate so the two classifications cannot drift apart.
pub(crate) fn is_hangul(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF)
}

/// Hangul, and Han ideographs (hanja) in Korean text: Korean is set word by word (KLREQ), so
/// these letters break like Western ones, at spaces.
fn korean_letter(g: &Glyph) -> bool {
    let c = g.ch;
    let han = matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF);
    is_hangul(c) || (han && g.lang.is_some_and(|t| designcraft_doc::language_subtag(t) == "ko"))
}

/// Is the place between glyphs `a` and `b` one where CJK text may break (next to an ideograph, kana
/// or hangul)? Korean letters take no breaks between characters unless the paragraph asks for
/// character-based breaking.
pub(crate) fn cjk_pair(a: &Glyph, b: &Glyph, korean_char_breaks: bool) -> bool {
    let cjk = |g: &Glyph| is_cjk(g.ch) && (korean_char_breaks || !korean_letter(g));
    cjk(a) || cjk(b)
}

/// [`cjk_break_between`] for glyphs `a` and `b` (see [`cjk_pair`]).
fn cjk_break(a: &Glyph, b: &Glyph, sp: &Spacing) -> bool {
    cjk_pair(a, b, sp.korean_char_breaks) && kinsoku_allows(a.ch, b.ch)
}

/// Whether `g` ends the word-like token a dash is judged in: a space of any kind, a tab or a
/// forced break.
fn ends_token(g: &Glyph) -> bool {
    g.is_space() || matches!(g.ch, '\u{A0}' | '\u{202F}' | '\t') || is_forced(g.ch)
}

/// How many source characters the cluster of `g` covers: a ligature (`ff`, `fi`) is one glyph for
/// two or more. A glyph keeps only its first character and its cluster's byte length, so a cluster
/// of other multi-byte characters counts a little high, which only allows a break.
fn source_chars(g: &Glyph) -> usize {
    1 + g.len.saturating_sub(g.ch.len_utf8())
}

/// Whether the hyphen-minus, en dash or slash at `glyphs[i]` is not a place to break after,
/// because it is a sign or a join inside a short token (`(-4)`, `x-4`, `ab-cd`, `4–5%`, `3/4`) and
/// not a dash between words (observed in InDesign 2026): a hyphen-minus breaks only after three or
/// more characters of its word, and not when a single letter follows it; an en dash only after
/// something and before at least two letters or digits; a slash only before at least two letters
/// or digits, and never between two digits. Characters are counted in the source text, so a
/// ligature counts as the characters it covers. A break the glyph asks for outright
/// (`break_after`, from the kinsoku set) stands.
fn dash_blocks_break(glyphs: &[Glyph], i: usize) -> bool {
    let Some(g) = glyphs.get(i) else { return false };
    if !matches!(g.ch, '-' | '\u{2013}' | '/') || g.break_after == Some(true) {
        return false;
    }
    // Only whether three characters precede it matters, so the scan stops there. A no-break space
    // or a tab ends the token too (their own break permissions are unchanged).
    let mut before = 0;
    for p in glyphs[..i].iter().rev() {
        if before >= 3 || ends_token(p) {
            break;
        }
        before += source_chars(p);
    }
    let mut after = glyphs[i + 1..].iter().take_while(|n| !ends_token(n));
    let first_glyph = after.next();
    let first = first_glyph.map(|n| n.ch);
    // The rest of a ligature is more letters.
    let second_is_word =
        first_glyph.is_some_and(|n| n.ch.is_alphabetic() && source_chars(n) > 1) || after.next().is_some_and(|n| n.ch.is_alphanumeric());
    if g.ch == '-' {
        before < 3 || first.is_some_and(char::is_alphabetic) && !second_is_word
    } else if g.ch == '/' {
        !(first.is_some_and(char::is_alphanumeric) && second_is_word)
            || glyphs[..i].last().is_some_and(|p| p.ch.is_numeric()) && first.is_some_and(char::is_numeric)
    } else {
        before == 0 || !(first.is_some_and(char::is_alphanumeric) && second_is_word)
    }
}

/// Is the boundary between `a` and `b` a word boundary for the ragged overrun allowance? A CJK
/// character is a word of its own (the text may break between any two), as is a place the
/// paragraph marks with an explicit `break_after`. A hyphenation point, or a break at an explicit
/// hyphen or slash, stays inside its word: the allowance measures the word, and such a point only
/// divides it when the line must break there.
fn overrun_word_break(a: &Glyph, b: &Glyph, sp: &Spacing) -> bool {
    !b.is_space()
        && !is_forced(b.ch)
        && b.ch != SOFT_HYPHEN
        && !a.no_break
        && a.break_after != Some(false)
        && (a.break_after == Some(true) || cjk_break(a, b, sp))
}

/// A space the line may break at. The Single-line Composer measures any other space as a box, so
/// it takes room at the line's end too.
pub(crate) fn is_break_space(g: &Glyph) -> bool {
    g.is_space() && !g.no_break && g.break_after != Some(false)
}

pub fn is_forced(c: char) -> bool {
    use designcraft_doc::story::{FORCED_LINE_BREAK, is_break_char};
    c == FORCED_LINE_BREAK || is_break_char(c)
}

/// Optical margin protrusion of `c` as fractions of its advance: (left edge, right edge).
pub fn hang(c: char) -> (f64, f64) {
    match c {
        '.' | ',' => (0.0, 1.0),
        '-' | '\u{2010}' | '\u{2011}' | '\u{AD}' => (0.75, 0.75),
        '\'' | '"' | '‘' | '’' | '“' | '”' | '‚' | '„' | '‹' | '›' | '«' | '»' => (1.0, 1.0),
        '\u{2013}' | '\u{2014}' => (0.5, 0.5),
        ':' | ';' => (0.0, 0.5),
        '!' | '?' => (0.0, 0.2),
        '*' => (0.3, 0.3),
        '(' | '[' | '{' => (0.1, 0.0),
        ')' | ']' | '}' => (0.0, 0.1),
        'A' | 'V' | 'W' | 'Y' | 'v' | 'w' | 'y' => (0.05, 0.05),
        'T' => (0.05, 0.05),
        'O' | 'C' | 'G' | 'Q' | 'o' | 'c' => (0.03, 0.03),
        _ => (0.0, 0.0),
    }
}

/// How much more than [`hang`]'s proportions `g` hangs: the hang is set for
/// [`Spacing::optical_size`] and grows with it, relative to the glyph's own size.
pub(crate) fn optical_scale(g: &Glyph, sp: &Spacing) -> f64 {
    match sp.optical_size {
        Some(s) if s.is_finite() && g.size.is_finite() && g.size > 0.0 => s / g.size,
        _ => 1.0,
    }
}

/// Optical hang of `g` at the start of a line (0 without optical margin alignment).
pub(crate) fn hang_left(g: &Glyph, sp: &Spacing) -> f64 {
    if sp.optical { hang(g.ch).0 * g.adv * optical_scale(g, sp) } else { 0.0 }
}

/// Optical hang of `g` at the end of a line (0 without optical margin alignment).
pub(crate) fn hang_right(g: &Glyph, sp: &Spacing) -> f64 {
    if sp.optical { hang(g.ch).1 * g.adv * optical_scale(g, sp) } else { 0.0 }
}

/// Whether `g` takes part in the line's visible width: it has width and is no space. The glyph
/// the line's trailing tracking is read from (as in `layout_line`) is the last of these.
fn is_visible(g: &Glyph) -> bool {
    g.adv > 0.0 && !g.is_space()
}

/// The tracking after the visible glyph `g` that hangs when it ends a line (`end`: the last line
/// of the paragraph). A justified line is shrunk flush to the measure instead, so it hangs none.
fn track_hang(g: Option<&Glyph>, sp: &Spacing, end: bool) -> f64 {
    match g {
        Some(g) if !sp.justify || (end && !sp.justify_last) => g.track_hang,
        _ => 0.0,
    }
}

/// How far `g` hangs past the line's end; `track` is the tracking that hangs after the line's last
/// visible glyph (see [`track_hang`]).
fn right_hang(g: &Glyph, track: f64, sp: &Spacing) -> f64 {
    g.cjk_hang.max(track).max(hang_right(g, sp)) - g.moji.end
}

/// May a line break after the dot at glyph `i`, as in a web address? It takes three letters right
/// before the dot and two right after it, so that abbreviations ("e.g.", "U.S.A.", "Ph.D.") and
/// decimals stay whole.
pub(super) fn dot_break(text: &str, glyphs: &[Glyph], i: usize) -> bool {
    let dot = &glyphs[i];
    if dot.ch != '.' || dot.generated_text.is_some() || dot.list_label || glyphs.get(i + 1).is_some_and(|next| next.byte == dot.byte) {
        return false;
    }
    // Only the first glyph owns the source bytes. Generated glyphs stop the letter run.
    let owns_text = |g: &&Glyph| g.len > 0 || g.generated_text.is_some() || g.list_label;
    let source = |g: &Glyph| {
        if g.generated_text.is_some() || g.list_label {
            return None;
        }
        text.get(g.byte..g.byte.checked_add(g.len)?)
    };
    let before = glyphs[..i].iter().rev().skip_while(|g| g.byte == dot.byte).filter(owns_text).map_while(source).flat_map(|s| s.chars().rev());
    let after = glyphs[i + 1..].iter().filter(owns_text).map_while(source).flat_map(str::chars);
    has_dot_letters(before, 3) && has_dot_letters(after, 2)
}

fn has_dot_letters(chars: impl Iterator<Item = char>, minimum: usize) -> bool {
    // Some combining marks have the Unicode Alphabetic property as well.
    chars
        .filter(|&c| c.is_ascii() || c.general_category_group() != GeneralCategoryGroup::Mark)
        .take_while(|&c| c.is_alphabetic() && !is_cjk(c))
        .take(minimum)
        .count()
        == minimum
}

/// The part of a hyphen after `g` (of width `hw`) that hangs past the line's end.
fn hyphen_hang(g: &Glyph, hw: f64, sp: &Spacing) -> f64 {
    if sp.optical { hw * hang('-').1 * optical_scale(g, sp) } else { 0.0 }
}

/// Advance of the hyphen glyph that would follow `g` (cached per face); none after a letter of
/// an Indian script, whose broken words take no hyphen ([`crate::shape::breaks_without_hyphen`]).
fn hyphen_width(g: &Glyph, cache: &mut Vec<(u32, f64)>) -> f64 {
    if crate::shape::breaks_without_hyphen(g) {
        return 0.0;
    }
    let id = g.face.id();
    let units = match cache.iter().find(|c| c.0 == id) {
        Some(c) => c.1,
        None => {
            let gid = designcraft_fonts::first_glyph(&g.face, &['-', '\u{2010}']);
            let u = g.face.advance(gid);
            cache.push((id, u));
            u
        }
    };
    units * g.sx
}

/// Push a break inside a word. Ragged text gets the line-end stretch around it
/// (`penalty(∞) glue(0, s) penalty glue(0, −s)`), so hyphenated ragged lines are measured like
/// lines broken at spaces.
fn push_inword(it: &mut Vec<Item>, ig: &mut Vec<usize>, p: Item, g: usize, sp: &Spacing) {
    if sp.justify {
        it.push(p);
        ig.push(g);
        return;
    }
    it.push(Item::penalty(0.0, INF, false));
    it.push(Item::glue(0.0, sp.ragged_stretch, 0.0));
    it.push(p);
    it.push(Item::glue(0.0, -sp.ragged_stretch, 0.0));
    ig.extend([g; 4]);
}

/// Build Knuth items. `item_glyph[k]` = glyph index of item k (penalties: the glyph *before* which the break happens).
/// `emergency_after[i]` allows an emergency break after glyph `i` (see [`overlong_words`]).
fn items(text: &str, glyphs: &[Glyph], hyph_after: &[u8], emergency_after: &[bool], sp: &Spacing) -> (Vec<Item>, Vec<usize>) {
    let mut it: Vec<Item> = Vec::with_capacity(glyphs.len() * 2 + 2);
    let mut ig = Vec::with_capacity(glyphs.len() * 2 + 2);
    let n = glyphs.len();
    let mut hy_cache = Vec::new();
    let mut last_space = NONE;
    // Spaces before the paragraph end or a forced break hang: they take no room on the line (as
    // in InDesign, where "2 VOOR " fits a frame as wide as "2 VOOR").
    let mut hangs = vec![false; n];
    for i in (0..n).rev() {
        hangs[i] = glyphs[i].is_space() && glyphs.get(i + 1).is_none_or(|nx| hangs[i + 1] || is_forced(nx.ch));
    }
    // The last glyph that isn't a soft hyphen, kept as the loop goes (a run of soft hyphens
    // searched back over all of them for every one).
    let mut last_plain: Option<&Glyph> = None;
    // The last glyph with width that isn't a space: the tracking after it hangs at a line end.
    let mut last_visible: Option<&Glyph> = None;
    for (i, g) in glyphs.iter().enumerate() {
        // Set before the soft-hyphen case below reads it; a soft hyphen leaves it as it was.
        if g.ch != SOFT_HYPHEN {
            last_plain = Some(g);
        }
        let prev_hang = if i > 0 { right_hang(&glyphs[i - 1], track_hang(last_visible, sp, false), sp) } else { 0.0 };
        if is_visible(g) {
            last_visible = Some(g);
        }
        if hangs[i] {
            continue;
        }
        if is_forced(g.ch) {
            // The fill glue is a break opportunity of its own: it carries the hang of the break after
            // it, or a line that only fits by hanging its last glyph would be given up here.
            let mut fill = Item::glue(0.0, INF, 0.0);
            fill.hang = prev_hang;
            let mut p = Item::penalty(0.0, -INF, false);
            p.hang = prev_hang;
            if let Some(prev) = i.checked_sub(1).and_then(|j| glyphs.get(j)) {
                p.edge_elastic = crate::mojikumi::end_elastic(prev, sp.justify, !sp.push_out_only());
                fill.edge_elastic = p.edge_elastic;
            }
            it.push(fill);
            ig.push(i);
            it.push(p);
            ig.push(i + 1);
            last_space = NONE;
            continue;
        }
        if g.is_space() && !g.no_break && g.break_after != Some(false) {
            let w = g.adv;
            if sp.justify {
                let (st, sh) = sp.space_elastic(g);
                let mut gl = Item::glue(w, st, sh);
                gl.hang = prev_hang;
                if let Some(prev) = i.checked_sub(1).and_then(|j| glyphs.get(j)) {
                    gl.edge_elastic = crate::mojikumi::end_elastic(prev, sp.justify, !sp.push_out_only());
                }
                gl.over = sp.space_overflow(g);
                last_space = it.len();
                it.push(gl);
                ig.push(i);
            } else {
                // Ragged right (Knuth): glue(0, s, 0) penalty(0) glue(w, -s, 0).
                // The fill glue is a break point too, so it measures the line with the last
                // glyph's hang, like the penalty after it does (#3036). It carries the penalty's
                // end elasticity as well: a line-end gap that can shrink is available at the fill
                // too, so a line that fits only by shrinking keeps its node alive past the fill.
                let mut fill = Item::glue(0.0, sp.ragged_stretch, 0.0);
                fill.hang = prev_hang;
                if let Some(prev) = i.checked_sub(1).and_then(|j| glyphs.get(j)) {
                    fill.edge_elastic = crate::mojikumi::end_elastic(prev, sp.justify, !sp.push_out_only());
                }
                it.push(fill);
                ig.push(i);
                let mut p = Item::penalty(0.0, 0.0, false);
                p.hang = prev_hang;
                if let Some(prev) = i.checked_sub(1).and_then(|j| glyphs.get(j)) {
                    p.edge_elastic = crate::mojikumi::end_elastic(prev, sp.justify, !sp.push_out_only());
                }
                last_space = it.len();
                it.push(p);
                ig.push(i);
                it.push(Item::glue(w, -sp.ragged_stretch, 0.0));
                ig.push(i);
            }
            continue;
        }
        if g.ch == SOFT_HYPHEN {
            let hw = last_plain.map_or(g.size * 0.33, |p| hyphen_width(p, &mut hy_cache));
            let mut p = Item::penalty(hw, sp.hyphen_penalty, true);
            p.auto = true;
            p.zone_from = last_space;
            p.hang = hyphen_hang(g, hw, sp);
            push_inword(&mut it, &mut ig, p, i + 1, sp);
            continue;
        }
        let (st, sh) = sp.box_elastic(g, glyphs.get(i + 1));
        let mut bx = Item::boxed(g.adv, st, sh);
        bx.hang = hang_left(g, sp) - g.moji.start;
        bx.start_elastic = crate::mojikumi::start_elastic(g, sp.justify, !sp.push_out_only());
        bx.cjk = sp.cjk_overflow(g);
        bx.space_box = g.is_justify_space();
        it.push(bx);
        ig.push(i);
        let next_is_space = glyphs.get(i + 1).is_none_or(|n| n.is_space());
        if i + 1 < n && !next_is_space && !g.no_break && g.break_after != Some(false) {
            let track = track_hang(last_visible, sp, false);
            if dash_blocks_break(glyphs, i) {
                // Not a natural break opportunity; a token wider than the measure still breaks here
                // when it has to.
                if emergency_after.get(i) == Some(&true) {
                    let mut p = Item::penalty(0.0, EMERGENCY_PENALTY, false);
                    p.emergency = true;
                    p.hang = right_hang(g, track, sp);
                    push_inword(&mut it, &mut ig, p, i + 1, sp);
                }
            } else if matches!(g.ch, '-' | '\u{2010}') {
                let mut p = Item::penalty(0.0, 50.0, true);
                p.hang = right_hang(g, track, sp);
                p.edge_elastic = crate::mojikumi::end_elastic(g, sp.justify, !sp.push_out_only());
                push_inword(&mut it, &mut ig, p, i + 1, sp);
            } else if matches!(g.ch, '\u{2013}' | '\u{2014}' | '/')
                || dot_break(text, glyphs, i)
                || g.break_after.unwrap_or_else(|| cjk_break(g, &glyphs[i + 1], sp))
            {
                let mut p = Item::penalty(0.0, 0.0, false);
                p.hang = right_hang(g, track, sp);
                p.edge_elastic = crate::mojikumi::end_elastic(g, sp.justify, !sp.push_out_only());
                push_inword(&mut it, &mut ig, p, i + 1, sp);
            } else if hyph_after[i] > 0 {
                let hw = hyphen_width(g, &mut hy_cache);
                let mut p = Item::penalty(hw, ranked_hyphen_penalty(sp.hyphen_penalty, hyph_after[i]), true);
                p.auto = true;
                p.zone_from = last_space;
                p.hang = hyphen_hang(g, hw, sp);
                push_inword(&mut it, &mut ig, p, i + 1, sp);
            } else if emergency_after.get(i) == Some(&true) {
                let mut p = Item::penalty(0.0, EMERGENCY_PENALTY, false);
                p.emergency = true;
                // No hyphen follows, so the tracking after the piece's last glyph hangs.
                p.hang = right_hang(g, track, sp);
                push_inword(&mut it, &mut ig, p, i + 1, sp);
            }
        }
    }
    // Paragraph end: fill glue + forced break. The fill glue is a break point, so it measures
    // the line with the final glyph's hang, like the forced break after it (#3036), and carries
    // the forced break's end elasticity, so a line that fits only by shrinking a line-end gap
    // keeps its node alive past the fill. Both end items come from the last glyph the line
    // shows: spaces hanging at the paragraph end are skipped and hang no glyph.
    let last = (0..n).rev().find(|&i| !hangs[i]);
    let end_hang = last.map_or(0.0, |i| right_hang(&glyphs[i], track_hang(last_visible, sp, true), sp));
    let end_elastic = last.map_or([0.0; 2], |i| crate::mojikumi::end_elastic(&glyphs[i], sp.justify, !sp.push_out_only()));
    let mut fill = Item::glue(0.0, INF, 0.0);
    fill.hang = end_hang;
    fill.edge_elastic = end_elastic;
    it.push(fill);
    ig.push(n);
    let mut p = Item::penalty(0.0, -INF, false);
    p.hang = end_hang;
    p.edge_elastic = end_elastic;
    it.push(p);
    ig.push(n);
    (it, ig)
}

#[derive(Clone, Copy, Debug)]
struct Node {
    pos: usize,
    line: usize,
    fitness: u8,
    tw: f64,
    ty: [f64; 3],
    tz: [f64; 3],
    to: f64,
    /// What the first box of the line starting here can close up of the gap before it.
    start_shrink: f64,
    demerits: f64,
    prev: Option<usize>,
    hyphens: u32,
    flagged: bool,
}

/// Knuth–Plass total-fit line breaking. `width(line)` gives each line's measure.
pub fn knuth_plass(text: &str, glyphs: &[Glyph], hyph_after: &[u8], sp: &Spacing, width: &dyn Fn(usize) -> f64) -> Vec<Break> {
    if glyphs.is_empty() {
        return vec![Break { start: 0, end: 0, next: 0, hyphen: false, forced: true }];
    }
    let (mut items, mut ig) = items(text, glyphs, hyph_after, &[], sp);
    // A word gets emergency breaks only when no line could hold it: beside a wrap object some
    // lines are slivers much narrower than the measure, and a word that fits a full line goes
    // there instead of being split.
    let widest = (0..=glyphs.len().min(64)).map(width).fold(1.0, f64::max);
    if let Some(emergency_after) = overlong_words(&items, &ig, glyphs, sp, widest) {
        (items, ig) = self::items(text, glyphs, hyph_after, &emergency_after, sp);
    }
    for tolerance in [2.5, 12.0, f64::INFINITY] {
        if let Some(b) =
            kp_pass(PassInput { items: &items, item_glyphs: &ig, glyphs, spacing: sp, width, tolerance, emergency: tolerance.is_infinite() })
        {
            return b;
        }
    }
    greedy(text, glyphs, hyph_after, sp, width, &|_, _, _| 0.0)
}

/// Width of the first word of `glyphs` after any leading spaces, fully shrunk (the boxes up to
/// the first break opportunity, emergency breaks aside, and the hyphen a break there adds).
pub fn first_word_width(text: &str, glyphs: &[Glyph], hyph_after: &[u8], sp: &Spacing) -> f64 {
    // A word this long is wider than any line; the rest of the paragraph doesn't matter.
    let n = glyphs.len().min(256);
    let (items, _) = items(text, glyphs.get(..n).unwrap_or(glyphs), hyph_after.get(..n).unwrap_or(hyph_after), &[], sp);
    let mut w = 0.0;
    let mut started = false;
    for it in &items {
        match it.kind {
            Kind::Box => {
                started = true;
                w += it.w - it.sh.iter().sum::<f64>();
            }
            Kind::Penalty if it.p >= INF => {}
            Kind::Penalty if started => return w + it.w,
            Kind::Glue if started => return w,
            Kind::Glue | Kind::Penalty => {}
        }
    }
    w
}

/// Glyphs after which a word wider than `measure` may take an emergency break, or `None` when every
/// word fits. A word is a run of boxes between two break opportunities (so a word with hyphenation
/// points only gets emergency breaks where a part between them is still too wide), measured at
/// its narrowest (fully shrunk) width. Emergency breaks respect no-break text and kinsoku.
fn overlong_words(items: &[Item], ig: &[usize], glyphs: &[Glyph], sp: &Spacing, measure: f64) -> Option<Vec<bool>> {
    let mut out: Option<Vec<bool>> = None;
    let mut seg: Option<(usize, usize)> = None;
    let mut w = 0.0;
    for (k, it) in items.iter().enumerate() {
        match it.kind {
            Kind::Box => {
                let g = ig.get(k).copied().unwrap_or(0);
                seg = Some(seg.map_or((g, g), |(a, _)| (a, g)));
                w += it.w - it.sh.iter().sum::<f64>();
            }
            Kind::Penalty if it.p >= INF => {}
            Kind::Glue | Kind::Penalty => {
                if let Some((a, b)) = seg.take()
                    && w - hanging_tracking(items, ig, glyphs, sp, k, a, b) > measure + FIT_EPS
                {
                    let marks = out.get_or_insert_with(|| vec![false; glyphs.len()]);
                    for i in a..b {
                        let (Some(g), Some(next)) = (glyphs.get(i), glyphs.get(i + 1)) else { continue };
                        // Glyphs of one source character (an automatic page number's digits, a
                        // multi-glyph cluster) stay together, as InDesign keeps them.
                        let one_char = next.byte == g.byte && (next.len == 0 || next.len == g.len);
                        let ok = !g.no_break
                            && !one_char
                            && g.break_after != Some(false)
                            && next.ch != SOFT_HYPHEN
                            && !is_forced(next.ch)
                            && kinsoku_allows(g.ch, next.ch);
                        if let Some(m) = marks.get_mut(i) {
                            *m = ok;
                        }
                    }
                }
                w = 0.0;
            }
        }
    }
    out
}

/// The tracking that hangs when a line breaks after the word `a..=b` (glyphs) at item `k`: that of
/// its last visible glyph, unless the break adds a hyphen, which the tracking would lie before.
fn hanging_tracking(items: &[Item], ig: &[usize], glyphs: &[Glyph], sp: &Spacing, k: usize, a: usize, b: usize) -> f64 {
    let hyphen = items.get(k..).unwrap_or_default().iter().take_while(|i| i.kind != Kind::Box).any(|i| i.kind == Kind::Penalty && i.auto);
    if hyphen {
        return 0.0;
    }
    let last = glyphs.get(a..=b).and_then(|word| word.iter().rev().find(|g| is_visible(g)));
    track_hang(last, sp, ig.get(k).is_some_and(|&g| g >= glyphs.len()))
}

/// Upper bound on the hyphen-count states tracked per breakpoint.
const MAX_HYPHEN_STATES: usize = 8;

struct PassInput<'a> {
    items: &'a [Item],
    item_glyphs: &'a [usize],
    glyphs: &'a [Glyph],
    spacing: &'a Spacing,
    width: &'a dyn Fn(usize) -> f64,
    tolerance: f64,
    emergency: bool,
}

/// Enforce consecutive-hyphen limits and the unjustified hyphenation zone.
fn hyphen_allowed(it: Item, n: Node, sp: &Spacing, widths: &[f64], items: &[Item], target: f64) -> bool {
    let limit = sp.hyphen_limit as usize;
    if limit > 0 && n.hyphens as usize >= limit {
        return false;
    }
    if it.auto && !sp.justify && sp.hyph_zone > 0.0 && it.zone_from != NONE && it.zone_from > n.pos {
        let before = widths[it.zone_from] - n.tw - items[it.zone_from].hang;
        if target - before < sp.hyph_zone {
            return false;
        }
    }
    true
}

/// Fitness class and cumulative penalty for a candidate line break.
fn break_demerits(n: Node, r: f64, pp: f64, flagged: bool, priority: u8, cjk: bool) -> (usize, f64) {
    // 禁則 priority (JIS X 4051): push-in-first rates breaks whose line would have to be
    // stretched (r > 0: the next character is pushed out) worse than ones it can reach by
    // compressing (追い込み); push-out-first the other way. Adjustment-amount mode and a
    // paragraph without CJK text rate every candidate by its adjustment alone.
    let preference = if !cjk {
        1.0
    } else {
        match priority {
            1 if r > 0.0 => 4.0,
            2 if r < 0.0 => 4.0,
            _ => 1.0,
        }
    };
    let bad = preference * 100.0 * r.abs().powi(3);
    let lp = 10.0 + bad;
    let mut d = if pp >= 0.0 {
        lp * lp + pp * pp
    } else if pp > -INF {
        lp * lp - pp * pp
    } else {
        lp * lp
    };
    if flagged && n.flagged {
        d += 3000.0;
    }
    let fit = if r < -0.5 {
        0
    } else if r <= 0.5 {
        1
    } else if r <= 1.0 {
        2
    } else {
        3
    };
    if (fit as i32 - n.fitness as i32).abs() > 1 {
        d += 3000.0;
    }
    (fit, n.demerits + d)
}

/// Width, stretch, shrink and overhang totals before each item.
struct PrefixSums {
    sw: Vec<f64>,
    sy: Vec<[f64; 3]>,
    sz: Vec<[f64; 3]>,
    so: Vec<f64>,
    sc: Vec<f64>,
    /// Word spaces set as boxes before each item.
    sb: Vec<u32>,
}

fn prefix_sums(items: &[Item]) -> PrefixSums {
    let mut sw = vec![0.0; items.len() + 1];
    let mut sy = vec![[0.0; 3]; items.len() + 1];
    let mut sz = vec![[0.0; 3]; items.len() + 1];
    let mut so = vec![0.0; items.len() + 1];
    let mut sc = vec![0.0; items.len() + 1];
    let mut sb = vec![0; items.len() + 1];
    for (i, it) in items.iter().enumerate() {
        let (w, y, z) = match it.kind {
            Kind::Box | Kind::Glue => (it.w, it.st, it.sh),
            Kind::Penalty => (0.0, [0.0; 3], [0.0; 3]),
        };
        sw[i + 1] = sw[i] + w;
        so[i + 1] = so[i] + it.over;
        sc[i + 1] = sc[i] + it.cjk;
        sb[i + 1] = sb[i] + u32::from(it.space_box);
        for t in 0..3 {
            sy[i + 1][t] = sy[i][t] + y[t];
            sz[i + 1][t] = sz[i][t] + z[t];
        }
    }
    PrefixSums { sw, sy, sz, so, sc, sb }
}

/// Glyph advances, word-space advances and word-space counts up to each glyph: the raw material
/// of the ragged overrun allowance (see [`GlyphSums::overrun_fit_eps`]).
struct GlyphSums {
    adv: Vec<f64>,
    space_adv: Vec<f64>,
    spaces: Vec<usize>,
}

impl GlyphSums {
    fn new(glyphs: &[Glyph]) -> Self {
        let mut sums = GlyphSums { adv: vec![0.0; glyphs.len() + 1], space_adv: vec![0.0; glyphs.len() + 1], spaces: vec![0; glyphs.len() + 1] };
        for (i, g) in glyphs.iter().enumerate() {
            sums.adv[i + 1] = sums.adv[i] + g.adv;
            let space = g.is_space();
            sums.space_adv[i + 1] = sums.space_adv[i] + if space { g.adv } else { 0.0 };
            sums.spaces[i + 1] = sums.spaces[i] + usize::from(space);
        }
        sums
    }

    /// The fit epsilon of a candidate line: the fixed rounding epsilon, or where that is wider,
    /// the ragged overrun allowance. On a ragged line, InDesign tolerates an overrun of 1% of the
    /// word the line's last space starts, together with the space before it — in the paragraph
    /// composer 1% more (of one more word space) for each further space in the line, on every
    /// ragged line, not only the last one (issue #3034). A CJK character is a word of its own, so
    /// a CJK run after the space counts from its last character, not as one long word. Justified
    /// lines stretch to the measure and keep the fixed epsilon, so they never end visibly overfull.
    /// Never used to change advances, only to decide whether an overfull line is accepted.
    ///
    /// The line runs from glyph `start_g` (where the previous break left it) to `end_g` (where
    /// this one happens). The span is bounded to it: spaces the previous line consumed are
    /// skipped, and hanging spaces at the end take no room on the line. Tabs (including
    /// right-indent tabs) have a breaking advance that differs from where they are finally
    /// placed, so the glyphs before the trailing word cannot be summed and tabbed paragraphs
    /// keep the fixed epsilon.
    fn overrun_fit_eps(&self, glyphs: &[Glyph], sp: &Spacing, has_tabs: bool, start_g: usize, end_g: usize) -> f64 {
        let mut fit_eps = FIT_EPS;
        if sp.justify || has_tabs {
            return fit_eps;
        }
        let end_g = end_g.min(glyphs.len());
        let mut s = start_g.min(end_g);
        while s < end_g && glyphs[s].is_space() {
            s += 1;
        }
        let mut e = end_g;
        while e > s && glyphs[e - 1].is_space() {
            e -= 1;
        }
        if self.spaces[e] > self.spaces[s] {
            let space_g = (s..e).rev().find(|&j| glyphs[j].is_space()).unwrap_or(s);
            // A breakable CJK character after the last space starts the trailing word: the whole
            // run back to the space would let its last character overrun by 1% of every character.
            let word_g = (space_g + 1..e).rev().find(|&j| overrun_word_break(&glyphs[j - 1], &glyphs[j], sp));
            let start = word_g.unwrap_or(space_g);
            // The trailing word together with the space before it, plus one word space
            // more for each further space in the line.
            let trailing = self.adv[e] - self.adv[start];
            let further_spaces = self.space_adv[start] - self.space_adv[s];
            fit_eps = fit_eps.max(0.01 * (trailing + further_spaces));
        }
        fit_eps
    }
}

/// Counts over the glyphs, built once per pass, that tell in constant time whether a candidate
/// line is Japanese or Chinese text with no word space.
struct CjkLineSums {
    /// CJK glyphs before each glyph.
    cjk: Vec<u32>,
    /// Hangul, word-space and mojikumi glyphs before each glyph.
    other: Vec<u32>,
    /// Word spaces in a row from each glyph on.
    spaces: Vec<u32>,
}

impl CjkLineSums {
    /// Only a justified paragraph is rated by them: the counts are empty for any other.
    fn new(glyphs: &[Glyph], justify: bool) -> Self {
        if !justify {
            return Self { cjk: Vec::new(), other: Vec::new(), spaces: Vec::new() };
        }
        let mut cjk = vec![0; glyphs.len() + 1];
        let mut other = vec![0; glyphs.len() + 1];
        let mut spaces = vec![0; glyphs.len() + 1];
        for (i, g) in glyphs.iter().enumerate() {
            cjk[i + 1] = cjk[i] + u32::from(is_cjk(g.ch));
            other[i + 1] = other[i] + u32::from(is_hangul(g.ch) || g.is_justify_space() || g.moji.active);
        }
        for (i, g) in glyphs.iter().enumerate().rev() {
            spaces[i] = if g.is_justify_space() { spaces[i + 1] + 1 } else { 0 };
        }
        Self { cjk, other, spaces }
    }

    /// Rates a candidate line (the glyphs in `line`) that is Japanese or Chinese text with no word
    /// space by the space it leaves (`d` of the measure `target`), so the composer prefers fuller
    /// lines: without this a line with nothing to stretch is hopeless unless it fits to the point.
    /// Any other line keeps the rating `r`.
    fn rate_by_space_left(&self, r: f64, justify: bool, (d, target): (f64, f64), line: std::ops::Range<usize>, at_start: bool) -> f64 {
        if justify && d > 0.0 && self.cjk_without_word_space(line.start, line.end, at_start) { r.min(d / target) } else { r }
    }

    /// Japanese or Chinese text with no word space: the characters take up what is left. With a
    /// word space, layout puts what the mojikumi and letter spacing cannot take into the word
    /// spaces, as the tiers already rate; Hangul is spaced that way. The space a break at a word
    /// space leaves at the head of the next line is not one (a space that starts the paragraph
    /// is). With a mojikumi table, the characters take up only what the table allows (the tiers
    /// rate that), so the rating is for text set without one.
    ///
    /// The line is the glyphs from `start` to `end`.
    fn cjk_without_word_space(&self, start: usize, end: usize, at_start: bool) -> bool {
        let len = self.cjk.len().saturating_sub(1);
        let (start, end) = (start.min(len), end.min(len));
        if start > end {
            return false;
        }
        let lead = if at_start { 0 } else { (self.spaces[start] as usize).min(end - start) };
        let start = start + lead;
        self.cjk[end] > self.cjk[start] && self.other[end] == self.other[start]
    }
}

/// The mojikumi shrink up to each glyph, of the glyphs the line counts as boxes. A word space is glue and a space
/// hanging at the paragraph end is no item at all: the shrink of a gap on one isn't in the line's shrink, so it
/// isn't free either.
fn mojikumi_shrink_sums(glyphs: &[Glyph], items: &[Item], item_glyphs: &[usize]) -> Vec<f64> {
    let mut own = vec![0.0; glyphs.len()];
    for (it, &i) in items.iter().zip(item_glyphs) {
        if it.kind == Kind::Box
            && let Some(g) = glyphs.get(i).filter(|g| !g.locked_advance)
        {
            own[i] = g.moji.shrink;
        }
    }
    let mut sums = vec![0.0; glyphs.len() + 1];
    for (i, shrink) in own.iter().enumerate() {
        sums[i + 1] = sums[i] + shrink;
    }
    sums
}

/// The last place before a break where the line could end too (or the paragraph start), and what lies between the two.
#[derive(Clone, Copy, Default)]
struct PreviousBreak {
    /// The first box after it.
    first: usize,
    /// Where that box's glyph ends, were it the last of its line with the gap after it closed up (in the running widths
    /// of [`PrefixSums`]).
    first_end: f64,
    /// The last box before the break.
    last: usize,
}

/// For each break item, the [`PreviousBreak`]. Hyphenation and emergency points divide a word only when they must, so
/// they don't count as places to break.
fn previous_breaks(items: &[Item], item_glyphs: &[usize], glyphs: &[Glyph], sw: &[f64], sp: &Spacing) -> Vec<PreviousBreak> {
    let after = |first: usize, last: usize| {
        let g = &glyphs[item_glyphs[first]];
        let end_gap = crate::mojikumi::end_elastic(g, sp.justify, true)[1] + g.moji.shrink;
        PreviousBreak { first, first_end: sw[first + 1] - right_hang(g, track_hang(Some(g), sp, false), sp) - end_gap, last }
    };
    let mut out = vec![PreviousBreak::default(); items.len()];
    // The first box after the last place to break. It changes only at the next box, so items with no box between them
    // (the fill and the break of a forced line end) stand at one place.
    let mut first: Option<usize> = None;
    let mut last = 0;
    let mut at_break = true;
    for (b, it) in items.iter().enumerate() {
        let is_break = match it.kind {
            Kind::Penalty => it.p < INF,
            Kind::Glue => b > 0 && items[b - 1].kind == Kind::Box,
            Kind::Box => {
                last = b;
                if at_break {
                    first = Some(b);
                    at_break = false;
                }
                false
            }
        };
        if !is_break {
            continue;
        }
        if let Some(first) = first {
            out[b] = after(first, last);
        }
        at_break |= !it.auto && !it.emergency;
    }
    out
}

/// What push in first does with the mojikumi shrink of an overfull line.
#[derive(Clone, Copy, PartialEq)]
enum Squeeze {
    /// The line may end where the text overflows: it ends there, and closes up nothing.
    None,
    /// Kinsoku forbids the break where the text overflows: the line closes up to take the character in, at no cost.
    Free,
    /// Neither (the text overflows inside a word): the line is rated by how tight it is.
    Rated,
}

/// Applies `squeeze` to an overfull line: `dz` is what it overruns by and the shrink it has, `gaps` the part of that
/// shrink the mojikumi table gives at the line's two edges and between its characters. The edges close up at no cost
/// whatever `squeeze` is. Returns the new overrun and shrink. A line left overrunning by a rounding error fits exactly.
fn push_in(squeeze: Squeeze, dz: (f64, f64), gaps: (f64, f64), fit_eps: f64) -> (f64, f64) {
    let (d, z0) = dz;
    let edges = gaps.0.clamp(0.0, z0);
    let between = gaps.1.clamp(0.0, z0 - edges);
    let free = (if squeeze == Squeeze::Free { edges + between } else { edges }).min(-d);
    let d = d + free;
    let d = if d < 0.0 && d > -fit_eps { 0.0 } else { d };
    (d, z0 - free - if squeeze == Squeeze::None { between } else { 0.0 })
}

/// Push in first, for the lines of one pass; under any other kinsoku type, or without CJK text, it changes nothing.
///
/// It closes up the spacing of the mojikumi table between characters only to keep kinsoku: where the text overflows at
/// a place the line may end, InDesign ends it there and closes up nothing (observed, InDesign 2026); where kinsoku
/// forbids that break it closes up as far as it takes, and the line isn't a tight one (observed, InDesign 20.4.1 and
/// 2026).
struct PushIn<'a> {
    /// The running widths of [`PrefixSums`].
    sw: &'a [f64],
    /// [`mojikumi_shrink_sums`]; empty when push in first is off.
    shrink: Vec<f64>,
    previous: Vec<PreviousBreak>,
    /// The first box at or after each item.
    next_box: Vec<usize>,
    /// The boxes kinsoku keeps off the start of a line.
    held: Vec<bool>,
}

impl<'a> PushIn<'a> {
    fn new(items: &[Item], item_glyphs: &[usize], glyphs: &[Glyph], sw: &'a [f64], sp: &Spacing) -> Self {
        if !sp.kinsoku_cjk || sp.kinsoku_priority != 1 {
            return Self { sw, shrink: Vec::new(), previous: Vec::new(), next_box: Vec::new(), held: Vec::new() };
        }
        let mut next_box = vec![items.len(); items.len()];
        for (i, it) in items.iter().enumerate().rev() {
            next_box[i] = if it.kind == Kind::Box { i } else { next_box.get(i + 1).copied().unwrap_or(items.len()) };
        }
        let held = items.iter().zip(item_glyphs).map(|(it, &g)| it.kind == Kind::Box && g > 0 && glyphs[g - 1].kinsoku && !glyphs[g - 1].no_break);
        Self {
            sw,
            shrink: mojikumi_shrink_sums(glyphs, items, item_glyphs),
            previous: previous_breaks(items, item_glyphs, glyphs, sw, sp),
            next_box,
            held: held.collect(),
        }
    }

    /// For the line from the box `start` to the break item `end`, whose text reaches the measure at `limit` (in the
    /// running widths).
    fn squeeze(&self, end: usize, start: usize, limit: f64) -> Squeeze {
        let p = self.previous[end];
        if p.first > start && p.first_end > limit {
            return Squeeze::None;
        }
        // The first box on the line, which starts it or fits, is not the one that overflows. A last box that overflows only
        // where the line ends (its gap there is wider) is. The widths can run back (tracking can make an advance
        // negative), so they are read in order, which stops within the line.
        let first = p.first.max(start);
        // Empty for a line with no more boxes.
        let ends = self.sw.get(first + 2..=p.last.max(first + 1)).unwrap_or_default();
        let over = first + 1 + ends.iter().position(|&end| end > limit).unwrap_or(ends.len());
        if self.held.get(over).copied().unwrap_or(false) { Squeeze::Free } else { Squeeze::Rated }
    }

    /// The overrun and shrink `dz` of the line from node `n` to the break item `end`, after what push in first closes
    /// up. `span` is the line's glyphs, `limit` where its measure ends in the running widths.
    fn close_up(&self, dz: (f64, f64), n: &Node, end: (usize, &Item), span: (usize, usize), limit: f64, fit_eps: f64) -> (f64, f64) {
        if dz.0 >= 0.0 || self.shrink.is_empty() {
            return dz;
        }
        let glyphs = self.shrink.len() - 1;
        let (from, to) = (span.0.min(glyphs), span.1.min(glyphs));
        let squeeze = self.squeeze(end.0, self.next_box[n.pos], limit + n.start_shrink + fit_eps);
        // The end's elasticity is counted against the shrink the last glyph has inside a line.
        let last = to.saturating_sub(1).max(from);
        let edges = n.start_shrink + self.shrink[to] - self.shrink[last] + end.1.edge_elastic[1];
        push_in(squeeze, dz, (edges, self.shrink[last] - self.shrink[from]), fit_eps)
    }
}

fn kp_pass(input: PassInput<'_>) -> Option<Vec<Break>> {
    let PassInput { items, item_glyphs, glyphs, spacing: sp, width, tolerance: tol, emergency } = input;
    let m = items.len();
    let PrefixSums { sw, sy, sz, so, sc, sb } = prefix_sums(items);
    let sums = GlyphSums::new(glyphs);
    let cjk_sums = CjkLineSums::new(glyphs, sp.justify);
    let has_tabs = glyphs.iter().any(|g| g.ch == '\t' || g.ch == designcraft_doc::story::RIGHT_INDENT_TAB);
    let push_in = PushIn::new(items, item_glyphs, glyphs, &sw, sp);
    let first_box = items.iter().find(|i| i.kind == Kind::Box);
    let first_hang = first_box.map_or(0.0, |b| b.hang);
    let first_elastic = first_box.map_or([0.0; 2], |b| b.start_elastic);
    let mut arena: Vec<Node> = vec![Node {
        pos: 0,
        line: 0,
        fitness: 1,
        tw: first_hang,
        ty: [-first_elastic[0], 0.0, 0.0],
        tz: [-first_elastic[1], 0.0, 0.0],
        to: 0.0,
        start_shrink: first_elastic[1],
        demerits: 0.0,
        prev: None,
        hyphens: 0,
        flagged: false,
    }];
    let limit = sp.hyphen_limit as usize;
    let states = if limit == 0 { 2 } else { (limit + 1).min(MAX_HYPHEN_STATES) };
    let mut active: Vec<usize> = vec![0];
    let mut best: Vec<Option<(f64, usize)>> = vec![None; 4 * states];
    let mut keep = Vec::new();
    for b in 0..m {
        let it = items[b];
        let (is_break, pw, pp, flagged) = match it.kind {
            Kind::Penalty if it.p < INF => (true, it.w, it.p, it.flagged),
            Kind::Glue if b > 0 && items[b - 1].kind == Kind::Box => (true, 0.0, 0.0, false),
            _ => (false, 0.0, 0.0, false),
        };
        if !is_break {
            continue;
        }
        let forced = pp <= -INF;
        best.iter_mut().for_each(|x| *x = None);
        keep.clear();
        let mut last_removed: Option<usize> = None;
        for &a in &active {
            let n = arena[a];
            let fit_eps = sums.overrun_fit_eps(glyphs, sp, has_tabs, item_glyphs.get(n.pos).copied().unwrap_or(0), item_glyphs[b]);
            let l = sw[b] - n.tw + pw - it.hang;
            let target = width(n.line).max(1.0);
            let mut y = [0.0; 3];
            let mut z = [0.0; 3];
            for t in 0..3 {
                y[t] = sy[b][t] - n.ty[t];
                z[t] = sz[b][t] - n.tz[t];
            }
            y[0] = (y[0] + it.edge_elastic[0]).max(0.0);
            z[0] = (z[0] + it.edge_elastic[1]).max(0.0);
            // A line that overruns its measure by a rounding error (or by the allowed 1% of its
            // trailing word on a ragged line) fits exactly.
            let d = target - l;
            let d = if d < 0.0 && d > -fit_eps { 0.0 } else { d };
            let (d, z0) = push_in.close_up((d, z[0]), &n, (b, &it), (item_glyphs[n.pos], item_glyphs[b]), target + n.tw, fit_eps);
            z[0] = z0;
            // Word spaces take the stretch past every tier; a line without one opens its CJK
            // characters (every box after the break at `n.pos` is on this line). A no-break
            // space is a word space set as a box: its line rates as it did.
            let over = so[b] - n.to;
            let over = if over > 1e-9 || sb[b] > sb[n.pos] { over } else { sc[b] - sc[n.pos] };
            let (mut r, feasible) = tiered_ratio(d, y, z, over);
            r = cjk_sums.rate_by_space_left(r, sp.justify, (d, target), item_glyphs[n.pos]..item_glyphs[b], n.pos == 0);
            if it.emergency && sp.justify && r > 0.0 {
                // A piece of an overlong word usually has no elastic material: rate it by the
                // space it leaves, so the fullest piece wins (the break at the last glyph that fits).
                r = d / target;
            }
            if feasible && !forced {
                keep.push(a);
            } else {
                last_removed = Some(a);
            }
            if !feasible || (r > tol && !forced) {
                continue;
            }
            // Push out first: a line that would have to be closed up is not taken while the
            // paragraph can be set without one (InDesign, observed: the line is ended before the
            // character, however much of its punctuation could close up). The last pass still
            // takes it, rated as [`break_demerits`] rates it.
            if sp.kinsoku_cjk && sp.kinsoku_priority == 2 && r < 0.0 && !forced && !emergency {
                continue;
            }
            if flagged && !hyphen_allowed(it, n, sp, &sw, items, target) {
                continue;
            }
            let (fit, total) = break_demerits(n, r, pp, flagged, sp.kinsoku_priority, sp.kinsoku_cjk);
            let hs = if flagged { (n.hyphens as usize + 1).min(states - 1) } else { 0 };
            let slot = &mut best[fit * states + hs];
            if slot.is_none_or(|(bd, _)| total < bd) {
                *slot = Some((total, a));
            }
        }
        // Emergency: nothing can reach this break and nothing remains active → accept an overfull line.
        if emergency
            && keep.is_empty()
            && best.iter().all(Option::is_none)
            && let Some(a) = last_removed
        {
            best[0] = Some((arena[a].demerits + 1e8, a));
        }
        std::mem::swap(&mut active, &mut keep);
        if best.iter().all(Option::is_none) {
            if active.is_empty() {
                return None;
            }
            continue;
        }
        // Totals after the break: skip glue and penalties up to the next box.
        let (mut tw, mut ty, mut tz, mut to) = (sw[b], sy[b], sz[b], so[b]);
        let mut start_shrink = 0.0;
        let mut i = b;
        while i < m {
            let x = items[i];
            match x.kind {
                Kind::Box => {
                    tw += x.hang;
                    ty[0] -= x.start_elastic[0];
                    tz[0] -= x.start_elastic[1];
                    start_shrink = x.start_elastic[1];
                    break;
                }
                Kind::Glue => {
                    tw += x.w;
                    to += x.over;
                    for t in 0..3 {
                        ty[t] += x.st[t];
                        tz[t] += x.sh[t];
                    }
                }
                Kind::Penalty if x.p <= -INF && i > b => break,
                Kind::Penalty => {}
            }
            i += 1;
        }
        // Knuth's pruning: a class is only worth a node if it is within the fitness demerit of the best.
        let min_d = best.iter().flatten().map(|x| x.0).fold(f64::INFINITY, f64::min);
        for (k, c) in best.iter().enumerate() {
            if let Some((d, a)) = *c
                && d <= min_d + 3000.0
            {
                let prev = arena[a];
                arena.push(Node {
                    pos: b,
                    line: prev.line + 1,
                    fitness: (k / states) as u8,
                    tw,
                    ty,
                    tz,
                    to,
                    start_shrink,
                    demerits: d,
                    prev: Some(a),
                    hyphens: if flagged { prev.hyphens + 1 } else { 0 },
                    flagged,
                });
                active.push(arena.len() - 1);
            }
        }
    }
    // The final forced break: best node at position m-1.
    let end = active.iter().copied().filter(|&a| arena[a].pos == m - 1).min_by(|&a, &b| arena[a].demerits.total_cmp(&arena[b].demerits))?;
    let mut chain = Vec::new();
    let mut cur = Some(end);
    while let Some(c) = cur {
        if arena[c].prev.is_some() {
            chain.push(arena[c].pos);
        }
        cur = arena[c].prev;
    }
    chain.reverse();
    Some(breaks_from_positions(items, item_glyphs, glyphs, &chain))
}

fn breaks_from_positions(items: &[Item], ig: &[usize], glyphs: &[Glyph], chain: &[usize]) -> Vec<Break> {
    let n = glyphs.len();
    let mut out = Vec::with_capacity(chain.len());
    let mut start = 0;
    for &b in chain {
        let it = items[b];
        let (end, hyphen, forced) = match it.kind {
            Kind::Penalty => {
                let e = ig[b].min(n);
                // A flagged penalty with width = an inserted hyphen (not an explicit '-'). A
                // hyphenation point after a letter of an Indian script inserts one of no width
                // (no hyphen is drawn there) but is still a hyphenated break: `auto` tells it from
                // the break after an explicit '-'.
                let explicit = e > 0 && matches!(glyphs[e - 1].ch, '-' | '\u{2010}');
                (e, it.flagged && (it.w > 0.0 || it.auto) && !explicit || (it.flagged && e > 0 && glyphs[e - 1].ch == SOFT_HYPHEN), it.p <= -INF)
            }
            Kind::Glue | Kind::Box => (ig[b], false, false),
        };
        // Trim trailing spaces from the visible range; skip leading spaces of the next line.
        let mut vis_end = end;
        while vis_end > start && glyphs[vis_end - 1].is_space() {
            vis_end -= 1;
        }
        let mut next = end;
        while next < n && glyphs[next].is_space() {
            next += 1;
        }
        let forced_glyph = end > 0 && end <= n && is_forced(glyphs[end - 1].ch);
        out.push(Break { start, end: vis_end, next, hyphen, forced: forced || forced_glyph });
        start = next;
    }
    if out.is_empty() {
        out.push(Break { start: 0, end: n, next: n, hyphen: false, forced: true });
    }
    // Lines produced past the paragraph end are dropped, except the empty line after a trailing
    // forced line break (a trailing column, frame or page break ends the paragraph).
    let trailing_forced = glyphs.last().is_some_and(|g| g.ch == designcraft_doc::story::FORCED_LINE_BREAK);
    out.retain(|b| b.start < n || (b.start == n && trailing_forced));
    out
}

/// Where a line with no break opportunity before glyph `i` (a word wider than the measure) is
/// split: before `i`, or earlier where kinsoku forbids that (no line starts with closing
/// punctuation).
fn emergency_split(glyphs: &[Glyph], start: usize, i: usize) -> usize {
    let allowed = |j: usize| matches!((glyphs.get(j.wrapping_sub(1)), glyphs.get(j)), (Some(a), Some(b)) if kinsoku_allows(a.ch, b.ch));
    (start + 1..=i).rev().find(|&j| allowed(j)).unwrap_or(i)
}

/// Where the trailing word of the ragged overrun allowance starts on the line: at the last space,
/// or after it at the last word break (a CJK character boundary) when one follows the space.
fn trailing_word_base(last_space: Option<(usize, f64)>, last_word_break: Option<(usize, f64)>) -> Option<f64> {
    last_space.map(|(space_g, space_x)| match last_word_break {
        Some((word_g, word_x)) if word_g > space_g => word_x,
        _ => space_x,
    })
}

/// The last word break before the end of a line being built: the boundary after `a` starts a new
/// trailing word for the overrun allowance when it is one (see [`overrun_word_break`]).
fn word_break_after(last: Option<(usize, f64)>, a: &Glyph, b: &Glyph, pos: usize, x: f64, sp: &Spacing) -> Option<(usize, f64)> {
    if overrun_word_break(a, b, sp) { Some((pos, x)) } else { last }
}

/// Greedy first-fit breaking (single-line composer; also used for paragraphs with tabs).
///
/// `tab(line, x, i)` is the advance of the tab glyph `i` when it starts `x` from the start of
/// line `line`: tabs have no width until they reach their stop, which depends on where they sit.
pub fn greedy(
    text: &str,
    glyphs: &[Glyph],
    hyph_after: &[u8],
    sp: &Spacing,
    width: &dyn Fn(usize) -> f64,
    tab: &dyn Fn(usize, f64, usize) -> f64,
) -> Vec<Break> {
    let n = glyphs.len();
    let mut out = Vec::new();
    let mut start = 0;
    let mut line = 0;
    let mut hyphens = 0u32;
    let mut hy_cache = Vec::new();
    if n == 0 {
        return vec![Break { start: 0, end: 0, next: 0, hyphen: false, forced: true }];
    }
    let may_hyphenate = |hyphens: u32| sp.hyphen_limit == 0 || hyphens < sp.hyphen_limit;
    // Tabs (including right-indent tabs) have a breaking advance that differs from where they are
    // finally placed, so the glyphs before the trailing word cannot be summed for the allowance.
    let has_tabs = glyphs.iter().any(|g| g.ch == '\t' || g.ch == designcraft_doc::story::RIGHT_INDENT_TAB);
    while start < n {
        let w = width(line).max(1.0);
        let mut x = -hang_left(&glyphs[start], sp) + glyphs[start].moji.start;
        let mut shrink = crate::mojikumi::start_elastic(&glyphs[start], sp.justify, !sp.push_out_only())[1];
        let mut last_natural: Option<(usize, bool)> = None;
        let mut last_ok: Option<(usize, bool)> = None; // (break position = end glyph, hyphen)
        // The rank of `last_ok` while it is a hyphenation point after the last word break: a
        // later fitting point replaces it only when it ranks as well or better.
        let mut last_rank: Option<u8> = None;
        let mut last_space: Option<(usize, f64)> = None; // (break position, line width there)
        // The last non-space word break (a CJK character boundary), as (break position, line
        // width there): the trailing word starts there, not at an earlier space.
        let mut last_word_break: Option<(usize, f64)> = None;
        let mut i = start;
        let mut brk: Option<(usize, bool, bool)> = None;
        // The last glyph before `i` that is not a soft hyphen, kept as `i` advances.
        let mut plain = glyphs[..start].iter().rposition(|p| p.ch != SOFT_HYPHEN);
        while i < n {
            let g = &glyphs[i];
            let before = plain;
            if g.ch != SOFT_HYPHEN {
                plain = Some(i);
            }
            if is_forced(g.ch) {
                brk = Some((i + 1, false, true));
                break;
            }
            if is_break_space(g) {
                if sp.justify {
                    shrink += sp.space_elastic(g).1;
                }
                last_ok = Some((i, false));
                last_rank = None;
                // The tracking after the glyph before the space hangs, as at a hyphen below.
                let hang_before = i
                    .checked_sub(1)
                    .filter(|&j| j >= start)
                    .and_then(|j| glyphs.get(j))
                    .map_or(0.0, |p| right_hang(p, track_hang(glyphs[start..i].iter().rev().find(|v| is_visible(v)), sp, false), sp));
                if x - hang_before <= w + glyph_fit_eps(glyphs[start..i].last()) {
                    last_natural = last_ok;
                }
                last_space = Some((i, x));
                x += g.adv;
                i += 1;
                continue;
            }
            let hang_r = right_hang(g, track_hang(glyphs[start..=i].iter().rev().find(|v| is_visible(v)), sp, i + 1 == n), sp);
            let adv = if g.ch == '\t' { tab(line, x, i) } else { g.adv };
            let end_shrink = crate::mojikumi::end_elastic(g, sp.justify, !sp.push_out_only())[1];
            let available = shrink + sp.box_elastic(g, glyphs.get(i + 1)).1.iter().sum::<f64>() + end_shrink;
            // InDesign tolerates a ragged line overrunning its measure by 1% of the word being
            // completed together with the space before it. A CJK character is a word of its own,
            // so a CJK run after the space counts from its last character, not as one long word.
            // It is a fit allowance only: advances stay natural, so a frame fitted to the text in
            // InDesign does not overset here. Justified lines are stretched to the measure and keep
            // the fixed epsilon, so they do not end visibly past the edge.
            let trailing_base = trailing_word_base(last_space, last_word_break);
            let trailing_allowance = if sp.justify || has_tabs { 0.0 } else { trailing_base.map_or(0.0, |base| (x + adv - hang_r - base).max(0.0)) };
            let eps = glyph_fit_eps(Some(g));
            let fit_eps = eps.max(0.01 * trailing_allowance);
            if sp.kinsoku_cjk
                && sp.kinsoku_priority == 2
                && x + adv - hang_r > w + fit_eps
                && let Some((end, hyphen)) = last_natural
            {
                brk = Some((end, hyphen, false));
                break;
            }
            if x + adv - hang_r > w + available.max(0.0) + fit_eps
                && i > start
                && (last_ok.is_some() || glyphs.get(i - 1).is_none_or(|p| p.break_after != Some(false) && !p.no_break))
            {
                // Overflow: break at the last opportunity, else before this glyph.
                brk = Some(match last_ok {
                    // Hyphenation zone: break before the word if that leaves little space.
                    Some((_, true)) if !sp.justify && sp.hyph_zone > 0.0 && last_space.is_some_and(|(_, xs)| w - xs < sp.hyph_zone) => {
                        (last_space.map_or(i, |s| s.0), false, false)
                    }
                    Some((p, h)) => (p, h, false),
                    None => (emergency_split(glyphs, start, i), false, false),
                });
                break;
            }
            x += adv;
            shrink += sp.box_elastic(g, glyphs.get(i + 1)).1.iter().sum::<f64>();
            // A dash that is a sign or a join in a short token is not a break opportunity.
            if i + 1 < n && !glyphs[i + 1].is_space() && !g.no_break && g.break_after != Some(false) && !dash_blocks_break(glyphs, i) {
                if g.ch == SOFT_HYPHEN {
                    if may_hyphenate(hyphens) {
                        // Line layout draws the hyphen after `line.last()`, this soft hyphen, in its
                        // face and size, so it is measured with it. None is drawn after a word of
                        // an Indian script (the letter before the soft hyphens).
                        let indic = before.is_some_and(|b| crate::shape::breaks_without_hyphen(&glyphs[b]));
                        let hw = if indic { 0.0 } else { hyphen_width(g, &mut hy_cache) };
                        let hy = (hw - hyphen_hang(g, hw, sp)).max(0.0);
                        // A soft hyphen ranks best.
                        if x + hy <= w + shrink + FIT_EPS {
                            last_ok = Some((i + 1, true));
                            last_rank = Some(1);
                        }
                    }
                } else if matches!(g.ch, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}' | '/')
                    || dot_break(text, glyphs, i)
                    || g.break_after.unwrap_or_else(|| cjk_break(g, &glyphs[i + 1], sp))
                {
                    last_word_break = word_break_after(last_word_break, g, &glyphs[i + 1], i + 1, x, sp);
                    last_ok = Some((i + 1, false));
                    last_rank = None;
                    if x - hang_r <= w + eps {
                        last_natural = last_ok;
                    }
                } else if hyph_after[i] > 0 && may_hyphenate(hyphens) {
                    let hw = hyphen_width(g, &mut hy_cache);
                    let hy = (hw - hyphen_hang(g, hw, sp)).max(0.0);
                    let rank = hyph_after[i];
                    if x + hy <= w + shrink + FIT_EPS && last_rank.is_none_or(|r| rank <= r) {
                        last_ok = Some((i + 1, true));
                        last_rank = Some(rank);
                    }
                }
            }
            i += 1;
        }
        let (end, hyphen, forced) = brk.unwrap_or((n, false, true));
        hyphens = if hyphen { hyphens + 1 } else { 0 };
        let mut vis_end = end;
        while vis_end > start && glyphs[vis_end - 1].is_space() {
            vis_end -= 1;
        }
        let mut next = end;
        while next < n && glyphs[next].is_space() {
            next += 1;
        }
        let next = next.max(start + 1).min(n.max(start + 1));
        out.push(Break { start, end: vis_end, next: next.min(n), hyphen, forced: forced || end == n });
        if next >= n {
            break;
        }
        start = next;
        line += 1;
    }
    // A forced line break as the very last glyph leaves an empty final line (InDesign shows it);
    // a column, frame or page break there ends the paragraph.
    if let Some(last) = glyphs.last()
        && last.ch == designcraft_doc::story::FORCED_LINE_BREAK
    {
        out.push(Break { start: n, end: n, next: n, hyphen: false, forced: true });
    }
    out
}

/// Natural width of a broken line (with its inserted hyphen).
pub fn line_width(glyphs: &[Glyph], b: &Break) -> f64 {
    let w: f64 = glyphs[b.start..b.end.max(b.start)].iter().map(|g| g.adv).sum();
    w + if b.hyphen && b.end > 0 { glyphs[b.end - 1].size * 0.33 } else { 0.0 }
}

/// Balance Ragged Lines: keep the composer's line count but make the lines as even as possible,
/// by composing against the narrowest measure that still yields that many lines.
pub fn balanced(text: &str, glyphs: &[Glyph], hyph_after: &[u8], sp: &Spacing, width: &dyn Fn(usize) -> f64) -> Vec<Break> {
    let base = knuth_plass(text, glyphs, hyph_after, sp, width);
    let n = base.len();
    if n < 2 || glyphs.len() > 3000 || base[..n - 1].iter().any(|b| b.forced) {
        return base;
    }
    let ok = |f: f64| -> Option<Vec<Break>> {
        let w = |j: usize| width(j) * f;
        let br = knuth_plass(text, glyphs, hyph_after, sp, &w);
        (br.len() == n && br.iter().enumerate().all(|(j, b)| line_width(glyphs, b) <= w(j) + 0.01)).then_some(br)
    };
    let (mut lo, mut hi) = (0.3, 1.0);
    let mut best = base;
    for _ in 0..14 {
        let mid = (lo + hi) / 2.0;
        match ok(mid) {
            Some(b) => {
                best = b;
                hi = mid;
            }
            None => lo = mid,
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alphabetic_and_extended_marks_do_not_add_dot_break_letters() {
        assert!('\u{0345}'.is_alphabetic());
        assert!('\u{093E}'.is_alphabetic());
        // Nonspacing, spacing, enclosing, and extended combining marks.
        for mark in ['\u{0345}', '\u{093E}', '\u{20DD}', '\u{1AB0}'] {
            assert!(!has_dot_letters(['P', 'e', mark].into_iter(), 3), "{mark:?}");
            assert!(has_dot_letters(['P', 'e', mark, 'r'].into_iter(), 3), "{mark:?}");
        }
    }

    #[test]
    fn push_in_looks_for_the_overflow_on_the_line_and_not_on_the_one_before() {
        // Six boxes with no place to break between them. The line starts at the fourth, after an emergency break; the
        // second ran past this line's measure before the third, of negative width, ran back.
        let sw = [0.0, 10.0, 40.0, 5.0, 10.0, 15.0, 25.0];
        let push_in = |held: [bool; 6]| PushIn {
            sw: &sw,
            shrink: vec![0.0; 7],
            previous: vec![PreviousBreak { first: 0, first_end: 10.0, last: 5 }; 6],
            next_box: (0..6).collect(),
            held: held.to_vec(),
        };
        // The sixth box overflows. Kinsoku holding the second says nothing about it.
        assert!(push_in([false, true, false, false, false, false]).squeeze(5, 3, 20.0) == Squeeze::Rated);
        assert!(push_in([false, false, false, false, false, true]).squeeze(5, 3, 20.0) == Squeeze::Free);
    }

    #[test]
    fn tiers_are_used_in_order() {
        // Word stretch alone.
        let (r, ok) = tiered_ratio(5.0, [10.0, 10.0, 10.0], [0.0; 3], 10.0);
        assert!(ok && (r - 0.5).abs() < 1e-9);
        // Word saturated, half the letter tier.
        let (r, _) = tiered_ratio(15.0, [10.0, 10.0, 10.0], [0.0; 3], 10.0);
        assert!((r - (1.0 + 0.5 * TIER_COST[1])).abs() < 1e-9);
        // Beyond every tier: unbounded word spacing.
        let (r, _) = tiered_ratio(40.0, [10.0, 10.0, 10.0], [0.0; 3], 10.0);
        assert!(r > 2.0);
        // Shrink beyond the tiers is infeasible.
        assert!(!tiered_ratio(-25.0, [0.0; 3], [10.0, 10.0, 0.0], 0.0).1);
        assert!(tiered_ratio(-15.0, [0.0; 3], [10.0, 10.0, 0.0], 0.0).1);
    }
}
