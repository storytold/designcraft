//! `table.dragTracks`: Alt-dragging a table border adds or removes rows and columns.

use std::sync::Arc;

use designcraft_doc::{StoryId, Table};
use designcraft_engine::Session;
use serde_json::{Value, json};

/// A table at the caret of a new text frame, made by `table.insert` with `params`. Returns the
/// session and the `{story, table}` the drag commands target.
fn table_fixture(params: Value) -> (Session, Value) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 560, 760], "content": "text", "text": ""})).unwrap();
    let story = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &params).unwrap()["table"].as_u64().unwrap();
    (s, json!({"story": story, "table": table}))
}

fn table(s: &Session, at: &Value) -> Arc<Table> {
    let story = StoryId(at["story"].as_u64().unwrap());
    s.doc().unwrap().doc.story(story).unwrap().tables[&at["table"].as_u64().unwrap()].clone()
}

fn drag(s: &mut Session, at: &Value, axis: &str, index: usize, delta: f64) -> Value {
    let mut p = at.clone();
    p["axis"] = json!(axis);
    p["index"] = json!(index);
    p["delta"] = json!(delta);
    s.execute("table.dragTracks", &p).unwrap()
}

fn widths(t: &Table) -> Vec<f64> {
    t.columns.iter().map(|c| c.width).collect()
}

#[test]
fn alt_drag_past_one_and_a_half_tracks_adds_copies() {
    // The first column narrower than the others, so a copy of it is told apart from a copy of
    // its neighbour.
    let narrow = |s: &mut Session, at: &Value| {
        let mut p = at.clone();
        p["col"] = json!(0);
        p["width"] = json!(50);
        s.execute("table.setColumnWidth", &p).unwrap();
        widths(&table(s, at))
    };

    let (mut s, at) = table_fixture(json!({"rows": 2, "cols": 3}));
    let before = narrow(&mut s, &at);
    let source = before[0];
    assert!(before[1] != source, "{before:?}");
    drag(&mut s, &at, "column", 0, source * 3.0);
    let after = widths(&table(&s, &at));
    let added = after.len() - before.len();
    assert!(added > 1, "{after:?}");
    assert!(after[1..=added].iter().all(|&w| w == source), "copies are as wide as the source: {after:?}");

    let (mut s, at) = table_fixture(json!({"rows": 2, "cols": 3}));
    let before = narrow(&mut s, &at);
    drag(&mut s, &at, "column", 0, source * 0.5);
    let after = widths(&table(&s, &at));
    assert_eq!(after.len(), before.len() + 1, "{after:?}");
    assert!(after[1] != source, "a single new column is as wide as the drag: {after:?}");
}

#[test]
fn alt_drag_inward_removes_only_trailing_tracks_and_keeps_one() {
    // The end edge: columns go from the end, and one stays.
    let (mut s, at) = table_fixture(json!({"rows": 2, "cols": 3}));
    let before = table(&s, &at);
    let total: f64 = widths(&before).iter().sum();
    drag(&mut s, &at, "column", before.ncols() - 1, -10.0 * total);
    let after = table(&s, &at);
    assert!(after.ncols() >= 1 && after.ncols() < before.ncols(), "{} of {}", after.ncols(), before.ncols());

    // The bottom edge of a table with a header row: body rows go, but one stays and the header
    // row is never reached.
    let (mut s, at) = table_fixture(json!({"rows": 3, "cols": 2, "headerRows": 1}));
    let before = table(&s, &at);
    drag(&mut s, &at, "row", before.nrows() - 1, -10_000.0);
    let after = table(&s, &at);
    assert!(after.nrows() < before.nrows(), "{} of {} rows", after.nrows(), before.nrows());
    assert!(!after.body_rows().is_empty());
    assert_eq!(after.header_rows(), before.header_rows());

    // An inner border dragged inward changes nothing.
    let (mut s, at) = table_fixture(json!({"rows": 2, "cols": 3}));
    let before = s.doc().unwrap().doc.clone();
    drag(&mut s, &at, "column", 0, -20.0);
    assert_eq!(s.doc().unwrap().doc, before);
}

/// The previews a border gesture sends: `resizeBorder` by `delta`, or `dragTracks` with Alt.
fn border_preview(at: &Value, cmd: &str, index: usize, delta: f64) -> designcraft_engine::tools::Action {
    let mut p = at.clone();
    p["axis"] = json!("column");
    p["index"] = json!(index);
    p["delta"] = json!(delta);
    designcraft_engine::tools::Action::Preview(cmd.into(), p)
}

/// A release previews again with its own modifiers before it commits. When that preview fails, the gesture still
/// ends, and the failure is reported.
#[test]
fn a_release_whose_last_preview_fails_ends_the_gesture() {
    use designcraft_engine::tools::Action;
    let (mut s, at) = table_fixture(json!({"rows": 2, "cols": 3}));
    s.run_actions(vec![Action::Begin("Resize Column".into()), border_preview(&at, "table.resizeBorder", 0, 10.0)]).unwrap();
    let release = s.run_actions(vec![border_preview(&at, "table.dragTracks", 99, 40.0), Action::Commit]);
    assert!(release.is_err(), "the failed preview is reported");
    assert!(s.doc().unwrap().interaction.is_none(), "the gesture ended");
}

/// A release whose last preview fails commits nothing, so the journal holds no command that fails on replay.
#[test]
fn a_failed_release_preview_is_not_journaled() {
    use designcraft_engine::tools::Action;
    let (mut s, at) = table_fixture(json!({"rows": 2, "cols": 3}));
    s.run_actions(vec![Action::Begin("Resize Column".into()), border_preview(&at, "table.resizeBorder", 0, 10.0)]).unwrap();
    let journal = s.journal.len();
    let _ = s.run_actions(vec![border_preview(&at, "table.dragTracks", 99, 40.0), Action::Commit]);
    assert!(s.journal[journal..].is_empty(), "the refused preview is not journaled: {:?}", &s.journal[journal..]);
}

/// Alt released at the end of an Alt-drag: the release resizes, and the canvas announces no added column.
#[test]
fn the_announced_table_gesture_is_the_one_the_release_commits() {
    use designcraft_engine::tools::Action;
    let (mut s, at) = table_fixture(json!({"rows": 2, "cols": 3}));
    let cols = table(&s, &at).ncols();
    s.run_actions(vec![Action::Begin("Resize Column".into()), border_preview(&at, "table.dragTracks", 0, 40.0)]).unwrap();
    assert!(table(&s, &at).ncols() > cols, "the Alt preview adds a column");
    s.run_actions(vec![border_preview(&at, "table.resizeBorder", 0, 40.0), Action::Commit]).unwrap();
    assert_eq!(table(&s, &at).ncols(), cols, "the release resizes");
    assert_eq!(s.committed_table_gesture, None, "nothing added to announce");
    // And the other way: Alt pressed only at the release adds the column it announces.
    s.run_actions(vec![Action::Begin("Resize Column".into()), border_preview(&at, "table.resizeBorder", 0, 40.0)]).unwrap();
    s.run_actions(vec![border_preview(&at, "table.dragTracks", 0, 40.0), Action::Commit]).unwrap();
    assert_eq!(table(&s, &at).ncols(), cols + 1);
    assert_eq!(s.committed_table_gesture, Some(designcraft_engine::cmd::table::TableGesture::Tracks { column: true, change: 1 }));
}
