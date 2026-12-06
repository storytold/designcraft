//! Paragraphs with Hyphenate on whose text is in a language with no bundled hyphenation.

use std::collections::BTreeMap;
use std::ops::Range;

use designcraft_compose::hyphen;
use designcraft_doc::{CharProps, Document, ItemId, ParaProps, Story};

use super::Issue;

/// By language without patterns: the first word found unhyphenated and the frame that shows it
/// (`None`: a note's, a cell's or an unplaced story, which has no frame of its own).
pub(super) type Found = BTreeMap<String, (Option<ItemId>, String)>;

/// A paragraph with Hyphenate on, whose runs are checked one by one.
pub(super) struct Paragraph<'a> {
    range: &'a Range<usize>,
    props: &'a ParaProps,
    /// Asked at the first run without patterns.
    korean: Option<bool>,
    /// The parts of the paragraph that conditional text hides: not set, so not a word to report
    /// and not a vote in the Korean test.
    hidden: Vec<Range<usize>>,
}

impl<'a> Paragraph<'a> {
    pub(super) fn new(range: &'a Range<usize>, props: &'a ParaProps, hidden: Vec<Range<usize>>) -> Self {
        Self { range, props, korean: None, hidden }
    }

    /// Records the language of `run` (the part of a run inside this paragraph) if it has no
    /// patterns and a word that would otherwise be hyphenated. `frames` names the frames that
    /// show some bytes of `story`.
    pub(super) fn check(
        &mut self,
        found: &mut Found,
        story: &Story,
        props: &CharProps,
        run: Range<usize>,
        frames: &mut dyn FnMut(Range<usize>) -> Vec<Option<ItemId>>,
    ) {
        let language = props.language.trim();
        let language = language.strip_prefix("$ID/").unwrap_or(language);
        // One occurrence per language is enough; one with no frame to go to is replaced by one with.
        let done = found.get(language).is_some_and(|(frame, _)| frame.is_some() || story.frames.is_empty());
        if done || props.no_break || is_no_language(language) || hyphen::Lang::for_language(&props.language).is_some() {
            return;
        }
        if self.hidden.iter().any(|h| h.start < run.end && run.start < h.end) {
            return;
        }
        let range = self.range;
        let Some(text) = story.text.get(range.clone()) else { return };
        // Korean is set word by word, whatever its language says. Hidden text takes no part.
        let hidden = &self.hidden;
        if *self.korean.get_or_insert_with(|| {
            hyphen::korean_paragraph(text.char_indices().map(|(i, c)| (range.start + i, c, hidden.iter().any(|h| h.contains(&(range.start + i))))))
        }) {
            return;
        }
        let Some((at, word)) = first_word(&story.text, range, &run, self.props) else { return };
        // Overset text is in no frame.
        if let Some(&frame) = frames(at..at + word.len()).first() {
            found.insert(language.to_string(), (frame, word.to_string()));
        }
    }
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

/// Whether conditional text hides `props`' text: every condition on it is switched off.
pub(super) fn is_hidden(d: &Document, props: &CharProps) -> bool {
    !props.conditions.is_empty() && props.conditions.iter().all(|c| d.conditions.iter().any(|x| x.name == *c && !x.visible))
}

/// The first word starting in `part` that the paragraph's settings would let hyphenation break.
fn first_word<'a>(story: &'a str, para: &Range<usize>, part: &Range<usize>, pp: &ParaProps) -> Option<(usize, &'a str)> {
    let text = story.get(para.clone())?;
    // Only the tokens `part` touches, so a paragraph of many runs is read once, not once per run.
    let (from, to) = (part.start.checked_sub(para.start)?, part.end.checked_sub(para.start)?);
    let start = text.get(..from)?.rfind(char::is_whitespace).map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    let end = text.get(to..)?.find(char::is_whitespace).map_or(text.len(), |i| to + i);
    let window = text.get(start..end)?;
    let min = (pp.hyph_min_word as usize).max(2).max((pp.hyph_after_first + pp.hyph_before_last) as usize);
    window
        .split(char::is_whitespace)
        .filter(|token| !hyphen::keep_whole(token))
        .flat_map(|token| token.split(|c: char| c.is_ascii_punctuation() || c.is_ascii_digit() || matches!(c, '–' | '—')))
        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()))
        .map(|w| (para.start + start + (w.as_ptr() as usize - window.as_ptr() as usize), w))
        .filter(|(at, _)| part.contains(at))
        .find(|&(at, w)| {
            !w.contains('\u{00AD}')
                && (pp.hyph_capitalized || !w.starts_with(char::is_uppercase))
                && w.chars().filter(|&c| hyphenates(c)).count() >= min
                // The paragraph's last word is left whole unless the paragraph allows it.
                && (pp.hyph_last_word || text.get(at - para.start + w.len()..).is_some_and(|rest| rest.chars().any(char::is_alphabetic)))
        })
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

    #[test]
    fn scripts_that_do_not_hyphenate_are_silent() {
        for (language, text) in
            [("Japanese", "日本語の文章です日本語の文章です"), ("Arabic", "العربية العربية"), ("Korean", "한국어문장입니다 한국어문장입니다")]
        {
            assert!(warnings(&[(language, text)], true).is_empty(), "{language}");
        }
    }
}
