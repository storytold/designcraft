//! Paragraphs with Hyphenate on whose text is in a language with no bundled hyphenation.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::ops::Range;

use designcraft_compose::shape::HIDDEN;
use designcraft_compose::{Cache, hyphen};
use designcraft_doc::{CharFormat, CharProps, Document, FOOTNOTE_REF, ItemId, ParaProps, Story};
use unicode_segmentation::UnicodeSegmentation;

use super::Issue;
use crate::preflight_profile::Rule;

/// By language without patterns: the words found unhyphenated, one for each frame that shows some,
/// until one is certain to be reported. Keyed so that "Russian" and "ru" are one language.
pub(super) type Found = BTreeMap<String, Vec<Unhyphenated>>;

#[derive(Debug)]
pub(super) struct Unhyphenated {
    /// The frame that shows it, also in a table cell or note there. `None`: in an unplaced story.
    frame: Option<ItemId>,
    word: String,
    language: String,
    /// Its issue stays, so no other word is needed. One on a parent page or outside the scope of the
    /// check may be dropped.
    certain: bool,
}

/// A story with the byte ranges of it that composition shows (conditional text that is switched
/// off is not set) and its runs. Each is taken once per story, and only when a run asks for it.
pub(super) struct StoryText<'a> {
    d: &'a Document,
    story: &'a Story,
    shown: OnceCell<Vec<Range<usize>>>,
    runs: OnceCell<Vec<(Range<usize>, &'a CharFormat)>>,
}

impl<'a> StoryText<'a> {
    pub(super) fn new(d: &'a Document, story: &'a Story) -> Self {
        Self { d, story, shown: OnceCell::new(), runs: OnceCell::new() }
    }

    fn shown(&self) -> &[Range<usize>] {
        self.shown.get_or_init(|| self.d.visible_spans(self.story))
    }

    /// The texts of footnotes whose reference doesn't show, so composition doesn't set them.
    pub(super) fn unshown_notes(&self) -> impl Iterator<Item = &'a Story> + '_ {
        let anchors = self.story.text.match_indices(FOOTNOTE_REF);
        self.story.notes.iter().zip(anchors).filter_map(|(note, (at, _))| {
            let shown = self.shown();
            let next = shown.get(shown.partition_point(|r| r.end <= at));
            (!next.is_some_and(|r| r.start <= at)).then_some(&note.text)
        })
    }

    /// The parts of the runs touching `range` that have No Break on, in order.
    fn no_break(&self, range: &Range<usize>, base: &CharProps) -> Vec<Range<usize>> {
        let runs = self.runs.get_or_init(|| self.story.runs().collect());
        let first = runs.partition_point(|(r, _)| r.end <= range.start);
        let touching = runs.get(first..).unwrap_or_default().iter().take_while(|(r, _)| r.start < range.end);
        touching.filter(|(_, f)| self.d.styles.resolve_char(base, f).no_break).map(|(r, _)| r.clone()).collect()
    }
}

/// A paragraph with Hyphenate on, whose runs are checked one by one.
pub(super) struct Paragraph<'a> {
    range: &'a Range<usize>,
    props: &'a ParaProps,
    /// The paragraph's character settings, which its runs build on.
    base: &'a CharProps,
    /// Built at the first run without patterns, so a document in languages with patterns pays nothing.
    scan: Option<Scan>,
}

impl<'a> Paragraph<'a> {
    pub(super) fn new(range: &'a Range<usize>, props: &'a ParaProps, base: &'a CharProps) -> Self {
        Self { range, props, base, scan: None }
    }

    /// Records the language of `run` (the part of a run inside this paragraph) if it has no
    /// patterns and a word that would otherwise be hyphenated. `frames` names the frames that
    /// show some bytes of the story; `certain` as in [`Unhyphenated`].
    pub(super) fn check(
        &mut self,
        found: &mut Found,
        certain: bool,
        text: &StoryText,
        props: &CharProps,
        run: Range<usize>,
        frames: &mut dyn FnMut(Range<usize>) -> Vec<Option<ItemId>>,
    ) {
        let language = props.language.trim();
        let language = language.strip_prefix("$ID/").unwrap_or(language);
        if props.no_break || is_no_language(language) || hyphen::Lang::for_language(&props.language).is_some() {
            return;
        }
        let key = match designcraft_doc::language_tag(language) {
            Some(tag) => designcraft_doc::language_subtag(tag).to_string(),
            None => language.to_lowercase(),
        };
        // One occurrence per language is enough, one with a frame to go to if there is any.
        let known = found.get(&key).map(Vec::as_slice).unwrap_or_default();
        if known.iter().any(|w| w.certain && w.frame.is_some()) {
            return;
        }
        // The last word that starts in the run may end after it. Overset text is in no frame.
        let rest = text.story.text.get(run.end..self.range.end).unwrap_or_default();
        let mut open = frames(run.start..run.end.saturating_add(rest.find(char::is_whitespace).unwrap_or(rest.len())));
        open.retain(|frame| !known.iter().any(|w| w.frame == *frame));
        if open.is_empty() {
            return;
        }
        let (range, para, base) = (self.range, self.props, self.base);
        let scan = self.scan.get_or_insert_with(|| Scan::new(text, range, para, base));
        for word in scan.starting_in(&run) {
            let Some(shown) = scan.text.get(word.text.clone()) else { continue };
            for frame in frames(word.source.clone()) {
                let Some(at) = open.iter().position(|f| *f == frame) else { continue };
                open.swap_remove(at);
                let word = Unhyphenated { frame, word: shown.to_string(), language: language.to_string(), certain };
                found.entry(key.clone()).or_default().push(word);
                if certain {
                    return;
                }
            }
            if open.is_empty() {
                return;
            }
        }
    }
}

/// A word hyphenation could break: the example in the shown text (without apostrophes around it)
/// and the word as composition sets it in the story, which gives it its language.
struct Word {
    text: Range<usize>,
    source: Range<usize>,
}

/// Part of the shown text: its offset there, its offset in the story and its length.
type Piece = (usize, usize, usize);

/// What composition shows of one paragraph, and the words in it, in order.
struct Scan {
    text: String,
    /// Empty when the paragraph is set word by word (Korean): nothing to hyphenate.
    words: Vec<Word>,
}

impl Scan {
    fn new(text: &StoryText, range: &Range<usize>, pp: &ParaProps, base: &CharProps) -> Self {
        let (shown, pieces) = shown_text(text.story, text.shown(), range);
        // Korean is set word by word, whatever its language says. Hidden text takes no part.
        let korean = hyphen::korean_paragraph(shown.char_indices().map(|(i, c)| (i, c, false)));
        let words = if korean { Vec::new() } else { breakable_words(&text.story.text, &shown, &pieces, &text.no_break(range, base), pp) };
        Self { text: shown, words }
    }

    /// The words that start inside `run` (a byte range of the story).
    fn starting_in(&self, run: &Range<usize>) -> impl Iterator<Item = &Word> {
        let at = self.words.partition_point(|w| w.source.start < run.start);
        let end = run.end;
        self.words.get(at..).unwrap_or_default().iter().take_while(move |w| w.source.start < end)
    }
}

/// The part of the story inside `range` that `shown` leaves, with the pieces it came from. Each
/// gap of hidden text keeps one separator: composition sets hidden characters as [`HIDDEN`], which
/// ends a word. A gap with a space in it keeps a space, so the tokens stay apart too.
fn shown_text(story: &Story, shown: &[Range<usize>], range: &Range<usize>) -> (String, Vec<Piece>) {
    let mut text = String::new();
    let mut pieces = Vec::new();
    let first = shown.partition_point(|s| s.end <= range.start);
    let mut end = None;
    for s in shown.get(first..).unwrap_or_default().iter().take_while(|s| s.start < range.end) {
        let piece = story.text.get(s.start.max(range.start)..s.end.min(range.end)).filter(|t| !t.is_empty());
        if let Some(piece) = piece {
            let from = s.start.max(range.start);
            if let Some(hidden) = end.and_then(|end| story.text.get(end..from)).filter(|hidden| !hidden.is_empty()) {
                text.push(hidden.chars().find(|c| c.is_whitespace()).unwrap_or(HIDDEN));
            }
            end = from.checked_add(piece.len());
            pieces.push((text.len(), from, piece.len()));
            text.push_str(piece);
        }
    }
    (text, pieces)
}

/// Where byte `at` of the shown text is in the story.
fn source_of(pieces: &[Piece], at: usize) -> Option<usize> {
    let &(from, source, len) = pieces.get(pieces.partition_point(|p| p.0 <= at).checked_sub(1)?)?;
    let inside = at.checked_sub(from).filter(|inside| *inside < len)?;
    source.checked_add(inside)
}

/// The words of `shown` that the paragraph's settings would let hyphenation break, by position.
/// `source` is the story's text and `no_break` the parts of it with No Break on.
fn breakable_words(source: &str, shown: &str, pieces: &[Piece], no_break: &[Range<usize>], pp: &ParaProps) -> Vec<Word> {
    // As composition counts: at least one letter stays on each side of a break.
    let ends = (pp.hyph_after_first.max(1) as usize).saturating_add(pp.hyph_before_last.max(1) as usize);
    let min = (pp.hyph_min_word as usize).max(2).max(ends);
    // Where the last letter of the paragraph is.
    let last_letter = shown.char_indices().rev().find(|&(_, c)| hyphen::is_letter(c)).map(|(i, _)| i);
    let no_break_at =
        |at: usize| source_of(pieces, at).is_some_and(|at| no_break.get(no_break.partition_point(|r| r.end <= at)).is_some_and(|r| r.contains(&at)));
    // The token the last word sat in and whether it is kept whole: unspaced text is one token
    // however many words it holds.
    let mut token: Option<(Range<usize>, bool)> = None;
    words(shown, no_break_at)
        .into_iter()
        // The paragraph's last word is left whole unless the paragraph allows it.
        .filter(|(at, w)| pp.hyph_last_word || last_letter.is_some_and(|l| l >= at.saturating_add(w.len())))
        .filter_map(|(at, w)| {
            let start = source_of(pieces, at)?;
            let last = w.chars().next_back()?.len_utf8();
            let end = source_of(pieces, at.checked_add(w.len())?.checked_sub(last)?)?.checked_add(last)?;
            // Capitals and length are judged without the apostrophes around a word.
            let apostrophe = |c: char| matches!(c, '\'' | '’');
            let trimmed = w.trim_start_matches(apostrophe);
            let at = at.checked_add(w.len().saturating_sub(trimmed.len()))?;
            let w = trimmed.trim_end_matches(apostrophe);
            if (!pp.hyph_capitalized && w.starts_with(char::is_uppercase))
                || !w.chars().any(hyphenates)
                || w.chars().filter(|c| c.is_alphabetic()).count() < min
            {
                return None;
            }
            // Addresses and the like are told by the story's text, hidden parts included.
            let keep = match &token {
                Some((t, keep)) if t.start <= start && end <= t.end => *keep,
                _ => {
                    let t = hyphen::token_around(source, start..end);
                    let keep = source.get(t.clone()).is_some_and(hyphen::keep_whole);
                    token = Some((t, keep));
                    keep
                }
            };
            (!keep).then(|| Word { text: at..at.saturating_add(w.len()), source: start..end })
        })
        .collect()
}

/// The words of `text` as [`hyphen::word_end`] splits them, with their offsets, leaving out those
/// with a discretionary hyphen. `no_break` tells whether the character at an offset has No Break on.
fn words(text: &str, no_break: impl Fn(usize) -> bool) -> Vec<(usize, &str)> {
    // Each character with its offset and whether it continues the cluster before it.
    let chars: Vec<(usize, char, bool)> =
        text.grapheme_indices(true).flat_map(|(at, cluster)| cluster.char_indices().map(move |(i, c)| (at.saturating_add(i), c, i > 0))).collect();
    let item = |k: usize| chars.get(k).map(|&(at, c, continues)| (c, continues, no_break(at)));
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let Some(j) = hyphen::word_end(i, item) else {
            i = i.saturating_add(1);
            continue;
        };
        let end = chars.get(j).map_or(text.len(), |c| c.0);
        if !hyphen::discretionary(i, j, item)
            && let Some((&(at, ..), word)) = chars.get(i).and_then(|c| Some((c, text.get(c.0..end)?)))
        {
            out.push((at, word));
        }
        i = j;
    }
    out
}

/// "[No Language]" and its like ask for no hyphenation.
fn is_no_language(language: &str) -> bool {
    let l = language.to_lowercase();
    matches!(l.as_str(), "" | "und" | "zxx") || l.trim_matches(['[', ']']) == "no language"
}

/// Letters of the scripts that break words with hyphens; Han, kana, Hangul, Arabic, Hebrew, Thai
/// and others never do.
fn hyphenates(c: char) -> bool {
    c.is_alphabetic()
        && matches!(c,
            'A'..='\u{024F}' | '\u{0370}'..='\u{058F}' | '\u{0900}'..='\u{0DFF}' | '\u{10A0}'..='\u{10FF}'
            | '\u{1C80}'..='\u{1CBF}' | '\u{1D00}'..='\u{1FFF}' | '\u{2C60}'..='\u{2D2F}' | '\u{2DE0}'..='\u{2DFF}'
            | '\u{A640}'..='\u{A69F}' | '\u{A720}'..='\u{A7FF}' | '\u{AB30}'..='\u{AB6F}' | '\u{FB00}'..='\u{FB17}'
            | '\u{FF21}'..='\u{FF5A}' | '\u{10780}'..='\u{107BF}' | '\u{1DF00}'..='\u{1DFFF}')
}

fn issue(language: &str, word: &str, item: Option<ItemId>) -> Issue {
    let word: String = word.chars().take(40).collect();
    let message = format!("No hyphenation for language “{language}”: text such as “{word}” is not hyphenated");
    Issue::new(Rule::Hyphenation, "hyphenationUnavailable", message, item, None)
}

/// One issue per language in [`Found`]: of a word whose issue `stays` keeps, in a frame if there is one.
pub(super) fn report(d: &Document, cache: &Cache, found: Found, stays: &dyn Fn(&mut Vec<Issue>), out: &mut Vec<Issue>) {
    for mut words in found.into_values() {
        words.sort_by_key(|w| (w.frame.is_none(), !w.certain));
        let mut issues: Vec<Issue> = words.iter().map(|w| issue(&w.language, &w.word, w.frame)).collect();
        if !words.first().is_some_and(|w| w.certain && w.frame.is_some()) {
            stays(&mut issues);
        }
        if let Some(mut issue) = issues.into_iter().next() {
            issue.page = issue.item.and_then(|id| super::shown_page(d, cache, ItemId(id)));
            out.push(issue);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::{Value, json};

    const GERMAN: &str = "donaudampfschiff und ein";

    /// The warnings for one text frame per `(language, text)`, each on the first page.
    fn warnings(frames: &[(&str, &str)], hyphenate: bool) -> Vec<Value> {
        warnings_with(frames, &json!({"hyphenate": hyphenate}))
    }

    /// As [`warnings`], with `para` as the paragraph settings.
    fn warnings_with(frames: &[(&str, &str)], para: &Value) -> Vec<Value> {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut ids = Vec::new();
        for (language, text) in frames {
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": text})).unwrap();
            s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
            s.execute("type.char", &json!({"attrs": {"language": language}})).unwrap();
            s.execute("type.para", para).unwrap();
            ids.push(r["id"].clone());
        }
        let report = s.execute("preflight.run", &json!({})).unwrap();
        let found: Vec<Value> = report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "hyphenationUnavailable").cloned().collect();
        for i in &found {
            assert!(ids.contains(&i["item"]), "{i}");
            assert_eq!(i["page"], 0);
        }
        found
    }

    #[test]
    fn a_language_without_patterns_is_named_with_its_text() {
        for language in ["$ID/German: 1901", "Klingon"] {
            let found = warnings(&[(language, GERMAN)], true);
            assert_eq!(found.len(), 1, "{language}");
            let message = found[0]["message"].as_str().unwrap();
            assert!(message.contains(language.trim_start_matches("$ID/")) && message.contains("donaudampfschiff"), "{message}");
        }
    }

    #[test]
    fn extended_latin_letters_count_towards_a_word() {
        // Latin Extended-D and Extended-C letters, which composition counts too.
        for text in ["\u{A733}\u{A733}\u{A733}\u{A733}\u{A733}\u{A733}", "ab\u{A733}\u{2C65}cd"] {
            let found = warnings(&[("Klingon", &format!("{text} und ein"))], true);
            assert_eq!(found.len(), 1, "{text}: {found:?}");
        }
    }

    #[test]
    fn each_language_is_reported_once_per_document() {
        let found = warnings(&[("German", GERMAN), ("German", GERMAN), ("Klingon", GERMAN)], true);
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn one_language_under_two_spellings_is_reported_once() {
        for pair in [["Russian", "ru"], ["Klingon", "klingon"]] {
            let found = warnings(&[(pair[0], GERMAN), (pair[1], GERMAN)], true);
            assert_eq!(found.len(), 1, "{pair:?}: {found:?}");
        }
    }

    #[test]
    fn a_note_whose_reference_is_hidden_is_not_quoted() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": "ein"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 3, "focus": 3})).unwrap();
        s.execute("footnote.insert", &json!({"text": GERMAN})).unwrap();
        s.execute("edit.selectAll", &json!({})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "German"}})).unwrap();
        s.execute("type.para", &json!({"hyphenate": true})).unwrap();
        let count = |s: &mut Session| {
            let report = s.execute("preflight.run", &json!({})).unwrap();
            report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "hyphenationUnavailable").count()
        };
        assert_eq!(count(&mut s), 1);
        let end = 3 + designcraft_doc::FOOTNOTE_REF.len_utf8();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 3, "focus": end})).unwrap();
        s.execute("condition.new", &json!({"name": "Hidden"})).unwrap();
        s.execute("condition.apply", &json!({"name": "Hidden"})).unwrap();
        s.execute("condition.options", &json!({"name": "Hidden", "visible": false})).unwrap();
        assert_eq!(count(&mut s), 0);
    }

    #[test]
    fn a_table_inside_a_hidden_note_is_not_quoted() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = |s: &mut Session, y: u32, text: &str| {
            let r = s.execute("frame.create", &json!({"rect": [72, y, 300, y + 100], "content": "text", "text": text})).unwrap();
            designcraft_doc::StoryId(r["story"].as_u64().unwrap())
        };
        // Only import puts a table in a footnote, so its parts are made in frames and moved there.
        let words = frame(&mut s, 400, GERMAN);
        let table = frame(&mut s, 520, "");
        s.execute("text.select", &json!({"story": table.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        let sid = frame(&mut s, 72, "ein");
        s.execute("text.select", &json!({"story": sid.0, "anchor": 3, "focus": 3})).unwrap();
        s.execute("footnote.insert", &json!({"text": "ein"})).unwrap();
        s.edit(|d, _| {
            let mut cell = d.story(words).unwrap().clone();
            cell.format_chars(0..cell.len(), |f| f.over.language = Some("German".into()));
            cell.paras[0].para.hyphenate = Some(true);
            cell.frames.clear();
            let held = d.story(table).unwrap().clone();
            let mut tables = held.tables.clone();
            for t in tables.values_mut() {
                let t = std::sync::Arc::make_mut(t);
                cell.id = t.cells[0].text.id;
                t.cells[0].text = cell.clone();
            }
            let note = &mut std::sync::Arc::make_mut(&mut d.story_mut(sid).unwrap().notes[0]).text;
            note.text = held.text.clone();
            note.paras = held.paras.clone();
            note.tables = tables;
            let words = d.story_mut(words).unwrap();
            words.delete(0..words.len());
            let table = d.story_mut(table).unwrap();
            table.tables.clear();
            table.delete(0..table.len());
            Ok(())
        })
        .unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 3, "focus": 3})).unwrap();
        let count = |s: &mut Session| {
            let report = s.execute("preflight.run", &json!({})).unwrap();
            report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "hyphenationUnavailable").count()
        };
        assert_eq!(count(&mut s), 1);
        let end = 3 + designcraft_doc::FOOTNOTE_REF.len_utf8();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 3, "focus": end})).unwrap();
        s.execute("condition.new", &json!({"name": "Hidden"})).unwrap();
        s.execute("condition.apply", &json!({"name": "Hidden"})).unwrap();
        s.execute("condition.options", &json!({"name": "Hidden", "visible": false})).unwrap();
        assert_eq!(count(&mut s), 0);
    }

    #[test]
    fn a_table_in_a_deleted_paragraph_is_not_quoted() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": "ein"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 3, "focus": 3})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        s.edit(|d, _| {
            let table = d.story_mut(sid).unwrap().tables.values_mut().next().unwrap();
            let cell = &mut std::sync::Arc::make_mut(table).cells[0].text;
            cell.insert(0, GERMAN);
            cell.format_chars(0..cell.len(), |f| f.over.language = Some("German".into()));
            cell.paras[0].para.hyphenate = Some(true);
            Ok(())
        })
        .unwrap();
        let count = |s: &mut Session| {
            let report = s.execute("preflight.run", &json!({})).unwrap();
            report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "hyphenationUnavailable").count()
        };
        assert_eq!(count(&mut s), 1);
        s.edit(|d, _| {
            let host = d.story_mut(sid).unwrap();
            host.format_chars(0..host.len(), |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
            Ok(())
        })
        .unwrap();
        assert_eq!(count(&mut s), 0);
    }

    #[test]
    fn text_with_patterns_or_no_language_is_silent() {
        for language in ["German: 2006 Reform", "English: USA", "$ID/[No Language]"] {
            assert!(warnings(&[(language, GERMAN)], true).is_empty(), "{language}");
        }
    }

    #[test]
    fn a_paragraph_with_hyphenate_off_is_silent() {
        assert!(warnings(&[("German", GERMAN)], false).is_empty());
    }

    #[test]
    fn words_the_paragraph_leaves_whole_are_silent() {
        // Too short, and capitalized (left whole by default).
        for text in ["ein hut", "Donaudampfschiff"] {
            assert!(warnings(&[("German", text)], true).is_empty(), "{text}");
        }
    }

    #[test]
    fn the_last_word_of_a_paragraph_is_left_whole_unless_allowed() {
        // A new document's paragraphs don't hyphenate their last word.
        assert!(warnings(&[("German", "ein donaudampfschiff")], true).is_empty());
        assert_eq!(warnings_with(&[("German", "ein donaudampfschiff")], &json!({"hyphenate": true, "hyphLastWord": true})).len(), 1);
    }

    #[test]
    fn the_example_is_a_word_with_room_for_a_break() {
        // "hallo" is long enough for the minimum word length, but with 3 characters kept at each end it has no break.
        let para = json!({"hyphenate": true, "hyphMinWord": 5, "hyphAfterFirst": 3, "hyphBeforeLast": 3});
        let found = warnings_with(&[("German", "hallo und donaudampfschiff ende")], &para);
        assert_eq!(found.len(), 1);
        let message = found[0]["message"].as_str().unwrap();
        assert!(message.contains("donaudampfschiff") && !message.contains("hallo"), "{message}");
    }

    #[test]
    fn hidden_text_does_not_make_a_paragraph_korean() {
        let visible = "donaudampfschiff und ein ende ";
        let hangul = "한국어문장입니다".repeat(4);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = format!("{visible}{hangul}");
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "German"}})).unwrap();
        s.execute("type.para", &json!({"hyphenate": true})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": visible.len(), "focus": text.len()})).unwrap();
        s.execute("condition.new", &json!({"name": "Hidden"})).unwrap();
        s.execute("condition.apply", &json!({"name": "Hidden"})).unwrap();
        let count = |s: &mut Session| {
            let report = s.execute("preflight.run", &json!({})).unwrap();
            report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "hyphenationUnavailable").count()
        };
        // Shown, the Hangul outweighs the German and the paragraph is set word by word.
        assert_eq!(count(&mut s), 0);
        s.execute("condition.options", &json!({"name": "Hidden", "visible": false})).unwrap();
        assert_eq!(count(&mut s), 1);
    }

    /// The hyphenation warnings (their messages) for German `text`, when the bytes `hidden` are
    /// switched off by a condition and `para` is the paragraph setting.
    fn messages_hiding(text: &str, hidden: std::ops::Range<usize>, para: &Value) -> Vec<String> {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "German"}})).unwrap();
        s.execute("type.para", para).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": hidden.start, "focus": hidden.end})).unwrap();
        s.execute("condition.new", &json!({"name": "Hidden"})).unwrap();
        s.execute("condition.apply", &json!({"name": "Hidden"})).unwrap();
        s.execute("condition.options", &json!({"name": "Hidden", "visible": false})).unwrap();
        let report = s.execute("preflight.run", &json!({})).unwrap();
        let issues = report["issues"].as_array().unwrap().iter();
        issues.filter(|i| i["kind"] == "hyphenationUnavailable").map(|i| i["message"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn hidden_text_ends_a_word() {
        // Composition hyphenates "dona" and "dampfschiff" apart, not "donadampfschiff".
        let messages = messages_hiding("donaXXXXdampfschiff und ein", 4..8, &json!({"hyphenate": true}));
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains("“dampfschiff”"), "{messages:?}");
        // Neither half is long enough, whether letters or a soft hyphen are hidden between them.
        for (text, hidden) in [("abcXXXXdef und", 3..7), ("abc\u{AD}def und", 3..5)] {
            let messages = messages_hiding(text, hidden, &json!({"hyphenate": true}));
            assert!(messages.is_empty(), "{text:?}: {messages:?}");
        }
    }

    #[test]
    fn a_hidden_word_is_not_a_word_boundary() {
        // Shown, the text is "ein wortlang und ein": the hidden word is no part of the one after it.
        let messages = messages_hiding("ein verborgenwortlang und ein", 4..13, &json!({"hyphenate": true}));
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains("wortlang") && !messages[0].contains("verborgen"), "{messages:?}");
    }

    #[test]
    fn a_hidden_word_after_the_last_shown_word_does_not_free_it() {
        let text = "ein donaudampfschiff verstecktwort";
        let hidden = text.find(" verstecktwort").unwrap()..text.len();
        // The last word shown is left whole, as it would be with nothing hidden after it.
        assert!(messages_hiding(text, hidden.clone(), &json!({"hyphenate": true})).is_empty());
        let allowed = messages_hiding(text, hidden, &json!({"hyphenate": true, "hyphLastWord": true}));
        assert!(allowed.len() == 1 && allowed[0].contains("donaudampfschiff") && !allowed[0].contains("versteckt"), "{allowed:?}");
    }

    #[test]
    fn an_apostrophe_is_part_of_its_word() {
        let found = warnings(&[("Ukrainian", "комп'ютер і все")], true);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0]["message"].as_str().unwrap().contains("комп'ютер"), "{found:?}");
    }

    #[test]
    fn what_is_not_a_letter_ends_a_word() {
        // An ellipsis, an index marker and non-breaking hyphens: no part is long enough.
        for text in ["abc…def und", "abc\u{E00D}def und", "ab\u{2011}cd\u{2011}ef und"] {
            assert!(warnings(&[("German", text)], true).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn a_discretionary_hyphen_at_either_end_of_a_word_leaves_it_alone() {
        for text in ["\u{AD}donaudampfschiff und ein", "donaudampfschiff\u{AD} und ein"] {
            assert!(warnings(&[("German", text)], true).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn each_break_limit_keeps_at_least_one_letter() {
        // Five letters kept after the break and at least one before it: "abcde" has no break.
        let para = json!({"hyphenate": true, "hyphMinWord": 5, "hyphAfterFirst": 0, "hyphBeforeLast": 5});
        assert!(warnings_with(&[("German", "abcde und")], &para).is_empty());
    }

    #[test]
    fn hidden_spaces_still_separate_words() {
        // Hides " XXXX ".
        let messages = messages_hiding("abc XXXX def und", 3..9, &json!({"hyphenate": true}));
        assert!(messages.is_empty(), "{messages:?}");
    }

    /// The number of hyphenation warnings for German `text` with `attrs` on the bytes `part`.
    fn count_with(text: &str, part: std::ops::Range<usize>, attrs: &Value) -> usize {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "German"}})).unwrap();
        s.execute("type.para", &json!({"hyphenate": true})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": part.start, "focus": part.end})).unwrap();
        s.execute("type.char", &json!({"attrs": attrs})).unwrap();
        let report = s.execute("preflight.run", &json!({})).unwrap();
        report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "hyphenationUnavailable").count()
    }

    #[test]
    fn a_leading_apostrophe_gives_the_word_its_language() {
        let text = "'donaudampfschiff und ein";
        let english = json!({"language": "English: USA"});
        assert_eq!(count_with(text, 0..1, &english), 0);
        assert_eq!(count_with(text, 1..text.len(), &english), 1);
    }

    #[test]
    fn hidden_text_does_not_change_what_is_an_address() {
        // The story reads "donaudampfschiffX.de", which stays whole.
        let messages = messages_hiding("donaudampfschiffX.de und ein", 16..18, &json!({"hyphenate": true}));
        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn no_break_ends_a_word_where_it_starts_and_stops() {
        let text = "donaudampfschiff und ein";
        let no_break = json!({"noBreak": true});
        // Only "don" is left to hyphenate.
        assert_eq!(count_with(text, 3..16, &no_break), 0);
        // "dampfschiff" is left to hyphenate.
        assert_eq!(count_with(text, 0..5, &no_break), 1);
    }

    #[test]
    fn ranges_that_do_not_fit_the_text_are_survived() {
        let text = "ünd donaudampfschiff und ein\n\ndonaudampfschiff und ein";
        for (first, second) in [(4, 3), (text.len(), 1000), (0, text.len())] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": text})).unwrap();
            s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
            s.execute("type.char", &json!({"attrs": {"language": "German"}})).unwrap();
            s.execute("type.para", &json!({"hyphenate": true})).unwrap();
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            for story in d.stories.values_mut() {
                let story = std::sync::Arc::make_mut(story);
                // Runs that stop short of the text, or reach past its end.
                let run = story.chars[0].clone();
                story.chars = vec![designcraft_doc::CharRun { len: first, ..run.clone() }, designcraft_doc::CharRun { len: second, ..run }];
            }
            s.execute("preflight.run", &json!({})).unwrap();
        }
    }

    #[test]
    fn paragraph_and_run_ranges_outside_the_story_name_no_word() {
        use designcraft_doc::{CharProps, ParaProps, Story, StoryId};
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let text = "donaudampfschiff und ein donaudampfschiff und ein";
        let mut story = Story::new(StoryId(1));
        story.text = text.into();
        story.chars[0].len = text.len();
        let (props, para) = (CharProps { language: "Klingon".into(), ..Default::default() }, ParaProps { hyphenate: true, ..Default::default() });
        let (end, past, (high, low)) = (text.len(), usize::MAX, (3, 1));
        // Paragraphs and runs that are empty, upside down, past the text or at the edge of `usize`.
        let spans = [0..0, high..low, end..end, end..past, past..past, past - 4..past, 0..past, 5..end];
        for paragraph in &spans {
            for run in &spans {
                let mut found = super::Found::new();
                let words = super::StoryText::new(&d, &story);
                super::Paragraph::new(paragraph, &para, &props).check(&mut found, true, &words, &props, run.clone(), &mut |_| vec![None]);
                // Only a run that starts in the text can have a word.
                if run.start >= end || paragraph.start >= end {
                    assert!(found.is_empty(), "{paragraph:?} {run:?} {found:?}");
                }
            }
        }
    }

    #[test]
    fn scripts_that_do_not_hyphenate_are_silent() {
        for (language, text) in
            [("Japanese", "日本語の文章です日本語の文章です"), ("Arabic", "العربية العربية"), ("Korean", "한국어문장입니다 한국어문장입니다")]
        {
            assert!(warnings(&[(language, text)], true).is_empty(), "{language}");
        }
    }
}
