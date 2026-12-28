//! Compose Using picks the hyphenation exceptions that compose a document: under `both` and
//! `document` the document's entry for a word breaks it, under `userDictionary` the user
//! dictionary's. Opening a file whose exceptions disagree with the user dictionary counts the
//! words for the window's word-list question. User dictionaries set during a data-merge preview
//! reach the template the preview puts back.
use designcraft_doc::{DictionaryWords, UserDictionaries};
use designcraft_engine::Session;
use serde_json::json;

/// 30 letters: too long for the frame, while either part fits a line after either break.
const WORD: &str = "quillfeatherbrookmeadowlarkfen";

/// The user dictionary breaks inside "br", where hyphenation patterns don't, so its break also
/// differs from the one composition finds with no exceptions.
fn user_dictionary() -> UserDictionaries {
    let words = DictionaryWords { language: "*".into(), exceptions: vec!["quillfeatherbr~ookmeadowlarkfen".into()], ..Default::default() };
    UserDictionaries { dictionaries: vec![words], ..Default::default() }
}

/// Where the story's first line ends, as a byte offset.
fn first_line_end(s: &mut Session, story: u64) -> u64 {
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.move", &json!({"dir": "lineEnd"})).unwrap()["pos"].as_u64().unwrap()
}

fn compose_using(s: &mut Session, story: u64, using: &str) -> u64 {
    s.execute("document.preferences", &json!({"composeUsing": using})).unwrap();
    first_line_end(s, story)
}

#[test]
fn compose_using_picks_the_exceptions_that_break_a_word() {
    let mut s = Session::new();
    s.set_user_dictionaries(user_dictionary());
    s.execute("file.new", &json!({})).unwrap();
    let text = format!("{WORD} and more");
    let story = s.execute("frame.create", &json!({"rect": [72, 72, 202, 400], "content": "text", "text": text})).unwrap()["story"].as_u64().unwrap();
    s.execute("hyphenation.addException", &json!({"word": "quillfeather~brookmeadowlarkfen"})).unwrap();

    let both = first_line_end(&mut s, story);
    let document = compose_using(&mut s, story, "document");
    let user = compose_using(&mut s, story, "userDictionary");
    assert!(both < WORD.len() as u64, "the word breaks inside: {both}");
    assert_eq!(both, document, "under both, the document's entry wins");
    assert!(
        document < user && user < WORD.len() as u64,
        "the user dictionary's break comes later in the word than the document's, inside it: {document} {user}"
    );

    s.set_user_dictionaries(UserDictionaries::default());
    let none = compose_using(&mut s, story, "userDictionary");
    assert_ne!(user, none, "the user dictionary's entry changes where the word breaks");
    s.set_user_dictionaries(user_dictionary());

    compose_using(&mut s, story, "both");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Exceptions.designcraft");
    s.execute("file.saveAs", &json!({"path": path})).unwrap();

    let mut reader = Session::new();
    reader.set_user_dictionaries(user_dictionary());
    let opened = reader.execute("file.open", &json!({"path": path})).unwrap();
    assert!(opened["wordListConflicts"].as_u64().is_some_and(|n| n > 0), "{opened}");
}

#[test]
fn new_document_defaults_name_compose_using_as_a_new_document_has_it() {
    let mut s = Session::new();
    let defaults = s.execute("prefs.documentDefaults", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let opened = s.execute("document.preferences", &json!({})).unwrap();
    for (k, v) in opened.as_object().unwrap() {
        assert!(defaults.get(k).is_some(), "the new-document defaults name {k}: {defaults}");
        if k == "composeUsing" {
            assert_eq!(defaults.get(k), Some(v), "a new document starts with the Compose Using the defaults name");
        }
    }
}

#[test]
fn anchors_listed_from_another_file_land_where_the_session_dictionaries_put_them() {
    // A user dictionary entry with a tilde before the word: it is never hyphenated.
    let never = || UserDictionaries {
        dictionaries: vec![DictionaryWords { language: "*".into(), exceptions: vec![format!("~{WORD}")], ..Default::default() }],
        ..Default::default()
    };
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    // Two lines fit the frame: hyphenated, the word ends the first line and starts the second;
    // whole, it takes a line of its own and the anchor after the last word is overset.
    let text = format!("aaaaaa {WORD} bbbbbbbb");
    let story = s.execute("frame.create", &json!({"rect": [72, 72, 272, 104], "content": "text", "text": text})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": text.len(), "focus": text.len()})).unwrap();
    s.execute("anchor.create", &json!({"name": "End"})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Anchors.designcraft");
    s.execute("file.saveAs", &json!({"path": path})).unwrap();

    let page = |s: &mut Session, p: serde_json::Value| s.execute("anchor.list", &p).unwrap()[0]["page"].clone();
    let hyphenated = page(&mut s, json!({}));
    s.set_user_dictionaries(never());
    let whole = page(&mut s, json!({}));
    assert_ne!(hyphenated, whole, "the user dictionary moves the anchor in the open document");
    assert_eq!(page(&mut s, json!({"path": path})), whole, "the file read from its path is composed with the same dictionaries");
}

/// A new document under a data-merge preview: the saved template is stashed and a filled copy
/// shows.
fn preview_a_record(s: &mut Session) {
    let st = s.active_mut().unwrap();
    let template = st.doc.clone();
    let mut filled = (*template).clone();
    filled.title = "record 1".into();
    st.preview_stash = Some(template);
    st.doc = std::sync::Arc::new(filled);
}

#[test]
fn user_dictionaries_set_during_a_data_preview_reach_the_template_it_restores() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    preview_a_record(&mut s);
    s.set_user_dictionaries(user_dictionary());
    s.stop_data_preview();
    let st = s.active().unwrap();
    assert_eq!(st.doc.dictionaries.generation, s.user_dictionaries().generation);
    assert!(!st.is_dirty(), "the restored template is still the saved document");
}

#[test]
fn cancelling_a_gesture_begun_before_a_data_preview_keeps_the_template_saved() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.begin_interaction("Move").unwrap();
    preview_a_record(&mut s);
    s.set_user_dictionaries(user_dictionary());
    s.cancel_interaction();
    let st = s.active().unwrap();
    assert_eq!(st.doc.dictionaries.generation, s.user_dictionaries().generation);
    assert!(!st.is_dirty(), "the template the gesture began on is still the saved document");
}

#[test]
fn user_dictionaries_set_after_a_gesture_is_cancelled_over_a_data_preview_leave_the_document_saved() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("data.source.select", &json!({"bytes": "TmFtZQpBZGEK", "name": "people.csv"})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_doc = st.doc.clone();
    s.begin_interaction("Move").unwrap();
    s.execute("data.preview", &json!({"record": 1})).unwrap();
    s.cancel_interaction();
    assert!(!s.active().unwrap().is_dirty(), "the gesture began on the saved document");
    s.set_user_dictionaries(user_dictionary());
    let st = s.active().unwrap();
    assert_eq!(st.doc.dictionaries.generation, s.user_dictionaries().generation);
    assert!(!st.is_dirty(), "and the document is still the saved one");
    s.stop_data_preview();
    assert!(!s.active().unwrap().is_dirty(), "also once the preview has ended");
}

/// The document, a preview's template, an interaction's snapshot and the saved document, each
/// being any of up to four documents: which of them are one document stays as it was.
#[test]
fn user_dictionaries_keep_which_documents_are_the_same() {
    use std::sync::Arc;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let choices = [None, Some(0), Some(1), Some(2)];
    for (stash, snapshot, saved) in choices.iter().flat_map(|a| choices.iter().flat_map(move |b| (0..4).map(move |c| (*a, *b, c)))) {
        let docs: Vec<_> = (0..4).map(|_| Arc::new((*s.active().unwrap().doc).clone())).collect();
        let case = format!("template {stash:?}, snapshot {snapshot:?}, saved {saved}");
        s.cancel_interaction();
        if snapshot.is_some() {
            s.begin_interaction("Move").unwrap();
        }
        let st = s.active_mut().unwrap();
        st.bump_revision();
        st.doc = docs[0].clone();
        st.preview_stash = stash.map(|i: usize| docs[i].clone());
        st.saved_doc = docs[saved].clone();
        let revision = st.revision;
        if let (Some(it), Some(i)) = (st.interaction.as_mut(), snapshot) {
            it.doc = docs[i].clone();
            it.revision = if i == 0 { revision } else { revision - 1 };
        }
        let held = |s: &Session| {
            let st = s.active().unwrap();
            let held = [Some(&st.doc), st.preview_stash.as_ref(), st.interaction.as_ref().map(|it| &it.doc), Some(&st.saved_doc)];
            held.map(|d| d.cloned())
        };
        let same = |held: &[Option<Arc<designcraft_doc::Document>>; 4]| {
            let ptr = |d: &Option<Arc<designcraft_doc::Document>>| d.as_ref().map(Arc::as_ptr);
            held.iter().flat_map(|a| held.iter().map(move |b| ptr(a) == ptr(b))).collect::<Vec<_>>()
        };
        let before = held(&s);

        s.set_user_dictionaries(user_dictionary());

        let after = held(&s);
        assert_eq!(same(&after), same(&before), "{case}");
        let generation = s.user_dictionaries().generation;
        assert!(after[..3].iter().flatten().all(|d| d.dictionaries.generation == generation), "{case}: all have them");
        let st = s.active().unwrap();
        assert_ne!(st.revision, revision, "{case}: text recomposes");
        if let Some(it) = &st.interaction {
            assert_eq!(it.revision == st.revision, Arc::ptr_eq(&it.doc, &st.doc), "{case}: a revision names one document");
        }
        assert_eq!(st.saved_revision == st.revision, !st.is_dirty(), "{case}");
    }
}
