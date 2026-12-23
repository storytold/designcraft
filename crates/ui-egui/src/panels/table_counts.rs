//! The Rows and Columns count edit shared by the Table panel and the Control bar's table mode, so the two always
//! add and remove the same tracks with the same commands.

use crate::DesignApp;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    Rows,
    Columns,
}

/// A Rows or Columns field commit: `wanted` (at least 1) against the table's `current` count. A larger count adds
/// the difference after the last track (in reading order) in one command (one Undo; the engine refuses a count past the table's
/// limits as a whole); a smaller one deletes the trailing tracks, text included. An engine refusal goes to the
/// status line.
pub(crate) fn set_track_count(app: &mut DesignApp, story: &Value, table: &Value, axis: Axis, current: usize, wanted: usize) {
    let wanted = wanted.max(1);
    if current == 0 || wanted == current {
        return;
    }
    let last = current - 1;
    // `where` names a visual side: after the last column in reading order is its left in a right-to-left table.
    let rtl = app
        .session
        .active()
        .zip(story.as_u64().zip(table.as_u64()))
        .and_then(|(st, (sid, tid))| st.doc.story(designcraft_doc::StoryId(sid))?.find_table(tid).map(|t| t.options.direction))
        .is_some_and(|d| d == designcraft_doc::TextDirection::RightToLeft);
    let after = if rtl { "left" } else { "right" };
    let (id, params) = match (axis, wanted > current) {
        (Axis::Rows, true) => {
            ("table.insertRow", json!({"story": story, "table": table, "rows": [last, last], "where": "below", "count": wanted - current}))
        }
        (Axis::Rows, false) => ("table.deleteRow", json!({"story": story, "table": table, "rows": [wanted, last]})),
        (Axis::Columns, true) => {
            ("table.insertColumn", json!({"story": story, "table": table, "cols": [last, last], "where": after, "count": wanted - current}))
        }
        (Axis::Columns, false) => ("table.deleteColumn", json!({"story": story, "table": table, "cols": [wanted, last]})),
    };
    if let Err(e) = app.run(id, params) {
        app.status_error("Table", e);
    }
}
