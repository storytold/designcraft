//! `table.dragTracks`: an Alt-drag on a row or column border adds rows or columns after it, or,
//! dragged inward on the table's bottom or end edge, removes trailing ones.

use super::sizing::{MAX_TRACK, MIN_TRACK, check_border_frame, composed_row_heights};
use super::structure::shift_selection;
use super::target::{edit_table, target};
use super::{Document, Result, RowKind, Session, StoryId, Value, bad, json, str_param};
use crate::EngineError;

/// What a drag of `delta` on the border after track `index` does to tracks of `sizes`.
#[derive(Debug, PartialEq)]
enum Change {
    None,
    /// `n` new tracks after `index`: one of `size`, or (`size` is `None`) copies of track `index`.
    Add { n: usize, size: Option<f64> },
    /// The last `n` tracks go (before the rows or columns that must stay are counted).
    Remove(usize),
}

fn plan(sizes: &[f64], index: usize, delta: f64) -> Change {
    let Some(&s) = sizes.get(index) else { return Change::None };
    if delta > 0.0 {
        if delta < MIN_TRACK {
            return Change::None;
        }
        if s.is_nan() || s <= 0.0 || delta < 1.5 * s {
            return Change::Add { n: 1, size: Some(delta.clamp(MIN_TRACK, MAX_TRACK)) };
        }
        // `as` saturates, and the table limits refuse a count that large.
        return Change::Add { n: (delta / s).round() as usize, size: None };
    }
    if delta < 0.0 && index + 1 == sizes.len() {
        let end = sizes.iter().sum::<f64>() + delta;
        let mut start = 0.0;
        // A track goes when its middle lies past the dragged edge; the later ones then do too.
        let first_gone = sizes.iter().position(|&size| {
            let middle = start + size / 2.0;
            start += size;
            middle > end
        });
        return Change::Remove(first_gone.map_or(0, |k| sizes.len() - k));
    }
    Change::None
}

pub(super) fn drag_tracks(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.dragTracks";
    let column = match str_param(p, "axis") {
        Some("column") => true,
        Some("row") => false,
        _ => return Err(bad(ID, "axis must be column or row")),
    };
    let index = p.get("index").and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(ID, "index required"))?;
    let delta = p.get("delta").and_then(Value::as_f64).filter(|d| d.is_finite()).ok_or_else(|| bad(ID, "delta must be a finite number"))?;
    let g = target(s, p, ID)?;
    let st = s.doc()?;
    check_border_frame(st, p, g.story).map_err(|e| match e {
        EngineError::BadParams { msg, .. } => bad(ID, msg),
        e => e,
    })?;
    let t = st.doc.story(g.story).and_then(|x| x.tables.get(&g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let sizes: Vec<f64> = if column {
        t.columns.iter().map(|c| c.width).collect()
    } else {
        let cs = s.cache.get(&st.doc, g.story, None);
        composed_row_heights(&cs, t)
    };
    if index >= sizes.len() {
        return Err(bad(ID, format!("index {index} out of range")));
    }
    match plan(&sizes, index, delta) {
        Change::None if delta < 0.0 => Ok(json!({"removed": 0})),
        Change::None => Ok(json!({"added": 0})),
        Change::Add { n, size } => {
            let (rows, cols) = if column { (0, n) } else { (n, 0) };
            t.check_growth(rows, cols).map_err(|e| bad(ID, e))?;
            let at = index + 1;
            edit_table(s, &g, ID, |t| {
                if column {
                    let width = size.unwrap_or_else(|| t.columns.get(index).map_or(MIN_TRACK, |c| c.width));
                    t.insert_cols_from(at, n, width, index);
                } else {
                    // Copies keep the source row's height and mode; a single new row keeps its
                    // mode and is as tall as the drag.
                    t.insert_rows_from(at, n, index);
                    if let Some(h) = size
                        && let Some(row) = t.rows.get_mut(at)
                    {
                        row.height = h;
                    }
                }
                Ok(())
            })?;
            shift_selection(s, g.table, at, n, !column);
            Ok(json!({"added": n}))
        }
        Change::Remove(n) => {
            let len = sizes.len();
            // One column stays; rows stop at the first body row, so header rows are never reached.
            let keep = if column { 1 } else { t.rows.iter().position(|r| r.kind == RowKind::Body).map_or(len, |b| b + 1) };
            let n = n.min(len.saturating_sub(keep));
            if n == 0 {
                return Ok(json!({"removed": 0}));
            }
            edit_table(s, &g, ID, |t| {
                if column {
                    t.delete_cols(len - n, n);
                } else {
                    t.delete_rows(len - n, n);
                }
                Ok(())
            })?;
            Ok(json!({"removed": n}))
        }
    }
}

/// What a table gesture on the canvas changed, for the announcement after it commits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TableGesture {
    /// Rows (`column` false) or columns added (`change` above zero) or removed (below zero).
    Tracks { column: bool, change: isize },
    /// The whole table resized from its corner.
    ResizedTable,
}

/// The change the open table gesture would commit, read before its pointer release.
pub fn table_gesture_change(s: &Session) -> Option<TableGesture> {
    let st = s.active()?;
    let it = st.interaction.as_ref()?;
    let (cmd, p) = it.preview.as_ref()?;
    match cmd.as_str() {
        "table.resizeTable" => Some(TableGesture::ResizedTable),
        "table.dragTracks" => {
            let column = str_param(p, "axis")? == "column";
            let story = StoryId(p.get("story")?.as_u64()?);
            let table = p.get("table")?.as_u64()?;
            let count = |d: &Document| {
                let t = d.story(story)?.tables.get(&table)?;
                isize::try_from(if column { t.ncols() } else { t.nrows() }).ok()
            };
            let change = count(&st.doc)? - count(&it.doc)?;
            (change != 0).then_some(TableGesture::Tracks { column, change })
        }
        _ => None,
    }
}
