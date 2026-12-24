//! HTML that another application put on the clipboard, already decoded to text by the clipboard
//! read: craft-html reads it into a craft-wordmodel document, which is then placed the same way as
//! a Word file. Tables keep their merged cells and text its emphasis. Scripts are skipped and
//! nesting is capped by the reader; table sizes are clamped as for Word, and one import builds at
//! most [`MAX_HTML_CELLS`] cells over all its tables.

use designcraft_doc::table::MAX_TABLE_CELLS;

use crate::{ImportError, Imported, docx, markdown};

/// Most table cells one HTML import builds, over all its tables: as many as one table may hold,
/// so every table within its own caps still comes in when it is the only one.
pub const MAX_HTML_CELLS: usize = MAX_TABLE_CELLS;

pub fn import(text: &str) -> Result<Imported, ImportError> {
    import_within(text, MAX_HTML_CELLS)
}

/// [`import`] with at most `budget` cells, counted twice before they are built: the cells the
/// reader makes from the markup, then the cells the document's tables become. Past it, nothing
/// is built and the import is [`ImportError::TooLarge`].
pub(crate) fn import_within(text: &str, budget: usize) -> Result<Imported, ImportError> {
    let too_large = || ImportError::TooLarge(format!("the copied HTML holds more than {budget} table cells"));
    let text = crate::drop_story_markers(text);
    if source_cells_over(&text, budget) {
        return Err(too_large());
    }
    // A fragment takes the document's own formatting, as a paste should (not a web page's defaults).
    let mut doc = craft_html::doc::import(&text);
    if docx::body_table_cells(&doc.body) > budget {
        return Err(too_large());
    }
    // Character references (`&#xE002;`) are decoded by the reader, past the filter above.
    markdown::drop_markers_in_blocks(&mut doc.body);
    Ok(docx::import_document_from(&doc, docx::Source::Html))
}

/// Whether the markup asks the reader for more than `budget` cells, counted from the raw text
/// without reading it. craft-html makes a cell for each `td` and `th` start tag and fills each
/// `rowspan` with covered cells (at most 1,000 rows; a `rowspan` of 0 runs to the end of its row
/// group). Every start tag begins with `<td` or `<th` in the text, so each such place counts, in
/// comments and scripts too, as the largest `rowspan` between it and the next one; a value that is
/// not plain digits (a character reference) counts as the most. The count is never below what
/// the reader builds. Stops at the budget.
fn source_cells_over(text: &str, budget: usize) -> bool {
    let b = text.as_bytes();
    let is_cell_tag = |i: usize| {
        b.get(i + 1..i + 3).is_some_and(|n| n.eq_ignore_ascii_case(b"td") || n.eq_ignore_ascii_case(b"th"))
            && b.get(i + 3).is_none_or(|&c| c.is_ascii_whitespace() || c == b'/' || c == b'>')
    };
    let mut cells = 0usize;
    let mut tags = text.match_indices('<').map(|(i, _)| i).filter(|&i| is_cell_tag(i)).peekable();
    while let Some(start) = tags.next() {
        let end = tags.peek().copied().unwrap_or(b.len());
        cells = cells.saturating_add(most_rows(b.get(start..end).unwrap_or_default()));
        if cells > budget {
            return true;
        }
    }
    false
}

/// The most rows a cell tag whose text starts `tag` can span: the largest `rowspan` value in it.
fn most_rows(tag: &[u8]) -> usize {
    const MAX_ROWSPAN: usize = 1000;
    const NAME: &[u8] = b"rowspan";
    let skip_ws = |mut i: usize| {
        while tag.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        i
    };
    let mut most = 1;
    for at in (0..tag.len()).filter(|&i| tag.get(i..i + NAME.len()).is_some_and(|n| n.eq_ignore_ascii_case(NAME))) {
        let mut i = skip_ws(at + NAME.len());
        if tag.get(i) != Some(&b'=') {
            // Another word, or `rowspan` with no value: one row.
            continue;
        }
        i = skip_ws(i + 1);
        let quote = tag.get(i).copied().filter(|&q| q == b'"' || q == b'\'');
        if quote.is_some() {
            i = skip_ws(i + 1);
        }
        let digits = tag.get(i..).unwrap_or_default().iter().take_while(|c| c.is_ascii_digit()).count();
        let after = match quote {
            Some(_) => skip_ws(i + digits),
            None => i + digits,
        };
        let ends = match quote {
            Some(q) => tag.get(after) == Some(&q),
            None => tag.get(after).is_none_or(|&c| c.is_ascii_whitespace() || c == b'>' || c == b'/'),
        };
        let rows = match std::str::from_utf8(tag.get(i..i + digits).unwrap_or_default()).ok().and_then(|d| d.parse::<usize>().ok()) {
            Some(n) if ends && n > 0 => n.min(MAX_ROWSPAN),
            _ if ends && digits == 0 => 1,
            _ => MAX_ROWSPAN,
        };
        most = most.max(rows);
    }
    most
}
