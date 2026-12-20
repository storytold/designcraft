//! A word removed from the document's dictionary is misspelled even though the language's
//! dictionary knows it, until it is added again.
use designcraft_engine::Session;
use serde_json::json;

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
