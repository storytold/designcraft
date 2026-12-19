//! Clear Cells: empty the selected cells and keep the table's structure.

use super::target::{edit_table, target};
use super::{Result, Session, Value, bad, json};

/// `table.clearCells {story?, table?, rows?|row?, cols?|col?}` (spec section 6; TBL-P06 builds on
/// it). Returns `{"cleared": n}`, the owner cells whose content changed. `text.delete` and
/// `edit.clear` call it when cells are selected.
///
/// Each cleared cell keeps the paragraph and character format of its first character (the rule
/// of `Cell::blank_like`), its spans, fill, strokes, insets and style. A graphic cell loses its
/// graphic and becomes an empty text cell.
pub(crate) fn clear_cells(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.clearCells";
    let g = target(s, p, ID)?;
    let owners: Vec<(usize, usize)> = {
        let st = s.doc()?;
        let t = st.doc.story(g.story).and_then(|x| x.tables.get(&g.table)).ok_or_else(|| bad(ID, "no table"))?;
        t.selected_owners(g.range)
            .into_iter()
            .filter(|&(r, c)| t.cell(r, c).is_some_and(|cell| !cell.text.is_empty() || cell.graphic.is_some()))
            .collect()
    };
    // Nothing to empty: the document stays the same object, so no undo step is recorded.
    if owners.is_empty() {
        return Ok(json!({"cleared": 0}));
    }
    edit_table(s, &g, ID, |t| {
        for &(r, c) in &owners {
            if let Some(cell) = t.cell_mut(r, c) {
                cell.text = cell.blank_like().text;
                cell.graphic = None;
            }
        }
        Ok(json!({"cleared": owners.len()}))
    })
}
