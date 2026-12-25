//! FND-INTER: `button.press` runs on the preview state, never on the document.

use designcraft_doc::ItemId;
use designcraft_engine::Session;
use serde_json::{Value, json};

fn frame(s: &mut Session, x: f64) -> u64 {
    s.execute("frame.create", &json!({"rect": [x, 72.0, x + 60.0, 120.0]})).unwrap()["id"].as_u64().unwrap()
}

fn preview(s: &mut Session) -> Value {
    s.execute("button.previewState", &json!({})).unwrap()
}

#[test]
fn presses_step_states_and_show_objects_without_editing_the_document() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let parts: Vec<u64> = [72.0, 144.0, 216.0].map(|x| frame(&mut s, x)).to_vec();
    let m = s.execute("states.create", &json!({"ids": &parts})).unwrap()["id"].as_u64().unwrap();
    let (next, looping, hidden, shower) = (frame(&mut s, 300.0), frame(&mut s, 372.0), frame(&mut s, 444.0), frame(&mut s, 516.0));
    s.execute("button.addAction", &json!({"ids": [next], "action": "nextState", "object": m})).unwrap();
    s.execute("button.addAction", &json!({"ids": [looping], "action": "nextState", "object": m, "wrap": true})).unwrap();
    s.execute("button.set", &json!({"ids": [hidden], "action": "firstPage"})).unwrap();
    s.execute("button.hiddenUntilTriggered", &json!({"ids": [hidden], "hidden": true})).unwrap();
    s.execute("button.addAction", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": hidden, "show": true}]})).unwrap();

    let st = s.doc().unwrap();
    let (revision, undo_depth, dirty) = (st.revision, st.history.undo.len(), st.is_dirty());
    let state = |s: &mut Session| preview(s)["states"][m.to_string()].as_u64().unwrap();
    let last = (parts.len() - 1) as u64;

    let first = state(&mut s);
    for _ in 0..3 {
        s.execute("button.press", &json!({"id": next})).unwrap();
    }
    assert_eq!(state(&mut s), last, "Next without Loop stops at the last state");
    s.execute("button.press", &json!({"id": looping})).unwrap();
    assert_eq!(state(&mut s), first, "Next with Loop goes round to the first state");

    assert_eq!(preview(&mut s)["shown"][hidden.to_string()], false, "Hidden Until Triggered starts hidden");
    s.execute("button.press", &json!({"id": shower})).unwrap();
    assert_eq!(preview(&mut s)["shown"][hidden.to_string()], true, "the show/hide press shows it");

    let st = s.doc().unwrap();
    assert_eq!((st.revision, st.history.undo.len(), st.is_dirty()), (revision, undo_depth, dirty), "presses leave the document alone");
    assert!(!st.doc.item(ItemId(hidden)).unwrap().hidden, "the document keeps drawing the object");
}

#[test]
fn previous_view_is_unavailable_when_its_page_was_deleted() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3})).unwrap();
    let (to_last, to_first) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [to_last], "action": "page", "page": 2})).unwrap();
    s.execute("button.set", &json!({"ids": [to_first], "action": "page", "page": 0})).unwrap();
    s.execute("button.press", &json!({"id": to_last})).unwrap();
    s.execute("button.press", &json!({"id": to_first})).unwrap();
    assert_eq!(preview(&mut s)["canGoBack"], true);

    s.execute("layout.pages.delete", &json!({"pages": [2]})).unwrap();
    assert_eq!(preview(&mut s)["canGoBack"], false, "the view before is on the deleted page");
}

/// A viewer can't press what it doesn't show: a hidden button runs none of its actions until something shows it.
#[test]
fn a_hidden_button_runs_nothing_until_it_is_shown() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let (b, shower) = (frame(&mut s, 72.0), frame(&mut s, 200.0));
    s.execute("button.set", &json!({"ids": [b], "action": "lastPage"})).unwrap();
    s.execute("button.hiddenUntilTriggered", &json!({"ids": [b], "hidden": true})).unwrap();
    s.execute("button.addAction", &json!({"ids": [shower], "action": "showHide", "targets": [{"id": b, "show": true}]})).unwrap();
    let press = |s: &mut Session| s.execute("button.press", &json!({"id": b})).unwrap()["effects"].clone();
    let page = preview(&mut s)["page"].clone();

    let hidden = press(&mut s);
    let skipped = hidden.as_array().is_some_and(|e| !e.is_empty() && e.iter().all(|e| e["skipped"]["reason"] == "hidden"));
    assert!(skipped, "every action is skipped as hidden: {hidden}");
    assert_eq!(preview(&mut s)["page"], page, "the press turned no page");

    s.execute("button.press", &json!({"id": shower})).unwrap();
    let shown = press(&mut s);
    assert!(shown[0].get("goToPage").is_some(), "shown, it runs: {shown}");
    assert_ne!(preview(&mut s)["page"], page);
}

/// The preview starts on the page the caller names (the page in view), and Reset can name one too.
#[test]
fn the_preview_starts_on_the_page_it_is_given() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3})).unwrap();
    let b = frame(&mut s, 72.0);
    s.execute("button.set", &json!({"ids": [b]})).unwrap();
    s.execute("button.press", &json!({"id": b, "page": 2, "event": "rollOver"})).unwrap();
    assert_eq!(preview(&mut s)["page"], 2, "a press with no preview running starts it on the given page");

    s.execute("button.resetPreview", &json!({"page": 1})).unwrap();
    assert_eq!(preview(&mut s)["page"], 1, "a reset starts the preview again on the given page");
    s.execute("button.press", &json!({"id": b, "page": 2, "event": "rollOver"})).unwrap();
    assert_eq!(preview(&mut s)["page"], 1, "a running preview keeps its page");

    assert!(s.execute("button.resetPreview", &json!({"page": 3})).is_err(), "a page past the last is refused");
}
