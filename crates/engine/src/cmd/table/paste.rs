//! Table › Paste Before / Paste After: whole rows or columns copied with Edit › Copy go in as new
//! tracks next to the target, turned when they are pasted onto the other kind of track.

use super::target::{in_table, target};
use super::{CellAddr, Result, Selection, Session, TableSel, TextSel, Value, bad, json};
use crate::clipboard::TrackKind;
use crate::cmd::object::CopyFrom;

/// Paste Before / Paste After: in a table, with a track copy to paste.
pub(super) fn has_track_copy(s: &Session) -> std::result::Result<(), String> {
    in_table(s)?;
    if s.copied_tracks.is_some() { Ok(()) } else { Err("copy whole rows or columns first".into()) }
}

pub(super) fn paste_before(s: &mut Session, p: &Value) -> Result<Value> {
    paste_tracks(s, p, false, "table.pasteBefore")
}

pub(super) fn paste_after(s: &mut Session, p: &Value) -> Result<Value> {
    paste_tracks(s, p, true, "table.pasteAfter")
}

/// Whole columns selected take columns, whole rows take rows; a caret, a partial range or the
/// whole table takes the copy's own kind. The tracks go before the target's first track or after
/// its last, and become the selection.
fn paste_tracks(s: &mut Session, p: &Value, after: bool, id: &str) -> Result<Value> {
    let copy = s.copied_tracks.clone().ok_or_else(|| bad(id, "copy whole rows or columns first"))?;
    let g = target(s, p, id)?;
    let (nr, nc) = {
        let st = s.doc()?.doc.story(g.story);
        let t = st.and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(id, "no table"))?;
        if !st.is_some_and(|x| x.cells_nest_within_limit(g.table, &copy.table)) {
            return Err(bad(id, "tables nest at most 8 deep"));
        }
        (t.nrows(), t.ncols())
    };
    let r = g.range;
    let copied_cols = copy.kind == TrackKind::Columns;
    // A caret (no cell selection and no target named in the params) is no track selection, even
    // in a one-row or one-column table where its cell spans the table.
    let named = ["rows", "row", "cols", "col"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()));
    let caret = !named && s.doc()?.selection.cells.is_none();
    let cols = match (r.c0 == 0 && r.c1 + 1 == nc, r.r0 == 0 && r.r1 + 1 == nr) {
        _ if caret => copied_cols,
        (true, false) => false,
        (false, true) => true,
        _ => copied_cols,
    };
    let turned = cols != copied_cols;
    let (first, last) = if cols { (r.c0, r.c1) } else { (r.r0, r.r1) };
    let (at, nb) = if after { (last + 1, last) } else { (first, first) };
    let (story, table) = (g.story, g.table);
    let frame = s.doc()?.selection.text.filter(|t| t.story == story).and_then(|t| t.frame);
    let here = s.doc().map(|st| (st.uid, st.identity_epoch))?;
    let copied_from = if copy.origin == here { CopyFrom::SameDocument } else { CopyFrom::OtherDocument };
    s.edit(|d, sel| {
        let (mut src, from) = crate::cmd::edit::adopt_tracks(d, (*copy.table).clone(), &copy.source, copied_from)?;
        // The copied cells' chains where they were copied from.
        let chains = from.copied_chains(&copy.regions, &src.cells);
        d.fresh_cell_table_ids(story, &mut src);
        let styles = std::sync::Arc::clone(&d.styles);
        let t = d.story_mut(story).and_then(|st| st.find_table_mut(table)).ok_or_else(|| bad(id, "no table"))?;
        let n = styles
            .keep_region_styles_inserting(t, &mut src, &chains, |t, src| t.insert_track_table(cols, at, nb, src, turned))
            .map_err(|e| bad(id, e))?;
        let range = t.track_range(cols, at, n);
        let (row, col) = t.owner(range.r0, range.c0);
        *sel = Selection {
            cells: Some(TableSel { story, table, range }),
            text: Some(TextSel { story, anchor: 0, focus: 0, frame, cell: Some(CellAddr { table, row, col }) }),
            ..Default::default()
        };
        Ok(json!({"pasted": n, "kind": if cols { "columns" } else { "rows" }, "turned": turned}))
    })
}
