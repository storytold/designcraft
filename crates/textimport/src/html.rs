//! HTML (a fragment another application put on the clipboard, or a `.html` file): read by
//! craft-html into a craft-wordmodel document, then placed the same way as a Word file. Tables
//! keep their merged cells and text its emphasis; scripts are skipped and nesting is capped by
//! the reader, table sizes by craft-flow's limits.

use crate::{ImportError, Imported, docx, markdown};

/// True for the HTML extensions.
pub fn is_html(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm")
}

pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    // The encoding a byte-order mark or the markup's own `meta` names, else UTF-8 or a guess.
    let text = crate::drop_story_markers(&craft_html::doc::decode(bytes));
    // A fragment takes the document's own formatting, as a paste should (not a web page's defaults).
    let mut doc = craft_html::doc::import(&text);
    // Character references (`&#xE002;`) are decoded by the reader, past the filter above.
    markdown::drop_markers_in_blocks(&mut doc.body);
    Ok(docx::import_document_from(&doc, docx::Source::Html))
}
