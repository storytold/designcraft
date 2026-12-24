//! Story markers for agents: the point markers and condition and tracked-change spans of a story
//! or one of its table cells.

use designcraft_doc::marks::point_kind_name;
use designcraft_doc::{ANCHOR_MARK, CellAddr, ENDNOTE_REF, FOOTNOTE_REF, FOOTNOTE_TABLE, NOTE_MARK, OBJECT_MARK, PointAt, Story, StoryId, XREF_MARK};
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
        "{story?: id (default the text selection's story), table?: id, row?: int, col?: int (a cell of `story`, all three or none), from?: byte offset, to?: byte offset (default the whole text)} → {story, points: [{kind, pos, index, id?, target?, caption? (an object's caption item id)}], spans: [{start, end, conditions, change}]}",
        has_doc,
        marks
    )]
}

/// A JSON offset as a byte offset, clamped (the story clamps it to its text).
fn offset(v: u64) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// Parameter `key`, absent or null as `None`; any other value must be an unsigned integer, so a
/// malformed id is an error rather than a quiet fall back to the selection or the whole text.
fn uint(p: &Value, key: &str) -> Result<Option<u64>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(ID, format!("`{key}` must be an unsigned integer"))),
    }
}

fn marks(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let sid = match uint(p, "story")? {
        Some(id) => StoryId(id),
        None => d.selection.text.map(|t| t.story).ok_or_else(|| bad(ID, "no story"))?,
    };
    let host = d.doc.story(sid).ok_or_else(|| bad(ID, "no story"))?;
    let st = match [uint(p, "table")?, uint(p, "row")?, uint(p, "col")?] {
        [None, None, None] => host,
        [Some(table), Some(row), Some(col)] => {
            let (mut row, mut col) = (offset(row), offset(col));
            // A position a merged cell covers names its owner; `owner` reads a flat grid, so a
            // column past the last one would land in the next row.
            if let Some(t) = host.find_table(table).filter(|_| table != FOOTNOTE_TABLE) {
                if row >= t.nrows() || col >= t.ncols() {
                    return Err(bad(ID, "no such cell"));
                }
                (row, col) = t.owner(row, col);
            }
            d.doc.text_story(sid, Some(CellAddr { table, row, col })).ok_or_else(|| bad(ID, "no such cell"))?
        }
        _ => return Err(bad(ID, "give table, row and col together")),
    };
    let from = uint(p, "from")?.map_or(0, offset);
    let to = uint(p, "to")?.map_or(usize::MAX, offset);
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
    if pt.ch == OBJECT_MARK
        && let Some(caption) = st.objects.get(i).and_then(|x| x.caption_id)
    {
        v["caption"] = json!(caption.0);
    }
    v
}
