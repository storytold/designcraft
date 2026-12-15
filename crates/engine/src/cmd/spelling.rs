//! Edit → Spelling, over the shared proofing engine (`craft-proof`): each text run is checked in
//! its own language, with that language's dictionary, plus the document's user dictionary.
//! All findings address the original story bytes, including across formatting runs.

use std::ops::Range;

/// Changes whenever Ignore All, the dictionaries folder or an installed dictionary changes what
/// is misspelled, so cached marks can be dropped.
pub use craft_proof::dictionary_generation;
use craft_proof::{IssueKind, ProofLang};
use designcraft_doc::StoryId;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "spelling.check", "Check Spelling…", ["Edit", "Spelling"], Some("Cmd+I"),
            "{story?, suggestions?: true} → [{story, start, end, word, suggestions, kind, message, language}]", has_doc, check),
        cmd!(query "spelling.at", "Spelling at Caret", [], None,
            "{story, at} → {language, tag, checked, issue}: the language of the run at byte offset `at`, whether it has a dictionary, and the misspelling around `at` with its suggestions, or null; null for generated text", has_doc, issue_at),
        cmd!(query "spelling.status", "Spelling Dictionaries", [], None,
            "{} → {languages: [{language, tag, checked}]} for the languages the document's text uses; text in an unchecked language has no marks, which doesn't mean it is correct", has_doc, status),
        cmd!(
            "spelling.ignoreWord",
            "Ignore All",
            [],
            None,
            "{word} — ignore the word everywhere until the app closes (not saved in the document)",
            has_doc,
            |_, p| {
                let word = str_param(p, "word").map(str::trim).filter(|w| !w.is_empty()).ok_or_else(|| bad("spelling.ignoreWord", "missing word"))?;
                craft_proof::ignore_word(word);
                Ok(Value::Null)
            }
        ),
        cmd!(
            "hyphenation.addException",
            "Add Hyphenation Exception",
            ["Edit", "Spelling", "User Dictionary"],
            None,
            "{word: \"ex~am~ple\" (breaks only at ~) or a word with no ~ (never hyphenated)}",
            has_doc,
            |s, p| {
                let w = str_param(p, "word")
                    .map(str::trim)
                    .filter(|w| !w.replace('~', "").is_empty())
                    .ok_or_else(|| bad("hyphenation.addException", "missing word"))?
                    .to_string();
                let plain = w.replace('~', "").to_lowercase();
                s.edit(|d, _| {
                    d.hyphenation_exceptions.retain(|e| e.replace('~', "").to_lowercase() != plain);
                    d.hyphenation_exceptions.push(w.clone());
                    Ok(Value::Null)
                })
            }
        ),
        cmd!("hyphenation.removeException", "Remove Hyphenation Exception", [], None, "{word} (with or without ~)", has_doc, |s, p| {
            let plain = str_param(p, "word").unwrap_or("").replace('~', "").to_lowercase();
            s.edit(|d, _| {
                d.hyphenation_exceptions.retain(|e| e.replace('~', "").to_lowercase() != plain);
                Ok(Value::Null)
            })
        }),
        cmd!(query "hyphenation.list", "Hyphenation Exceptions", [], None, "{} → [word]", has_doc, |s, _| Ok(serde_json::to_value(&s.doc()?.doc.hyphenation_exceptions).unwrap_or_default())),
        cmd!("spelling.setWords", "User Dictionary", [], None, "{words: [word]} — replace the document's user dictionary", has_doc, |s, p| {
            let mut words: Vec<String> = p
                .get("words")
                .and_then(Value::as_array)
                .ok_or_else(|| bad("spelling.setWords", "`words` required"))?
                .iter()
                .filter_map(Value::as_str)
                .map(|w| w.trim().to_lowercase())
                .filter(|w| !w.is_empty())
                .collect();
            words.sort();
            words.dedup();
            s.edit(|d, _| {
                d.user_words = words.clone();
                Ok(json!({"words": words.len()}))
            })
        }),
        cmd!(query "spelling.words", "User Dictionary Words", [], None, "{} → [word]", has_doc, |s, _| Ok(json!(s.doc()?.doc.user_words))),
        cmd!("spelling.addWord", "Add to Dictionary", ["Edit", "Spelling"], None, "{word}", has_doc, |s, p| {
            let w = str_param(p, "word").ok_or_else(|| bad("spelling.addWord", "missing word"))?.to_lowercase();
            s.edit(|d, _| {
                if !d.user_words.contains(&w) {
                    d.user_words.push(w.clone());
                }
                Ok(Value::Null)
            })
        }),
        cmd!("spelling.change", "Change", [], None, "{story, start, end, to}", has_doc, |s, p| {
            let sid = StoryId(p.get("story").and_then(Value::as_u64).ok_or_else(|| bad("spelling.change", "missing story"))?);
            let offset = |key| {
                p.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| bad("spelling.change", "start and end must be byte offsets"))
            };
            let (a, b) = (offset("start")?, offset("end")?);
            let to = str_param(p, "to").unwrap_or("").to_string();
            s.edit(|d, sel| {
                if generated(d, sid) {
                    return Err(bad("spelling.change", "generated text is rebuilt from its source: correct it there"));
                }
                let st = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
                if a > b || st.text.get(a..b).is_none() {
                    return Err(bad("spelling.change", "range must address original UTF-8 character boundaries"));
                }
                st.replace(a..b, &to);
                d.adjust_text_ranges(sid, a..b, to.len());
                // The selection follows the text: a selected word stays selected at its new length.
                let end = a + to.len();
                let follow = |pos: usize| {
                    if pos <= a {
                        pos
                    } else if pos >= b {
                        pos - b + end
                    } else {
                        end
                    }
                };
                if let Some(t) = sel.text.as_mut().filter(|t| t.story == sid && t.cell.is_none()) {
                    t.anchor = follow(t.anchor);
                    t.focus = follow(t.focus);
                }
                Ok(Value::Null)
            })
        }),
    ]
}

/// A misspelled word; `range` addresses the story's own UTF-8 bytes.
#[derive(Clone, Debug)]
pub struct ProofIssue {
    pub range: Range<usize>,
    pub message: String,
    /// The language's tag (`en`, `fr-fr`, …): suggestions come from its dictionary.
    pub language: String,
    pub suggestions: Vec<String>,
}

/// The language proofing checks a run in. A language it doesn't know, or No Language, is
/// [`ProofLang::Other`]: no marks.
fn proof_language(language: &str) -> ProofLang {
    let name = language.trim().trim_start_matches("$ID/");
    match designcraft_doc::language_tag(name) {
        Some(tag) => ProofLang::from_tag(Some(tag)),
        // No tag means English to craft-proof; for a name it means [No Language] or an unknown one.
        None if designcraft_compose::is_english(name) => ProofLang::En,
        None => ProofLang::Other,
    }
}

/// Is text in `language` (a document language name) checked: does it have a dictionary?
/// No Language and languages proofing doesn't know are never checked.
pub fn language_checked(language: &str) -> bool {
    let lang = proof_language(language);
    lang != ProofLang::Other && lang.is_proofed()
}

/// Character runs intersected with paragraphs (one run can span paragraphs with different base
/// languages), each with `f` of its resolved language name. Formatting boundaries do not become
/// word boundaries.
fn language_spans_with<T>(
    doc: &designcraft_doc::Document,
    story: &designcraft_doc::Story,
    paragraphs: impl IntoIterator<Item = (usize, Range<usize>)>,
    f: impl Fn(&str) -> T,
) -> Vec<(Range<usize>, T)> {
    let mut runs = story.runs().peekable();
    let mut spans = Vec::new();
    for (pi, para) in paragraphs {
        let Some(format) = story.paras.get(pi) else { continue };
        let base = doc.styles.resolve_para(format).1;
        while runs.peek().is_some_and(|(r, _)| r.end <= para.start) {
            runs.next();
        }
        while let Some((run, format)) = runs.peek() {
            if run.start >= para.end {
                break;
            }
            let range = run.start.max(para.start)..run.end.min(para.end);
            if range.start < range.end {
                spans.push((range, f(&doc.styles.resolve_char(&base, format).language)));
            }
            if run.end > para.end {
                break;
            }
            runs.next();
        }
    }
    spans
}

fn language_spans(
    doc: &designcraft_doc::Document,
    story: &designcraft_doc::Story,
    paragraphs: impl IntoIterator<Item = (usize, Range<usize>)>,
) -> Vec<(Range<usize>, ProofLang)> {
    language_spans_with(doc, story, paragraphs, proof_language)
}

/// A paragraph's misspellings from the shared proofing, at story offsets, each word in its own
/// run's language. The document's user dictionary counts.
fn paragraph_issues(
    story: &designcraft_doc::Story,
    user: &[String],
    suggestions: bool,
    paragraph: Range<usize>,
    spans: &[(Range<usize>, ProofLang)],
) -> Vec<ProofIssue> {
    let Some(text) = story.text.get(paragraph.clone()) else { return Vec::new() };
    let local: Vec<_> = spans
        .iter()
        .filter(|(r, _)| r.start < paragraph.end && r.end > paragraph.start)
        .map(|(r, l)| (r.start.max(paragraph.start) - paragraph.start..r.end.min(paragraph.end) - paragraph.start, *l))
        .collect();
    // As `spelling.addWord` stores a word: lowercase, whatever the script. Either apostrophe.
    let fold = |word: &str| word.to_lowercase().replace('’', "'");
    let known = |word: &str| {
        let word = fold(word);
        user.iter().any(|w| fold(w) == word)
    };
    craft_proof::check_text_with(text, &local, &craft_proof::Options::default(), false, false)
        .into_iter()
        .filter(|issue| issue.kind == IssueKind::Spelling)
        .filter_map(|issue| {
            let word = text.get(issue.start..issue.end).filter(|word| !known(word))?;
            Some(ProofIssue {
                range: paragraph.start + issue.start..paragraph.start + issue.end,
                message: issue.message,
                language: issue.lang.tag().into_owned(),
                suggestions: if suggestions { craft_proof::suggest_in(word, MAX_SUGGESTIONS, issue.lang) } else { Vec::new() },
            })
        })
        .collect()
}

/// Most suggestions offered for one word.
const MAX_SUGGESTIONS: usize = 6;

/// A story's misspellings, paragraph by paragraph. Pass false for `suggestions` for marks
/// only, which skips the edit-distance search.
pub fn proof_issues(doc: &designcraft_doc::Document, story: &designcraft_doc::Story, user: &[String], suggestions: bool) -> Vec<ProofIssue> {
    let paragraphs = story.para_ranges();
    let spans = language_spans(doc, story, paragraphs.iter().cloned().enumerate());
    let mut out: Vec<_> = paragraphs.into_iter().flat_map(|paragraph| paragraph_issues(story, user, suggestions, paragraph, &spans)).collect();
    out.sort_by_key(|issue| (issue.range.start, issue.range.end));
    out
}

/// Misspelled words of a story, as byte ranges; the user dictionary counts. Text in a language
/// without a dictionary has none: `spelling.status` tells unchecked text from correct text.
pub fn misspellings(doc: &designcraft_doc::Document, story: &designcraft_doc::Story, user: &[String]) -> Vec<Range<usize>> {
    proof_issues(doc, story, user, false).into_iter().map(|issue| issue.range).collect()
}

fn issue_value(sid: StoryId, text: &str, issue: ProofIssue) -> Option<Value> {
    let word = text.get(issue.range.clone())?;
    Some(json!({
        "story": sid.0, "start": issue.range.start, "end": issue.range.end,
        "word": word, "suggestions": issue.suggestions, "kind": "spelling",
        "message": issue.message, "language": issue.language,
    }))
}

/// The paragraph of `story` around byte offset `at`.
fn paragraph_around(story: &designcraft_doc::Story, at: usize) -> Option<Range<usize>> {
    let (before, tail) = (story.text.get(..at)?, story.text.get(at..)?);
    Some(before.rfind('\n').map_or(0, |i| i + 1)..tail.find('\n').map_or(story.len(), |i| at + i))
}

fn issue_at(s: &mut Session, p: &Value) -> Result<Value> {
    let command = "spelling.at";
    let sid = StoryId(p.get("story").and_then(Value::as_u64).ok_or_else(|| bad(command, "missing story"))?);
    let at = p.get("at").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(command, "at must be a byte offset"))?;
    let doc = &s.doc()?.doc;
    let story = doc.story(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
    if generated(doc, sid) {
        return Ok(Value::Null);
    }
    let paragraph = paragraph_around(story, at).ok_or_else(|| bad(command, "at must be on a UTF-8 character boundary inside the story"))?;
    let pi = story.para_at(paragraph.start);
    // The run the caret is in: the one holding the character before it, else the one after.
    let names = language_spans_with(doc, story, std::iter::once((pi, paragraph.clone())), str::to_owned);
    let language = names
        .iter()
        .find(|(r, _)| r.start < at && at <= r.end)
        .or_else(|| names.first())
        .map(|(_, name)| name.clone())
        .or_else(|| story.paras.get(pi).map(|format| doc.styles.resolve_para(format).1.language))
        .unwrap_or_default();
    let spans = language_spans(doc, story, std::iter::once((pi, paragraph.clone())));
    let issue = paragraph_issues(story, &doc.user_words, true, paragraph, &spans)
        .into_iter()
        .find(|i| i.range.contains(&at) || i.range.end == at)
        .and_then(|issue| issue_value(sid, &story.text, issue));
    Ok(json!({
        "language": language,
        "tag": designcraft_doc::language_tag(&language),
        "checked": language_checked(&language),
        "issue": issue,
    }))
}

/// Text rebuilt from its source (endnotes, a table of contents, an index): an edit here wouldn't last.
fn generated(d: &designcraft_doc::Document, sid: StoryId) -> bool {
    d.endnote_story == Some(sid) || d.toc.as_ref().is_some_and(|t| t.story == sid) || d.index.as_ref().is_some_and(|i| i.story == sid)
}

/// The languages of the checked stories' text, each once, in the order first met, and whether
/// each has a dictionary.
fn status(s: &mut Session, _: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    let mut names: Vec<String> = Vec::new();
    for (sid, story) in &d.stories {
        if generated(d, *sid) {
            continue;
        }
        for (_, name) in language_spans_with(d, story, story.para_ranges().into_iter().enumerate(), str::to_owned) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let languages: Vec<Value> =
        names.iter().map(|name| json!({"language": name, "tag": designcraft_doc::language_tag(name), "checked": language_checked(name)})).collect();
    Ok(json!({"languages": languages}))
}

/// Hunspell dictionaries in the settings folder's `dictionaries` folder are read before the
/// system's. The folder isn't created; the user adds it. Nothing on the web, or with
/// `DESIGNCRAFT_NO_PREFS` set (the settings folder is not read then).
pub fn use_settings_dictionaries() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var_os("DESIGNCRAFT_NO_PREFS").is_none() {
        craft_proof::set_dictionaries_folder(crate::profile::settings_dir().map(|dir| dir.join("dictionaries")));
    }
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let d = &st.doc;
    let want_sugg = p.get("suggestions").and_then(Value::as_bool).unwrap_or(true);
    let stories: Vec<StoryId> = match p.get("story").and_then(Value::as_u64) {
        Some(id) => vec![StoryId(id)],
        None => d.stories.keys().copied().filter(|sid| !generated(d, *sid)).collect(),
    };
    let mut out = Vec::new();
    for sid in stories {
        let Some(story) = d.story(sid) else { continue };
        out.extend(proof_issues(d, story, &d.user_words, want_sugg).into_iter().filter_map(|issue| issue_value(sid, &story.text, issue)));
    }
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_with(text: &str) -> (Session, u64) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 400, 200], "content": "text", "text": text})).unwrap();
        (s, frame["story"].as_u64().unwrap())
    }

    fn flagged(s: &mut Session) -> Vec<String> {
        let r = s.execute("spelling.check", &json!({"suggestions": false})).unwrap();
        r.as_array().unwrap().iter().map(|m| m["word"].as_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn known_words_and_suggestions() {
        let (mut s, _) = session_with("Typography pages composed arranging quickly layouts stopped typograpy designcraft.");
        assert_eq!(flagged(&mut s), ["typograpy", "designcraft"]);
        let r = s.execute("spelling.check", &json!({})).unwrap();
        assert!(r[0]["suggestions"].as_array().unwrap().iter().any(|v| v == "typography"));
        s.execute("spelling.addWord", &json!({"word": "designcraft"})).unwrap();
        assert_eq!(flagged(&mut s), ["typograpy"]);
    }

    #[test]
    fn user_dictionary_replaces_and_counts() {
        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        s.execute("spelling.setWords", &serde_json::json!({"words": ["Zorbo", " zorbo", "", "Quux"]})).unwrap();
        assert_eq!(s.execute("spelling.words", &serde_json::json!({})).unwrap(), serde_json::json!(["quux", "zorbo"]));
        let mut story = designcraft_doc::Story::new(designcraft_doc::StoryId(1));
        story.insert(0, "zorbo qwzx");
        let bad = misspellings(&s.doc().unwrap().doc, &story, &s.doc().unwrap().doc.user_words);
        assert_eq!(bad, vec![6..10]);
    }

    /// `spelling.addWord` lowers the case in any script, and a word is typed with either apostrophe.
    #[test]
    fn the_user_dictionary_holds_for_any_case_and_apostrophe() {
        let (mut s, _) = session_with("Zqémile. Zqdon’t.");
        assert_eq!(s.execute("spelling.check", &json!({"suggestions": false})).unwrap().as_array().unwrap().len(), 2);
        s.execute("spelling.addWord", &json!({"word": "Zqémile"})).unwrap();
        s.execute("spelling.addWord", &json!({"word": "zqdon't"})).unwrap();
        assert_eq!(s.execute("spelling.check", &json!({"suggestions": false})).unwrap(), json!([]));
    }

    /// Everyday words an old word list lacks aren't misspelled ("we", "us", "if", "email"…),
    /// and neither are contractions typed with a typographer's apostrophe, which Use
    /// Typographer's Quotes turns ' into.
    #[test]
    fn common_words_and_curly_apostrophes_are_known() {
        let (mut s, _) = session_with("We don’t email us if we’re online. It’s a website, they’ve downloaded databases. Don't.");
        assert_eq!(flagged(&mut s), Vec::<String>::new());
        let (mut s, _) = session_with("dont wee’re emial");
        assert_eq!(flagged(&mut s).len(), 3);
    }

    /// A "word" longer than any in a dictionary is flagged once and gets no candidates: searching
    /// edits of it would cost thousands of lookups per character.
    #[test]
    fn very_long_words_get_no_suggestions() {
        let long = "a".repeat(5000);
        let (mut s, _) = session_with(&format!("The {long} word."));
        let r = s.execute("spelling.check", &json!({})).unwrap();
        let found: Vec<_> = r.as_array().unwrap().iter().filter(|m| m["word"] == long.as_str()).collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["suggestions"], json!([]));
    }

    #[test]
    fn check_finds_misspellings() {
        let (mut s, _) = session_with("Thw quick brown fox jumpd over the NASA dog.");
        let r = s.execute("spelling.check", &json!({})).unwrap();
        let words: Vec<&str> = r.as_array().unwrap().iter().map(|m| m["word"].as_str().unwrap()).collect();
        assert_eq!(words, vec!["Thw", "jumpd"]);
        assert!(r[0]["suggestions"].as_array().unwrap().iter().any(|v| v == "The"), "in the word's own capitalization");
        s.execute("spelling.addWord", &json!({"word": "jumpd"})).unwrap();
        assert_eq!(s.execute("spelling.check", &json!({})).unwrap().as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_change_keeps_the_selection_with_the_text() {
        let (mut s, story) = session_with("ete and more");
        let selection = |s: &Session| {
            let t = s.doc().unwrap().selection.text.unwrap();
            (t.anchor, t.focus)
        };
        let change = |s: &mut Session, to: &str| s.execute("spelling.change", &json!({"story": story, "start": 0, "end": 3, "to": to})).unwrap();
        s.execute("text.select", &json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
        change(&mut s, "été");
        assert_eq!(selection(&s), (5, 5), "a caret inside the word lands after it, on a character boundary");
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 3})).unwrap();
        change(&mut s, "an");
        assert_eq!(selection(&s), (0, 2), "a selected word stays selected, reaching no further");
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("text.select", &json!({"story": story, "anchor": 8, "focus": 12})).unwrap();
        change(&mut s, "an");
        assert_eq!(selection(&s), (7, 11), "later text keeps its selection");
    }

    /// The endnote list is rebuilt after every edit: a correction there would report success and vanish.
    #[test]
    fn generated_text_is_left_out_of_the_review() {
        let (mut s, story) = session_with("Plain.");
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        s.execute("endnote.insert", &json!({"text": "A zqwrong endnote."})).unwrap();
        let list = s.doc().unwrap().doc.endnote_story.expect("the endnote list").0;
        assert!(s.doc().unwrap().doc.story(StoryId(list)).unwrap().text.contains("zqwrong"));
        assert_eq!(s.execute("spelling.check", &json!({"suggestions": false})).unwrap(), json!([]));
        assert_eq!(s.execute("spelling.at", &json!({"story": list, "at": 5})).unwrap(), Value::Null);
        assert!(s.execute("spelling.change", &json!({"story": list, "start": 0, "end": 1, "to": "x"})).is_err());
    }

    /// Each run is checked in its own language: French words are never English misspellings, and
    /// French text without a French dictionary is reported unchecked, not correct.
    #[test]
    fn each_run_is_checked_in_its_own_language() {
        let english = "The qick fox ";
        let (mut s, story) = session_with(&format!("{english}mange une pomme rouge."));
        s.execute("text.select", &json!({"story": story, "anchor": english.len(), "focus": english.len() + 23})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "French"}})).unwrap();
        let r = s.execute("spelling.check", &json!({"suggestions": false})).unwrap();
        let found: Vec<(usize, String, String)> = r
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["start"].as_u64().unwrap() as usize, m["word"].as_str().unwrap().to_owned(), m["language"].as_str().unwrap().to_owned()))
            .collect();
        assert!(found.iter().any(|(_, w, _)| w == "qick"), "the English misspelling is reported: {found:?}");
        let french = |start: usize| start >= english.len();
        assert!(
            found.iter().filter(|(start, ..)| french(*start)).all(|(_, _, language)| !language.starts_with("en")),
            "French words are never English misspellings: {found:?}"
        );
        let status = s.execute("spelling.status", &json!({})).unwrap();
        let french_status = status["languages"].as_array().unwrap().iter().find(|l| l["language"] == "French").expect("French is listed").clone();
        assert_eq!(french_status["checked"], json!(craft_proof::has_dictionary(Some("fr"))));
        assert!(status["languages"].as_array().unwrap().iter().any(|l| l["checked"] == json!(true)), "English is checked");
        if !craft_proof::has_dictionary(Some("fr")) {
            assert!(found.iter().all(|(start, ..)| !french(*start)), "no marks in unchecked text");
            let at = s.execute("spelling.at", &json!({"story": story, "at": english.len() + 2})).unwrap();
            assert_eq!((at["language"].as_str(), at["checked"].as_bool(), at["issue"].is_null()), (Some("French"), Some(false), true));
        }
    }

    #[test]
    fn ignore_all_leaves_the_word_out_of_the_check() {
        let (mut s, _) = session_with("A zqignorable word.");
        assert!(flagged(&mut s).contains(&"zqignorable".to_owned()));
        s.execute("spelling.ignoreWord", &json!({"word": "zqignorable"})).unwrap();
        assert!(!flagged(&mut s).contains(&"zqignorable".to_owned()));
        assert_eq!(s.execute("spelling.words", &json!({})).unwrap(), json!([]), "not saved in the document");
    }
}

#[cfg(test)]
mod hyphenation_exception_tests {
    use serde_json::json;

    use crate::Session;

    fn first_line(s: &Session, sid: designcraft_doc::StoryId) -> String {
        let d = &s.doc().unwrap().doc;
        let cs = s.cache.get(d, sid, None);
        let l = &cs.frames[0].lines[0];
        let mut t = d.stories[&sid].text[l.range.clone()].to_string();
        if l.hyphenated {
            t.push('-');
        }
        t
    }

    #[test]
    fn user_exceptions_decide_where_words_break() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 172, 400], "content": "text", "text": "a internationalization"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("type.para", &json!({"hyphenate": true, "hyphLastWord": true})).unwrap();
        s.execute("hyphenation.addException", &json!({"word": "in~ternationalization"})).unwrap();
        assert_eq!(first_line(&s, sid), "a in-", "the only break allowed");
        s.execute("hyphenation.addException", &json!({"word": "internationalization"})).unwrap();
        assert_eq!(s.execute("hyphenation.list", &json!({})).unwrap().as_array().unwrap().len(), 1, "replaces the earlier entry");
        assert!(!first_line(&s, sid).ends_with('-'), "never hyphenated");
    }
}
