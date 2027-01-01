//! Hyphenation. English uses the bundled dictionary and patterns below. Other languages use the
//! Liang patterns compiled into `hypher`, one cargo feature per language: Spanish is Javier Bezos's
//! `hyph-es.tex` 5.0 from hyph-utf8, MIT; Portuguese is `hyph-pt.tex` 1.4 from hyph-utf8 (Pedro J.
//! de Rezende, J. Joao Dias Almeida, Leonardo Araujo, Aline Benevides), BSD-3-Clause; Norwegian is
//! `hyph-no.tex` from hyph-utf8 (Rune Kleveland, Ole Michael Selberg), permissive (see NOTICE);
//! Danish is `hyph-da.tex` 2011-01-11 from hyph-utf8 (Frank Jensen), LPPL or MIT, taken under MIT;
//! Estonian is Enn Saar's `hyph-et.tex` from hyph-utf8, LPPL or MIT, taken under MIT;
//! Dutch is Piet Tutelaers's `hyph-nl.tex` 1.1 from hyph-utf8, MIT; Greek is `hyph-el-monoton.tex` 5.0 from hyph-utf8 (Dimitrios Filippou), LPPL or MIT, taken
//! under MIT. Those are the **monotonic** patterns, which is what `hypher` maps `el` to, so
//! polytonic text hyphenates by them as well. French is `hyph-fr.tex` 2.13 from hyph-utf8 (Daniel
//! Flipo, Bernard Gaulle, Arthur Reutenauer), MIT; Italian is `hyph-it.tex` 4.9 from hyph-utf8
//! (Claudio Beccari), LPPL or MIT, taken under MIT. A word with an elision (`l'imprimerie`)
//! hyphenates after its apostrophe.
//! Russian uses `hyph-ru.tex` (2003/03/10) from hyph-utf8 (Alexander I. Lebedev),
//! LPPL 1.2 or later (see NOTICE).
//! Hindi, Marathi, Bengali, Assamese, Gujarati, Punjabi, Odia, Tamil, Telugu, Kannada and
//! Malayalam are Santhosh Thottingal's `hyph-{hi,mr,bn,as,gu,pa,or,ta,te,kn,ml}.tex` 0.9.0 from
//! hyph-utf8, MIT. Combining marks and the zero-width (non-)joiner count as word characters
//! ([`is_word_char`]), so neither Indic conjuncts nor combining accents and stress marks split a
//! word.
//! German uses `hyph-de-1996.tex` (2024-02-28, Deutschsprachige Trennmustermannschaft, MIT):
//! despite the filename, these are the reformed 2006 spelling patterns. Only the two 2006 reform
//! names and German locale codes without a reform year or with 2006 use this set. Traditional,
//! 1901 and unknown German variants have no automatic hyphenation; no old-spelling set is bundled.
//! Croatian uses Igor Marinović's `hyph-hr.tex` (1994–2015) from hyph-utf8, LPPL or permissive
//! data-file licence, taken under the permissive licence (see NOTICE). The patterns are
//! syllable-based: the digraphs dž, lj and nj are single letters and stay whole, prefixes detach,
//! and syllabic r carries a syllable (hr-vat-ski). The bundled set systematically splits the long
//! jat reflex ije (`a1je` … `u1je`), where the strict pravopis keeps it whole (rije-ka, mlije-ko);
//! `croatian_long_jat_deviation_is_pinned` pins this behaviour — InDesign 2026 shows the same
//! cvi-jet/bi-jel breaks — so a fix belongs upstream in hyph-utf8, not here.
//!
//! English lookup order for each word:
//! 1. the **dictionary** ([`Dictionary::en_us`]) — the public-domain Moby Hyphenator II word list
//!    by Grady Ward (~160k words), stored compactly in `assets/hyphenation/en-us.dic`; simple
//!    inflections (`'s`, `-s`, `-es`, `-ed`, `-d`, `-ing`) inherit the breaks of their stem, and
//!    `-ing` and `-ed` after t or d break off it;
//! 2. **Liang patterns** ([`Patterns::en_us`]) for words not in the dictionary — our own pattern
//!    set, trained from the same list by [`patgen`] (`examples/hyphgen.rs` regenerates both files);
//! 3. a small syllable **heuristic** for words outside the pattern alphabet.
//!
//! Then the paragraph's limits ([`Limits`]) are applied.

pub mod dict;
pub mod patgen;
pub mod patterns;

use std::sync::OnceLock;

use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

pub use dict::Dictionary;
pub use patterns::Patterns;

static EN_US_DIC: &[u8] = include_bytes!("../../../assets/hyphenation/en-us.dic");
static EN_US_PAT: &str = include_str!("../../../assets/hyphenation/en-us.pat");

impl Dictionary {
    /// The bundled US English dictionary (decoded on first use).
    pub fn en_us() -> &'static Dictionary {
        static D: OnceLock<Dictionary> = OnceLock::new();
        D.get_or_init(|| {
            if EN_US_DIC.is_empty() {
                return Dictionary::default();
            }
            Dictionary::from_bytes(EN_US_DIC).unwrap_or_else(|e| {
                log::error!("{e}");
                Dictionary::default()
            })
        })
    }
}

impl Patterns {
    /// The bundled US English patterns (parsed on first use).
    pub fn en_us() -> &'static Patterns {
        static P: OnceLock<Patterns> = OnceLock::new();
        P.get_or_init(|| Patterns::parse(EN_US_PAT))
    }
}

/// Hyphenation limits from the paragraph's Hyphenation settings.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub min_word: usize,
    pub after_first: usize,
    pub before_last: usize,
    pub capitalized: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { min_word: 5, after_first: 2, before_last: 2, capitalized: true }
    }
}

/// The hyphenator for a run of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    English,
    Patterns(hypher::Lang),
}

impl Lang {
    /// The hyphenator for a language name or locale code (see [`designcraft_doc::language_tag`]).
    /// None when the language has no bundled hyphenation.
    pub fn for_language(language: &str) -> Option<Lang> {
        if language.starts_with("English") {
            return Some(Lang::English);
        }
        let tag = designcraft_doc::language_tag(language)?;
        let sub = designcraft_doc::language_subtag(tag);
        // language_tag deliberately drops spelling variants for shaping and quotes. Hyphenation
        // must retain that distinction: the 2006 patterns are wrong for traditional ck/st breaks.
        if sub == "de" && !german_2006_language(language) {
            return None;
        }
        if sub == "en" {
            return Some(Lang::English);
        }
        let b = sub.as_bytes();
        if b.len() != 2 {
            return None;
        }
        hypher::Lang::from_iso([b[0], b[1]]).map(Lang::Patterns)
    }
}

/// Accept explicit reform names and unqualified German locales (our modern default), but never
/// silently substitute reform patterns for another spelling variant imported from IDML.
fn german_2006_language(language: &str) -> bool {
    let language = language.trim();
    let normalized = language.strip_prefix("$ID/").unwrap_or(language).to_lowercase();
    let words: Vec<&str> = normalized.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    matches!(words.as_slice(), ["german", "2006", "reform"] | ["german", "swiss", "2006", "reform"] | ["de"] | ["de", _] | ["de", _, "2006"])
}

/// Where a word's break points came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Dictionary,
    Patterns,
    Heuristic,
    None,
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’' | 'ʼ')
}

fn is_combining_mark(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Mark
}

fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

fn is_word_char(c: char) -> bool {
    c.is_alphabetic() || is_apostrophe(c) || is_combining_mark(c) || is_joiner(c)
}

fn is_indic_lang(lang: Lang) -> bool {
    matches!(
        lang,
        Lang::Patterns(
            hypher::Lang::Hindi
                | hypher::Lang::Marathi
                | hypher::Lang::Bengali
                | hypher::Lang::Assamese
                | hypher::Lang::Gujarati
                | hypher::Lang::Panjabi
                | hypher::Lang::Oriya
                | hypher::Lang::Tamil
                | hypher::Lang::Telugu
                | hypher::Lang::Kannada
                | hypher::Lang::Malayalam
        )
    )
}

/// Whether `lang`'s patterns know the combining mark or joiner `c` directly. Indic pattern sets
/// spell words with their script's vowel signs, viramas, nuktas and ZWJ/ZWNJ; every other
/// bundled language uses precomposed NFC letters alone, so any mark left after canonical
/// composition (such as a Russian acute stress mark U+0301) is unknown to its patterns.
fn keeps_mark(c: char, lang: Lang) -> bool {
    is_indic_lang(lang) && (('\u{0900}'..='\u{0DFF}').contains(&c) || is_joiner(c))
}

fn counts_as_letter(c: char, lang: Lang) -> bool {
    c.is_alphabetic() && (!is_combining_mark(c) || keeps_mark(c, lang))
}

/// The whitespace-delimited token of `text` around the bytes `word`: what [`keep_whole`] judges.
pub fn token_around(text: &str, word: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let before = text.get(..word.start).and_then(|t| t.char_indices().rev().find(|(_, c)| c.is_whitespace()));
    let start = before.map_or(0, |(i, c)| i.saturating_add(c.len_utf8()));
    let end = text.get(word.end..).and_then(|t| t.find(char::is_whitespace)).map_or(text.len(), |i| word.end.saturating_add(i));
    start..end
}

/// A character of the words hyphenation looks at.
pub fn is_letter(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '\'' | '’')
}

/// Where the word that starts at item `i` ends. `item(k)` is the `k`th set glyph or character as
/// `(character, continues the cluster before it, no_break)`, `None` past the last.
/// `None`: no word starts at `i`.
pub fn word_end(i: usize, item: impl Fn(usize) -> Option<(char, bool, bool)>) -> Option<usize> {
    let (c, continues, no_break) = item(i)?;
    if !is_letter(c) || continues || no_break {
        return None;
    }
    let mut j = i.saturating_add(1);
    while item(j).is_some_and(|(c, continues, no_break)| (is_word_char(c) || continues || c == crate::shape::SOFT_HYPHEN) && !no_break) {
        j = j.saturating_add(1);
    }
    Some(j)
}

/// Where the letters from the word that ends at item `j` end when one or more `~` join them to
/// the words after it (`alpha~bet`, `alpha~~bet`), for the hyphenation exceptions that name such a
/// word. It stops at `limit`, the longest such word, so a long `a~a~a…` costs nothing past it,
/// and a joined run longer than that is no candidate. `None` when no `~` with a letter after it
/// follows.
pub fn tilde_joined_end(j: usize, limit: usize, item: impl Fn(usize) -> Option<(char, bool, bool)>) -> Option<usize> {
    let tilde = |k: usize| item(k).is_some_and(|(c, continues, no_break)| c == '~' && !continues && !no_break);
    let mut end = j;
    while end < limit && tilde(end) {
        let mut after = end;
        while tilde(after) {
            after = after.saturating_add(1);
        }
        let Some(next) = word_end(after, &item) else { break };
        if next > limit {
            // Longer than any exception word: no exception names it, and a prefix isn't the word.
            return None;
        }
        end = next;
    }
    if end >= limit && tilde(end) {
        return None;
    }
    (end > j).then_some(end)
}

/// Whether the word `i..j` has a discretionary hyphen in it or right before it, which replaces
/// automatic hyphenation.
pub fn discretionary(i: usize, j: usize, item: impl Fn(usize) -> Option<(char, bool, bool)>) -> bool {
    (i.saturating_sub(1)..j).any(|k| item(k).is_some_and(|(c, ..)| c == crate::shape::SOFT_HYPHEN))
}

/// Unrestricted break points of one lowercase core (letters and `'` only, no leading/trailing `'`).
fn core_breaks(core: &[char], lang: Lang) -> (Vec<usize>, Source) {
    let n = core.len();
    if n < 2 {
        return (vec![], Source::None);
    }
    if let Lang::Patterns(l) = lang {
        if let Some(ap) = core.iter().rposition(|&c| c == '\'') {
            // An elision (French "l'", Italian "dell'"): the word after the apostrophe hyphenates,
            // with no break up to it. Elsewhere (German "Rock'n'Roll") an apostrophe word gets none.
            if !matches!(l, hypher::Lang::French | hypher::Lang::Italian) {
                return (vec![], Source::None);
            }
            let (pts, src) = if ap + 1 < n { core_breaks(&core[ap + 1..], lang) } else { (vec![], Source::None) };
            return (pts.into_iter().map(|p| p + ap + 1).collect(), src);
        }
        let s: String = core.iter().collect();
        let mut out = Vec::new();
        let mut at = 0;
        let syl: Vec<&str> = hypher::hyphenate_bounded(&s, l, 1, 1).collect();
        for part in &syl[..syl.len().saturating_sub(1)] {
            at += part.chars().count();
            out.push(at);
        }
        return (out, Source::Patterns);
    }
    let dict = Dictionary::en_us();
    let s: String = core.iter().collect();
    let from_mask = |m: u64, len: usize| (1..len.min(64)).filter(|&i| m & (1 << i) != 0).collect::<Vec<_>>();
    if let Some(m) = dict.get(&s) {
        return (from_mask(m, n), Source::Dictionary);
    }
    // Inflections inherit the stem's breaks. `-s`, `-es` and `-ed` after a vowel or other
    // consonant add no syllable, hence no break; `-ed` after t or d does (af-flict-ed, field-ed,
    // and ro-tat-ed from "rotate" + d), and breaks off the stem.
    for suf in ["'s", "s", "es", "ed", "d"] {
        if let Some(stem) = s.strip_suffix(suf)
            && stem.chars().count() >= 2
            && let Some(m) = dict.get(stem)
        {
            let mut points = from_mask(m, stem.chars().count());
            let syllabic = match suf {
                "ed" => stem.ends_with(['t', 'd']),
                "d" => stem.ends_with("te") || stem.ends_with("de"),
                _ => false,
            };
            if syllabic && !points.contains(&(n - 2)) {
                points.push(n - 2);
            }
            return (points, Source::Dictionary);
        }
    }
    // `-ing` is a syllable of its own and breaks off a stem the list has (staff-ing, stiff-ing,
    // scoff-ing, pull-ing), which the patterns do not find after a doubled f. The rule is for any
    // word ending in `ing` whose stem of three or more letters is in the list, not only a stem
    // ending in a doubled f.
    if let Some(stem) = s.strip_suffix("ing")
        && stem.chars().count() >= 3
        && let Some(m) = dict.get(stem)
    {
        let stem_len = stem.chars().count();
        let mut points = from_mask(m, stem_len);
        points.push(stem_len);
        return (points, Source::Dictionary);
    }
    let pats = Patterns::en_us();
    if !pats.is_empty()
        && let Some(p) = pats.points(core)
    {
        return (p, Source::Patterns);
    }
    (heuristic_points(core), Source::Heuristic)
}

/// Unrestricted break points of `word` (char indices; a hyphen goes before that char), handling
/// case, apostrophes (`don't`, `’s`), surrounding punctuation and compounds (each letter run is
/// hyphenated separately). No break is ever placed next to an apostrophe or non-letter.
pub fn word_breaks(word: &str) -> (Vec<usize>, Source) {
    word_breaks_in(word, Lang::English)
}

/// Normalize a single word run for pattern/dictionary lookup: lowercase, canonically compose each
/// base-plus-marks cluster (so decomposed letters such as `и` + U+0306 -> `й` or `e` + U+0301 ->
/// `é` match their precomposed forms), and drop combining marks or joiners that `lang`'s patterns
/// do not know. Returns `(core, orig_starts)` where `orig_starts[k]` is the index in `run` of the
/// cluster that produced `core[k]`.
fn normalize_run(run: &[char], lang: Lang) -> (Vec<char>, Vec<usize>) {
    let mut core = Vec::with_capacity(run.len());
    let mut map = Vec::with_capacity(run.len());
    let mut k = 0;
    while k < run.len() {
        let start = k;
        k += 1;
        while k < run.len() && (is_combining_mark(run[k]) || is_joiner(run[k])) {
            k += 1;
        }
        if is_apostrophe(run[start]) {
            core.push('\'');
            map.push(start);
            continue;
        }
        for nc in run[start..k].iter().flat_map(|c| c.to_lowercase()).nfc() {
            if (is_combining_mark(nc) || is_joiner(nc)) && !keeps_mark(nc, lang) {
                continue;
            }
            core.push(nc);
            map.push(start);
        }
    }
    while core.last() == Some(&'\'') {
        core.pop();
        map.pop();
    }
    let lead = core.iter().take_while(|&&c| c == '\'').count();
    if lead > 0 {
        core.drain(..lead);
        map.drain(..lead);
    }
    (core, map)
}

/// [`word_breaks`] for a language.
pub fn word_breaks_in(word: &str, lang: Lang) -> (Vec<usize>, Source) {
    let chars: Vec<char> = word.chars().collect();
    let mut out = Vec::new();
    let mut src = Source::None;
    let mut i = 0;
    while i < chars.len() {
        if !is_word_char(chars[i]) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && is_word_char(chars[j]) {
            j += 1;
        }
        let (mut a, mut b) = (i, j);
        while a < b && !counts_as_letter(chars[a], lang) {
            a += 1;
        }
        while b > a && is_apostrophe(chars[b - 1]) {
            b -= 1;
        }
        let (core, map) = normalize_run(&chars[a..b], lang);
        let (pts, s) = core_breaks(&core, lang);
        if src == Source::None {
            src = s;
        }
        out.extend(
            pts.into_iter()
                .filter(|&p| p > 0 && p < core.len() && map[p] != map[p - 1] && core[p - 1] != '\'' && core[p] != '\'')
                .map(|p| a + map[p]),
        );
        i = j;
    }
    (out, src)
}

/// Whether a whitespace-delimited token is one no language's hyphenation should break.
///
/// Korean attaches particles straight onto Latin words ("News와", "PDF로"), and notices are full
/// of addresses. With the paragraph language left at the default English -- which is what an
/// ordinary Korean document has -- a word run inside such a token was hyphenated as English,
/// giving `New-` / `s와` and `library.exam-` / `ple.kr` (#1688).
///
/// A token is kept whole when it carries Hangul, kana or Han, or when it reads as an address: a
/// URL with a scheme, an e-mail address, a dotted domain, a `/`-rooted path or a Windows drive
/// path. Breaking at a hyphen the author typed is still allowed; this only stops hyphens being
/// invented inside the token.
pub fn keep_whole(token: &str) -> bool {
    let cjk = |c: char| {
        matches!(c as u32,
            0xAC00..=0xD7A3       // Hangul syllables
            | 0x1100..=0x11FF     // Hangul Jamo
            | 0x3130..=0x318F     // Hangul compatibility Jamo
            | 0xA960..=0xA97F     // Hangul Jamo Extended-A
            | 0xD7B0..=0xD7FF     // Hangul Jamo Extended-B
            | 0x3040..=0x30FF     // kana
            | 0xFF66..=0xFF9F     // halfwidth katakana
            | 0x4E00..=0x9FFF     // CJK unified ideographs
            | 0x3400..=0x4DBF
            | 0xF900..=0xFAFF
            | 0x20000..=0x3FFFF) // supplementary ideographs
    };
    if token.chars().any(cjk) {
        return true;
    }
    // Prose punctuation around a token is not part of the address inside it: `(https://...)` was
    // not recognised because the bracket came first, and `library.example.kr,` because the comma
    // ended the last label. Only this classification ignores it; the text keeps
    // every character it had.
    let wrapper = |c: char| {
        matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | ',' | ';' | ':' | '!' | '?' | '\u{201C}' | '\u{201D}' | '\u{2018}' | '\u{2019}')
    };
    // Full stops count with the wrapper characters at the end, so `(library.example.kr).` loses
    // both its closing bracket and the sentence's full stop.
    let token = token.trim_start_matches(wrapper).trim_end_matches(|c: char| wrapper(c) || c == '.');
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://") || lower.starts_with("www.") {
        return true;
    }
    // An e-mail address: one `@` with something either side, no space (tokens have none).
    if let Some((user, host)) = token.split_once('@') {
        return !user.is_empty() && host.contains('.');
    }
    // A path, rooted or with a drive letter.
    if token.starts_with('/') || token.starts_with('\\') {
        return true;
    }
    let mut cs = token.chars();
    if let (Some(a), Some(b), Some(c)) = (cs.next(), cs.next(), cs.next())
        && a.is_ascii_alphabetic()
        && b == ':'
        && (c == '/' || c == '\\')
    {
        return true;
    }
    // A domain: dot-separated labels up to the first `/`, whose last label is a short run of
    // letters -- "example.kr", "library.example.kr". Ordinary prose ("end. Next") never reaches
    // here, because a token holds no space.
    // Judged as written, not lower-cased: a domain's last label is lower-case letters, so `Mr.Smith`
    // is not one and stays a word to hyphenate.
    let host = token.split('/').next().unwrap_or("");
    let labels: Vec<&str> = host.trim_end_matches('.').split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && labels.last().is_some_and(|tld| tld.len() <= 6 && tld.chars().all(|c| c.is_ascii_lowercase()))
}

/// Whether a paragraph is set in Korean, so automatic hyphenation does not apply to it.
///
/// Korean is set word by word and is not hyphenated (KLREQ). A paragraph with at least as many
/// Hangul syllables as Latin letters is treated as Korean however its language is set, since an
/// ordinary Korean document leaves the paragraph language at the default English (#1688).
pub fn mostly_hangul(text: &str) -> bool {
    mostly_hangul_chars(text.chars())
}

/// [`mostly_hangul`] over characters, for judging the text that is actually set: hidden text has
/// no glyphs, and counting it let hidden Korean turn hyphenation off for the visible English
/// around it, and hidden Latin keep it on for visible Korean.
pub fn mostly_hangul_chars(chars: impl Iterator<Item = char>) -> bool {
    let (mut hangul, mut latin) = (0usize, 0usize);
    for c in chars {
        match c as u32 {
            _ if crate::breaker::is_hangul(c) => hangul += 1,
            _ if c.is_ascii_alphabetic() => latin += 1,
            _ => {}
        }
    }
    hangul > 0 && hangul >= latin
}

/// [`mostly_hangul`] over a paragraph's set glyphs, given as `(source byte, character,
/// generated)` so it can be tested without a font.
///
/// One vote per set character, not per glyph. Shaping makes a cluster several glyphs over one
/// character and each repeats that character, so a syllable shaped into three glyphs voted three
/// times -- and since the test is `hangul >= latin`, that can turn hyphenation off for a
/// paragraph that is mostly Latin. Consecutive glyphs on one source byte are one character.
///
/// Generated glyphs do not vote: a list bullet or number, or a footnote label, is not the
/// paragraph's own text, and `prepend_label` gives it the paragraph's *first* byte -- so counting
/// it would also swallow the real first character in the deduplication.
///
/// **Approximation.** A ligature is one glyph over several characters, so those characters vote
/// once between them and Latin is under-counted. That can change the answer: 16 Hangul with
/// `office hyphenation` is 17 Latin letters, and a font that shapes `fi` counts at most 16, so
/// the paragraph classifies as Korean and loses its hyphens. Fixing it needs
/// the visible source characters each cluster stands for; `byte..byte + len` is not that, because
/// the glyph after a hidden run spans it -- measured, every byte of the paragraph came out
/// covered -- which would revive the hidden-text bug this function was changed to avoid.
pub fn korean_paragraph(glyphs: impl Iterator<Item = (usize, char, bool)>) -> bool {
    let mut chars: Vec<char> = Vec::new();
    let mut last: Option<usize> = None;
    for (byte, ch, generated) in glyphs {
        if generated {
            continue;
        }
        if last != Some(byte) {
            chars.push(ch);
        }
        last = Some(byte);
    }
    mostly_hangul_chars(chars.into_iter())
}

/// Allowed hyphenation points in `word` as char indices (a hyphen goes before that char), with
/// the paragraph limits applied to each letter run.
pub fn hyphen_points(word: &str, lim: &Limits) -> Vec<usize> {
    hyphen_points_in(word, lim, Lang::English)
}

/// [`hyphen_points`] for a language.
pub fn hyphen_points_in(word: &str, lim: &Limits, lang: Lang) -> Vec<usize> {
    let (pts, _) = word_breaks_in(word, lang);
    if pts.is_empty() {
        return pts;
    }
    let chars: Vec<char> = word.chars().collect();
    let allowed = within_limits(&chars, lim, lang);
    pts.into_iter().filter(|&p| allowed(p)).collect()
}

/// The paragraph limits as a test of one hyphenation point of the word `chars` (a char index;
/// the hyphen goes before that char), applied to the point's letter run: the run's minimum
/// length, the letters before and after the point, and Hyphenate Capitalized Words. A point
/// outside the word is not allowed.
pub(crate) fn within_limits<'a>(chars: &'a [char], lim: &'a Limits, lang: Lang) -> impl Fn(usize) -> bool + 'a {
    let min_before = lim.after_first.max(1);
    let min_after = lim.before_last.max(1);
    let elides = matches!(lang, Lang::Patterns(hypher::Lang::French | hypher::Lang::Italian));
    // Run bounds of each point's letter run (trimmed of apostrophes).
    let run_of = move |p: usize| {
        let mut a = p;
        while a > 0 && is_word_char(chars[a - 1]) {
            a -= 1;
        }
        let mut b = p;
        while b < chars.len() && is_word_char(chars[b]) {
            b += 1;
        }
        while a < b && !counts_as_letter(chars[a], lang) {
            a += 1;
        }
        while b > a && !counts_as_letter(chars[b - 1], lang) {
            b -= 1;
        }
        // After an elision the word is the part after its last apostrophe: the limits count that.
        if elides && let Some(ap) = chars[a..b].iter().rposition(|&c| is_apostrophe(c)) {
            a += ap + 1;
            while a < b && !counts_as_letter(chars[a], lang) {
                a += 1;
            }
        }
        (a, b)
    };
    move |p| {
        if p >= chars.len() || is_combining_mark(chars[p]) || is_joiner(chars[p]) {
            return false;
        }
        let (a, b) = run_of(p);
        if a > p || p > b {
            return false;
        }
        let run = &chars[a..b];
        let letters = run.iter().filter(|&&c| counts_as_letter(c, lang)).count();
        if letters < lim.min_word.max(2) {
            return false;
        }
        // Words in capitals (FERRUM COMMODI) hyphenate like capitalized words, as InDesign's: Hyphenate
        // Capitalized Words off keeps both, acronyms included, whole.
        if !lim.capitalized && run[0].is_uppercase() {
            return false;
        }
        let before = chars[a..p].iter().filter(|&&c| counts_as_letter(c, lang)).count();
        let after = chars[p..b].iter().filter(|&&c| counts_as_letter(c, lang)).count();
        before >= min_before && after >= min_after
    }
}

/// `word` with `-` at every hyphenation point (tests and diagnostics).
pub fn hyphenate_word(word: &str, lim: &Limits) -> String {
    let pts = hyphen_points(word, lim);
    let mut s = String::with_capacity(word.len() + pts.len());
    for (i, ch) in word.chars().enumerate() {
        if pts.contains(&i) {
            s.push('-');
        }
        s.push(ch);
    }
    s
}

// ---------- heuristic fallback (words outside the pattern alphabet) ----------

fn is_vowel(c: char) -> bool {
    matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y') || (c.is_alphabetic() && !c.is_ascii())
}

fn onset_pair(a: char, b: char) -> bool {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    matches!(
        (a, b),
        ('c' | 's' | 't' | 'p' | 'w' | 'g', 'h')
            | ('b' | 'c' | 'd' | 'f' | 'g' | 'k' | 'p' | 't', 'r')
            | ('b' | 'c' | 'f' | 'g' | 'k' | 'p' | 's', 'l')
            | ('q', 'u')
            | ('s', 't' | 'p' | 'c' | 'k')
    )
}

/// Syllable heuristic: V-CV ("ty-po"), VC-CV ("hap-pen"), keeping onset clusters ("gra-phy").
fn heuristic_points(c: &[char]) -> Vec<usize> {
    let n = c.len();
    if n < 4 || !c.iter().all(|c| c.is_alphabetic()) {
        return vec![];
    }
    let v: Vec<bool> = c.iter().map(|&x| is_vowel(x)).collect();
    // A trailing silent `ed`, `es` or `e` comes off the right part. Which one depends only on how
    // the word ends, so the right part's core is `c[i..n - silent]` (nothing comes off a right
    // part shorter than the ending). Prefix sums of vowels and UTF-8 lengths then answer "does the
    // core have a vowel" and "is it longer than one byte" without building each suffix, which was
    // quadratic in the word's length.
    let ends = |s: &str| c.ends_with(&s.chars().collect::<Vec<char>>());
    let silent = if ends("ed") || ends("es") {
        2
    } else if ends("e") {
        1
    } else {
        0
    };
    let mut vowels = vec![0_usize; n + 1];
    let mut bytes = vec![0_usize; n + 1];
    for (k, ch) in c.iter().enumerate() {
        vowels[k + 1] = vowels[k] + usize::from(v[k]);
        bytes[k + 1] = bytes[k] + ch.len_utf8();
    }
    let mut out = vec![];
    for i in 1..n {
        let ok = if v[i - 1] && !v[i] {
            (i + 1 < n && v[i + 1]) || (i + 2 < n && onset_pair(c[i], c[i + 1]) && v[i + 2])
        } else if !v[i - 1] && !v[i] {
            i >= 2 && v[i - 2] && i + 1 < n && v[i + 1] && !onset_pair(c[i - 1], c[i]) && c[i - 1] != c[i] || (c[i - 1] == c[i] && i >= 2 && v[i - 2])
        } else {
            false
        };
        // Both parts need a sounded vowel: a trailing silent `e`, `ed` or `es` doesn't count.
        let core_end = if n - i >= silent { n - silent } else { n };
        if ok && vowels[core_end] > vowels[i] && bytes[core_end] - bytes[i] > 1 && vowels[i] > 0 {
            out.push(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// A token no language's hyphenation should break: Korean particles on Latin words, and the
    /// addresses a notice is full of (#1688).
    #[test]
    fn a_token_with_hangul_or_an_address_is_kept_whole() {
        for t in [
            "News\u{C640}",             // News와
            "PDF\u{B85C}",              // PDF로
            "\u{C77C}\u{BCF8}\u{C5B4}", // 일본어
            "https://example.kr/page",
            "www.example.kr",
            "library.example.kr",
            "mail@example.kr",
            "/usr/share/fonts",
            "C:\\Users\\Hong",
            "example.kr",
        ] {
            assert!(keep_whole(t), "{t} should be kept whole");
        }
        // Ordinary words, including ones with a hyphen or a full stop, are still hyphenated.
        for t in ["hyphenation", "well-known", "sentence.", "Mr.", "re-examine", "3.5"] {
            assert!(!keep_whole(t), "{t} should not be protected");
        }

        // An address wrapped in prose punctuation is the same address.
        for t in [
            "library.example.kr,",
            "(https://example.kr/page)",
            "\u{201C}www.example.kr\u{201D}",
            "mail@example.kr;",
            "example.kr.",
            // A bracket and then the sentence's full stop.
            "(library.example.kr).",
            "[https://example.kr]",
        ] {
            assert!(keep_whole(t), "{t} should be kept whole");
        }

        // Halfwidth katakana and a supplementary ideograph are CJK too.
        for t in ["News\u{FF76}", "\u{20B9F}\u{C640}", "x\u{FF9F}"] {
            assert!(keep_whole(t), "{t:?} should be kept whole");
        }

        // A domain's last label is lower-case letters as written: a name run into the next word
        // after a full stop is not one, and its words still hyphenate.
        for t in ["Mr.Smith", "Section.Introduction", "End.Next"] {
            assert!(!keep_whole(t), "{t} is not an address");
        }
    }

    /// A Korean paragraph gets no automatic hyphens whatever its language is set to (#1688).
    #[test]
    fn a_paragraph_that_is_mostly_hangul_is_not_hyphenated() {
        assert!(mostly_hangul("\u{C774}\u{BC88} \u{D1B5}\u{C9C0}\u{BB38}\u{C740} News\u{C640} \u{AD00}\u{B828}"));
        assert!(!mostly_hangul("An English paragraph about hyphenation and composition"));
        // A Latin paragraph with a Korean word in it is still hyphenated as Latin.
        assert!(!mostly_hangul("The Korean word \u{D55C}\u{AD6D} appears once in this English sentence"));
        assert!(!mostly_hangul(""));
    }

    use super::*;

    fn h(w: &str) -> String {
        hyphenate_word(w, &Limits::default())
    }

    #[test]
    fn bundled_data_loads() {
        assert!(Dictionary::en_us().len() > 150_000, "{}", Dictionary::en_us().len());
        assert!(Patterns::en_us().len() > 1000, "{}", Patterns::en_us().len());
    }

    #[test]
    fn dictionary_words() {
        assert_eq!(h("happen"), "hap-pen");
        assert_eq!(h("typography"), "ty-pog-ra-phy");
        assert_eq!(h("composition"), "com-po-si-tion");
        assert_eq!(h("hyphenation"), "hy-phen-a-tion");
        assert_eq!(h("international"), "in-ter-na-tion-al");
        assert_eq!(h("cat"), "cat");
        assert!(!h("changed").contains('-'));
        assert_eq!(h("NASA"), "NASA");
        assert_eq!(word_breaks("publication").1, Source::Dictionary);
    }

    #[test]
    fn a_suffix_that_is_a_syllable_breaks_off_its_stem() {
        // Break points of each word measured in InDesign 2026 (English: USA), the word set alone in
        // a frame: none of these is in the word list, and the patterns find none of the breaks
        // after the stem.
        for (word, points) in [
            ("staffing", vec![5]),
            ("stiffing", vec![5]),
            ("scoffing", vec![5]),
            ("sniffing", vec![5]),
            ("afflicted", vec![2, 7]),
            ("rotated", vec![2, 5]),
            ("fielded", vec![5]),
            ("threaded", vec![6]),
            ("targeted", vec![3, 6]),
            ("conducted", vec![3, 7]),
        ] {
            assert_eq!(word_breaks(word).0, points, "{word}");
        }
        // The suffix adds a syllable only after t or d: "-ed" after any other letter leaves the
        // stem's breaks alone.
        assert_eq!(word_breaks("restrained").0, vec![2]);
        assert_eq!(h("Staffing"), "Staff-ing");
        assert_eq!(h("afflicted"), "af-flict-ed");
        // The two-letter "ed" is allowed by the default limits (as InDesign's) and dropped by the
        // limit of three letters before the last break.
        let three = Limits { before_last: 3, ..Limits::default() };
        assert_eq!(hyphen_points("afflicted", &Limits::default()), vec![2, 7]);
        assert_eq!(hyphen_points("afflicted", &three), vec![2]);
    }

    #[test]
    fn case_apostrophes_and_punctuation() {
        assert_eq!(h("Typography"), "Ty-pog-ra-phy");
        assert_eq!(h("TYPOGRAPHY"), "TY-POG-RA-PHY");
        assert_eq!(h("COMMODI"), "COM-MO-DI");
        let whole = Limits { capitalized: false, ..Limits::default() };
        assert_eq!(hyphenate_word("TYPOGRAPHY", &whole), "TYPOGRAPHY", "Hyphenate Capitalized Words off");
        assert_eq!(h("typography,"), "ty-pog-ra-phy,");
        assert_eq!(h("“typography”"), "“ty-pog-ra-phy”");
        assert_eq!(h("typography's"), "ty-pog-ra-phy's");
        assert_eq!(h("typography’s"), "ty-pog-ra-phy’s");
        assert_eq!(h("'typography'"), "'ty-pog-ra-phy'");
        // Compounds: each part separately, never next to the hyphen.
        assert_eq!(h("typography-composition"), "ty-pog-ra-phy-com-po-si-tion");
    }

    #[test]
    fn inflections_inherit_the_stem() {
        assert_eq!(h("ripples"), "rip-ples");
        assert_eq!(h("gradients"), "gra-di-ents");
        assert_eq!(h("restrained"), "re-strained");
    }

    #[test]
    fn patterns_cover_unknown_words() {
        // Not in the word list: the trained patterns decide.
        let (pts, src) = word_breaks("hyperlocalization");
        assert_eq!(src, Source::Patterns);
        assert!(pts.len() >= 4, "{}", h("hyperlocalization"));
        let (_, src) = word_breaks("zzyzx");
        assert_ne!(src, Source::Dictionary);
    }

    #[test]
    fn limits_are_respected() {
        let lim = Limits { min_word: 5, after_first: 3, before_last: 3, capitalized: false };
        for w in ["typography", "hyphenation", "justification", "Paragraph", "beautiful"] {
            for p in hyphen_points(w, &lim) {
                assert!(p >= 3 && p <= w.chars().count() - 3, "{w} {p}");
            }
        }
        assert!(hyphen_points("Paragraph", &lim).is_empty());
        let lim = Limits { min_word: 12, ..Limits::default() };
        assert!(hyphen_points("typography", &lim).is_empty());
    }

    /// Only French and Italian elide at an apostrophe; other languages leave such words unbroken.
    #[test]
    fn apostrophe_words_hyphenate_only_in_french_and_italian() {
        let de = Lang::for_language("German: 2006 Reform").unwrap();
        assert!(hyphen_points_in("Rock'n'Roll", &Limits::default(), de).is_empty());
        let fr = Lang::for_language("French").unwrap();
        assert!(!hyphen_points_in("l'information", &Limits::default(), fr).is_empty());
    }

    #[test]
    fn german_2006_uses_reformed_patterns() {
        let de = Lang::for_language("German: 2006 Reform").unwrap();
        assert_eq!(de, Lang::Patterns(hypher::Lang::German));
        for name in [
            "$ID/German: 2006 Reform",
            " german: 2006 reform ",
            "de",
            "de-DE",
            "de_AT",
            "de_CH",
            "de_DE_2006",
            "German: Swiss 2006 Reform",
            "$ID/German: Swiss 2006 Reform",
            "de_CH_2006",
        ] {
            assert_eq!(Lang::for_language(name), Some(de), "{name}");
        }
        for (word, expected) in [
            ("Silbentrennung", "Sil-ben-tren-nung"),
            ("Zucker", "Zu-cker"),
            ("Bäcker", "Bä-cker"),
            ("Fenster", "Fens-ter"),
            ("Straße", "Stra-ße"),
            ("Fußgänger", "Fuß-gän-ger"),
            ("Donaudampfschifffahrt", "Do-nau-dampf-schiff-fahrt"),
            ("SILBENTRENNUNG", "SIL-BEN-TREN-NUNG"),
        ] {
            let pts = hyphen_points_in(word, &Limits::default(), de);
            let actual: String = word.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect();
            assert_eq!(actual, expected, "{word}");
        }
    }

    #[test]
    fn non_2006_german_has_no_bundled_hyphenation() {
        for name in [
            "German",
            "German: Traditional",
            "$ID/German: Traditional",
            "German: Swiss",
            "German: 1901",
            "German: 1996 Reform",
            "German: Unknown",
            "German: Traditional 2006 Reform",
            "de_DE_1901",
            "de-CH-1901",
            "de_AT_1996",
            "de_DE_2099",
        ] {
            assert_eq!(designcraft_doc::language_subtag(designcraft_doc::language_tag(name).unwrap()), "de", "{name}");
            assert_eq!(Lang::for_language(name), None, "{name}: do not use 2006 ck/st breaks for unsupported spelling variants");
        }
    }

    #[test]
    fn german_2006_respects_paragraph_limits() {
        let de = Lang::for_language("de_DE_2006").unwrap();
        let lim = Limits { after_first: 4, before_last: 5, ..Limits::default() };
        assert_eq!(hyphen_points_in("Silbentrennung", &lim, de), vec![6]);
        let lim = Limits { min_word: 15, ..Limits::default() };
        assert!(hyphen_points_in("Silbentrennung", &lim, de).is_empty());
        let lim = Limits { capitalized: false, ..Limits::default() };
        assert!(hyphen_points_in("Silbentrennung", &lim, de).is_empty());
        assert!(!hyphen_points_in("silbentrennung", &lim, de).is_empty());
    }

    #[test]
    fn spanish_uses_the_bezos_patterns() {
        let es = Lang::for_language("Spanish").unwrap();
        assert_eq!(es, Lang::for_language("es_ES").unwrap());
        let h = |w: &str| {
            let pts = hyphen_points_in(w, &Limits::default(), es);
            w.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect::<String>()
        };
        assert_eq!(h("transición"), "tran-si-ción");
        assert_eq!(h("pingüino"), "pin-güino");
        assert_eq!(h("Construcción"), "Cons-truc-ción");
        assert_eq!(h("desesperación"), "de-ses-pe-ra-ción");
        assert_eq!(h("teatro"), "tea-tro", "a vowel run stays whole");
        assert_eq!(h("calle"), "ca-lle", "ll stays whole");
        assert!(Lang::for_language("Swedish").is_none(), "only languages built in");
    }

    #[test]
    fn portuguese_uses_the_hyph_pt_patterns() {
        let pt = Lang::for_language("Portuguese: Brazilian").unwrap();
        assert_eq!(pt, Lang::for_language("Portuguese").unwrap());
        assert_eq!(pt, Lang::for_language("pt_BR").unwrap());
        assert_ne!(pt, Lang::for_language("Spanish").unwrap());
        // hyph-pt's own minimum: three letters after the last break.
        let lim = Limits { before_last: 3, ..Limits::default() };
        let h = |w: &str| {
            let pts = hyphen_points_in(w, &lim, pt);
            w.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect::<String>()
        };
        assert_eq!(h("matemática"), "ma-te-má-tica");
        assert_eq!(h("orientação"), "ori-en-ta-ção");
        assert_eq!(h("Universidade"), "Uni-ver-si-dade");
        assert_eq!(h("experiência"), "ex-pe-ri-ên-cia");
        assert_eq!(h("pós-graduação"), "pós-gra-du-a-ção", "each part of a compound");
    }

    /// Croatian resolves to the hyph-hr patterns and breaks by the pravopis syllable rules:
    /// digraphs stay whole, syllabic r carries a syllable, prefixes detach, short jat je stays whole.
    #[test]
    fn croatian_uses_the_hyph_hr_patterns() {
        let hr = Lang::for_language("Croatian").unwrap();
        assert_eq!(hr, Lang::Patterns(hypher::Lang::Croatian));
        for name in ["$ID/Croatian", "hr", "hr_HR", "hr-HR", " croatian "] {
            assert_eq!(Lang::for_language(name), Some(hr), "{name}");
        }
        assert_ne!(hr, Lang::English);
        let h = |w: &str| {
            let pts = hyphen_points_in(w, &Limits::default(), hr);
            w.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect::<String>()
        };
        // Syllable breaks; the digraphs dž, lj and nj are single letters and stay whole.
        assert_eq!(h("udžbenik"), "udž-be-nik");
        assert_eq!(h("ljubav"), "lju-bav");
        assert_eq!(h("njegovati"), "nje-go-va-ti");
        assert_eq!(h("majka"), "maj-ka");
        assert_eq!(h("trava"), "tra-va");
        assert_eq!(h("rastavljanje"), "ras-tav-lja-nje");
        // Syllabic r carries a syllable; one-syllable words stay whole.
        assert_eq!(h("hrvatski"), "hr-vat-ski");
        assert_eq!(h("prst"), "prst");
        assert_eq!(h("vrt"), "vrt");
        assert_eq!(h("trg"), "trg");
        // Prefixes detach; the short jat reflex je after a consonant stays whole.
        assert_eq!(h("najbolji"), "naj-bo-lji");
        assert_eq!(h("izvor"), "iz-vor");
        assert_eq!(h("vjetar"), "vje-tar");
        assert_eq!(h("pjesma"), "pje-sma");
        assert_eq!(h("dječak"), "dje-čak");
        assert_eq!(h("mjesec"), "mje-sec");
        assert_eq!(h("sunce"), "sun-ce");
        assert_eq!(h("prozor"), "pro-zor");
        assert_eq!(h("PROZOR"), "PRO-ZOR");
        // No elision in Croatian: an apostrophe word gets no breaks.
        assert_eq!(h("Rock'n'Roll"), "Rock'n'Roll");
    }

    /// The bundled patterns split the long jat reflex ije (`a1je` … `u1je`) where the strict pravopis
    /// (gramatika.hr, pravopis.hr) keeps it whole: rije-ka, mlije-ko, and one-syllable cvijet/bijel.
    /// InDesign 2026's Croatian dictionary shows the same cvi-jet/bi-jel breaks (observed black-box),
    /// so this pins the bundled behavior; a fix belongs upstream in hyph-utf8, not in the app.
    #[test]
    fn croatian_long_jat_deviation_is_pinned() {
        let hr = Lang::for_language("Croatian").unwrap();
        let h = |w: &str| {
            let pts = hyphen_points_in(w, &Limits::default(), hr);
            w.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect::<String>()
        };
        assert_eq!(h("rijeka"), "ri-je-ka");
        assert_eq!(h("mlijeko"), "mli-je-ko");
        assert_eq!(h("tijelo"), "ti-je-lo");
        assert_eq!(h("cvijet"), "cvi-jet");
        assert_eq!(h("bijel"), "bi-jel");
    }

    /// The paragraph's hyphenation limits apply to Croatian points too: after-first/before-last
    /// margins, minimum word length and the capitalized-words switch.
    #[test]
    fn croatian_respects_paragraph_limits() {
        let hr = Lang::for_language("hr").unwrap();
        let lim = Limits { after_first: 4, before_last: 3, ..Limits::default() };
        assert_eq!(hyphen_points_in("udžbenik", &lim, hr), vec![5]);
        let lim = Limits { min_word: 9, ..Limits::default() };
        assert!(hyphen_points_in("udžbenik", &lim, hr).is_empty());
        let lim = Limits { capitalized: false, ..Limits::default() };
        assert!(hyphen_points_in("UDŽBENIK", &lim, hr).is_empty());
        assert!(!hyphen_points_in("udžbenik", &lim, hr).is_empty());
    }

    #[test]
    fn danish_uses_the_hyph_da_patterns() {
        let da = Lang::for_language("Danish").unwrap();
        assert_eq!(da, Lang::Patterns(hypher::Lang::Danish));
        assert_eq!(da, Lang::for_language("da").unwrap());
        assert_ne!(da, Lang::English);
        assert_ne!(da, Lang::for_language("Norwegian").unwrap());
        for w in ["bacheloruddannelser", "industrialiseringens", "samarbejdspartnere"] {
            assert!(!hyphen_points_in(w, &Limits::default(), da).is_empty(), "{w} gets break points");
        }
    }

    #[test]
    fn indic_languages_use_the_hyph_utf8_patterns() {
        for (name, code, lang) in [
            ("Hindi", "hi", hypher::Lang::Hindi),
            ("Marathi", "mr", hypher::Lang::Marathi),
            ("Bengali", "bn", hypher::Lang::Bengali),
            ("Assamese", "as", hypher::Lang::Assamese),
            ("Gujarati", "gu", hypher::Lang::Gujarati),
            ("Punjabi", "pa", hypher::Lang::Panjabi),
            ("Odia", "or", hypher::Lang::Oriya),
            ("Oriya", "or_IN", hypher::Lang::Oriya),
            ("Tamil", "ta", hypher::Lang::Tamil),
            ("Telugu", "te", hypher::Lang::Telugu),
            ("Kannada", "kn", hypher::Lang::Kannada),
            ("Malayalam", "ml_IN", hypher::Lang::Malayalam),
        ] {
            assert_eq!(Lang::for_language(name), Some(Lang::Patterns(lang)), "{name}");
            assert_eq!(Lang::for_language(code), Some(Lang::Patterns(lang)), "{code}");
        }
        assert_eq!(Lang::for_language("Sanskrit"), None, "no Sanskrit patterns are built in");
    }

    /// A virama joins consonants inside a word: the word is hyphenated whole, between syllables,
    /// never inside a conjunct. Before viramas counted as word characters, विद्यार्थी was
    /// hyphenated as the fragments वि, द, यार and थी, which gave it no break at all.
    #[test]
    fn indic_words_hyphenate_between_syllables_across_their_conjuncts() {
        let lang = |name: &str| Lang::for_language(name).unwrap();
        assert_eq!(marked("विद्यार्थी", lang("Hindi")), "वि-द्या-र्थी");
        assert_eq!(marked("प्रधानमंत्री", lang("Hindi")), "प्र-धा-न-मं-त्री");
        assert_eq!(marked("महाराष्ट्र", lang("Marathi")), "महा-रा-ष्ट्र");
        assert_eq!(marked("വിദ്യാർത്ഥി", lang("Malayalam")), "വി-ദ്യാർ-ത്ഥി");
        assert_eq!(marked("തിരുവനന്തപുരം", lang("Malayalam")), "തി-രു-വ-ന-ന്ത-പു-രം");
        assert_eq!(marked("தொழில்நுட்பம்", lang("Tamil")), "தொ-ழில்-நுட்-பம்");
        // The default Before Last limit keeps the final য় with the ল before it.
        assert_eq!(marked("বিশ্ববিদ্যালয়", lang("Bengali")), "বি-শ্ব-বি-দ্যা-লয়");
        assert_eq!(marked("విశ్వవిద్యాలయం", lang("Telugu")), "వి-శ్వ-వి-ద్యా-ల-యం");
        assert_eq!(marked("ವಿಶ್ವವಿದ್ಯಾಲಯ", lang("Kannada")), "ವಿ-ಶ್ವ-ವಿ-ದ್ಯಾ-ಲಯ");
        assert_eq!(marked("વિશ્વવિદ્યાલય", lang("Gujarati")), "વિ-શ્વ-વિ-દ્યા-લય");
    }

    /// A zero-width joiner or non-joiner (old-style Malayalam chillus, explicit half forms) and a
    /// nukta stay inside the word they're in, so no break lands next to them.
    #[test]
    fn indic_joiners_and_nuktas_do_not_split_words() {
        for c in ['\u{094D}', '\u{0D4D}', '\u{0BCD}', '\u{093C}', '\u{200C}', '\u{200D}'] {
            assert!(is_word_char(c), "U+{:04X}", c as u32);
        }
        let hi = Lang::for_language("Hindi").unwrap();
        let (pts, _) = word_breaks_in("पढ़ना", hi);
        assert!(!pts.contains(&2), "no break between ढ and its nukta: {pts:?}");
        assert!(pts.contains(&3), "पढ़-ना: {pts:?}");
        // Old chillu encoding (ന + virama + ZWJ): the word stays one word.
        let ml = Lang::for_language("Malayalam").unwrap();
        let (pts, _) = word_breaks_in("അവന്\u{200D}റെ", ml);
        assert!(pts.iter().all(|&p| !matches!("അവന്\u{200D}റെ".chars().nth(p), Some('\u{200D}' | '\u{0D4D}'))), "{pts:?}");
    }

    #[test]
    fn norwegian_uses_the_hyph_no_patterns() {
        let nb = Lang::for_language("Norwegian: Bokmål").unwrap();
        assert_eq!(nb, Lang::for_language("Norwegian").unwrap());
        assert_eq!(nb, Lang::for_language("Norwegian: Nynorsk").unwrap());
        assert_eq!(nb, Lang::for_language("nb").unwrap());
        assert_eq!(nb, Lang::for_language("nn").unwrap());
        assert_eq!(nb, Lang::for_language("no").unwrap());
        assert_ne!(nb, Lang::for_language("Spanish").unwrap());
        let h = |w: &str| {
            let pts = hyphen_points_in(w, &Limits::default(), nb);
            w.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect::<String>()
        };
        assert_eq!(h("kaller"), "kal-ler");
        assert_eq!(h("bilde"), "bil-de");
        assert_eq!(h("sjøfugl"), "sjø-fugl");
        assert_eq!(h("sirkulasjonen"), "sir-ku-la-sjo-nen");
        assert_eq!(h("beveger"), "be-ve-ger");
    }

    /// The paragraph limits count the letters of the word after an elision, not the elided prefix.
    #[test]
    fn elision_limits_apply_to_the_word_after_it() {
        let fr = Lang::for_language("French").unwrap();
        let lim = Limits { min_word: 5, after_first: 3, before_last: 2, capitalized: true };
        assert_eq!(hyphen_points_in("l'imprimerie", &lim, fr), vec![7, 9]);
        let lim = Limits { min_word: 11, ..Limits::default() };
        assert!(hyphen_points_in("l'imprimerie", &lim, fr).is_empty());
    }

    /// A word with an elision ("l'", "dell'") hyphenates as the word after it.
    fn marked(w: &str, l: Lang) -> String {
        let pts = hyphen_points_in(w, &Limits::default(), l);
        w.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect()
    }

    #[test]
    fn russian_uses_the_hyph_ru_patterns() {
        let ru = Lang::for_language("Russian").unwrap();
        assert_eq!(ru, Lang::for_language("ru_RU").unwrap());
        assert_eq!(ru, Lang::for_language("ru").unwrap());
        assert_ne!(ru, Lang::for_language("Spanish").unwrap());
        assert_eq!(marked("переносы", ru), "пе-ре-но-сы");
        assert_eq!(marked("Типография", ru), "Ти-по-гра-фия");
        assert_eq!(marked("трактование", ru), "трак-то-ва-ние");
        assert_eq!(marked("пассажиры", ru), "пас-са-жи-ры");
        assert_eq!(marked("объединение", ru), "объ-еди-не-ние", "the hard sign stays with its syllable");
    }

    #[test]
    fn combining_marks_do_not_split_russian_words() {
        let ru = Lang::for_language("Russian").unwrap();
        // Acute stress marks (U+0301) do not compose with Cyrillic vowels and must not split words.
        assert_eq!(hyphen_points_in("объедине\u{0301}ние", &Limits::default(), ru), vec![3, 6, 9]);
        assert_eq!(marked("объедине\u{0301}ние", ru), "объ-еди-не\u{0301}-ние");
        assert_eq!(hyphen_points_in("пере\u{0301}носы", &Limits::default(), ru), vec![2, 5, 7]);
        assert_eq!(marked("пере\u{0301}носы", ru), "пе-ре\u{0301}-но-сы");
        assert_eq!(hyphen_points_in("за\u{0301}хватывающую", &Limits::default(), ru), vec![3, 6, 8, 10, 11]);
        assert_eq!(marked("за\u{0301}хватывающую", ru), "за\u{0301}-хва-ты-ва-ю-щую");
        assert_eq!(marked("переносы\u{0301}", ru), "пе-ре-но-сы\u{0301}");

        // Decomposed Cyrillic letters compose before lookup and map breaks back after the mark.
        assert_eq!(hyphen_points_in("настрои\u{0306}ками", &Limits::default(), ru), vec![2, 8, 10]);
        assert_eq!(marked("настрои\u{0306}ками", ru), "на-строи\u{0306}-ка-ми");
        assert_eq!(hyphen_points_in("настрои\u{0306}\u{0301}ками", &Limits::default(), ru), vec![2, 9, 11]);
        assert_eq!(marked("НАСТРОИ\u{0306}КАМИ", ru), "НА-СТРОИ\u{0306}-КА-МИ");
        assert_eq!(marked("ребе\u{0308}нок", ru), "ре-бе\u{0308}-нок");

        // Paragraph limits count letters across combining marks, never the marks themselves.
        let lim9 = Limits { min_word: 9, ..Limits::default() };
        let lim8 = Limits { min_word: 8, ..Limits::default() };
        assert!(hyphen_points_in("пере\u{0301}носы", &lim9, ru).is_empty());
        assert_eq!(hyphen_points_in("пере\u{0301}носы", &lim8, ru), vec![2, 5, 7]);
        let after4 = Limits { after_first: 4, ..Limits::default() };
        let after5 = Limits { after_first: 5, ..Limits::default() };
        assert_eq!(hyphen_points_in("пере\u{0301}носы", &after4, ru), vec![5, 7]);
        assert_eq!(hyphen_points_in("пере\u{0301}носы", &after5, ru), vec![7]);
        let lim12 = Limits { min_word: 12, ..Limits::default() };
        assert!(hyphen_points_in("настрои\u{0306}ками", &lim12, ru).is_empty());

        // Capitalized check applies to the first real letter even with a combining mark.
        let no_caps = Limits { capitalized: false, ..Limits::default() };
        assert!(hyphen_points_in("Пере\u{0301}носы", &no_caps, ru).is_empty());
        assert!(hyphen_points_in("\u{0301}Переносы", &no_caps, ru).is_empty());

        // Standalone combining marks produce no breaks, and limits forbid breaking before a mark.
        assert!(hyphen_points_in("\u{0301}", &Limits::default(), ru).is_empty());
        let chars: Vec<char> = "пере\u{0301}носы".chars().collect();
        let default_lim = Limits::default();
        let allowed = within_limits(&chars, &default_lim, ru);
        assert!(!allowed(4), "never break between base letter and its combining mark");
        assert!(allowed(5));
    }

    #[test]
    fn combining_marks_and_decomposed_letters_across_languages() {
        let fr = Lang::for_language("French").unwrap();
        assert_eq!(marked("hyphe\u{0301}nation", fr), "hy-phe\u{0301}-na-tion");
        assert_eq!(marked("De\u{0301}veloppement", fr), "De\u{0301}-ve-lop-pe-ment");
        assert_eq!(marked("l'imprime\u{0301}rie", fr), "l'im-pri-me\u{0301}-rie");

        let de = Lang::for_language("German: 2006 Reform").unwrap();
        assert_eq!(marked("Ba\u{0308}cker", de), "Ba\u{0308}-cker");
        assert_eq!(marked("Fußga\u{0308}nger", de), "Fuß-ga\u{0308}n-ger");
        assert_eq!(marked("Silben\u{200C}trennung", de), "Sil-ben\u{200C}-tren-nung");

        let es = Lang::for_language("Spanish").unwrap();
        assert_eq!(marked("transicio\u{0301}n", es), "tran-si-cio\u{0301}n");
        assert_eq!(marked("pingu\u{0308}ino", es), "pin-gu\u{0308}ino");

        let pt = Lang::for_language("Portuguese").unwrap();
        let pt_lim = Limits { before_last: 3, ..Limits::default() };
        let pts = hyphen_points_in("orientac\u{0327}a\u{0303}o", &pt_lim, pt);
        let actual: String =
            "orientac\u{0327}a\u{0303}o".chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect();
        assert_eq!(actual, "ori-en-ta-c\u{0327}a\u{0303}o");

        let hr = Lang::for_language("Croatian").unwrap();
        assert_eq!(marked("udz\u{030C}benik", hr), "udz\u{030C}-be-nik");

        let et = Lang::for_language("Estonian").unwrap();
        assert_eq!(marked("o\u{0303}petamine", et), "o\u{0303}pe-ta-mi-ne");

        let el = Lang::for_language("Greek").unwrap();
        assert_eq!(marked("α\u{0301}νθρωπος", el), "α\u{0301}ν-θρω-πος");

        // English dictionary and heuristic handle stress marks and decomposed loanwords.
        assert_eq!(h("typog\u{0301}raphy"), "ty-pog\u{0301}-ra-phy");
        assert_eq!(word_breaks("na\u{0069}\u{0308}vete\u{0301}").0, vec![2, 6]);

        // word_end keeps a combining mark in its own glyph cluster (continues = false) inside the
        // word, while never starting a word on a standalone combining mark.
        let glyphs: Vec<(char, bool, bool)> = "пере\u{0301}носы".chars().map(|c| (c, false, false)).collect();
        let item = |k: usize| glyphs.get(k).copied();
        assert_eq!(word_end(0, item), Some(glyphs.len()));
        assert_eq!(word_end(4, item), None);
    }

    #[test]
    fn french_uses_the_hyph_fr_patterns() {
        let fr = Lang::for_language("French").unwrap();
        for name in ["fr", "fr_FR", "French: Canadian", "French: Swiss"] {
            assert_eq!(Lang::for_language(name), Some(fr), "{name}");
        }
        assert_eq!(marked("hyphénation", fr), "hy-phé-na-tion");
        assert_eq!(marked("typographie", fr), "ty-po-gra-phie");
        assert_eq!(marked("Développement", fr), "Dé-ve-lop-pe-ment");
        assert_eq!(marked("anticonstitutionnellement", fr), "an-ti-cons-ti-tu-tion-nel-le-ment");
        assert_eq!(marked("paragraphe", fr), "pa-ra-graphe", "no break before a final mute syllable of two letters");
        assert_eq!(marked("l'imprimerie", fr), "l'im-pri-me-rie", "after an elision");
        assert_eq!(marked("l’imprimerie", fr), "l’im-pri-me-rie", "a typographer's apostrophe too");
    }

    #[test]
    fn italian_uses_the_hyph_it_patterns() {
        let it = Lang::for_language("Italian").unwrap();
        for name in ["it", "it_IT"] {
            assert_eq!(Lang::for_language(name), Some(it), "{name}");
        }
        assert_ne!(it, Lang::for_language("French").unwrap());
        assert_eq!(marked("sillabazione", it), "sil-la-ba-zio-ne");
        assert_eq!(marked("tipografia", it), "ti-po-gra-fia");
        assert_eq!(marked("Repubblica", it), "Re-pub-bli-ca");
        assert_eq!(marked("impaginazione", it), "im-pa-gi-na-zio-ne");
        assert_eq!(marked("dell'impaginazione", it), "dell'im-pa-gi-na-zio-ne", "after an elision");
    }

    #[test]
    fn dutch_uses_the_hyph_nl_patterns() {
        let nl = Lang::for_language("Dutch").unwrap();
        // InDesign writes the 2005 spelling as `nl_NL_2005`.
        assert_eq!(nl, Lang::for_language("nl_NL_2005").unwrap());
        assert_ne!(nl, Lang::for_language("Spanish").unwrap());
        let h = |w: &str| {
            let pts = hyphen_points_in(w, &Limits::default(), nl);
            w.chars().enumerate().map(|(i, c)| if pts.contains(&i) { format!("-{c}") } else { c.to_string() }).collect::<String>()
        };
        assert_eq!(h("uitspraak"), "uit-spraak");
        assert_eq!(h("kinderen"), "kin-de-ren");
        assert_eq!(h("leesvaardigheid"), "lees-vaar-dig-heid");
        assert_eq!(h("zelfvertrouwen"), "zelf-ver-trou-wen");
        assert_eq!(h("Ontwikkelen"), "Ont-wik-ke-len");
        // Long compounds break at their parts and at the syllables inside them.
        assert_eq!(h("arbeidsongeschiktheidsverzekering"), "ar-beids-on-ge-schikt-heids-ver-ze-ke-ring");
        assert_eq!(h("ziekenhuisopname"), "zie-ken-huis-op-na-me");
        assert_eq!(h("gemeenteraadsverkiezingen"), "ge-meen-te-raads-ver-kie-zin-gen");
        assert_eq!(h("kinderdagverblijf"), "kin-der-dag-ver-blijf");
    }

    #[test]
    fn estonian_uses_the_hyph_et_patterns() {
        let et = Lang::for_language("et").expect("Estonian patterns are bundled");
        assert_ne!(et, Lang::English);
        for name in ["Estonian", "$ID/Estonian", " estonian ", "et-EE", "et_EE"] {
            assert_eq!(Lang::for_language(name), Some(et), "{name}");
        }
        for (word, expected) in [
            ("raamatukogu", "raa-ma-tu-ko-gu"),
            ("õpetamine", "õpe-ta-mi-ne"),
            ("tähelepanu", "tä-he-le-pa-nu"),
            ("küsimused", "kü-si-mu-sed"),
            ("tööpäev", "töö-päev"),
            ("ÕPETAMINE", "ÕPE-TA-MI-NE"),
            ("“õpetamine,”", "“õpe-ta-mi-ne,”"),
        ] {
            assert_eq!(word_breaks_in(word, et).1, Source::Patterns, "{word}");
            assert_eq!(marked(word, et), expected, "{word}");
        }
    }

    #[test]
    fn estonian_respects_paragraph_limits() {
        let et = Lang::for_language("et").expect("Estonian patterns are bundled");
        let lim = Limits { after_first: 4, before_last: 4, ..Limits::default() };
        assert_eq!(hyphen_points_in("raamatukogu", &lim, et), vec![5, 7]);
        let lim = Limits { min_word: 12, ..Limits::default() };
        assert!(hyphen_points_in("raamatukogu", &lim, et).is_empty());
        let lim = Limits { capitalized: false, ..Limits::default() };
        assert!(hyphen_points_in("Õpetamine", &lim, et).is_empty());
        assert!(!hyphen_points_in("õpetamine", &lim, et).is_empty());
    }

    #[test]
    fn heuristic_fallback() {
        let c: Vec<char> = "happen".chars().collect();
        assert_eq!(heuristic_points(&c), vec![3]);
    }

    /// The heuristic as it was written before the prefix sums, building each right part.
    fn heuristic_by_suffixes(c: &[char]) -> Vec<usize> {
        let n = c.len();
        if n < 4 || !c.iter().all(|c| c.is_alphabetic()) {
            return vec![];
        }
        let v: Vec<bool> = c.iter().map(|&x| is_vowel(x)).collect();
        let mut out = vec![];
        for i in 1..n {
            let ok = if v[i - 1] && !v[i] {
                (i + 1 < n && v[i + 1]) || (i + 2 < n && onset_pair(c[i], c[i + 1]) && v[i + 2])
            } else if !v[i - 1] && !v[i] {
                i >= 2 && v[i - 2] && i + 1 < n && v[i + 1] && !onset_pair(c[i - 1], c[i]) && c[i - 1] != c[i]
                    || (c[i - 1] == c[i] && i >= 2 && v[i - 2])
            } else {
                false
            };
            let right: String = c[i..].iter().collect();
            let core = right.strip_suffix("ed").or_else(|| right.strip_suffix("es")).or_else(|| right.strip_suffix('e')).unwrap_or(&right);
            if ok && core.chars().any(is_vowel) && core.len() > 1 && v[..i].iter().any(|x| *x) {
                out.push(i);
            }
        }
        out
    }

    #[test]
    fn heuristic_matches_building_each_suffix() {
        for w in [
            "happen",
            "typography",
            "zzzzed",
            "bakes",
            "baked",
            "flute",
            "strengths",
            "aeiou",
            "rhythms",
            "bookkeeper",
            "naïveté",
            "çabcde",
            "ABCDE",
            "plopped",
            "staples",
            "queued",
            "ed",
            "eded",
            "abed",
            "abes",
            "cafés",
            "aed",
            "xaxed",
            "xaxes",
            "xaxe",
            "ŝtupoe",
            "ŝtupoed",
            "ababababed",
        ] {
            let c: Vec<char> = w.chars().collect();
            assert_eq!(heuristic_points(&c), heuristic_by_suffixes(&c), "{w}");
        }
    }

    /// A very long word (no dictionary or pattern entry) takes time linear in its length.
    #[test]
    fn heuristic_on_a_long_word_is_linear() {
        let c: Vec<char> = "taco".repeat(100_000).chars().collect();
        let t = std::time::Instant::now();
        let pts = heuristic_points(&c);
        assert!(!pts.is_empty());
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }
}

#[cfg(test)]
mod korean_paragraph_tests {
    use super::korean_paragraph;

    /// `(byte, ch, generated)` per glyph, which is all the classification reads -- so these cases
    /// need no font and state the counting rules directly.
    fn k(glyphs: &[(usize, char, bool)]) -> bool {
        korean_paragraph(glyphs.iter().copied())
    }

    /// One character per source byte, however many glyphs shaping made of it. A syllable shaped
    /// into three glyphs voted three times, which could classify a mostly-Latin paragraph as
    /// Korean.
    #[test]
    fn glyphs_of_one_cluster_vote_once() {
        // Two Hangul characters, the first shaped into three glyphs, against three Latin letters.
        let clustered = [
            (0, '\u{AC00}', false),
            (0, '\u{AC00}', false),
            (0, '\u{AC00}', false),
            (3, '\u{B098}', false),
            (6, 'a', false),
            (7, 'b', false),
            (8, 'c', false),
        ];
        assert!(!k(&clustered), "two Hangul against three Latin is not Korean");
        // Counting each glyph instead gives four Hangul against three, which flips it -- so the
        // deduplication is what decides this case.
        let per_glyph: Vec<char> = clustered.iter().map(|(_, c, _)| *c).collect();
        assert!(super::mostly_hangul_chars(per_glyph.into_iter()), "per-glyph counting would call it Korean");
    }

    /// A generated label is not the paragraph's own text, and `prepend_label` gives it the
    /// paragraph's *first* byte -- so counting it also swallowed the real first character in the
    /// deduplication.
    #[test]
    fn a_generated_label_neither_votes_nor_hides_the_first_character() {
        // A footnote label at byte 0, then two Hangul characters (the first also at byte 0) and
        // two Latin letters. Two against two is Korean, since the test is `hangul >= latin` --
        // and losing one Hangul character to the label makes it one against two, which is not.
        let labelled = [(0, '1', true), (0, '\u{AC00}', false), (3, '\u{B098}', false), (6, 'a', false), (7, 'b', false)];
        assert!(k(&labelled), "two Hangul against two Latin is Korean");
        // Without the exclusion the label takes byte 0, the Hangul character there is deduplicated
        // away, and one Hangul against two Latin is no longer Korean.
        let counted: Vec<char> = {
            let mut out = Vec::new();
            let mut last = None;
            for (b, c, _) in labelled {
                if last != Some(b) {
                    out.push(c);
                }
                last = Some(b);
            }
            out
        };
        assert!(!super::mostly_hangul_chars(counted.into_iter()), "counting the label loses the first character");
    }

    /// The remaining approximation, pinned so it is visible rather than surprising: a ligature is
    /// one glyph over several characters, so Latin is under-counted and this paragraph classifies
    /// as Korean although it has more Latin letters.
    #[test]
    fn a_ligature_under_counts_latin_which_is_a_known_approximation() {
        // Two Hangul characters against three Latin letters shaped as one `ffi` glyph.
        let ligated = [(0, '\u{AC00}', false), (3, '\u{B098}', false), (6, '\u{FB03}', false)];
        assert!(k(&ligated), "the ligature counts as one character, so this reads as Korean");
        // Spelled out, the same text is not Korean -- which is the error the approximation makes.
        let spelled = [(0, '\u{AC00}', false), (3, '\u{B098}', false), (6, 'f', false), (7, 'f', false), (8, 'i', false)];
        assert!(!k(&spelled), "the same characters unligated are not Korean");
    }
}
