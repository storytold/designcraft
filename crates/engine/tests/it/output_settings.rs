//! Output settings stored with the document (`document.outputSettings`) and used with
//! `useDocumentSettings`.

use designcraft_engine::Session;
use serde_json::{Value, json};

const CREATED: i64 = 1_700_000_000;

/// The PDF `file.exportPdf` writes for `params`, as base64: equal strings are equal files.
fn pdf(s: &mut Session, mut params: Value) -> String {
    params["created"] = json!(CREATED);
    s.execute("file.exportPdf", &params).unwrap()["base64"].as_str().unwrap().to_string()
}

fn stored(s: &mut Session, kind: &str) -> Value {
    s.execute("document.outputSettings", &json!({"kind": kind})).unwrap()["settings"].clone()
}

#[test]
fn stored_settings_export_as_the_same_params_given_explicitly() {
    let settings = json!({
        "marks": {"crop": true, "bleed": true, "weight": 0.5},
        "standard": "x4",
        "compression": {"color": {"downsample": "bicubic", "ppi": 150}},
    });
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Stored"})).unwrap();
    s.execute("document.outputSettings", &json!({"kind": "pdfExport", "settings": settings})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(stored(&mut s, "pdfExport").is_null(), "undo removes the stored settings");
    s.execute("edit.redo", &json!({})).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stored.designcraft");
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    assert!(!stored(&mut s, "pdfExport").is_null(), "the settings are saved with the document");

    let from_document = pdf(&mut s, json!({"useDocumentSettings": true}));
    assert_eq!(from_document, pdf(&mut s, settings.clone()), "the stored settings export as the explicit params");
    assert_ne!(from_document, pdf(&mut s, json!({})), "the stored settings change the export");

    // An explicit object merges into the stored one: only the crop marks go.
    let without_crop = pdf(&mut s, json!({"useDocumentSettings": true, "marks": {"crop": false}}));
    let mut expected = settings;
    expected["marks"]["crop"] = json!(false);
    assert_eq!(without_crop, pdf(&mut s, expected), "an explicit mark changes only that mark");
    assert_ne!(without_crop, from_document);
}

#[test]
fn settings_the_command_would_refuse_are_not_stored() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    for (kind, settings) in
        [("pdfExport", json!({"pages": "1-2"})), ("pdfExport", json!({"standard": "x9"})), ("print", json!({"sequence": "odd", "spreads": true}))]
    {
        let r = s.execute("document.outputSettings", &json!({"kind": kind, "settings": settings}));
        assert!(r.is_err(), "{kind} {settings} is refused");
    }
    assert_eq!(s.doc().unwrap().doc, before, "a refused value leaves the document unchanged");
}
