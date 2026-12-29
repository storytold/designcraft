//! What a page hosting DesignCraft can call from JavaScript. A browser has no system fonts and
//! can't look beside a file it opens, so a page that holds a document's fonts hands them over.

/// Adds the faces of a font file (TrueType, OpenType or a collection) to the fonts every
/// document uses, and returns how many it added: 0 for bytes that aren't a font, or faces already
/// there. Call it for each font file before opening the document (`file.openBytes`), so the
/// document lays out in its own fonts and Find Font reports none of them missing.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn add_font(bytes: Vec<u8>) -> usize {
    designcraft_fonts::FontDb::global().add_font(bytes)
}

#[cfg(test)]
mod tests {
    use designcraft_engine::Session;
    use serde_json::{Value, json};

    /// #1870: a font a host page adds before opening a document is that document's font, not a
    /// missing one; bytes that aren't a font add nothing.
    #[test]
    fn a_font_added_before_opening_a_document_is_not_missing() {
        const FAMILY: &str = "Host Page Font Test";
        // A document whose text is set in the family.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"fontFamily": FAMILY, "fontStyle": "Regular"})).unwrap();
        let doc = s.execute("file.serialize", &json!({})).unwrap()["base64"].clone();
        let missing = |doc: &Value| {
            let mut s = Session::new();
            s.execute("file.openBytes", &json!({"name": "Hosted.designcraft", "base64": doc})).unwrap();
            let l = s.execute("font.list", &json!({})).unwrap();
            l.as_array().unwrap().iter().find(|f| f["family"] == FAMILY).map(|f| f["missing"].clone())
        };
        assert_eq!(missing(&doc), Some(json!(true)), "missing before the page adds it");
        assert_eq!(super::add_font(b"not a font".to_vec()), 0);
        let font = designcraft_fonts::testing::font_with(FAMILY, &['H', 'e', 'l', 'o']).unwrap();
        assert!(super::add_font(font.clone()) > 0);
        assert_eq!(super::add_font(font), 0, "already there");
        assert_eq!(missing(&doc), Some(json!(false)), "found once added");
    }
}
