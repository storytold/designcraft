//! Paragraphs with Hyphenate on whose text is in a language with no bundled hyphenation.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::ops::Range;

use designcraft_compose::hyphen;
use designcraft_compose::shape::HIDDEN;
use designcraft_doc::{CharProps, Document, ItemId, ParaProps, Story};
use unicode_segmentation::UnicodeSegmentation;

use super::Issue;

/// By language without patterns: the first word found unhyphenated and the frame that shows it
/// (`None`: a note's, a cell's or an unplaced story, which has no frame of its own).
pub(super) type Found = BTreeMap<String, (Option<ItemId>, String)>;

/// A story with the byte ranges of it that composition shows (conditional text that is switched
/// off is not set). Taken once per story, and only when a run asks for them.
pub(super) struct StoryText<'a> {
    d: &'a Document,
    story: &'a Story,
    shown: OnceCell<Vec<Range<usize>>>,
}

impl<'a> StoryText<'a> {
    pub(super) fn new(d: &'a Document, story: &'a Story) -> Self {
        Self { d, story, shown: OnceCell::new() }
    }

    fn shown(&self) -> &[Range<usize>] {
        self.shown.get_or_init(|| self.d.visible_spans(self.story))
    }
}

/// A paragraph with Hyphenate on, whose runs are checked one by one.
pub(super) struct Paragraph<'a> {
    range: &'a Range<usize>,
    props: &'a ParaProps,
    /// Built at the first run without patterns, so a document in languages with patterns pays nothing.
    scan: Option<Scan>,
}

impl<'a> Paragraph<'a> {
    pub(super) fn new(range: &'a Range<usize>, props: &'a ParaProps) -> Self {
        Self { range, props, scan: None }
    }

    /// Records the language of `run` (the part of a run inside this paragraph) if it has no
    /// patterns and a word that would otherwise be hyphenated. `frames` names the frames that
    /// show some bytes of the story.
    pub(super) fn check(
        &mut self,
        found: &mut Found,
        text: &StoryText,
        props: &CharProps,
        run: Range<usize>,
        frames: &mut dyn FnMut(Range<usize>) -> Vec<Option<ItemId>>,
    ) {
        let language = props.language.trim();
        let language = language.strip_prefix("$ID/").unwrap_or(language);
        // One occurrence per language is enough; one with no frame to go to is replaced by one with.
        let done = found.get(language).is_some_and(|(frame, _)| frame.is_some() || text.story.frames.is_empty());
        if done || props.no_break || is_no_language(language) || hyphen::Lang::for_language(&props.language).is_some() {
            return;
        }
        let (range, para) = (self.range, self.props);
        let scan = self.scan.get_or_insert_with(|| Scan::new(text, range, para));
        let Some(word) = scan.first_starting_in(&run) else { return };
        let Some(shown) = scan.text.get(word.text.clone()) else { return };
        // Overset text is in no frame.
        if let Some(&frame) = frames(word.source.clone()).first() {
            found.insert(language.to_string(), (frame, shown.to_string()));
        }
    }
}

/// A word hyphenation could break: where it is in the shown text and in the story.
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
    fn new(text: &StoryText, range: &Range<usize>, pp: &ParaProps) -> Self {
        let (shown, pieces) = shown_text(text.story, text.shown(), range);
        // Korean is set word by word, whatever its language says. Hidden text takes no part.
        let korean = hyphen::korean_paragraph(shown.char_indices().map(|(i, c)| (i, c, false)));
        let words = if korean { Vec::new() } else { breakable_words(&shown, &pieces, pp) };
        Self { text: shown, words }
    }

    /// The first word that starts inside `run` (a byte range of the story).
    fn first_starting_in(&self, run: &Range<usize>) -> Option<&Word> {
        let at = self.words.partition_point(|w| w.source.start < run.start);
        self.words.get(at).filter(|w| w.source.start < run.end)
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
fn breakable_words(shown: &str, pieces: &[Piece], pp: &ParaProps) -> Vec<Word> {
    // As composition counts: at least one letter stays on each side of a break.
    let ends = (pp.hyph_after_first.max(1) as usize).saturating_add(pp.hyph_before_last.max(1) as usize);
    let min = (pp.hyph_min_word as usize).max(2).max(ends);
    // Where the last letter of the paragraph is.
    let last_letter = shown.char_indices().rev().find(|&(_, c)| hyphen::is_letter(c)).map(|(i, _)| i);
    words(shown)
        // The paragraph's last word is left whole unless the paragraph allows it.
        .filter(|(at, w)| pp.hyph_last_word || last_letter.is_some_and(|l| l >= at.saturating_add(w.len())))
        .filter_map(|(at, w)| {
            // Capitals and length are judged without the apostrophes around a word.
            let apostrophe = |c: char| matches!(c, '\'' | '’');
            let trimmed = w.trim_start_matches(apostrophe);
            let at = at.checked_add(w.len().saturating_sub(trimmed.len()))?;
            let w = trimmed.trim_end_matches(apostrophe);
            let breakable = (pp.hyph_capitalized || !w.starts_with(char::is_uppercase)) && w.chars().filter(|&c| hyphenates(c)).count() >= min;
            let end = at.checked_add(w.len())?;
            let last = w.chars().next_back().filter(|_| breakable)?;
            let source_end = source_of(pieces, end.checked_sub(last.len_utf8())?)?.checked_add(last.len_utf8())?;
            Some(Word { text: at..end, source: source_of(pieces, at)?..source_end })
        })
        .collect()
}

/// The words of `text` that composition would hyphenate by its language, with their offsets: those
/// of [`hyphen::word_end`], outside tokens kept whole and without a discretionary hyphen.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    split_offsets(text, char::is_whitespace)
        .filter(|(_, token)| !hyphen::keep_whole(token))
        .flat_map(|(token_at, token)| words_in(token).into_iter().filter_map(move |(at, w)| Some((token_at.checked_add(at)?, w))))
}

/// [`words`] of one token.
fn words_in(token: &str) -> Vec<(usize, &str)> {
    // Each character with its offset and whether it continues the cluster before it.
    let chars: Vec<(usize, char, bool)> =
        token.grapheme_indices(true).flat_map(|(at, cluster)| cluster.char_indices().map(move |(i, c)| (at.saturating_add(i), c, i > 0))).collect();
    let item = |k: usize| chars.get(k).map(|&(_, c, continues)| (c, continues, false));
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let Some(j) = hyphen::word_end(i, item) else {
            i = i.saturating_add(1);
            continue;
        };
        let end = chars.get(j).map_or(token.len(), |c| c.0);
        if !hyphen::discretionary(i, j, item)
            && let Some((&(at, ..), word)) = chars.get(i).and_then(|c| Some((c, token.get(c.0..end)?)))
        {
            out.push((at, word));
        }
        i = j;
    }
    out
}

/// [`str::split`] by `is_break`, with the offset of each part.
fn split_offsets(text: &str, is_break: impl Fn(char) -> bool) -> impl Iterator<Item = (usize, &str)> {
    let (mut start, mut chars, mut done) = (0, text.char_indices(), false);
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        for (i, c) in chars.by_ref() {
            if is_break(c) {
                let part = (start, text.get(start..i).unwrap_or_default());
                start = i.saturating_add(c.len_utf8());
                return Some(part);
            }
        }
        done = true;
        Some((start, text.get(start..).unwrap_or_default()))
    })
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
            | '\u{1C90}'..='\u{1CBF}' | '\u{1E00}'..='\u{1FFF}' | '\u{2D00}'..='\u{2D2F}')
}

pub(super) fn issue(language: &str, word: &str, item: Option<u64>, page: Option<usize>) -> Issue {
    let word: String = word.chars().take(40).collect();
    Issue {
        severity: "warning",
        kind: "hyphenationUnavailable",
        message: format!("No hyphenation for language “{language}”: text such as “{word}” is not hyphenated"),
        item,
        page,
    }
}

/// One issue per language in [`Found`].
pub(super) fn report(d: &Document, found: Found, out: &mut Vec<Issue>) {
    for (language, (item, word)) in found {
        let page = item.and_then(|id| d.find(id).zip(d.item(id))).and_then(|(loc, it)| super::page_of(d, loc.spread, it, d.parent_xf(&loc)));
        out.push(issue(&language, &word, item.map(|i| i.0), page));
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
    fn each_language_is_reported_once_per_document() {
        let found = warnings(&[("German", GERMAN), ("German", GERMAN), ("Klingon", GERMAN)], true);
        assert_eq!(found.len(), 2, "{found:?}");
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
                super::Paragraph::new(paragraph, &para).check(&mut found, &words, &props, run.clone(), &mut |_| vec![None]);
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
