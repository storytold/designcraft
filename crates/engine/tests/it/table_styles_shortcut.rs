//! TBL-128: a keyboard chord belongs to at most one style, whatever its kind.
use designcraft_doc::TableStyle;
use designcraft_engine::Session;
use serde_json::json;
use std::sync::Arc;

#[test]
fn a_chord_belongs_to_one_style_across_all_kinds() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Body Text", "shortcut": "Cmd+Alt+1"})).unwrap();

    // Off macOS Ctrl is Cmd: the paragraph style's chord, so the cell style is refused and not created.
    let err = s.execute("style.cell.create", &json!({"name": "Grid Cell", "shortcut": "Ctrl+Alt+1"})).unwrap_err().to_string();
    assert!(err.contains("Body Text"), "{err}");
    assert!(s.execute("style.list", &json!({})).unwrap()["cell"].as_array().unwrap().iter().all(|n| n != "Grid Cell"));

    let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    Arc::make_mut(&mut doc.styles).table.push(TableStyle { name: "Grid".into(), shortcut: "Cmd+Alt+2".into(), ..Default::default() });
    let before = s.execute("style.list", &json!({})).unwrap()["shortcuts"].clone();
    assert!(before["table"].get("Grid").is_some(), "style.list reports table style shortcuts: {before}");

    // The paragraph style asking for the table style's chord is refused and keeps its own.
    let err = s.execute("style.paragraph.edit", &json!({"name": "Body Text", "shortcut": "Cmd+Alt+2"})).unwrap_err().to_string();
    assert!(err.contains("Grid"), "{err}");
    assert_eq!(s.execute("style.list", &json!({})).unwrap()["shortcuts"], before);
}
