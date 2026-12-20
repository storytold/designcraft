//! What automation reads about the fonts: `font.families` and the format of `font.list` entries.

use designcraft_engine::Session;
use designcraft_engine::cmd::base64_encode;
use serde_json::{Value, json};

/// The Document source lists nothing for a document without fonts of its own, and the document's
/// family once they are loaded.
#[test]
fn the_document_source_lists_the_documents_own_families() {
    const FAMILY: &str = "Families Own Serif";
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let document = |s: &mut Session| s.execute("font.families", &json!({"source": ["document"]})).unwrap();
    assert!(document(&mut s).as_array().is_some_and(Vec::is_empty), "{}", document(&mut s));
    let font = designcraft_fonts::testing::font_with(FAMILY, &['a']).unwrap();
    s.execute("font.loadDocumentFonts", &json!({"files": [{"path": "Document Fonts/Own.ttf", "base64": base64_encode(&font)}]})).unwrap();
    let listed = document(&mut s);
    assert!(listed.as_array().is_some_and(|rows| rows.iter().any(|row| row["family"] == FAMILY)), "{listed}");
}

/// Each `font.list` entry names its family's format, and a missing font has none.
#[test]
fn font_list_entries_carry_their_format() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Plain Gone"})).unwrap();
    let story = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": 6, "focus": 10})).unwrap();
    s.execute("type.char", &json!({"fontFamily": "Nonexistent Sans", "fontStyle": "Regular"})).unwrap();
    let l = s.execute("font.list", &json!({})).unwrap();
    let rows = l.as_array().unwrap();
    let (missing, found): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|row| row["missing"] == true);
    assert!(!missing.is_empty() && missing.iter().all(|row| row["format"].is_null()), "{l}");
    assert!(!found.is_empty() && found.iter().all(|row| row["format"].is_string()), "{l}");
}
