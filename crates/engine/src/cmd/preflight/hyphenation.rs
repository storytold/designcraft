//! Paragraphs with Hyphenate on whose text is in a language with no bundled hyphenation.

use std::collections::BTreeMap;
use std::ops::Range;

use designcraft_compose::{Cache, hyphen};
use designcraft_doc::{Document, ItemId, ParaProps, Story};

use super::{Issue, white_overprint};

/// One word left unhyphenated, by language and the frame that shows it (`None`: a note's, a
/// cell's or an unplaced story, which has no frame of its own).
pub(super) type Found = BTreeMap<(String, Option<ItemId>), String>;

pub(super) fn scan(d: &Document, cache: &Cache, story: &Story, found: &mut Found) {
    let ranges = story.para_ranges();
    let mut shown = None;
    for (pf, range) in story.paras.iter().zip(ranges) {
        let (para, base) = d.styles.resolve_para(pf);
        if !para.hyphenate {
            continue;
        }
        let Some(text) = story.text.get(range.clone()) else { continue };
        // Korean is set word by word, whatever its language says.
        let mut korean = None;
        for (run, f) in story.runs().filter(|(run, _)| run.start < range.end && run.end > range.start) {
            let props = d.styles.resolve_char(&base, f);
            let language = props.language.trim();
            let language = language.strip_prefix("$ID/").unwrap_or(language);
            if props.no_break || is_no_language(language) || hyphen::Lang::for_language(&props.language).is_some() {
                continue;
            }
            if *korean.get_or_insert_with(|| hyphen::korean_paragraph(text.char_indices().map(|(i, c)| (range.start + i, c, false)))) {
                break;
            }
            let part = run.start.max(range.start)..run.end.min(range.end);
            let Some((at, word)) = first_word(&story.text, &range, &part, &para) else { continue };
            let shown = shown.get_or_insert_with(|| white_overprint::frame_ranges(cache, d, story));
            for frame in white_overprint::frames_showing(story, shown, at..at + word.len()) {
                found.entry((language.to_string(), frame)).or_insert_with(|| word.to_string());
            }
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

/// The first word starting in `part` that the paragraph's settings would let hyphenation break.
fn first_word<'a>(story: &'a str, para: &Range<usize>, part: &Range<usize>, pp: &ParaProps) -> Option<(usize, &'a str)> {
    let text = story.get(para.clone())?;
    text.split(char::is_whitespace)
        .filter(|token| !hyphen::keep_whole(token))
        .flat_map(|token| token.split(|c: char| c.is_ascii_punctuation() || c.is_ascii_digit() || matches!(c, '–' | '—')))
        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()))
        .map(|w| (para.start + (w.as_ptr() as usize - text.as_ptr() as usize), w))
        .filter(|(at, _)| part.contains(at))
        .find(|(_, w)| {
            !w.contains('\u{00AD}')
                && (pp.hyph_capitalized || !w.starts_with(char::is_uppercase))
                && w.chars().filter(|&c| hyphenates(c)).count() >= (pp.hyph_min_word as usize).max(2)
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

/// One issue per language and frame found by [`scan`].
pub(super) fn report(d: &Document, found: Found, out: &mut Vec<super::Issue>) {
    for ((language, item), word) in found {
        let page = item.and_then(|id| d.find(id).zip(d.item(id))).and_then(|(loc, it)| super::page_of(d, loc.spread, it, d.parent_xf(&loc)));
        out.push(issue(&language, &word, item.map(|i| i.0), page));
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::{Value, json};

    fn warnings(language: &str, text: &str, hyphenate: bool) -> Vec<Value> {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": language}})).unwrap();
        s.execute("type.para", &json!({"hyphenate": hyphenate})).unwrap();
        let report = s.execute("preflight.run", &json!({})).unwrap();
        let found: Vec<Value> = report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "hyphenationUnavailable").cloned().collect();
        for i in &found {
            assert_eq!(i["item"], r["id"]);
            assert_eq!(i["page"], 0);
        }
        found
    }

    #[test]
    fn a_language_without_patterns_is_named_with_its_text() {
        for language in ["German", "German: Traditional", "$ID/German: 1901", "Klingon"] {
            let found = warnings(language, "ein donaudampfschiff", true);
            assert_eq!(found.len(), 1, "{language}");
            let message = found[0]["message"].as_str().unwrap();
            assert!(message.contains(language.trim_start_matches("$ID/")) && message.contains("donaudampfschiff"), "{message}");
        }
    }

    #[test]
    fn nothing_to_hyphenate_is_not_reported() {
        let latin = "ein donaudampfschiff";
        for language in ["German: 2006 Reform", "French", "English: USA", "[No Language]", "$ID/[No Language]"] {
            assert!(warnings(language, latin, true).is_empty(), "{language}");
        }
        assert!(warnings("German", latin, false).is_empty());
        assert!(warnings("German", "ein hut", true).is_empty());
        // Capitalized words are left whole by default.
        assert!(warnings("German", "Donaudampfschiff", true).is_empty());
        assert!(warnings("Japanese", "日本語の文章です日本語の文章です", true).is_empty());
        assert!(warnings("Chinese: Simplified", "这是一个很长的中文句子", true).is_empty());
        assert!(warnings("Arabic", "العربية العربية", true).is_empty());
        assert!(warnings("Korean", "한국어문장입니다 한국어문장입니다", true).is_empty());
    }
}
