//! Edit → Spelling, over the shared proofing engine (`craft-proof`): each text run is checked in
//! its own language, with that language's dictionary, after the word lists ([`WordLists`]) have
//! had their say. All findings address the original story bytes, including across formatting runs.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

/// Changes whenever Ignore All or the session's dictionaries change what is misspelled, so cached
/// marks can be dropped.
pub use craft_proof::dictionary_generation;
use craft_proof::{IssueKind, ProofLang};
use designcraft_doc::{Document, StoryId, UserDictionaries};
pub use designcraft_doc::{key_chain, language_key};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    let mut specs = vec![
        cmd!(query "spelling.check", "Check Spelling…", ["Edit", "Spelling"], Some("Cmd+I"),
            "{story?, suggestions?: true} → [{story, start, end, word, suggestions, kind, message, language, tag}]: `language` is the proofing language's code (`en`, `fr`: no dialect); `tag` is the run's BCP-47 tag, as `spelling.at` and `spelling.status` give it (null for English with no tag)", has_doc, check),
        cmd!(query "spelling.at", "Spelling at Caret", [], None,
            "{story, at} → {language, tag, checked, issue}: the language of the word at byte offset `at` (else of the character at `at`, else before it), whether it has a dictionary, and the misspelling around `at` with its suggestions, or null; null for generated text", has_doc, issue_at),
        cmd!(query "spelling.status", "Spelling Dictionaries", [], None,
            "{} → {languages: [{language, tag, checked, userDictionaries}]} for the languages the document's text uses; text in an unchecked language has no marks, which doesn't mean it is correct. `userDictionaries`: how many user dictionaries of the language's own key are used (dictionary.list)", has_doc, status),
        cmd!(
            noundo "spelling.ignoreWord",
            "Ignore All",
            [],
            None,
            "{word, language?: key or language name = \"*\"} — accept the word in text of that language (`fr` covers `fr-ca`; `*` every language) until the app closes, when no word list decides it; not saved anywhere",
            always,
            |s, p| {
                let command = "spelling.ignoreWord";
                let word = list_word(command, str_param(p, "word").unwrap_or(""))?;
                let key = crate::dictionaries::key_param(command, p, Some("*"))?.unwrap_or_else(|| "*".to_owned());
                crate::dictionaries::ignore_word(&key, &word);
                s.ignored_words_changed();
                Ok(Value::Null)
            }
        ),
        cmd!(query "spelling.ignoredWords", "Ignored Words", [], None,
            "{language?} → [word] ignored for that key (`*` for every language), or {key: [word]} for every key when `language` is omitted",
            always,
            |_, p| {
                Ok(match crate::dictionaries::key_param("spelling.ignoredWords", p, None)? {
                    Some(key) => json!(craft_proof::ignored_words(&key)),
                    None => json!(crate::dictionaries::ignored_lists()),
                })
            }
        ),
        cmd!(
            noundo "spelling.unignoreWord",
            "Stop Ignoring",
            [],
            None,
            "{word, language? = \"*\"} — stop ignoring the word for that key → {unignored: whether it was ignored there}",
            always,
            |s, p| {
                let command = "spelling.unignoreWord";
                let word = list_word(command, str_param(p, "word").unwrap_or(""))?;
                let key = crate::dictionaries::key_param(command, p, Some("*"))?.unwrap_or_else(|| "*".to_owned());
                let unignored = craft_proof::unignore_word(&key, &word);
                if unignored {
                    s.ignored_words_changed();
                }
                Ok(json!({"unignored": unignored}))
            }
        ),
        cmd!(
            "hyphenation.addException",
            "Add Hyphenation Exception",
            ["Edit", "Spelling", "User Dictionary"],
            None,
            "{word: \"ex~am~ple\" (breaks only at ~; ~~ a second choice, ~~~ a poor one; \\~ a literal tilde) or a word with no ~ (never hyphenated: stored as ~word)}",
            has_doc,
            |s, p| {
                let command = "hyphenation.addException";
                let entry = str_param(p, "word").map(str::trim).unwrap_or("");
                let plain = list_word(command, &exception_word(entry))?;
                // A leading `~` means never hyphenate for every reader of the list, a word without one only here.
                let entry =
                    if designcraft_doc::parse_hyphenation_exception(entry, false).1.is_some() { entry.to_owned() } else { format!("~{entry}") };
                s.edit(|d, _| {
                    d.hyphenation_exceptions.retain(|e| fold(&exception_word(e)) != fold(&plain));
                    d.hyphenation_exceptions.push(entry.clone());
                    // An exception is an added word: it leaves the removed list.
                    d.removed_words.retain(|w| fold(w) != fold(&plain));
                    Ok(Value::Null)
                })
            }
        ),
        cmd!("hyphenation.removeException", "Remove Hyphenation Exception", [], None, "{word} (with or without ~)", has_doc, |s, p| {
            let plain = fold(&exception_word(str_param(p, "word").unwrap_or("")));
            s.edit(|d, _| {
                d.hyphenation_exceptions.retain(|e| fold(&exception_word(e)) != plain);
                Ok(Value::Null)
            })
        }),
        cmd!(query "hyphenation.list", "Hyphenation Exceptions", [], None, "{} → [word] as stored", has_doc, |s, _| Ok(serde_json::to_value(&s.doc()?.doc.hyphenation_exceptions).unwrap_or_default())),
        cmd!(
            "spelling.setWords",
            "User Dictionary",
            [],
            None,
            "{words: [word], list?: \"added\"|\"removed\" = \"added\"} — replace one of the document's word lists; its words leave the other list. A new word must be a single word of at most 64 letters; an entry already in the list is kept as stored. Removed words are misspelled even when a dictionary knows them",
            has_doc,
            |s, p| {
                let command = "spelling.setWords";
                let list = word_list(command, p)?;
                // Older documents can hold entries that aren't single words: one already in the
                // list stays as stored, and only new words must be single words.
                let stored: HashSet<String> = {
                    let d = &s.doc()?.doc;
                    let current = match list {
                        Listed::Added => &d.user_words,
                        Listed::Removed => &d.removed_words,
                    };
                    current.iter().cloned().collect()
                };
                let mut words = p
                    .get("words")
                    .and_then(Value::as_array)
                    .ok_or_else(|| bad(command, "`words` required"))?
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|w| !w.trim().is_empty())
                    .map(|w| match stored.get(w).or_else(|| stored.get(w.trim())) {
                        Some(kept) => Ok(kept.clone()),
                        None => list_word(command, w),
                    })
                    .collect::<Result<Vec<_>>>()?;
                words.sort();
                words.dedup();
                s.edit(|d, _| {
                    let (this, other) = match list {
                        Listed::Added => (&mut d.user_words, &mut d.removed_words),
                        Listed::Removed => (&mut d.removed_words, &mut d.user_words),
                    };
                    this.clone_from(&words);
                    let folded: HashSet<String> = words.iter().map(|w| fold(w)).collect();
                    other.retain(|w| !folded.contains(&fold(w)));
                    if list == Listed::Removed {
                        // An exception is an added word, so a removed word takes its exception away.
                        d.hyphenation_exceptions.retain(|e| !folded.contains(&fold(&exception_word(e))));
                    }
                    Ok(json!({"words": words.len()}))
                })
            }
        ),
        cmd!(query "spelling.words", "User Dictionary Words", [], None, "{list?: \"added\"|\"removed\" = \"added\"} → [word]", has_doc, |s, p| {
            let list = word_list("spelling.words", p)?;
            let d = &s.doc()?.doc;
            let words = match list {
                Listed::Added => &d.user_words,
                Listed::Removed => &d.removed_words,
            };
            Ok(json!(words))
        }),
        cmd!(
            "spelling.addWord",
            "Add to Dictionary",
            ["Edit", "Spelling"],
            None,
            "{word} — add to the document's words (and out of its removed words)",
            has_doc,
            |s, p| {
                let w = list_word("spelling.addWord", str_param(p, "word").unwrap_or(""))?;
                s.edit(|d, _| {
                    let folded = fold(&w);
                    d.removed_words.retain(|r| fold(r) != folded);
                    if !d.user_words.contains(&w) {
                        d.user_words.push(w.clone());
                    }
                    Ok(Value::Null)
                })
            }
        ),
        cmd!(
            "dictionary.mergeIntoDocument",
            "Merge User Dictionary",
            [],
            None,
            "{} → {added, removed, exceptions}: copy every user dictionary's added words, removed words and hyphenation exceptions into the document's lists; the document's own entry for a word wins",
            has_doc,
            |s, _| {
                s.edit(|d, _| {
                    let user = d.dictionaries.clone();
                    let counts = merge_user_dictionaries(d, &user);
                    Ok(json!({"added": counts.added, "removed": counts.removed, "exceptions": counts.exceptions}))
                })
            }
        ),
        cmd!(query "dictionary.hyphenate", "Hyphenate", [], None,
            "{word, language?} → {word, source: \"installed\"|\"patterns\"|\"dictionary\"|\"heuristic\"|\"none\"}: `word` with ~ at each break composition would use without hyphenation exceptions or paragraph limits (a literal ~ as \\~), and where the breaks came from; `none` and no ~ for a word that isn't hyphenated. `language`: a language name or key (`fr-ca`); default the document's default language, else English",
            always, hyphenate),
        cmd!(
            "spelling.change",
            "Change",
            [],
            None,
            "{story, start, end, to, word?} — `word`: the text expected at start..end; refused when it differs",
            has_doc,
            |s, p| {
                let sid = StoryId(p.get("story").and_then(Value::as_u64).ok_or_else(|| bad("spelling.change", "missing story"))?);
                let offset = |key| {
                    p.get(key)
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or_else(|| bad("spelling.change", "start and end must be byte offsets"))
                };
                let (a, b) = (offset("start")?, offset("end")?);
                let to = str_param(p, "to").unwrap_or("").to_string();
                let expected = str_param(p, "word").map(str::to_owned);
                s.edit(|d, sel| {
                    if generated(d, sid) {
                        return Err(bad("spelling.change", "generated text is rebuilt from its source: correct it there"));
                    }
                    let st = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
                    let Some(current) = st.text.get(a..b).filter(|_| a <= b) else {
                        return Err(bad("spelling.change", "range must address original UTF-8 character boundaries"));
                    };
                    if expected.as_deref().is_some_and(|word| word != current) {
                        return Err(bad("spelling.change", "the text changed: the word is no longer at that range"));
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
            }
        ),
    ];
    specs.extend(crate::dictionaries::specs());
    specs
}

/// A misspelled word; `range` addresses the story's own UTF-8 bytes.
#[derive(Clone, Debug)]
pub struct ProofIssue {
    pub range: Range<usize>,
    pub message: String,
    /// The language's tag (`en`, `fr-fr`, …): suggestions come from its dictionary.
    pub language: String,
    /// The BCP-47 tag of the run's document language (`designcraft_doc::language_tag`): the same
    /// tag `spelling.at` and `spelling.status` report. `None` for English with no tag.
    pub tag: Option<&'static str>,
    lang: ProofLang,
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

/// Is text in `language` (a document language name) checked: did a dictionary for it load?
/// No Language and languages proofing doesn't know are never checked. A language with spelling
/// code but no Hunspell file accepts every word, so it isn't checked either.
pub fn language_checked(language: &str) -> bool {
    let lang = proof_language(language);
    // The document's own tag, not `lang.tag()`: the proofing tag of every Spanish is `es`, which
    // would look up Spain's dictionary for Mexico or Latin America.
    let tag = designcraft_doc::language_tag(language);
    lang != ProofLang::Other && lang.is_proofed() && (lang.is_english() || craft_proof::missing_dictionary(tag).is_none())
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

/// A word as the word lists compare it: lower-case and composed (NFC) as a list stores it,
/// whatever the script, with either apostrophe.
fn fold(word: &str) -> String {
    craft_proof::custom_word(word).unwrap_or_else(|| word.to_lowercase()).replace('’', "'")
}

/// `word` trimmed and lower-cased as a word list stores it, or the error for a word that isn't one.
fn list_word(command: &str, word: &str) -> Result<String> {
    let word = word.trim();
    if word.is_empty() {
        return Err(bad(command, "missing word"));
    }
    craft_proof::custom_word(word).ok_or_else(|| bad(command, format!("{word} isn't a single word of at most 64 letters")))
}

/// Whether `word`, trimmed, is a word a document word list can hold (the rule `spelling.setWords` applies).
pub fn is_list_word(word: &str) -> bool {
    craft_proof::custom_word(word.trim()).is_some()
}

/// The document word list a command's `list` names: `added` (the default) or `removed`.
fn word_list(command: &str, p: &Value) -> Result<Listed> {
    match str_param(p, "list") {
        None | Some("added") => Ok(Listed::Added),
        Some("removed") => Ok(Listed::Removed),
        Some(other) => Err(bad(command, format!("list must be \"added\" or \"removed\", not \"{other}\""))),
    }
}

/// The word of a hyphenation exception: its unescaped `~` marks dropped, `\~` read as a literal `~`.
pub fn exception_word(entry: &str) -> String {
    let mut word = String::with_capacity(entry.len());
    let mut chars = entry.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'~') => {
                word.push('~');
                chars.next();
            }
            '~' => {}
            c => word.push(c),
        }
    }
    word
}

/// The key chain ([`key_chain`]) of a run in `language` (a document language name); only `*` for
/// a language without a key.
fn language_chain(language: &str) -> Vec<String> {
    language_key(language).map_or_else(|| vec!["*".to_owned()], |key| key_chain(&key))
}

/// What a word list says about a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listed {
    /// Spelled correctly, whatever the dictionary says.
    Added,
    /// Misspelled even when the dictionary knows it, and never suggested.
    Removed,
}

/// One word list of the spelling decision, for one language key.
#[derive(Clone, Debug, Default)]
pub struct WordSource {
    /// The language key ([`language_key`]) the list applies to; `*` for every language.
    pub key: String,
    /// Words accepted, folded ([`fold`]).
    pub added: HashSet<String>,
    /// Words flagged, folded. The removed list wins over the added one, which only matters for
    /// words added through a hyphenation exception: the commands keep the two lists apart.
    pub removed: HashSet<String>,
}

impl WordSource {
    /// A list for `key` from stored words, folded.
    pub fn new<'a>(key: &str, added: impl IntoIterator<Item = &'a str>, removed: impl IntoIterator<Item = &'a str>) -> Self {
        WordSource { key: key.to_owned(), added: added.into_iter().map(fold).collect(), removed: removed.into_iter().map(fold).collect() }
    }

    fn listed(&self, folded: &str) -> Option<Listed> {
        if self.removed.contains(folded) {
            Some(Listed::Removed)
        } else if self.added.contains(folded) {
            Some(Listed::Added)
        } else {
            None
        }
    }
}

/// The word lists that decide a word's spelling before craft-proof does, in decision order: the
/// first list that applies to the run's language and lists the word as added or removed decides;
/// when none does, craft-proof's dictionary decides. Checks leave craft-proof's own user word
/// lists and ignored words out ([`craft_proof::without_user_words`]): they reach the decision
/// through [`Document::dictionaries`], in this order.
///
/// The document comes first. Lists of more specific keys go before less specific ones (`fr-ca`,
/// then `fr`, then `*`), so for every run they are met in its [`key_chain`] order. A list of ignored
/// words is a source with only added words.
#[derive(Clone, Debug, Default)]
pub struct WordLists {
    /// The document's own list.
    pub document: WordSource,
    /// The user dictionaries' lists, then the ignored words', in decision order: built once per
    /// [`UserDictionaries::generation`] and shared by every check.
    pub user: Arc<[WordSource]>,
}

/// The user lists last built, by generation: a dictionary of 100,000 words isn't folded again for
/// every check.
static USER_SOURCES: Mutex<Option<(u64, Arc<[WordSource]>)>> = Mutex::new(None);

/// The decision lists of `user` (see [`WordLists`]).
fn user_sources(user: &UserDictionaries) -> Arc<[WordSource]> {
    let cached = USER_SOURCES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, sources)) = cached.as_ref().filter(|(g, _)| *g == user.generation && user.generation != 0) {
        return sources.clone();
    }
    drop(cached);
    let mut sources = Vec::new();
    let mut dictionaries: Vec<_> = user.dictionaries.iter().collect();
    dictionaries.sort_by_key(|d| key_rank(&d.language));
    for d in dictionaries {
        let exceptions: Vec<String> = d.exceptions.iter().map(|e| exception_word(e)).collect();
        let added = d.added.iter().map(String::as_str).chain(exceptions.iter().map(String::as_str));
        sources.push(WordSource::new(&d.language, added, d.removed.iter().map(String::as_str)));
    }
    let mut ignored: Vec<_> = user.ignored.iter().collect();
    ignored.sort_by_key(|(key, _)| key_rank(key));
    for (key, words) in ignored {
        sources.push(WordSource::new(key, words.iter().map(String::as_str), []));
    }
    let sources: Arc<[WordSource]> = sources.into();
    if user.generation != 0 {
        *USER_SOURCES.lock().unwrap_or_else(PoisonError::into_inner) = Some((user.generation, sources.clone()));
    }
    sources
}

impl WordLists {
    /// The lists that decide spelling in `doc`, in order: the document's own (its added words and the words of its
    /// hyphenation exceptions, and its removed words, for every language), then its user
    /// dictionaries ([`Document::dictionaries`]: added words, exception words and removed words,
    /// more specific keys first, list order within a key), then the ignored words per key.
    pub fn for_document(doc: &Document) -> Self {
        let exceptions: Vec<String> = doc.hyphenation_exceptions.iter().map(|e| exception_word(e)).collect();
        let added = doc.user_words.iter().map(String::as_str).chain(exceptions.iter().map(String::as_str));
        let document = WordSource::new("*", added, doc.removed_words.iter().map(String::as_str));
        WordLists { document, user: user_sources(&doc.dictionaries) }
    }

    /// Every list, in decision order.
    fn sources(&self) -> impl Iterator<Item = &WordSource> {
        std::iter::once(&self.document).chain(self.user.iter())
    }

    /// What the lists decide for `word` in a run whose key chain is `chain`; None leaves it to
    /// craft-proof.
    pub fn decide(&self, word: &str, chain: &[String]) -> Option<Listed> {
        let folded = fold(word);
        self.sources().filter(|source| source.key == "*" || chain.contains(&source.key)).find_map(|source| source.listed(&folded))
    }

    fn any_removed(&self) -> bool {
        self.sources().any(|source| !source.removed.is_empty())
    }

    /// `suggestions` without the words the lists remove.
    fn without_removed(&self, mut suggestions: Vec<String>, chain: &[String]) -> Vec<String> {
        suggestions.retain(|word| self.decide(word, chain) != Some(Listed::Removed));
        suggestions
    }
}

/// Sorts language keys most specific first (`zh-hant-tw`, `fr-ca`, `fr`, then `*`), so every
/// run meets the lists in its [`key_chain`] order.
fn key_rank(key: &str) -> std::cmp::Reverse<usize> {
    std::cmp::Reverse(if key == "*" { 0 } else { 1 + key.matches('-').count() })
}

/// What [`merge_user_dictionaries`] copied into the document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeCounts {
    pub added: usize,
    pub removed: usize,
    pub exceptions: usize,
}

/// Merge User Dictionary into Document: every user dictionary's added words, removed words and
/// exceptions, for all keys, are copied into the document's lists. Priority goes to the document,
/// then the dictionaries: `*` first, then the keys in alphabetical order, each key's in list
/// order. A word the document or an earlier dictionary decides, in any list, keeps that decision.
/// Within one dictionary its removed words come first, then its added words and plain (no-tilde)
/// exception entries, then its exceptions with breaks. Adds no undo step:
/// `dictionary.mergeIntoDocument` wraps it in one, and a save runs it inside its own.
pub fn merge_user_dictionaries(doc: &mut Document, user: &UserDictionaries) -> MergeCounts {
    let mut counts = MergeCounts::default();
    let mut dictionaries: Vec<_> = user.dictionaries.iter().collect();
    dictionaries.sort_by(|a, b| (a.language != "*", &a.language).cmp(&(b.language != "*", &b.language)));
    // The words the document and the dictionaries merged so far decide, folded; an exception's
    // word, plain or with breaks, counts.
    let mut decided: HashSet<String> = doc
        .user_words
        .iter()
        .chain(&doc.removed_words)
        .map(|w| fold(w))
        .chain(doc.hyphenation_exceptions.iter().map(|e| fold(&exception_word(e))))
        .collect();
    for d in dictionaries {
        let (mut removed, mut added, mut excepted) = (HashSet::new(), HashSet::new(), HashSet::new());
        for w in &d.removed {
            let word = fold(w.trim());
            if word.is_empty() || decided.contains(&word) || !removed.insert(word.clone()) {
                continue;
            }
            doc.removed_words.push(word);
            counts.removed += 1;
        }
        let has_breaks = |entry: &str| designcraft_doc::parse_hyphenation_exception(entry, false).1.is_some();
        // A plain exception entry is an added word that hyphenates by the usual rules.
        let plain = d.exceptions.iter().filter(|e| !has_breaks(e)).map(|e| fold(&exception_word(e)));
        for word in d.added.iter().map(|w| fold(w.trim())).chain(plain) {
            if word.is_empty() || decided.contains(&word) || removed.contains(&word) || !added.insert(word.clone()) {
                continue;
            }
            doc.user_words.push(word);
            counts.added += 1;
        }
        for entry in d.exceptions.iter().filter(|e| has_breaks(e)) {
            let word = fold(&exception_word(entry));
            // A word is never in both lists: this dictionary's removed words win too.
            if word.is_empty() || decided.contains(&word) || removed.contains(&word) || !excepted.insert(word) {
                continue;
            }
            doc.hyphenation_exceptions.push(entry.trim().to_owned());
            counts.exceptions += 1;
        }
        decided.extend(removed.into_iter().chain(added).chain(excepted));
    }
    counts
}

/// The words whose document exception and user-dictionary exception break differently, for a
/// language the document's text uses or for All Languages: what the word-list choice on open
/// asks about. 0 unless Compose Using is `both` (under the others only one list composes).
pub fn word_list_conflicts(doc: &Document) -> usize {
    if !doc.settings.compose_using.is_both() || doc.hyphenation_exceptions.is_empty() || !doc.dictionaries.has_exceptions() {
        return 0;
    }
    let mut keys = vec!["*".to_owned()];
    for (sid, story) in &doc.stories {
        if generated(doc, *sid) {
            continue;
        }
        for (_, key) in language_spans_with(doc, story, story.para_ranges().into_iter().enumerate(), language_key) {
            if let Some(key) = key.filter(|k| !keys.contains(k)) {
                keys.push(key);
            }
        }
    }
    let user: Vec<_> = keys.iter().map(|key| doc.dictionaries.exceptions_for(key)).collect();
    doc.hyphenation_exception_map().iter().filter(|(word, breaks)| user.iter().any(|map| map.get(*word).is_some_and(|b| b != *breaks))).count()
}

/// Each run's key chain ([`language_chain`]), at story offsets, in story order.
type Chains = [(Range<usize>, Vec<String>)];

/// The key chain of the run holding story offset `at`; empty outside every run.
fn chain_at(chains: &Chains, at: usize) -> &[String] {
    let i = chains.partition_point(|(r, _)| r.end <= at);
    match chains.get(i) {
        Some((r, chain)) if r.start <= at => chain.as_slice(),
        _ => &[],
    }
}

/// Is a hyphenated compound ("designcraft-based") known part by part? The checker takes it as one
/// word.
fn compound_known(lists: &WordLists, word: &str, chain: &[String], lang: ProofLang) -> bool {
    word.contains(['-', '‐'])
        && word.split(['-', '‐']).all(|part| {
            !part.is_empty()
                && match lists.decide(part, chain) {
                    Some(Listed::Added) => true,
                    Some(Listed::Removed) => false,
                    None => craft_proof::is_correct_in(part, lang),
                }
        })
}

/// craft-proof's spelling message in `lang`, or None when `lang` checks no spelling (no
/// dictionary): read off a check of a word no dictionary has.
fn spelling_message(lang: ProofLang) -> Option<String> {
    craft_proof::check_spelling_in("qzxvqzxvqzxv", lang).into_iter().next().map(|issue| issue.message)
}

/// A paragraph's misspellings from the shared proofing, at story offsets, each word in its own
/// run's language. `spans` and `chains` are the paragraph's own, at story offsets. The word lists
/// decide first ([`WordLists::decide`]), also for each part of a hyphenated compound.
fn paragraph_issues(
    story: &designcraft_doc::Story,
    lists: &WordLists,
    suggestions: bool,
    cache: &mut SuggestionCache,
    paragraph: Range<usize>,
    spans: &[(Range<usize>, ProofLang)],
    chains: &Chains,
) -> Vec<ProofIssue> {
    let Some(text) = story.text.get(paragraph.clone()) else { return Vec::new() };
    let local: Vec<_> = spans
        .iter()
        .filter(|(r, _)| r.start < paragraph.end && r.end > paragraph.start)
        .map(|(r, l)| (r.start.max(paragraph.start) - paragraph.start..r.end.min(paragraph.end) - paragraph.start, *l))
        .collect();
    let chain_of = |at: usize| chain_at(chains, paragraph.start + at);
    let flag_removed = lists.any_removed();
    let mut out = Vec::new();
    // One check per stretch of one language: craft-proof decides whether a whole text reads as
    // Vietnamese, and a Vietnamese-tagged run must not turn the English beside it unchecked.
    for (stretch, lang) in language_stretches(&local, text.len()) {
        let Some(part) = text.get(stretch.clone()) else { continue };
        let offset = stretch.start;
        let mut issues: Vec<craft_proof::Issue> =
            craft_proof::check_text_with(part, &[(0..part.len(), lang)], &craft_proof::Options::default(), false, false)
                .into_iter()
                .filter(|issue| issue.kind == IssueKind::Spelling)
                .map(|issue| craft_proof::Issue { start: offset + issue.start, end: offset + issue.end, ..issue })
                .collect();
        // Removed words the dictionary knows, in a language that checks spelling at all.
        if flag_removed && let Some(message) = spelling_message(lang) {
            for (a, b) in craft_proof::words(part) {
                let (start, end) = (offset + a, offset + b);
                let removed = text.get(start..end).is_some_and(|word| lists.decide(word, chain_of(start)) == Some(Listed::Removed));
                if removed && !issues.iter().any(|issue| issue.start <= start && end <= issue.end) {
                    issues.push(craft_proof::Issue {
                        start,
                        end,
                        kind: IssueKind::Spelling,
                        message: message.clone(),
                        suggestions: Vec::new(),
                        lang,
                    });
                }
            }
        }
        for issue in issues {
            let Some(word) = text.get(issue.start..issue.end) else { continue };
            let chain = chain_of(issue.start);
            let accepted = match lists.decide(word, chain) {
                Some(Listed::Added) => true,
                Some(Listed::Removed) => false,
                None => compound_known(lists, word, chain, issue.lang) || (issue.lang.is_english() && accented_english_known(word)),
            };
            if accepted {
                continue;
            }
            let language = issue.lang.tag().into_owned();
            let suggestions = if suggestions {
                let found = cache
                    .entry((word.to_owned(), language.clone()))
                    .or_insert_with(|| craft_proof::suggest_in(word, MAX_SUGGESTIONS, issue.lang))
                    .clone();
                lists.without_removed(found, chain)
            } else {
                Vec::new()
            };
            out.push(ProofIssue {
                range: paragraph.start + issue.start..paragraph.start + issue.end,
                message: issue.message,
                language,
                tag: None,
                lang: issue.lang,
                suggestions,
            });
        }
    }
    out.sort_by_key(|issue| (issue.range.start, issue.range.end));
    out
}

/// Suggestions found within one check, per word and language: a word flagged many times is
/// searched once.
type SuggestionCache = HashMap<(String, String), Vec<String>>;

/// Is `word`, English with a non-ASCII letter (café, résumé, naïve), in the bundled English word
/// list, as itself or with a plural or possessive `s`? The embedded dictionaries of craft-proof
/// hold only the unaccented spelling (cafe, naive), so without this such words would be flagged.
fn accented_english_known(word: &str) -> bool {
    if word.is_ascii() {
        return false;
    }
    let lower = word.to_lowercase().replace('’', "'");
    let dictionary = designcraft_compose::hyphen::Dictionary::en_us();
    let stem = lower.strip_suffix("'s").or_else(|| lower.strip_suffix('s'));
    dictionary.get(&lower).is_some() || stem.is_some_and(|stem| dictionary.get(stem).is_some())
}

/// Sets each issue's `tag` from the document language of the run it starts in. `tags` are in story
/// order, as `language_spans_with` gives them.
fn tag_issues(issues: &mut [ProofIssue], tags: &[(Range<usize>, Option<&'static str>)]) {
    for issue in issues {
        let at = tags.partition_point(|(r, _)| r.end <= issue.range.start);
        issue.tag = tags.get(at).filter(|(r, _)| r.start <= issue.range.start).and_then(|(_, tag)| *tag);
    }
}

/// `spans` (in order, within `0..len`) with neighbours of one language merged, so a word across a
/// formatting boundary stays whole; text no span covers is English, as craft-proof takes it.
fn language_stretches(spans: &[(Range<usize>, ProofLang)], len: usize) -> Vec<(Range<usize>, ProofLang)> {
    let mut out: Vec<(Range<usize>, ProofLang)> = Vec::new();
    let mut push = |range: Range<usize>, lang: ProofLang| match out.last_mut() {
        Some((last, l)) if *l == lang && last.end == range.start => last.end = range.end,
        _ if range.start < range.end => out.push((range, lang)),
        _ => {}
    };
    let mut at = 0;
    for (range, lang) in spans {
        if range.start > at {
            push(at..range.start, ProofLang::En);
        }
        push(range.start.max(at)..range.end, *lang);
        at = at.max(range.end);
    }
    if at < len {
        push(at..len, ProofLang::En);
    }
    out
}

/// Most suggestions offered for one word.
const MAX_SUGGESTIONS: usize = 6;

/// A story's misspellings, paragraph by paragraph, as `lists` and the dictionaries decide. Pass
/// false for `suggestions` for marks only, which skips the edit-distance search.
pub fn proof_issues(doc: &designcraft_doc::Document, story: &designcraft_doc::Story, lists: &WordLists, suggestions: bool) -> Vec<ProofIssue> {
    // `lists` holds the user words and ignored words in decision order; craft-proof's copies stay out.
    craft_proof::without_user_words(|| story_issues(doc, story, lists, suggestions))
}

fn story_issues(doc: &designcraft_doc::Document, story: &designcraft_doc::Story, lists: &WordLists, suggestions: bool) -> Vec<ProofIssue> {
    let paragraphs = story.para_ranges();
    let spans = language_spans(doc, story, paragraphs.iter().cloned().enumerate());
    let chains = language_spans_with(doc, story, paragraphs.iter().cloned().enumerate(), language_chain);
    let mut cache = SuggestionCache::new();
    // Spans run in story order: each paragraph gets its own slice.
    let mut out: Vec<_> = paragraphs
        .into_iter()
        .flat_map(|paragraph| {
            let from = spans.partition_point(|(r, _)| r.end <= paragraph.start);
            let to = from + spans.get(from..).unwrap_or_default().partition_point(|(r, _)| r.start < paragraph.end);
            paragraph_issues(story, lists, suggestions, &mut cache, paragraph, spans.get(from..to).unwrap_or_default(), &chains)
        })
        .collect();
    tag_issues(&mut out, &language_spans_with(doc, story, story.para_ranges().into_iter().enumerate(), designcraft_doc::language_tag));
    out.sort_by_key(|issue| (issue.range.start, issue.range.end));
    out
}

/// Misspelled words of a story, as byte ranges; the word lists count. Text in a language without
/// a dictionary has none: `spelling.status` tells unchecked text from correct text.
pub fn misspellings(doc: &designcraft_doc::Document, story: &designcraft_doc::Story, lists: &WordLists) -> Vec<Range<usize>> {
    proof_issues(doc, story, lists, false).into_iter().map(|issue| issue.range).collect()
}

fn issue_value(sid: StoryId, text: &str, issue: ProofIssue) -> Option<Value> {
    let word = text.get(issue.range.clone())?;
    Some(json!({
        "story": sid.0, "start": issue.range.start, "end": issue.range.end,
        "word": word, "suggestions": issue.suggestions, "kind": "spelling",
        "message": issue.message, "language": issue.language, "tag": issue.tag,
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
    // The run of the word at `at` (the one it ends at counts, as for the issue below); outside a
    // word, the run holding the character at `at`, else the one holding the character before it.
    let names = language_spans_with(doc, story, std::iter::once((pi, paragraph.clone())), str::to_owned);
    let local = at - paragraph.start;
    let words = craft_proof::words(story.text.get(paragraph.clone()).unwrap_or_default());
    let probe = words
        .iter()
        .find(|&&(start, end)| start <= local && local < end)
        .or_else(|| words.iter().find(|&&(_, end)| end == local))
        .map_or(at, |&(start, _)| paragraph.start + start);
    let language = names
        .iter()
        .find(|(r, _)| r.start <= probe && probe < r.end)
        .or_else(|| names.iter().find(|(r, _)| r.end == probe))
        .or_else(|| names.first())
        .map(|(_, name)| name.clone())
        .or_else(|| story.paras.get(pi).map(|format| doc.styles.resolve_para(format).1.language))
        .unwrap_or_default();
    let spans = language_spans(doc, story, std::iter::once((pi, paragraph.clone())));
    let chains = language_spans_with(doc, story, std::iter::once((pi, paragraph.clone())), language_chain);
    let lists = WordLists::for_document(doc);
    // As in `proof_issues`: the word lists decide, not craft-proof's copies of them.
    let issue = craft_proof::without_user_words(|| {
        // Suggestions for the word at `at` only.
        let mut issues = paragraph_issues(story, &lists, false, &mut SuggestionCache::new(), paragraph.clone(), &spans, &chains);
        let tags = language_spans_with(doc, story, std::iter::once((pi, paragraph)), designcraft_doc::language_tag);
        tag_issues(&mut issues, &tags);
        issues.into_iter().find(|i| i.range.contains(&at) || i.range.end == at).and_then(|mut issue| {
            let found = craft_proof::suggest_in(story.text.get(issue.range.clone())?, MAX_SUGGESTIONS, issue.lang);
            issue.suggestions = lists.without_removed(found, chain_at(&chains, issue.range.start));
            issue_value(sid, &story.text, issue)
        })
    });
    Ok(json!({
        "language": language,
        "tag": designcraft_doc::language_tag(&language),
        "checked": language_checked(&language),
        "issue": issue,
    }))
}

/// Text rebuilt from its source (endnotes, a table of contents, an index): an edit here wouldn't last.
pub fn generated(d: &designcraft_doc::Document, sid: StoryId) -> bool {
    d.endnote_story == Some(sid) || d.tocs.iter().any(|t| t.story == sid) || d.index.as_ref().is_some_and(|i| i.story == sid)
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
    let languages: Vec<Value> = names
        .iter()
        .map(|name| {
            let dictionaries = language_key(name).map_or(0, |key| s.user_dictionary_count(&key));
            json!({"language": name, "tag": designcraft_doc::language_tag(name), "checked": language_checked(name), "userDictionaries": dictionaries})
        })
        .collect();
    Ok(json!({"languages": languages}))
}

/// Hunspell dictionaries in the `dictionaries` folder of `settings` (the caller's settings folder)
/// are read before the system's, and the user dictionaries listed there
/// ([`crate::dictionaries`]) apply to every session made from now on. The folder isn't created
/// until a user dictionary list is saved. Nothing on the web, or with `DESIGNCRAFT_NO_PREFS` set
/// (the settings folder is not read then).
///
/// Keep the returned guard until the app ends: dropping it removes this session's locks on the
/// user dictionary files.
#[must_use = "dropping the guard removes the user dictionary locks at once"]
pub fn use_settings_dictionaries(settings: Option<std::path::PathBuf>) -> crate::dictionaries::DictionaryLocks {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var_os("DESIGNCRAFT_NO_PREFS").is_none() {
        super::dictionary_install::use_settings_folder(settings.clone());
        craft_proof::set_dictionaries_folder(settings.as_ref().map(|dir| dir.join("dictionaries")));
        if let Some(dir) = &settings {
            crate::dictionaries::open_default(dir);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = settings;
    crate::dictionaries::DictionaryLocks::new()
}

/// `dictionary.hyphenate`: the breaks composition finds in a word on its own, without hyphenation
/// exceptions or paragraph limits.
fn hyphenate(s: &mut Session, p: &Value) -> Result<Value> {
    use designcraft_compose::hyphen::{Lang, Source, installed_breaks, installed_language, word_breaks_in};
    let word = exception_word(str_param(p, "word").unwrap_or(""));
    if word.is_empty() {
        return Err(bad("dictionary.hyphenate", "missing word"));
    }
    let language = match str_param(p, "language").map(str::trim).filter(|l| !l.is_empty() && *l != "*") {
        Some(language) => language.to_owned(),
        None => {
            s.doc().map_or_else(|_| "English: USA".to_owned(), |st| st.doc.styles.resolve_para(&designcraft_doc::ParaFormat::default()).1.language)
        }
    };
    // Installed hyphenation first, then the bundled patterns or dictionary, then the heuristic.
    let installed = installed_language(&language).and_then(|lang| installed_breaks(&word, lang));
    let (breaks, source) = match installed {
        Some(breaks) => (breaks, "installed"),
        None => {
            let (breaks, source) = Lang::for_language(&language).map_or((Vec::new(), Source::None), |lang| word_breaks_in(&word, lang));
            let source = match source {
                Source::Patterns => "patterns",
                Source::Dictionary => "dictionary",
                Source::Heuristic => "heuristic",
                Source::None => "none",
            };
            (breaks, source)
        }
    };
    let source = if breaks.is_empty() { "none" } else { source };
    let mut marked = String::with_capacity(word.len() + breaks.len());
    for (i, c) in word.chars().enumerate() {
        if breaks.contains(&i) {
            marked.push('~');
        }
        if c == '~' {
            marked.push('\\');
        }
        marked.push(c);
    }
    Ok(json!({"word": marked, "source": source}))
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let d = &st.doc;
    let want_sugg = p.get("suggestions").and_then(Value::as_bool).unwrap_or(true);
    let stories: Vec<StoryId> = match p.get("story").and_then(Value::as_u64) {
        Some(id) => vec![StoryId(id)],
        None => d.stories.keys().copied().collect(),
    };
    let stories = stories.into_iter().filter(|sid| !generated(d, *sid));
    let lists = WordLists::for_document(d);
    let mut out = Vec::new();
    for sid in stories {
        let Some(story) = d.story(sid) else { continue };
        out.extend(proof_issues(d, story, &lists, want_sugg).into_iter().filter_map(|issue| issue_value(sid, &story.text, issue)));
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
        let (mut s, _) = session_with("Typography pages composed arranging quickly layouts stopped typograpy designcraft designcraft-based.");
        let found = flagged(&mut s);
        assert!(found.contains(&"typograpy".to_owned()), "{found:?}");
        for word in ["Typography", "pages", "composed", "arranging", "quickly", "layouts", "stopped"] {
            assert!(!found.iter().any(|w| w == word), "{word} in {found:?}");
        }
        assert!(found.contains(&"designcraft".to_owned()), "{found:?}");
        let r = s.execute("spelling.check", &json!({})).unwrap();
        let typograpy = r.as_array().unwrap().iter().find(|m| m["word"] == "typograpy").unwrap();
        assert!(typograpy["suggestions"].as_array().unwrap().iter().any(|v| v == "typography"));
        // A user word counts alone and as a part of a hyphenated compound.
        s.execute("spelling.addWord", &json!({"word": "designcraft"})).unwrap();
        let found = flagged(&mut s);
        assert!(!found.iter().any(|w| w.contains("designcraft")), "{found:?}");
        assert!(found.contains(&"typograpy".to_owned()));
    }

    #[test]
    fn user_dictionary_replaces_and_counts() {
        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        s.execute("spelling.setWords", &serde_json::json!({"words": ["Zorbo", " zorbo", "", "Quux"]})).unwrap();
        assert_eq!(s.execute("spelling.words", &serde_json::json!({})).unwrap(), serde_json::json!(["quux", "zorbo"]));
        let mut story = designcraft_doc::Story::new(designcraft_doc::StoryId(1));
        story.insert(0, "zorbo qwzx");
        let doc = &s.doc().unwrap().doc;
        let bad = misspellings(doc, &story, &WordLists::for_document(doc));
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
        assert!(words.contains(&"Thw") && words.contains(&"jumpd"), "{words:?}");
        assert!(!words.iter().any(|w| ["quick", "brown", "fox", "over", "the", "NASA", "dog"].contains(w)), "{words:?}");
        let thw = r.as_array().unwrap().iter().find(|m| m["word"] == "Thw").unwrap();
        assert!(thw["suggestions"].as_array().unwrap().iter().any(|v| v == "The"), "in the word's own capitalization");
        s.execute("spelling.addWord", &json!({"word": "jumpd"})).unwrap();
        let words = flagged(&mut s);
        assert!(words.contains(&"Thw".to_owned()) && !words.contains(&"jumpd".to_owned()));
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
        let text = |s: &Session| s.doc().unwrap().doc.story(StoryId(story)).unwrap().text.clone();
        let before = text(&s);
        let stale = s.execute("spelling.change", &json!({"story": story, "start": 0, "end": 3, "to": "x", "word": "ete"}));
        assert!(stale.is_err(), "the word given is no longer there");
        assert_eq!(text(&s), before);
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
        assert_eq!(s.execute("spelling.check", &json!({"story": list, "suggestions": false})).unwrap(), json!([]));
        assert_eq!(s.execute("spelling.at", &json!({"story": list, "at": 5})).unwrap(), Value::Null);
        assert!(s.execute("spelling.change", &json!({"story": list, "start": 0, "end": 1, "to": "x"})).is_err());
    }

    /// Each run is checked in its own language: French and Spanish words are never English
    /// misspellings, and text in a language whose dictionary didn't load is reported unchecked,
    /// not correct.
    #[test]
    fn each_run_is_checked_in_its_own_language() {
        let (english, french) = ("The qick fox ", "mange une pomme ");
        let (mut s, story) = session_with(&format!("{english}{french}el perro come."));
        let spanish_at = english.len() + french.len();
        for (anchor, focus, language) in [(english.len(), spanish_at, "French"), (spanish_at, spanish_at + 14, "Spanish")] {
            s.execute("text.select", &json!({"story": story, "anchor": anchor, "focus": focus})).unwrap();
            s.execute("type.char", &json!({"attrs": {"language": language}})).unwrap();
        }
        let r = s.execute("spelling.check", &json!({"suggestions": false})).unwrap();
        let found: Vec<(usize, String, String)> = r
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["start"].as_u64().unwrap() as usize, m["word"].as_str().unwrap().to_owned(), m["language"].as_str().unwrap().to_owned()))
            .collect();
        assert!(found.iter().any(|(_, w, _)| w == "qick"), "the English misspelling is reported: {found:?}");
        let foreign = |start: usize| start >= english.len();
        assert!(
            found.iter().filter(|(start, ..)| foreign(*start)).all(|(_, _, language)| !language.starts_with("en")),
            "French and Spanish words are never English misspellings: {found:?}"
        );
        let status = s.execute("spelling.status", &json!({})).unwrap();
        let checked = |name: &str| status["languages"].as_array().unwrap().iter().find(|l| l["language"] == name).map(|l| l["checked"].clone());
        assert!(status["languages"].as_array().unwrap().iter().any(|l| l["checked"] == json!(true)), "English is checked");
        // Whether a dictionary loaded on this machine.
        let (has_french, has_spanish) =
            (craft_proof::missing_dictionary(Some("fr")).is_none(), craft_proof::missing_dictionary(Some("es")).is_none());
        assert_eq!(checked("French"), Some(json!(has_french)));
        assert_eq!(checked("Spanish"), Some(json!(has_spanish)), "Spanish has spelling rules, but no dictionary means unchecked");
        if !has_french {
            assert!(found.iter().all(|(start, ..)| !(english.len()..spanish_at).contains(start)), "no marks in unchecked text");
            let at = s.execute("spelling.at", &json!({"story": story, "at": english.len() + 2})).unwrap();
            assert_eq!((at["language"].as_str(), at["checked"].as_bool(), at["issue"].is_null()), (Some("French"), Some(false), true));
        }
        if !has_spanish {
            let at = s.execute("spelling.at", &json!({"story": story, "at": spanish_at + 4})).unwrap();
            assert_eq!((at["language"].as_str(), at["checked"].as_bool()), (Some("Spanish"), Some(false)));
        }
    }

    /// craft-proof reads a whole text typed in Vietnamese as Vietnamese; a Vietnamese-tagged run
    /// must not take the English run beside it along.
    #[test]
    fn a_vietnamese_run_leaves_the_english_beside_it_checked() {
        let english = "The typograpy ";
        let (mut s, story) = session_with(&format!("{english}Anh ơi, đẹp quá."));
        s.execute("text.select", &json!({"story": story, "anchor": english.len(), "focus": english.len() + "Anh ơi, đẹp quá.".len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "vi_VN"}})).unwrap();
        assert!(flagged(&mut s).contains(&"typograpy".to_owned()));
    }

    /// The embedded English dictionaries hold only the unaccented spelling; accented words the
    /// bundled English list knows aren't misspelled, with a plural or possessive `s` either.
    #[test]
    fn accented_english_words_are_not_misspelled() {
        let (mut s, _) = session_with("A café, two cafés, the résumé and a naïve façade; Café’s décor. A zqcafé.");
        let found = flagged(&mut s);
        assert_eq!(found, vec!["zqcafé".to_owned()], "only the made-up word is flagged");
    }

    /// A word flagged many times gets the same suggestions each time.
    #[test]
    fn a_repeated_word_gets_the_same_suggestions() {
        let (mut s, _) = session_with("typograpy and typograpy.\ntypograpy again.");
        let r = s.execute("spelling.check", &json!({})).unwrap();
        let found: Vec<&Value> = r.as_array().unwrap().iter().filter(|m| m["word"] == "typograpy").collect();
        assert_eq!(found.len(), 3);
        assert!(!found[0]["suggestions"].as_array().unwrap().is_empty());
        assert!(found.iter().all(|m| m["suggestions"] == found[0]["suggestions"]));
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
