//! Story markers for agents: the point markers and condition and tracked-change spans of a story
//! or one of its table cells.

use designcraft_doc::marks::point_kind_name;
use designcraft_doc::{ANCHOR_MARK, CellAddr, ENDNOTE_REF, FOOTNOTE_REF, NOTE_MARK, OBJECT_MARK, PointAt, Story, StoryId, XREF_MARK};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

const ID: &str = "story.marks";

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        query "story.marks",
        "Story Markers",
        [],
        None,
        "{story?: id (default the text selection's story), table?: id, row?: int, col?: int (a cell of `story`, all three or none), from?: byte offset, to?: byte offset (default the whole text)} → {story, points: [{kind, pos, index, id?, target?}], spans: [{start, end, conditions, change}]}",
        has_doc,
        marks
    )]
}

/// A JSON offset as a byte offset, clamped (the story clamps it to its text).
fn offset(v: u64) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

fn marks(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let sid = match p.get("story").and_then(Value::as_u64) {
        Some(id) => StoryId(id),
        None => d.selection.text.map(|t| t.story).ok_or_else(|| bad(ID, "no story"))?,
    };
    let host = d.doc.story(sid).ok_or_else(|| bad(ID, "no story"))?;
    let st = match ["table", "row", "col"].map(|k| p.get(k).and_then(Value::as_u64)) {
        [None, None, None] => host,
        [Some(table), Some(row), Some(col)] => {
            host.cell_story(&[CellAddr { table, row: offset(row), col: offset(col) }]).ok_or_else(|| bad(ID, "no such cell"))?
        }
        _ => return Err(bad(ID, "give table, row and col together")),
    };
    let from = p.get("from").and_then(Value::as_u64).map_or(0, offset);
    let to = p.get("to").and_then(Value::as_u64).map_or(usize::MAX, offset);
    let points: Vec<Value> = st.points(from..to).map(|pt| point_json(st, pt)).collect();
    let spans: Vec<Value> = st
        .attr_spans(from..to)
        .map(|sp| json!({"start": sp.range.start, "end": sp.range.end, "conditions": sp.conditions, "change": sp.change}))
        .collect();
    Ok(json!({"story": sid.0, "points": points, "spans": spans}))
}

fn point_json(st: &Story, pt: PointAt) -> Value {
    let mut v = json!({"kind": point_kind_name(pt.ch), "pos": pt.pos, "index": pt.index});
    let i = pt.index;
    let id = match pt.ch {
        FOOTNOTE_REF => st.notes.get(i).map(|x| x.id),
        ENDNOTE_REF => st.endnotes.get(i).map(|x| x.id),
        NOTE_MARK => st.editorial.get(i).map(|x| x.id),
        ANCHOR_MARK => st.anchors.get(i).map(|x| x.id),
        OBJECT_MARK => st.objects.get(i).map(|x| x.item.id.0),
        _ => None,
    };
    if let Some(id) = id {
        v["id"] = json!(id);
    }
    if pt.ch == XREF_MARK
        && let Some(x) = st.xrefs.get(i)
    {
        v["target"] = json!(x.target);
    }
    v
}
