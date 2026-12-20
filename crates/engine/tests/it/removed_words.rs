//! A word removed from the document's dictionary is misspelled even though the language's
//! dictionary knows it, until it is added again.
use designcraft_doc::{DictionaryWords, UserDictionaries};
use designcraft_engine::Session;
use serde_json::{Value, json};

fn flagged(s: &mut Session) -> Vec<String> {
    let found = s.execute("spelling.check", &json!({"suggestions": false})).unwrap();
    found.as_array().unwrap().iter().filter_map(|issue| issue["word"].as_str()).map(str::to_lowercase).collect()
}

#[test]
fn a_removed_word_is_flagged_until_it_is_added_again() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 400, 200], "content": "text", "text": "Pick which page to print."})).unwrap();
    let word = "which".to_owned();
    assert!(!flagged(&mut s).contains(&word), "the English dictionary knows it");

    s.execute("spelling.setWords", &json!({"list": "removed", "words": ["Which"]})).unwrap();
    assert!(flagged(&mut s).contains(&word), "removed words are misspelled");

    s.execute("spelling.addWord", &json!({"word": "which"})).unwrap();
    assert!(!flagged(&mut s).contains(&word), "added again, it is spelled correctly");
    let removed = s.execute("spelling.words", &json!({"list": "removed"})).unwrap();
    assert!(!removed.as_array().unwrap().iter().any(|w| w == "which"), "adding takes it out of the removed list: {removed}");
}

#[test]
fn an_added_word_matches_its_decomposed_spelling_in_the_text() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    // `e` plus a combining acute accent: the list stores the word composed.
    s.execute("frame.create", &json!({"rect": [36, 36, 400, 200], "content": "text", "text": "A zqprue\u{301}ba here."})).unwrap();
    let is_flagged = |s: &mut Session| flagged(s).iter().any(|w| w.starts_with("zqpru"));
    assert!(is_flagged(&mut s), "no dictionary knows it");

    s.execute("spelling.addWord", &json!({"word": "zqprue\u{301}ba"})).unwrap();
    assert!(!is_flagged(&mut s), "the decomposed text matches the stored composed word");
}

/// Merging the user dictionaries into the document keeps their priority: within a dictionary its
/// removed words beat its added ones, and a plain word an earlier dictionary lists keeps a later
/// dictionary's exception for it out.
#[test]
fn merging_user_dictionaries_keeps_their_priority() {
    let mut s = Session::new();
    let all =
        DictionaryWords { language: "*".into(), added: vec!["which".into(), "example".into()], removed: vec!["which".into()], ..Default::default() };
    let french = DictionaryWords { language: "fr".into(), exceptions: vec!["ex~ample".into()], ..Default::default() };
    s.set_user_dictionaries(UserDictionaries { dictionaries: vec![french, all], ..Default::default() });
    s.execute("file.new", &json!({})).unwrap();
    s.execute("dictionary.mergeIntoDocument", &json!({})).unwrap();

    let listed = |s: &mut Session, cmd: &str, p: Value| -> Vec<String> {
        s.execute(cmd, &p).unwrap().as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_owned).collect()
    };
    assert!(listed(&mut s, "spelling.words", json!({"list": "removed"})).contains(&"which".to_owned()), "the dictionary's removed word wins");
    let added = listed(&mut s, "spelling.words", json!({}));
    assert!(!added.contains(&"which".to_owned()), "a word is in one list only: {added:?}");
    assert!(added.contains(&"example".to_owned()));
    let exceptions = listed(&mut s, "hyphenation.list", json!({}));
    assert!(exceptions.is_empty(), "the All Languages dictionary decided `example` first: {exceptions:?}");
}
