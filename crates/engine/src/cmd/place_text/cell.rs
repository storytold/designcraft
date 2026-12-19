//! Text placed with the insertion point in a table cell: what a cell can hold of an import.

use designcraft_doc::{Document, Story, TABLE_ANCHOR, Table, TextSel};

/// The refusal for a caret in a cell that holds a graphic (as `text.insert` gives it).
pub(super) const GRAPHIC_CELL: &str = "a graphic cell holds no text; use Table › Convert Cell to Text Cell first";
/// Why a spreadsheet or a file with tables placed into a table cell arrives as tabbed text.
pub(super) const TABBED: &str = "tables were placed as tabbed text: a table cell can't hold a table";

/// Does the text selection sit in a table cell that holds a graphic?
pub(super) fn in_graphic_cell(d: &Document, t: &TextSel) -> bool {
    t.cell.filter(|c| c.footnote_id().is_none()).is_some_and(|c| {
        d.story(t.story).and_then(|s| s.tables.get(&c.table)).and_then(|tb| tb.cell(c.row, c.col)).is_some_and(|x| x.graphic.is_some())
    })
}

/// Marks of objects and anchors kept in a story's side lists; plain text inserted without its
/// list entry must not carry them.
const MARKS: [char; 8] = [
    designcraft_doc::FOOTNOTE_REF,
    designcraft_doc::ENDNOTE_REF,
    designcraft_doc::NOTE_MARK,
    designcraft_doc::XREF_MARK,
    designcraft_doc::OBJECT_MARK,
    designcraft_doc::ANCHOR_MARK,
    designcraft_doc::INDEX_MARK,
    TABLE_ANCHOR,
];

/// Marks the warning about left-out notes and anchored objects counts.
const NOTE_MARKS: [char; 4] = [designcraft_doc::FOOTNOTE_REF, designcraft_doc::ENDNOTE_REF, designcraft_doc::NOTE_MARK, designcraft_doc::OBJECT_MARK];

/// A table's text as tabbed text: rows as paragraphs, cells joined by tabs. A merged region's
/// text sits in its top-left cell; a cell's own breaks and tabs become spaces. The flag says
/// whether a cell held notes or anchored objects (left out).
fn tabbed(t: &Table) -> (String, bool) {
    let owners = t.owners();
    let cols = t.ncols();
    let mut dropped = false;
    let mut out = String::new();
    for r in 0..t.nrows() {
        if r > 0 {
            out.push('\n');
        }
        for c in 0..cols {
            if c > 0 {
                out.push('\t');
            }
            if owners.get(r * cols + c).is_some_and(|o| *o != (r, c)) {
                continue;
            }
            let text = t.cell(r, c).map_or("", |x| x.text.text.as_str());
            dropped |= text.contains(NOTE_MARKS);
            out.extend(
                text.chars()
                    .filter(|ch| !MARKS.contains(ch))
                    .map(|ch| if matches!(ch, '\n' | '\t' | designcraft_doc::FORCED_LINE_BREAK) { ' ' } else { ch }),
            );
        }
    }
    (out, dropped)
}

/// The imported story made fit for a table cell or a footnote: every table written as tabbed
/// text; footnotes, endnotes, notes, cross-references and anchored objects left out, as a paste
/// into a cell leaves them out. Returns the warnings that say so.
pub(super) fn for_cell(story: &Story) -> (Story, Vec<String>) {
    let mut out = story.clone();
    let mut dropped = story.text.contains(NOTE_MARKS);
    let mut anchored: Vec<(usize, u64)> = out.tables.keys().filter_map(|&id| Some((out.table_anchor(id)?, id))).collect();
    let converted = !out.tables.is_empty();
    // From the end, so earlier anchors keep their offsets.
    anchored.sort_unstable_by(|a, b| b.cmp(a));
    for (at, id) in anchored {
        let Some(table) = out.tables.get(&id).cloned() else { continue };
        let (text, lost) = tabbed(&table);
        dropped |= lost;
        // Deleting the anchor drops the table; its paragraph takes the rows.
        out.delete(at..at + TABLE_ANCHOR.len_utf8());
        out.insert(at, &text);
    }
    let mut out = super::super::edit::strip_objects(&out, true);
    while let Some(i) = out.text.find(designcraft_doc::OBJECT_MARK) {
        out.delete(i..i + designcraft_doc::OBJECT_MARK.len_utf8());
    }
    let mut warnings = Vec::new();
    if converted {
        warnings.push(TABBED.to_string());
    }
    if dropped {
        warnings.push("notes and anchored objects were left out of the cell".to_string());
    }
    (out, warnings)
}
