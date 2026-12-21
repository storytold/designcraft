//! User dictionaries shared by every document: the first dictionary of a language's list that
//! lists a word decides, a missing file's words stop counting until it is relinked, each language
//! keeps a dictionary, a second session sees a locked file it can't edit, and ignored words are
//! per language and can be taken back.
use std::path::Path;
use std::sync::{Arc, Mutex};

use designcraft_engine::Session;
use designcraft_engine::dictionaries::DictionaryStore;
use serde_json::{Value, json};

use crate::settings_lock;

/// A word no dictionary knows.
const WORD: &str = "zqvorplex";

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A session using the store of `settings`, with an English document holding `WORD`.
fn session(settings: &Path) -> Session {
    let mut s = Session::new();
    s.set_dictionary_store(Some(Arc::new(Mutex::new(DictionaryStore::open(settings)))));
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 400, 200], "content": "text", "text": format!("A {WORD} here.")})).unwrap();
    s
}

fn flagged(s: &mut Session, word: &str) -> bool {
    let found = s.execute("spelling.check", &json!({"suggestions": false})).unwrap();
    found.as_array().unwrap().iter().any(|issue| issue["word"].as_str().is_some_and(|w| w.eq_ignore_ascii_case(word)))
}

fn rows(s: &mut Session, language: &str) -> Vec<Value> {
    s.execute("dictionary.list", &json!({"language": language})).unwrap()["dictionaries"].as_array().unwrap().clone()
}

fn state(s: &mut Session, language: &str, path: &Path) -> String {
    let row = rows(s, language).into_iter().find(|r| r["path"] == text(path)).unwrap();
    row["state"].as_str().unwrap().to_owned()
}

#[test]
fn the_first_listed_dictionary_decides_until_its_file_goes_missing() {
    let _held = settings_lock::hold();
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings");
    let (adds, removes) = (dir.path().join("adds.txt"), dir.path().join("removes.txt"));
    let mut s = session(&settings);
    assert!(flagged(&mut s, WORD), "unknown to the dictionary");

    for path in [&adds, &removes] {
        s.execute("dictionary.new", &json!({"language": "en-us", "path": text(path)})).unwrap();
    }
    s.execute("dictionary.addWord", &json!({"word": WORD, "language": "en-us", "dictionary": text(&adds)})).unwrap();
    s.execute("dictionary.addWord", &json!({"word": WORD, "language": "en-us", "list": "removed", "dictionary": text(&removes)})).unwrap();
    assert!(!flagged(&mut s, WORD), "the first dictionary adds it");
    s.execute("dictionary.move", &json!({"language": "en-us", "path": text(&removes), "index": 0})).unwrap();
    assert!(flagged(&mut s, WORD), "moved first, the dictionary that removes it decides");

    // The file and its removed-words file move away while the session runs.
    let moved = dir.path().join("moved");
    std::fs::create_dir(&moved).unwrap();
    for name in ["removes.txt", "removes.removed.txt"] {
        std::fs::rename(dir.path().join(name), moved.join(name)).unwrap();
    }
    assert_eq!(state(&mut s, "en-us", &removes), "missing");
    assert!(!flagged(&mut s, WORD), "a missing dictionary's words don't count");
    assert!(s.missing_dictionaries() > 0);

    let relinked = moved.join("removes.txt");
    s.execute("dictionary.relink", &json!({"language": "en-us", "path": text(&removes), "to": text(&relinked)})).unwrap();
    assert_eq!(rows(&mut s, "en-us")[0]["path"], text(&relinked), "relinked in its place in the list");
    assert!(flagged(&mut s, WORD), "relinked, its words count again");

    let default = settings.join("custom-dictionary.txt");
    let refused = s.execute("dictionary.remove", &json!({"language": "*", "path": text(&default)}));
    assert!(refused.unwrap_err().to_string().contains("Each language keeps at least one user dictionary."));
    assert!(rows(&mut s, "*").iter().any(|r| r["isDefault"] == json!(true)), "the default stays listed");
}

#[test]
fn a_second_session_uses_a_locked_dictionary_but_cannot_edit_it() {
    let _held = settings_lock::hold();
    let dir = tempfile::tempdir().unwrap();
    let mut first = session(dir.path());
    first.execute("dictionary.addWord", &json!({"word": WORD})).unwrap();

    let mut second = session(dir.path());
    let row = rows(&mut second, "*").into_iter().find(|r| r["isDefault"] == json!(true)).unwrap();
    assert_eq!(row["state"], "locked");
    assert!(row["lockedSince"].is_string(), "{row}");
    assert!(!flagged(&mut second, WORD), "a locked dictionary's words are used");
    let refused = second.execute("dictionary.addWord", &json!({"word": "zqother"})).unwrap_err().to_string();
    assert!(refused.contains("Locked by another"), "{refused}");

    // The first session ends and takes its lock with it.
    drop(first);
    second.execute("dictionary.addWord", &json!({"word": "zqother"})).unwrap();
    assert_eq!(rows(&mut second, "*")[0]["state"], "ok");
}

#[test]
fn a_word_ignored_for_one_language_stays_flagged_in_another_until_ignored_there() {
    let _held = settings_lock::hold();
    let word = "zqfrignorable";
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 400, 200], "content": "text", "text": format!("An {word} word.")})).unwrap();

    s.execute("spelling.ignoreWord", &json!({"word": word, "language": "fr"})).unwrap();
    assert!(flagged(&mut s, word), "ignored for French only");
    let ignored = s.execute("spelling.ignoredWords", &json!({"language": "fr"})).unwrap();
    assert!(ignored.as_array().unwrap().iter().any(|w| w == word), "{ignored}");

    s.execute("spelling.ignoreWord", &json!({"word": word, "language": "en-us"})).unwrap();
    assert!(!flagged(&mut s, word), "ignored for the run's language");
    let back = s.execute("spelling.unignoreWord", &json!({"word": word, "language": "en-us"})).unwrap();
    assert_eq!(back["unignored"], json!(true));
    assert!(flagged(&mut s, word), "taken back, it is flagged again");
    s.execute("spelling.unignoreWord", &json!({"word": word, "language": "fr"})).unwrap();
}
