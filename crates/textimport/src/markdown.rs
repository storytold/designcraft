//! Markdown (`.md`, `.markdown`): read by craft-markdown, the importer WordCraft uses, into a
//! craft-wordmodel document, then placed the same way as a Word file. Headings, lists, block
//! quotes and code become paragraph styles (Heading1…, ListParagraph, Quote, …) that the place
//! dialog's style map can point at the layout's own styles; emphasis becomes character
//! formatting and GitHub tables become real tables.

use std::sync::Arc;

use craft_wordmodel::Block;

use crate::{ImportError, Imported, docx};

/// True for the Markdown extensions (`.md` is read as plain text by the format detector; for
/// `.markdown` it finds no format at all).
pub fn is_markdown(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown")
}

pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    // craft-markdown splits lines only at LF.
    let text = crate::tagged::decode(bytes).replace("\r\n", "\n").replace('\r', "\n");
    let text = crate::drop_story_markers(&text);
    let mut doc = craft_markdown::import(&text);
    // Character references (`&#xE002;`) are decoded by the reader, past the filter above.
    drop_markers_in_blocks(&mut doc.body);
    let mut imported = docx::import_document_from(&doc, docx::Source::Markdown);
    // The reader only logs what it leaves out of a larger table, so the user is told from the
    // tables' size: one at a limit, or all of them near the cell budget, may have been cut.
    if tables_may_be_cut(&doc.body) {
        imported.warnings.push(format!(
            "Markdown tables keep {} columns and {} rows at most, and {} cells in all: a table this large may have been cut.",
            craft_wordmodel::table::MAX_COLS,
            craft_wordmodel::table::MAX_ROWS,
            craft_markdown::MAX_TABLE_CELLS
        ));
    }
    // Placed text carries no hyperlinks: [text](url) arrives as "text".
    if blocks_have_links(&doc.body) {
        imported.warnings.push("Link targets in the Markdown file were not imported: the linked text is placed without its address.".to_string());
    }
    Ok(imported)
}

/// Whether a run in `blocks` (tables' cells included) carries a link target.
fn blocks_have_links(blocks: &[Arc<Block>]) -> bool {
    blocks.iter().any(|b| match b.as_ref() {
        Block::Para(p) => p.runs.iter().any(|r| r.props.link.as_deref().is_some_and(|l| !l.is_empty())),
        Block::Table(t) => t.rows.iter().any(|r| r.cells.iter().any(|c| blocks_have_links(&c.blocks))),
    })
}

/// Whether a table reaches craft-markdown's column or row limit, or the tables hold so many cells
/// that the budget for them (which is shared by the document) may have run out.
fn tables_may_be_cut(blocks: &[Arc<Block>]) -> bool {
    let mut cells = 0usize;
    for block in blocks {
        if let Block::Table(t) = block.as_ref() {
            let cols = t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
            if cols >= craft_wordmodel::table::MAX_COLS || t.rows.len() >= craft_wordmodel::table::MAX_ROWS {
                return true;
            }
            cells = cells.saturating_add(t.rows.iter().map(|r| r.cells.len()).sum());
        }
    }
    cells > craft_markdown::MAX_TABLE_CELLS.saturating_sub(craft_wordmodel::table::MAX_COLS)
}

/// The story markers dropped from the text of `blocks`, tables' cells included.
pub(crate) fn drop_markers_in_blocks(blocks: &mut [Arc<Block>]) {
    for block in blocks {
        match Arc::make_mut(block) {
            Block::Para(p) => {
                if crate::drop_story_markers(&p.text).len() == p.text.len() {
                    continue;
                }
                // Runs count bytes: each one gives up the bytes of the markers inside it.
                let mut start = 0usize;
                for run in &mut p.runs {
                    let end = start.saturating_add(run.len);
                    let kept = p.text.get(start..end).map(|s| crate::drop_story_markers(s).len());
                    if let Some(kept) = kept {
                        run.len = kept;
                    }
                    start = end;
                }
                p.text = crate::drop_story_markers(&p.text);
            }
            Block::Table(t) => {
                for cell in t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()) {
                    drop_markers_in_blocks(&mut cell.blocks);
                }
            }
        }
    }
}
