use std::sync::Arc;

use designcraft_doc::ItemId;
use designcraft_engine::{Session, cmd::base64_encode};
use serde_json::{Value, json};

fn document_with_text() -> (Session, Value) {
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    let frame = session
        .execute("frame.create", &json!({"rect": [0, 0, 100, 100], "content": "text", "text": "Keep this artwork", "caret": false}))
        .unwrap()["id"]
        .clone();
    (session, frame)
}

fn nest_groups(session: &mut Session, mut group: Value) {
    // Fixed synthetic reproduction, not a stress sweep: this legally edited document exceeded
    // the reader's JSON nesting budget. Exercise commands (and native preview generation on
    // Save), even if that makes this regression slower than a metadata-only format test.
    for _ in 0..48 {
        let sibling = session.execute("frame.create", &json!({"rect": [120, 0, 130, 10]})).unwrap()["id"].clone();
        group = session.execute("object.group", &json!({"ids": [group, sibling]})).unwrap()["id"].clone();
    }
}

/// The readability check encodes the document without image payloads; reopening must still
/// read the real archive's embedded image bytes.
#[test]
fn a_document_with_a_placed_image_saves_and_reopens_with_its_image_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("placed.designcraft");
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    let png = designcraft_render::Rendered { width: 4, height: 3, pixels: vec![200; 4 * 3 * 4] }.to_png();
    let placed = session.execute("file.place", &json!({"base64": base64_encode(&png), "name": "photo.png", "x": 0, "y": 0, "width": 72})).unwrap();
    let id = ItemId(placed["id"].as_u64().unwrap());

    session.execute("file.saveAs", &json!({"path": path})).expect("a document with a placed image saves");
    assert!(!session.doc().unwrap().is_dirty());

    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path": path})).expect("the saved document with an image reopens");
    let doc = &reopened.doc().unwrap().doc;
    let asset = doc.item(id).and_then(|item| item.graphic()).map(|graphic| graphic.asset).expect("the placed graphic survives");
    assert_eq!(doc.assets[&asset].data.load().unwrap().as_slice(), png.as_slice(), "the embedded image bytes survive");
}

#[test]
fn nested_group_save_is_readable_or_preserves_the_good_file_and_dirty_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested.designcraft");
    let (mut session, root) = document_with_text();
    session.execute("file.saveAs", &json!({"path": path})).unwrap();
    let good_bytes = std::fs::read(&path).unwrap();
    let mut baseline = Session::new();
    baseline.execute("file.open", &json!({"path": path})).expect("the previous saved file must be readable");
    nest_groups(&mut session, root);
    let before = session.doc().unwrap().clone();
    assert!(before.is_dirty());

    let saved = session.execute("file.save", &json!({}));
    let mut reopened = Session::new();
    match saved {
        Ok(_) => {
            assert!(!session.doc().unwrap().is_dirty(), "acknowledged Save is clean");
            reopened.execute("file.open", &json!({"path": path})).expect("acknowledged Save must produce a readable replacement");
            assert_eq!(*reopened.doc().unwrap().doc, *session.doc().unwrap().doc, "the complete artwork and text survive Save and reopen");
        }
        Err(_) => {
            let after = session.doc().unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), good_bytes, "refused Save leaves previous good bytes alone");
            assert!(after.is_dirty(), "refused Save retains dirty edits");
            assert_eq!(after.path, before.path, "refused Save keeps the original path");
            assert!(Arc::ptr_eq(&after.doc, &before.doc), "refused Save keeps the edited document");
            assert!(Arc::ptr_eq(&after.saved_doc, &before.saved_doc), "refused Save does not acknowledge edits");
            assert_eq!((after.revision, after.saved_revision), (before.revision, before.saved_revision));
            reopened.execute("file.open", &json!({"path": path})).expect("refused Save must leave a readable baseline");
            assert_eq!(*reopened.doc().unwrap().doc, *baseline.doc().unwrap().doc);
        }
    }
}

#[test]
fn nested_group_recovery_is_readable_or_preserves_the_previous_recoverable_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let recovery = dir.path().join("recovery");
    let (mut session, root) = document_with_text();
    session.execute("file.recovery.save", &json!({"dir": recovery})).unwrap();
    let uid = session.doc().unwrap().uid;
    let checkpoint = recovery.join(format!("{uid}.designcraft"));
    let metadata = recovery.join(format!("{uid}.json"));
    let good_bytes = std::fs::read(&checkpoint).unwrap();
    let good_metadata = std::fs::read(&metadata).unwrap();
    let baseline = designcraft_format::load(&good_bytes).expect("the previous checkpoint must be readable");
    nest_groups(&mut session, root);
    let before = session.doc().unwrap().clone();

    let saved = session.execute("file.recovery.save", &json!({"dir": recovery}));
    assert!(session.doc().unwrap().is_dirty(), "recovery must not acknowledge normal Save");
    assert!(Arc::ptr_eq(&session.doc().unwrap().doc, &before.doc), "checkpointing must not change dirty edits");
    let expected = match saved {
        Ok(_) => {
            let decoded = designcraft_format::load(&std::fs::read(&checkpoint).unwrap()).expect("accepted checkpoint must be readable");
            assert_eq!(decoded, *before.doc, "accepted recovery preserves the complete edited document");
            decoded
        }
        Err(_) => {
            assert_eq!(std::fs::read(&checkpoint).unwrap(), good_bytes, "refused checkpoint replacement preserves good recovery bytes");
            assert_eq!(std::fs::read(&metadata).unwrap(), good_metadata, "refusal does not consume or replace checkpoint metadata");
            baseline
        }
    };
    let mut recovered = Session::new();
    let result = recovered.execute("file.recovery.open", &json!({"dir": recovery})).unwrap();
    assert!(!result["opened"].as_array().unwrap().is_empty(), "the surviving checkpoint must actually recover");
    assert_eq!(*recovered.doc().unwrap().doc, expected, "the recoverable document retains artwork and text");
}

/// The document's file opens without a repair: every story threads exactly the frames that show
/// it, so the stories that come back are the ones that were saved.
fn assert_reopens_as_saved(session: &Session, case: &str) {
    let doc = &session.doc().unwrap().doc;
    assert_eq!(doc.check(), Ok(()), "{case}");
    let reopened = designcraft_format::load(&designcraft_format::save(doc).unwrap()).unwrap_or_else(|error| panic!("{case}: {error}"));
    assert_eq!(reopened.stories, doc.stories, "{case}");
}

/// Replacing what a frame holds takes the text frames in it out of their stories' threads, as
/// deleting them does: a story left threading a frame that is gone made a file that would not
/// open ("no such item i220", #1686).
#[test]
fn replacing_the_contents_of_a_frame_leaves_no_story_threading_a_frame_that_is_gone() {
    let png = base64_encode(&designcraft_render::Rendered { width: 4, height: 3, pixels: vec![200; 4 * 3 * 4] }.to_png());
    let text = base64_encode(b"Placed text");
    let holder_of_text = || {
        let (mut session, card) = document_with_text();
        let holder = session.execute("frame.create", &json!({"rect": [200, 0, 400, 200]})).unwrap()["id"].clone();
        session.execute("selection.set", &json!({"ids": [card]})).unwrap();
        session.execute("edit.copy", &json!({})).unwrap();
        session.execute("edit.pasteInto", &json!({"id": holder})).unwrap();
        (session, holder)
    };
    // Each command puts something else into the frame `id`.
    let cases: [(&str, &dyn Fn(&Value) -> Value); 7] = [
        ("edit.pasteInto", &|id| json!({"id": id})),
        ("object.qrCode", &|_| json!({"content": "https://example.com"})),
        ("file.place", &|id| json!({"base64": png, "name": "photo.png", "frame": id})),
        ("file.place", &|id| json!({"base64": text, "name": "notes.txt", "frame": id})),
        ("file.place", &|id| json!({"base64": text, "name": "clip.mp4", "frame": id})),
        ("place.drop", &|id| json!({"frame": id})),
        ("math.insert", &|id| json!({"latex": "x^2", "id": id})),
    ];
    for (command, params) in cases {
        let (mut session, holder) = holder_of_text();
        if command == "place.drop" {
            session.execute("file.place", &json!({"base64": png, "name": "photo.png", "loadCursor": true, "append": true})).unwrap();
        }
        session.execute("selection.set", &json!({"ids": [holder]})).unwrap();
        let params = params(&holder);
        let case = format!("{command} {params}");
        let stories = session.doc().unwrap().doc.stories.clone();

        session.execute(command, &params).unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_reopens_as_saved(&session, &case);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(session.doc().unwrap().doc.stories, stories, "{case}: Undo brings the replaced text back");
    }
}

/// Deleting the type from a path that is threaded to another frame takes only the path out of the
/// thread. The story used to go with it, leaving a frame that showed a story the file did not have.
#[test]
fn deleting_type_from_a_threaded_path_keeps_the_text_in_the_other_frame() {
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    let path = session.execute("line.create", &json!({"a": [0, 0], "b": [200, 0]})).unwrap()["id"].clone();
    session.execute("type.onPath", &json!({"id": path, "text": "Along the path and into the frame"})).unwrap();
    let frame = session.execute("text.thread", &json!({"from": path, "rect": [0, 50, 200, 100]})).unwrap()["to"].clone();

    session.execute("type.pathOptions", &json!({"id": path, "delete": true})).unwrap();

    assert_reopens_as_saved(&session, "type.pathOptions delete");
    let doc = &session.doc().unwrap().doc;
    let shown = doc.item(ItemId(frame.as_u64().unwrap())).and_then(|item| item.text_frame()).and_then(|text| doc.story(text.story));
    assert_eq!(shown.map(|story| story.text.as_str()), Some("Along the path and into the frame"));
}

/// An image or QR field put on a text frame replaces its text in the merged document's records. An
/// image on the web counts as missing and leaves the frame empty; one in a file is placed in it.
#[test]
fn merging_a_picture_field_into_a_text_frame_makes_a_document_that_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("photo.png");
    std::fs::write(&photo, designcraft_render::Rendered { width: 4, height: 3, pixels: vec![200; 4 * 3 * 4] }.to_png()).unwrap();
    let photo = photo.display().to_string();
    let web = "https://example.com/a";
    for (role, cell, placed) in [("qr", web, false), ("image", web, false), ("image", photo.as_str(), true)] {
        let case = format!("{role} {cell}");
        // Quoted: the folder the photo is in may have a comma in its name.
        let quoted = format!("\"{}\"", cell.replace('"', "\"\""));
        let csv = base64_encode(format!("Web\n{quoted}\n{quoted}\n").as_bytes());
        let (mut session, frame) = document_with_text();
        session.execute("data.source.select", &json!({"bytes": csv, "name": "people.csv"})).unwrap();
        session.execute("data.placeholder.add", &json!({"field": "Web", "role": role, "item": frame})).unwrap();
        let records = session.execute("data.merge", &json!({})).unwrap()["records"].as_u64().unwrap();
        assert_eq!(session.documents().len(), 2, "{case}: the merged document is a new one");
        let items = session.doc().unwrap().doc.spreads.iter().flat_map(|spread| spread.items.iter());
        let graphics = items.filter(|item| item.graphic().is_some()).count();
        assert_eq!(graphics as u64, if placed { records } else { 0 }, "{case}: the frames that show an image");
        assert_reopens_as_saved(&session, &case);
    }
}

/// A text frame anchored in the text a merged picture replaces goes with that text, and its story
/// goes with it. The merged document used to keep that story, threading the frame that was gone.
#[test]
fn merging_a_picture_over_text_that_holds_an_anchored_text_frame_makes_a_document_that_reopens() {
    let csv = base64_encode(b"Web\nhttps://example.com/a\nhttps://example.com/b\n");
    for role in ["qr", "image"] {
        let (mut session, frame) = document_with_text();
        let story = session.doc().unwrap().doc.item(ItemId(frame.as_u64().unwrap())).and_then(|item| item.text_frame()).unwrap().story;
        let note = session
            .execute("frame.create", &json!({"rect": [0, 200, 40, 220], "content": "text", "text": "Anchored", "caret": false}))
            .unwrap()["id"]
            .clone();
        session.execute("anchored.insert", &json!({"ids": [note], "story": story.0, "pos": 4})).unwrap();
        session.execute("data.source.select", &json!({"bytes": csv, "name": "people.csv"})).unwrap();
        session.execute("data.placeholder.add", &json!({"field": "Web", "role": role, "item": frame})).unwrap();
        assert_eq!(session.execute("data.merge", &json!({})).unwrap()["records"], 2, "{role}");
        assert_reopens_as_saved(&session, role);
    }
}
