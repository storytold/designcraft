//! HTML that another application put on the clipboard, already decoded to text by the clipboard
//! read: craft-html reads it into a craft-wordmodel document, which is then placed the same way as
//! a Word file. Tables keep their merged cells and text its emphasis. Scripts are skipped and
//! nesting is capped by the reader; table sizes are clamped as for Word.

use crate::{Imported, docx, markdown};

pub fn import(text: &str) -> Imported {
    let text = crate::drop_story_markers(text);
    // A fragment takes the document's own formatting, as a paste should (not a web page's defaults).
    let mut doc = craft_html::doc::import(&text);
    // Character references (`&#xE002;`) are decoded by the reader, past the filter above.
    markdown::drop_markers_in_blocks(&mut doc.body);
    docx::import_document_from(&doc, docx::Source::Html)
}
