use designcraft_doc::is_story_marker;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::{
    CellAddr, Content, ItemId, Point, Result, Selection, Session, StoryId, TextSel, Value, bad, bool_or, compose, floor_char_boundary, id_param,
    json, ok, point_param, str_param,
};

pub(crate) fn story_of(s: &Session, p: &Value) -> Option<StoryId> {
    let st = s.active()?;
    if let Some(v) = p.get("story").and_then(Value::as_u64) {
        return Some(StoryId(v));
    }
    let frame = id_param(p, "frame").or_else(|| st.selection.items.first().copied());
    if let Some(f) = frame {
        return st.doc.item(f).and_then(|i| i.text_frame()).map(|t| t.story);
    }
    st.selection.text.map(|t| t.story)
}

/// What a command that reads or edits a story was told to act on.
pub(crate) enum StoryTarget {
    /// A story: named directly, or the story of a frame that holds text.
    Story(StoryId),
    /// An explicit frame that holds no text yet. Only Fill with Placeholder Text converts it.
    TextlessFrame(ItemId),
}

/// The `story` id `p` gives `cmd`, checked: it must be an unsigned integer naming a story.
///
/// Ids come from callers and are hostile, and a target the document doesn't have is an error
/// rather than a quiet fall back to the selection, which read or edited another story (#1809).
fn explicit_story(doc: &designcraft_doc::Document, p: &Value, cmd: &str) -> Result<Option<StoryId>> {
    let Some(value) = p.get("story").filter(|v| !v.is_null()) else { return Ok(None) };
    let id = value.as_u64().ok_or_else(|| bad(cmd, "`story` must be an unsigned integer"))?;
    let sid = StoryId(id);
    if doc.story(sid).is_none() {
        return Err(bad(cmd, format!("no such story {id}")));
    }
    Ok(Some(sid))
}

/// The `frame` id `p` gives `cmd`, checked the same way, and what it holds: the story of a frame
/// that has text, or the frame itself when it has none.
fn explicit_frame(doc: &designcraft_doc::Document, p: &Value, cmd: &str) -> Result<Option<StoryTarget>> {
    let Some(value) = p.get("frame").filter(|v| !v.is_null()) else { return Ok(None) };
    let id = value.as_u64().ok_or_else(|| bad(cmd, "`frame` must be an unsigned integer"))?;
    let item = doc.item(ItemId(id)).ok_or_else(|| bad(cmd, format!("no such frame {id}")))?;
    Ok(Some(match item.text_frame() {
        Some(t) => StoryTarget::Story(t.story),
        None => StoryTarget::TextlessFrame(ItemId(id)),
    }))
}

/// The target `p` names for `cmd`, or `None` when it names neither and the selection decides. Both
/// ids are checked when both are given, even though `story` wins.
pub(crate) fn story_target(s: &Session, p: &Value, cmd: &str) -> Result<Option<StoryTarget>> {
    let doc = &s.doc()?.doc;
    let story = explicit_story(doc, p, cmd)?;
    let frame = explicit_frame(doc, p, cmd)?;
    Ok(story.map(StoryTarget::Story).or(frame))
}

/// The story `cmd` acts on, from [`story_target`] or the selection. A frame that holds no text is
/// refused: only Fill with Placeholder Text converts one.
pub(crate) fn validated_story_of(s: &Session, p: &Value, cmd: &str) -> Result<Option<StoryId>> {
    let doc = &s.doc()?.doc;
    explicit_story(doc, p, cmd)?;
    if let Some(StoryTarget::TextlessFrame(fid)) = explicit_frame(doc, p, cmd)? {
        return Err(bad(cmd, format!("frame {} holds no text", fid.0)));
    }
    Ok(story_of(s, p))
}

/// Story byte at spread point `pt` in text frame `frame` (in a table cell's story when the point is in a cell).
fn hit_byte(s: &Session, frame: ItemId, pt: Point) -> Option<(StoryId, usize, Option<CellAddr>)> {
    hit_byte_with(s, frame, pt, compose::hit)
}

/// A spread point in a text frame, in the frame's composition: the story, its composition, the
/// frame's index there and the point in frame inner space.
struct FramePoint {
    story: StoryId,
    cs: std::sync::Arc<compose::ComposedStory>,
    fi: usize,
    inner: Point,
}

fn frame_point(s: &Session, frame: ItemId, pt: Point) -> Option<FramePoint> {
    let st = s.active()?;
    let loc = st.doc.find(frame)?;
    let it = st.doc.item_at(&loc)?;
    let story = it.text_frame()?.story;
    let xf = st.doc.parent_xf(&loc) * st.doc.text_xf(it);
    let inner = xf.inverse() * pt;
    let cs = s.cache.get(&st.doc, story, None);
    let fi = cs.frames.iter().position(|f| f.frame == frame)?;
    // Map path-text hits along the curve before choosing the character unit.
    let inner = cs.frames.get(fi).and_then(|ft| compose::PathTextMap::new(it, ft)).map_or(inner, |m| m.to_line(inner));
    Some(FramePoint { story, cs, fi, inner })
}

/// [`hit_byte`] with a choice of hit test. Use [`compose::hit`] for a caret position,
/// [`compose::hit_with_variable_side`] to keep the visual side of a variable, or [`compose::hit_char`]
/// for the character under the point. A locked, repeated header or footer cell returns `None`
/// (see [`miss`]).
pub(super) fn hit_byte_with<T: Default>(
    s: &Session,
    frame: ItemId,
    pt: Point,
    hit: fn(&compose::ComposedStory, usize, Point) -> Option<T>,
) -> Option<(StoryId, T, Option<CellAddr>)> {
    hit_in(&frame_point(s, frame, pt)?, hit)
}

fn hit_in<T: Default>(fp: &FramePoint, hit: fn(&compose::ComposedStory, usize, Point) -> Option<T>) -> Option<(StoryId, T, Option<CellAddr>)> {
    let (cs, fi, inner) = (&fp.cs, fp.fi, fp.inner);
    if let Some((table, row, col, b)) = compose::hit_cell_with(cs, fi, inner, hit) {
        return Some((fp.story, b, Some(CellAddr { table, row, col })));
    }
    if compose::table::hit_repeated_cell(cs, fi, inner).is_some() {
        return None;
    }
    if let Some((id, b)) = compose::hit_note_with(cs, fi, inner, hit) {
        return Some((fp.story, b, Some(CellAddr::footnote(id))));
    }
    let b = hit(cs, fi, inner).unwrap_or_default();
    Some((fp.story, b, None))
}

/// [`hit_byte`] for a drag that extends the selection: on a repeated header or footer row, the
/// point moves into the nearest row of the same fragment that is not repeated.
fn hit_byte_extending(s: &Session, frame: ItemId, pt: Point) -> Option<(StoryId, compose::CaretHit, Option<CellAddr>)> {
    let mut fp = frame_point(s, frame, pt)?;
    if let Some(p) = compose::table::off_repeated_row(&fp.cs, fp.fi, fp.inner) {
        fp.inner = p;
    }
    hit_in(&fp, compose::hit_with_variable_side)
}

const REPEATED_HEADER: &str = "This header row repeats the one at the start of the table. Edit it there.";
const REPEATED_FOOTER: &str = "This footer row repeats the one at the end of the table. Edit it there.";

/// Why a press of `cmd` at spread point `pt` in `frame` found nothing to act on: the status text
/// for a repeated (locked) header or footer cell, else "not a text frame".
pub(super) fn miss(s: &Session, frame: ItemId, pt: Point, cmd: &str) -> crate::EngineError {
    match repeated_row_text(s, frame, pt) {
        Some(text) => crate::EngineError::Other(text.into()),
        None => bad(cmd, "not a text frame"),
    }
}

/// The status text for the repeated header or footer cell at spread point `pt` in `frame`.
fn repeated_row_text(s: &Session, frame: ItemId, pt: Point) -> Option<&'static str> {
    let fp = frame_point(s, frame, pt)?;
    let (table, row, _) = compose::table::hit_repeated_cell(&fp.cs, fp.fi, fp.inner)?;
    let kind = s.active()?.doc.story(fp.story)?.tables.get(&table)?.rows.get(row)?.kind;
    Some(if kind == designcraft_doc::RowKind::Footer { REPEATED_FOOTER } else { REPEATED_HEADER })
}

impl Session {
    /// The lock text (English, to translate) when canvas point `p` is over a repeated header or
    /// footer cell of the frontmost text frame there, at `zoom`. The canvas shows it as the Type
    /// tool's tooltip with the not-allowed cursor.
    pub fn repeated_row_at(&self, p: Point, zoom: f64) -> Option<&'static str> {
        let st = self.active()?;
        let (sr, sp) = self.layout().spread_at(p)?;
        let tol = 4.0 / zoom.max(1e-6);
        let id = st.doc.hit_stack(sr, sp, tol).next()?;
        let it = st.doc.item(id)?;
        let frame = if it.is_text_frame() { id } else { designcraft_doc::hit_descendant(it, sp, tol, &|c| c.is_text_frame())? };
        repeated_row_text(self, frame, sp)
    }

    /// The status text (English, to translate) when the text cursor is in a header row Skip
    /// First hides, or a footer row Skip Last hides: such a row has no placed cell, so no caret
    /// shows.
    pub fn hidden_row_note(&self) -> Option<(StoryId, CellAddr, &'static str)> {
        let st = self.active()?;
        let t = st.selection.text?;
        let c = t.cell.filter(|c| c.footnote_id().is_none())?;
        let table = st.doc.story(t.story)?.find_table(c.table)?;
        let text = match table.rows.get(c.row)?.kind {
            designcraft_doc::RowKind::Header if table.options.skip_first_header => "This row is hidden by Skip First",
            designcraft_doc::RowKind::Footer if table.options.skip_last_footer => "This row is hidden by Skip Last",
            _ => return None,
        };
        let cs = self.cache.get(&st.doc, t.story, None);
        compose::find_cell(&cs, c.table, c.row, c.col).is_none().then_some((t.story, c, text))
    }
}

/// Select the word, line, paragraph or story at `point` in `frame` (multiple clicks).
pub(super) fn select_at(s: &mut Session, p: &Value, unit: &str) -> Result<Value> {
    const ID: &str = "text.selectAt";
    let frame = id_param(p, "frame").ok_or_else(|| bad(ID, "missing frame"))?;
    let pt = point_param(p, "point").ok_or_else(|| bad(ID, "missing point"))?;
    let (sid, b, cell) = hit_byte_with(s, frame, pt, compose::hit_char).ok_or_else(|| miss(s, frame, pt, ID))?;
    if let Some(c) = cell
        && crate::cmd::table::is_graphic_cell(&s.doc()?.doc, sid, cell)
    {
        s.text_drag = false;
        s.typing_format = None;
        s.text_unit = None;
        return select_graphic_cell(s, sid, frame, c);
    }
    let (a, e) = unit_at(s, sid, cell, b, unit, ID)?;
    s.text_drag = false;
    s.typing_format = None;
    let sel = TextSel { story: sid, anchor: a, focus: e, frame: Some(frame), cell };
    s.text_unit = Some(sel);
    let st = s.doc_mut()?;
    st.selection = Selection::text(sel);
    // Explicit reselection invalidates the Find scope even when the range is unchanged.
    st.bump_revision();
    Ok(json!({"story": sid.0, "anchor": a, "focus": e}))
}

/// The `unit` (word, line, paragraph or story) around byte `b` of story `sid` (a cell's story
/// with `cell`), as the multiple clicks select it.
fn unit_at(s: &Session, sid: StoryId, cell: Option<CellAddr>, b: usize, unit: &str, cmd: &str) -> Result<(usize, usize)> {
    let st = s.doc()?;
    let story = st.doc.text_story(sid, cell).ok_or(designcraft_doc::DocError::NoStory(sid))?;
    let text = story.text.as_str();
    let b = floor_char_boundary(text, b);
    Ok(match unit {
        "word" => word_or_spaces_at(text, b),
        "line" => {
            let cs = s.cache.get(&st.doc, sid, None);
            line_at(&text_composition(cs, cell), text, b).unwrap_or((b, b))
        }
        // The paragraph with its return (the last paragraph has none).
        "paragraph" => story.para_ranges().get(story.para_at(b)).map_or((b, b), |r| (r.start, (r.end + 1).min(text.len()))),
        "story" => (0, text.len()),
        other => return Err(bad(cmd, format!("unknown unit `{other}` (word, line, paragraph or story)"))),
    })
}

/// The word at byte `i`; on spaces the run of spaces; on anything else that one character
/// (grapheme cluster). At the end of a paragraph, what ends it; on an empty paragraph, its
/// return if it has one. Grapheme clusters are never split: combining marks, viramas, variation
/// selectors and emoji ZWJ sequences stay with their base.
fn word_or_spaces_at(s: &str, i: usize) -> (usize, usize) {
    use unicode_segmentation::UnicodeSegmentation;
    let i = floor_char_boundary(s, i.min(s.len()));
    // Clusters never span a paragraph return, so the paragraph is enough.
    let ps = s[..i].rfind('\n').map_or(0, |k| k + 1);
    let pe = s[i..].find('\n').map_or(s.len(), |k| i + k);
    let g: Vec<(usize, &str)> = s[ps..pe].grapheme_indices(true).collect();
    let Some(k) = g.iter().rposition(|(o, _)| ps + o <= i) else {
        // An empty paragraph has only its return; select it so double-clicking selects the line.
        return if s.as_bytes().get(i) == Some(&b'\n') { (i, i + 1) } else { (i, i) };
    };
    let kind = |c: &str| match c.chars().next() {
        Some(c) if is_word(c) => 1,
        Some(c) if c.is_whitespace() => 2,
        _ => 0,
    };
    let span = |a: usize, e: usize| g.get(a).zip(g.get(e)).map_or((i, i), |((oa, _), (oe, ge))| (ps + oa, ps + oe + ge.len()));
    let kd = g.get(k).map_or(0, |(_, c)| kind(c));
    if kd == 0 {
        return span(k, k);
    }
    let mut a = k;
    while a > 0 && g.get(a - 1).is_some_and(|(_, c)| kind(c) == kd) {
        a -= 1;
    }
    let mut e = k;
    while g.get(e + 1).is_some_and(|(_, c)| kind(c) == kd) {
        e += 1;
    }
    span(a, e)
}

/// The composition whose lines hold a story's text: the story's own, a table cell's or a footnote's.
fn text_composition(cs: std::sync::Arc<compose::ComposedStory>, cell: Option<CellAddr>) -> std::sync::Arc<compose::ComposedStory> {
    match cell {
        Some(c) if c.footnote_id().is_some() => compose::find_note(&cs, c.row as u64).map(|(_, n)| n.text.clone()).unwrap_or(cs),
        Some(c) => compose::find_cell(&cs, c.table, c.row, c.col).map(|(_, _, pc)| pc.text.clone()).unwrap_or(cs),
        None => cs,
    }
}

/// The composed line holding the character at byte `pos`, or an empty line's return if it has one.
fn line_at(cs: &compose::ComposedStory, text: &str, pos: usize) -> Option<(usize, usize)> {
    let lines = || cs.frames.iter().flat_map(|f| f.lines.iter());
    let line = lines().find(|l| l.range.contains(&pos)).or_else(|| compose::caret_line_with_affinity(cs, pos, None, false).map(|(_, line)| line))?;
    let (a, e) = (line.range.start, line.range.end);
    Some(if a == e && text.as_bytes().get(e) == Some(&b'\n') { (a, e + 1) } else { (a, e) })
}

pub(super) fn place(s: &mut Session, p: &Value, extend: bool) -> Result<Value> {
    let frame = id_param(p, "frame").ok_or_else(|| bad("text.placeCaret", "missing frame"))?;
    let pt = point_param(p, "point").unwrap_or(Point::ZERO);
    // Empty frames become text frames; a locked one stays as it is.
    let st = s.doc()?;
    let locked = st.doc.item(frame).is_some_and(|i| i.locked || st.doc.layer(i.layer).is_some_and(|l| l.locked));
    let needs_convert = st.doc.item(frame).is_some_and(|i| matches!(i.content, Content::Unassigned));
    if needs_convert && locked {
        return Err(bad("text.placeCaret", "the frame is locked"));
    }
    if needs_convert {
        s.execute("object.content", &json!({"ids": [frame.0], "type": "text"}))?;
    }
    // A drag that reaches a repeated header or footer row stops at the nearest row it can select.
    let hit = if extend { hit_byte_extending(s, frame, pt) } else { hit_byte_with(s, frame, pt, compose::hit_with_variable_side) };
    let (sid, hit, cell) = hit.ok_or_else(|| miss(s, frame, pt, "text.placeCaret"))?;
    let b = hit.byte;
    // A drag after several clicks: whole units from the one first selected, in either direction.
    if extend
        && let Some(unit) = str_param(p, "unit")
        && let Some(u) = s.text_unit.filter(|u| u.story == sid && u.cell == cell)
    {
        // The remembered unit may predate edits that shortened the text.
        let text = s.doc()?.doc.text_story(sid, cell).map_or("", |t| t.text.as_str());
        let (ua, ue) = (floor_char_boundary(text, u.anchor.min(u.focus)), floor_char_boundary(text, u.anchor.max(u.focus)));
        let (na, ne) = unit_at(s, sid, cell, b, unit, "text.extendTo")?;
        let (anchor, focus) = if na < ua { (ue, na) } else { (ua, ne.max(ue)) };
        s.typing_format = None;
        let st = s.doc_mut()?;
        st.selection = Selection::text(TextSel { story: sid, anchor, focus, frame: Some(frame), cell });
        st.bump_revision();
        return Ok(json!({"story": sid.0, "anchor": anchor, "focus": focus}));
    }
    // Drag and drop: a press inside the selected text keeps it (to be dragged).
    if !extend {
        s.text_drag = s.doc()?.selection.text.is_some_and(|t| t.story == sid && t.cell == cell && !t.range().is_empty() && t.range().contains(&b));
        if s.text_drag {
            return Ok(json!({"story": sid.0, "dragging": true}));
        }
    } else if s.text_drag {
        return Ok(json!({"story": sid.0, "dragging": true}));
    }
    s.typing_format = None;
    let st = s.doc_mut()?;
    // Dragging from one cell into another selects cells.
    if extend
        && let (Some(t), Some(c)) = (st.selection.text, cell)
        && let Some(a) = t.cell
        && t.story == sid
        && a.table == c.table
        && (a.row, a.col) != (c.row, c.col)
    {
        let range = designcraft_doc::CellRange::new(a.row, a.col, c.row, c.col);
        st.selection.cells = Some(designcraft_doc::TableSel { story: sid, table: c.table, range });
        st.bump_revision();
        return Ok(json!({"story": sid.0, "cells": range}));
    }
    if let Some(c) = cell
        && crate::cmd::table::is_graphic_cell(&st.doc, sid, cell)
    {
        return select_graphic_cell(s, sid, frame, c);
    }
    let t = match (extend, st.selection.text) {
        (true, Some(t)) if t.story == sid && t.cell == cell => TextSel { focus: b, frame: Some(frame), ..t },
        _ => TextSel { story: sid, anchor: b, focus: b, frame: Some(frame), cell },
    };
    let text_variable_caret = hit.variable_side.map(|side| (t, side));
    st.selection = Selection { text_variable_caret, ..Selection::text(t) };
    st.bump_revision();
    Ok(json!({"story": sid.0, "pos": b, "cell": cell}))
}

/// A click in graphic cell `c` (which has no text to put a caret in) selects the cell, with the
/// caret at the start of its empty text.
fn select_graphic_cell(s: &mut Session, sid: StoryId, frame: ItemId, c: CellAddr) -> Result<Value> {
    let st = s.doc_mut()?;
    let (row, col) = st.doc.story(sid).and_then(|x| x.find_table(c.table)).map_or((c.row, c.col), |t| t.owner(c.row, c.col));
    let cell = CellAddr { row, col, ..c };
    let range = designcraft_doc::CellRange::cell(row, col);
    st.selection = Selection {
        cells: Some(designcraft_doc::TableSel { story: sid, table: c.table, range }),
        text: Some(TextSel { story: sid, anchor: 0, focus: 0, frame: Some(frame), cell: Some(cell) }),
        ..Default::default()
    };
    st.bump_revision();
    Ok(json!({"story": sid.0, "pos": 0, "cell": cell, "cells": range, "graphicCell": true}))
}

pub(super) fn release(s: &mut Session, p: &Value) -> Result<Value> {
    if !std::mem::take(&mut s.text_drag) {
        return ok();
    }
    let frame = id_param(p, "frame").ok_or_else(|| bad("text.release", "missing frame"))?;
    let pt = point_param(p, "point").unwrap_or(Point::ZERO);
    if !p.get("moved").and_then(Value::as_bool).unwrap_or(false) {
        // A click in the selection: the caret goes there.
        s.doc_mut()?.selection.text = None;
        return place(s, &json!({"frame": frame.0, "point": [pt.x, pt.y]}), false);
    }
    let copy = p.get("copy").and_then(Value::as_bool).unwrap_or(false);
    let Some(t) = s.doc()?.selection.text else { return ok() };
    let Some((sid, b, cell)) = hit_byte(s, frame, pt) else { return ok() };
    let r = t.range();
    if sid != t.story || cell != t.cell || ((r.start..=r.end).contains(&b) && !copy) {
        return ok();
    }
    s.edit(|d, sel| {
        // A copy is a slice of the story put back into it, made fit as any inserted slice is.
        let mut piece = None;
        let mut tables_as_text = 0;
        if copy {
            let mut p = d.text_story(sid, cell).ok_or(designcraft_doc::DocError::NoStory(sid))?.extract(r.clone());
            tables_as_text = crate::cmd::edit::slice_for_story(d, sid, &mut p);
            piece = Some(p);
        }
        let (piece_len, at, before, report) = {
            let st = d.text_story_mut(sid, cell).ok_or(designcraft_doc::DocError::NoStory(sid))?;
            let before = crate::cmd::edit::anchored_table_ids(st);
            let (piece_len, moved, report) = if let Some(piece) = piece {
                let end = st.insert_story(b, &piece);
                (piece.text.len(), b..end, None)
            } else {
                // A move keeps the markers' payloads: anchors keep their ids, objects their captions.
                // Its tables are inserted again under ids free only in the receiving text.
                let piece_len = st.slice(r.clone()).len();
                let report = st.move_text_reporting(r.clone(), b);
                (piece_len, report.range.clone(), Some(report))
            };
            sel.text = Some(TextSel { story: sid, anchor: moved.start, focus: moved.end, frame: Some(frame), cell });
            (piece_len, moved.start, before, report)
        };
        if cell.is_none() {
            match &report {
                None => d.adjust_text_ranges(sid, at..at, piece_len),
                Some(m) => d.moved_text_ranges(sid, r, m),
            }
        }
        // Copied and moved tables get ids free in the whole story's tree, not only in the
        // receiving text.
        crate::cmd::edit::fresh_pasted_tables(d, sid, cell, &before)?;
        let mut result = json!({"moved": piece_len, "at": at});
        crate::cmd::edit::report_tables_as_text(&mut result, tables_as_text);
        Ok(result)
    })
}

/// The end of the character at `i`: a whole grapheme cluster, so a Thai letter with its vowel
/// and tone mark (กี่), a letter with a combining accent or an emoji sequence is passed over and
/// deleted as one. The clusters are those of the whole text, so a caret that Backspace left inside
/// one (between two regional indicators of a flag) deletes through the end of it. Only the text
/// around `i` is looked at, so a long story costs no more than a short one.
pub fn next_char(s: &str, i: usize) -> usize {
    let i = floor_char_boundary(s, i.min(s.len()));
    // A story marker (page break, anchor, ...) is one character of its own, whatever mark follows.
    if let Some(c) = s[i..].chars().next().filter(|&c| is_story_marker(c)) {
        return i + c.len_utf8();
    }
    GraphemeCursor::new(i, s.len(), true).next_boundary(s, 0).ok().flatten().unwrap_or(s.len())
}

/// The start of the cluster that holds `i`: `i` itself when it is a boundary, else the one before.
fn cluster_start(s: &str, i: usize) -> usize {
    let mut cursor = GraphemeCursor::new(i, s.len(), true);
    if cursor.is_boundary(s, 0).unwrap_or(true) { i } else { cursor.prev_boundary(s, 0).ok().flatten().unwrap_or(0) }
}

/// The start of the character (grapheme cluster) before `i`.
pub fn prev_char(s: &str, i: usize) -> usize {
    let i = i.min(s.len());
    let Some(g) = s[..i].graphemes(true).next_back() else { return 0 };
    let start = i - g.len();
    // A story marker is one character of its own, whatever mark follows: stop between them.
    match g.chars().next().filter(|&c| is_story_marker(c)) {
        Some(c) if g.len() > c.len_utf8() => start + c.len_utf8(),
        _ => start,
    }
}

/// The start of the code point before `i`: what Backspace removes, so a mistyped Thai vowel or
/// tone mark goes without its letter.
pub fn prev_code_point(s: &str, i: usize) -> usize {
    s[..i.min(s.len())].chars().next_back().map(|c| i - c.len_utf8()).unwrap_or(0)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '\'' || c == '’'
}

/// A leading prepend character (Arabic number signs and the like), which joins the cluster after it.
fn is_prepend(c: char) -> bool {
    matches!(c, '\u{600}'..='\u{605}' | '\u{6DD}' | '\u{70F}' | '\u{890}' | '\u{891}' | '\u{8E2}')
}

/// A cluster that is part of a word: one that starts with a word character (the marks after it,
/// such as a Thai tone mark, go with it; a leading prepend character does not hide it). A comma or
/// a story marker with a mark after it is not a word.
fn is_word_cluster(g: &str) -> bool {
    g.chars().find(|&c| !is_prepend(c)).is_some_and(is_word)
}

/// The end of the word at or after `i`. The clusters are those of the whole text, so a caret that
/// Backspace left between a letter and its mark counts as inside that letter's word. Clusters are
/// read one at a time from the one holding `i`, so the text before it is not segmented.
pub fn next_word(s: &str, i: usize) -> usize {
    let i = floor_char_boundary(s, i.min(s.len()));
    let mut k = cluster_start(s, i);
    let mut cursor = GraphemeCursor::new(k, s.len(), true);
    let mut seen = false;
    while let Ok(Some(end)) = cursor.next_boundary(s, 0) {
        if is_word_cluster(&s[k..end]) {
            seen = true;
        } else if seen {
            return k.max(i);
        }
        k = end;
    }
    s.len()
}

pub fn prev_word(s: &str, i: usize) -> usize {
    let mut seen = false;
    for (k, g) in s[..i].grapheme_indices(true).rev() {
        if is_word_cluster(g) {
            seen = true;
        } else if seen {
            return k + g.len();
        }
    }
    0
}

/// Selects `bounds(text, byte)` around the byte under `point` in `frame`. Unlike a caret
/// placement, a press inside the current selection is no start of a text drag here: it is the
/// third or later click of a row, which lands in the word or sentence just selected.
pub(super) fn select_around(s: &mut Session, p: &Value, id: &str, bounds: fn(&str, usize) -> (usize, usize)) -> Result<Value> {
    let frame = id_param(p, "frame").ok_or_else(|| bad(id, "missing frame"))?;
    let pt = point_param(p, "point").unwrap_or(Point::ZERO);
    let (sid, b, cell) = hit_byte(s, frame, pt).ok_or_else(|| miss(s, frame, pt, id))?;
    let st = s.doc_mut()?;
    let text = st.doc.text_story(sid, cell).map(|x| x.text.clone()).unwrap_or_default();
    let (anchor, focus) = bounds(&text, floor_char_boundary(&text, b));
    s.text_drag = false;
    s.typing_format = None;
    let st = s.doc_mut()?;
    st.selection = Selection::text(TextSel { story: sid, anchor, focus, frame: Some(frame), cell });
    st.bump_revision();
    Ok(json!({"story": sid.0, "anchor": anchor, "focus": focus}))
}

/// The paragraph around byte `i`, without its `\n`.
pub(super) fn para_bounds(s: &str, i: usize) -> (usize, usize) {
    let i = i.min(s.len());
    let a = s.get(..i).and_then(|t| t.rfind('\n')).map_or(0, |k| k + 1);
    let b = s.get(i..).and_then(|t| t.find('\n')).map_or(s.len(), |k| i + k);
    (a, b)
}

/// The sentence around byte `i`, within its paragraph: it ends after `.`, `!`, `?` or `…` (and
/// any closing quotes or brackets) followed by a space or the paragraph end, or after a CJK full
/// stop, and takes the spaces after it, as deleting a sentence should leave none behind.
pub(super) fn sentence_bounds(s: &str, i: usize) -> (usize, usize) {
    let (pa, pb) = para_bounds(s, i);
    let para = s.get(pa..pb).unwrap_or("");
    let mut start = 0;
    let mut it = para.char_indices().peekable();
    while let Some((_, c)) = it.next() {
        let cjk = matches!(c, '。' | '！' | '？');
        if !cjk && !matches!(c, '.' | '!' | '?' | '…') {
            continue;
        }
        while it.peek().is_some_and(|&(_, c)| {
            matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？' | '"' | '\'' | '”' | '’' | '»' | '›' | ')' | ']' | '」' | '』' | '）')
        }) {
            it.next();
        }
        if !cjk && it.peek().is_some_and(|&(_, c)| !c.is_whitespace()) {
            continue;
        }
        while it.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
            it.next();
        }
        let end = it.peek().map_or(para.len(), |&(k, _)| k);
        if pa + end > i || end == para.len() {
            return (pa + start, pa + end);
        }
        start = end;
    }
    (pa + start, pb)
}

pub(super) fn move_caret(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = str_param(p, "dir").unwrap_or("right").to_string();
    let extend = bool_or(p, "extend", false);
    let word = bool_or(p, "word", false);
    let last_end = s.line_end_caret.take();
    let st = s.doc()?;
    let t = st.selection.text.ok_or_else(|| bad("text.move", "no caret"))?;
    let story = st.doc.text_story(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
    let text = story.text.clone();
    // In a cell, lines come from the cell's own composition.
    let cs = text_composition(s.cache.get(&st.doc, t.story, None), t.cell);
    let pos = t.focus.min(text.len());
    // Cell grid directions are visual, so a table move takes the arrow as pressed, before the
    // vertical-text remap below. Footnote text addressed as a cell is no table cell.
    let arrow = t.cell.filter(|c| c.footnote_id().is_none()).and_then(|_| crate::cmd::table::Arrow::parse(&dir));
    // A graphic cell's text is hidden: its caret is at both ends, so an arrow leaves the cell.
    let in_graphic_cell = arrow.is_some() && crate::cmd::table::is_graphic_cell(&st.doc, t.story, t.cell);
    if extend
        && let Some(arrow) = arrow
        && st.selection.cells.is_some()
    {
        // Shift+arrow with cells selected grows or shrinks the cell range; the text stays.
        s.typing_format = None;
        return crate::cmd::table::extend_cells(s, arrow);
    }
    let variable_side = st.selection.text_variable_side();
    // End put the caret at a soft line break and nothing has changed since: the caret stays on the
    // line End was pressed on, not the next line it is drawn on.
    let held = last_end.is_some_and(|(sel, rev)| sel == t && rev == st.revision);
    // Vertical lines run top to bottom and follow each other right to left: Down and Up move along
    // the line (Right and Left of horizontal text), Left and Right to the next and previous line.
    let current_line = compose::caret_line_with_affinity(&cs, pos, variable_side, held);
    let vertical_text = current_line.and_then(|(fi, _)| cs.frames.get(fi)).is_some_and(|f| f.vertical);
    let dir = match (vertical_text, dir.as_str()) {
        (true, "down") => "right",
        (true, "up") => "left",
        (true, "left") => "down",
        (true, "right") => "up",
        (_, d) => d,
    };
    let mut at_break = false;
    let collapse_to = |left: bool| if left { t.range().start } else { t.range().end };
    let mut picked_side = None;
    let new = match dir {
        "left" if !extend && !t.is_caret() => collapse_to(true),
        "right" if !extend && !t.is_caret() => collapse_to(false),
        "left" | "right" => {
            // Lines with right-to-left text move as drawn; at a line's edge, or by words, a
            // right-to-left line's "left" is forward in the text.
            let left = dir == "left";
            // A table's line has no glyphs, so visual order cannot step over its anchor: beside
            // one, step in text order, which passes the anchor as one character.
            let beside_table = text.get(pos..).is_some_and(|r| r.starts_with(designcraft_doc::TABLE_ANCHOR))
                || text.get(..pos).is_some_and(|r| r.ends_with(designcraft_doc::TABLE_ANCHOR));
            let visual = if word || beside_table { None } else { compose::visual_step_with_variable_side(&cs, pos, variable_side, left) };
            match visual {
                Some(hit) => {
                    picked_side = Some(hit.variable_side);
                    hit.byte
                }
                None => {
                    let forward = left == compose::line_rtl_with_variable_side(&cs, pos, variable_side);
                    match (forward, word) {
                        (true, true) => next_word(&text, pos),
                        (true, false) => next_char(&text, pos),
                        (false, true) => prev_word(&text, pos),
                        (false, false) => prev_char(&text, pos),
                    }
                }
            }
        }
        "up" | "down" => vertical(&cs, pos, variable_side, dir == "up", held).map_or(pos, |hit| {
            picked_side = Some(hit.variable_side);
            hit.byte
        }),
        "lineStart" => current_line.map_or(0, |(_, line)| line.range.start),
        "lineEnd" => match current_line.and_then(|(_, line)| line_end(line, &text)) {
            Some((p, ambiguous)) => {
                at_break = ambiguous;
                p
            }
            None => text.len(),
        },
        "storyStart" => 0,
        "storyEnd" => text.len(),
        other => return Err(bad("text.move", format!("unknown dir `{other}`"))),
    };
    let new = if in_graphic_cell { pos } else { new };
    s.typing_format = None;
    if let Some(arrow) = arrow
        && new == pos
        // Adjacent variables can share a byte but have distinct visual stops.
        && (in_graphic_cell || picked_side.is_none_or(|side| side == variable_side))
        && (extend || t.is_caret())
    {
        // The caret could not move further in its cell: an arrow leaves the cell, a Shift+arrow
        // starts a cell selection.
        return if extend { crate::cmd::table::extend_cells(s, arrow) } else { leave_cell_result(s, arrow, new) };
    }
    let stm = s.doc_mut()?;
    let next = if extend { TextSel { focus: new, ..t } } else { TextSel { anchor: new, focus: new, ..t } };
    stm.selection.text = Some(next);
    if let Some(side) = picked_side {
        stm.selection.text_variable_caret = side.map(|side| (next, side));
    } else if next != t {
        stm.selection.text_variable_caret = None;
    }
    // Moving the caret leaves the selected cells, so typing inserts at the caret.
    stm.selection.cells = None;
    stm.bump_revision();
    let rev = stm.revision;
    let caret = stm.selection.text.filter(|_| at_break);
    s.line_end_caret = caret.map(|c| (c, rev));
    Ok(json!({"pos": new}))
}

/// `{"pos"}` with the fields of [`crate::cmd::table::leave_cell`]'s result: the cell entered, or
/// `"left": "before"` when the caret left the table.
fn leave_cell_result(s: &mut Session, arrow: crate::cmd::table::Arrow, pos: usize) -> Result<Value> {
    let mut out = json!({"pos": pos});
    if let (Some(o), Value::Object(extra)) = (out.as_object_mut(), crate::cmd::table::leave_cell(s, arrow)?) {
        o.extend(extra);
    }
    Ok(out)
}

/// Where End puts the caret, and whether that is a soft line break, where the caret is also the
/// start of the next line: the end of the line's text. A line that wraps ends before the spaces the
/// break trimmed, or after its last character when it has none (a long word, CJK text, a break after
/// a hyphen).
fn line_end(l: &compose::Line, text: &str) -> Option<(usize, bool)> {
    let (start, end) = (l.range.start, l.range.end);
    if l.last_in_para {
        return Some((end, false));
    }
    let trimmed = start + text.get(start..end)?.trim_end_matches(char::is_whitespace).len();
    if trimmed > start && trimmed < end {
        return Some((trimmed, false));
    }
    Some((end, true))
}

fn vertical(
    cs: &compose::ComposedStory,
    pos: usize,
    side: Option<designcraft_doc::TextVariableSide>,
    up: bool,
    held: bool,
) -> Option<compose::CaretHit> {
    let (_, x, caret_y, _, _) = compose::caret_with_affinity(cs, pos, side, held)?;
    let (fi, l) = compose::caret_line_with_affinity(cs, pos, side, held)?;
    let lines: Vec<(usize, &compose::Line)> = cs.frames.iter().enumerate().flat_map(|(i, f)| f.lines.iter().map(move |l| (i, l))).collect();
    let cur = lines.iter().position(|(i, candidate)| *i == fi && std::ptr::eq(*candidate, l))?;
    if let Some(y) = compose::adjacent_row(l, x, caret_y, up)
        && let Some(p) = compose::hit_with_variable_side(cs, fi, Point::new(x, y))
        && (p.byte, p.variable_side) != (pos, side)
    {
        return Some(p);
    }
    // The next row: segments of the same line (beside a wrap object) share its baseline.
    let other_row = |(i, t): &&(usize, &compose::Line)| *i != fi || (t.baseline - l.baseline).abs() > 1e-6;
    let (tf, tl) = if up { lines.get(..cur)?.iter().rfind(other_row)? } else { lines.get(cur + 1..)?.iter().find(other_row)? };
    compose::hit_with_variable_side(cs, *tf, Point::new(x, tl.baseline - 1.0))
}

#[cfg(test)]
mod multi_click_tests {
    use serde_json::{Value, json};

    use crate::Session;

    #[test]
    fn moving_the_caret_drops_the_pending_typing_format() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 200], "content": "text", "text": "Hello world"})).unwrap();
        let (fid, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
        let size_at = |s: &Session, b: usize| s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().char_format_at(b).over.size;
        let pending = |s: &mut Session| {
            s.execute("text.select", &json!({"story": sid, "anchor": 5})).unwrap();
            s.execute("type.char", &json!({"attrs": {"size": 30}})).unwrap();
        };
        // Away and back by arrow keys, by a click, by selecting and by double-clicking: typing at the
        // same caret is in the text's own format.
        let moves: Vec<Box<dyn Fn(&mut Session)>> = vec![
            Box::new(|s| {
                s.execute("text.move", &json!({"dir": "right"})).unwrap();
                s.execute("text.move", &json!({"dir": "left"})).unwrap();
            }),
            Box::new(|s| {
                s.execute("text.placeCaret", &json!({"frame": fid, "point": [80, 80]})).unwrap();
                s.execute("text.select", &json!({"story": sid, "anchor": 5})).unwrap();
            }),
            Box::new(|s| {
                s.execute("text.selectAt", &json!({"frame": fid, "point": [80, 80], "unit": "story"})).unwrap();
                s.execute("text.select", &json!({"story": sid, "anchor": 5})).unwrap();
            }),
        ];
        for m in &moves {
            pending(&mut s);
            m(&mut s);
            s.execute("text.insert", &json!({"text": "x"})).unwrap();
            assert_eq!(size_at(&s, 6), None);
            s.execute("edit.undo", &json!({})).unwrap();
        }
        // Without a move it applies.
        pending(&mut s);
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        assert_eq!(size_at(&s, 6), Some(30.0));
        // Selecting a sentence or paragraph around a point drops it too.
        for id in ["text.selectSentence", "text.selectParagraph"] {
            pending(&mut s);
            assert!(s.typing_format.is_some());
            s.execute(id, &json!({"frame": fid, "point": [80, 80]})).unwrap();
            assert!(s.typing_format.is_none(), "{id}");
        }
    }

    #[test]
    fn word_selection_keeps_grapheme_clusters_whole() {
        use super::word_or_spaces_at as word;
        // Decomposed "café": the combining acute belongs to the word, wherever the click lands.
        let s = "un cafe\u{301} noir";
        let cafe = (3, 3 + "cafe\u{301}".len());
        assert_eq!(word(s, 4), cafe);
        assert_eq!(word(s, 7), cafe, "on the combining mark");
        // Devanagari with a virama (U+094D) and a dependent vowel sign.
        let s = "\u{928}\u{92E}\u{938}\u{94D}\u{924}\u{947} x";
        let w = "\u{928}\u{92E}\u{938}\u{94D}\u{924}\u{947}".len();
        assert_eq!(word(s, 0), (0, w));
        assert_eq!(word(s, 9), (0, w), "on the virama");
        // An emoji ZWJ sequence and a variation selector stay one character.
        let s = "a \u{1F469}\u{200D}\u{1F4BB} b \u{263A}\u{FE0F}";
        let e = (2, 2 + "\u{1F469}\u{200D}\u{1F4BB}".len());
        assert_eq!(word(s, 2), e);
        assert_eq!(word(s, 6), e, "on the joiner");
        assert_eq!(word(s, s.len() - 1), (s.len() - 6, s.len()), "at the end: the last character whole");
        // Empty paragraphs select their return when one is present, otherwise nothing.
        assert_eq!(word("a\n\nb", 2), (2, 3));
        assert_eq!(word("a\n", 2), (2, 2));
        assert_eq!(word("", 0), (0, 0));
    }

    /// Issue #981: holding the button after a double, triple or quadruple click and moving extends
    /// the selection a word, line or paragraph at a time, from the unit first selected, either way.
    #[test]
    fn a_drag_after_several_clicks_extends_the_selection_by_units() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = "Hello  brave world.\nSecond paragraph here.";
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 200], "content": "text", "text": text})).unwrap();
        let (fid, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
        let at = |s: &Session, b: usize| {
            let d = &s.doc().unwrap().doc;
            let cs = designcraft_compose::compose_story(d, designcraft_doc::StoryId(sid), &Default::default());
            let (l, g) = cs.frames[0].lines.iter().find_map(|l| l.glyphs.iter().find(|g| g.byte == b && g.len > 0).map(|g| (l, g))).unwrap();
            json!([g.x + g.adv * 0.75, l.baseline - 3.0])
        };
        let sel = |s: &Session| s.doc().unwrap().selection.text.map(|t| (t.anchor, t.focus)).unwrap();
        let extend = |s: &mut Session, b: usize, unit: &str| {
            let p = at(s, b);
            s.execute("text.extendTo", &json!({"frame": fid, "point": p, "unit": unit})).unwrap();
            sel(s)
        };
        // Double-click "brave", drag into "world.": whole words, anchored at the start of "brave".
        s.execute("text.selectAt", &json!({"frame": fid, "point": at(&s, 8), "unit": "word"})).unwrap();
        assert_eq!(sel(&s), (7, 12));
        assert_eq!(extend(&mut s, 14, "word"), (7, 18), "forward: through \"world\"");
        assert_eq!(extend(&mut s, 9, "word"), (7, 12), "back inside the word: just the word");
        assert_eq!(extend(&mut s, 1, "word"), (12, 0), "backward: from \"Hello\" to the end of \"brave\"");
        assert_eq!(&text[0..12], "Hello  brave");
        // Triple-click the first line, drag into the second: both lines.
        s.execute("text.selectAt", &json!({"frame": fid, "point": at(&s, 8), "unit": "line"})).unwrap();
        assert_eq!(sel(&s), (0, 19));
        assert_eq!(extend(&mut s, 22, "line"), (0, text.len()));
        // Without `unit` a drag still moves the focus a character at a time.
        s.execute("text.selectAt", &json!({"frame": fid, "point": at(&s, 8), "unit": "word"})).unwrap();
        s.execute("text.extendTo", &json!({"frame": fid, "point": at(&s, 14)})).unwrap();
        assert_eq!(sel(&s).0, 7);
        assert!(sel(&s).1 > 12 && sel(&s).1 < 18, "{:?}", sel(&s));
        assert!(s.execute("text.extendTo", &json!({"frame": fid, "point": at(&s, 14), "unit": "sentence"})).is_err());
        // A unit remembered before the text was deleted stays inside what is left.
        s.execute("text.selectAt", &json!({"frame": fid, "point": at(&s, 14), "unit": "word"})).unwrap();
        s.execute("story.setText", &json!({"story": sid, "text": ""})).unwrap();
        s.execute("text.extendTo", &json!({"frame": fid, "point": [100, 90], "unit": "word"})).unwrap();
        assert_eq!(sel(&s), (0, 0));
    }

    #[test]
    fn clicks_select_words_spaces_lines_paragraphs_and_the_story() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = "Hello  brave world.\nSecond paragraph here.";
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 200], "content": "text", "text": text})).unwrap();
        let (fid, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
        // Spread point over the right half of the glyph at byte `b`.
        let at = |s: &Session, b: usize| {
            let d = &s.doc().unwrap().doc;
            let cs = designcraft_compose::compose_story(d, designcraft_doc::StoryId(sid), &Default::default());
            let (l, g) = cs.frames[0].lines.iter().find_map(|l| l.glyphs.iter().find(|g| g.byte == b && g.len > 0).map(|g| (l, g))).unwrap();
            json!([g.x + g.adv * 0.75, l.baseline - 3.0])
        };
        let mut select = |unit: &str, b: usize| {
            let p = at(&s, b);
            let r: Value = s.execute("text.selectAt", &json!({"frame": fid, "point": p, "unit": unit})).unwrap();
            (r["anchor"].as_u64().unwrap() as usize, r["focus"].as_u64().unwrap() as usize)
        };
        assert_eq!(select("word", 1), (0, 5), "inside a word");
        assert_eq!(select("word", 4), (0, 5), "its last letter");
        assert_eq!(select("word", 5), (5, 7), "the run of spaces after it");
        assert_eq!(select("word", 18), (18, 19), "punctuation alone");
        assert_eq!(select("line", 9), (0, 19));
        assert_eq!(select("paragraph", 9), (0, 20), "with its return");
        assert_eq!(select("paragraph", 22), (20, text.len()));
        assert_eq!(select("story", 9), (0, text.len()));
        // A second click inside the selected word selects again rather than starting a text drag.
        s.execute("text.select", &json!({"story": sid, "anchor": 7, "focus": 12})).unwrap();
        let p = at(&s, 9);
        s.execute("text.selectAt", &json!({"frame": fid, "point": p, "unit": "line"})).unwrap();
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((t.anchor, t.focus), (0, 19));
        s.execute("text.release", &json!({"frame": fid, "point": p, "moved": false})).unwrap();
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((t.anchor, t.focus), (0, 19), "releasing keeps it");
        // The older word command agrees.
        let p = at(&s, 8);
        s.execute("text.selectWord", &json!({"frame": fid, "point": p})).unwrap();
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((t.anchor, t.focus), (7, 12));
        assert!(s.execute("text.selectAt", &json!({"frame": fid, "point": p, "unit": "sentence"})).is_err());
        assert!(s.execute("text.selectAt", &json!({"frame": fid, "unit": "word"})).is_err(), "no point");
    }

    /// Issue #3321: double- or triple-clicking an empty line selects its paragraph return so the
    /// selection is visible and character formatting such as leading applies to that line.
    #[test]
    fn double_and_triple_clicking_an_empty_line_selects_its_return_and_applies_leading() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = "First\n\nSecond";
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 300], "content": "text", "text": text})).unwrap();
        let (fid, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
        let line_pt = |s: &Session, idx: usize| {
            let cs = s.cache.get(&s.doc().unwrap().doc, designcraft_doc::StoryId(sid), None);
            let l = &cs.frames[0].lines[idx];
            json!([l.x0 + 4.0, l.baseline - l.ascent * 0.5])
        };
        let sel = |s: &Session| s.doc().unwrap().selection.text.map(|t| (t.anchor, t.focus)).unwrap();
        let baselines = |s: &Session| -> Vec<f64> {
            let cs = s.cache.get(&s.doc().unwrap().doc, designcraft_doc::StoryId(sid), None);
            cs.frames[0].lines.iter().map(|l| l.baseline).collect()
        };

        let base = baselines(&s);
        assert_eq!(base.len(), 3);
        let default_gap = base[2] - base[0];

        // Double-click ("word"), triple-click ("line") and text.selectWord on the empty middle
        // line all select its paragraph return (byte 6..7).
        let empty_pt = line_pt(&s, 1);
        for unit in ["word", "line"] {
            s.execute("text.selectAt", &json!({"frame": fid, "point": empty_pt, "unit": unit})).unwrap();
            assert_eq!(sel(&s), (6, 7), "unit={unit}");
        }
        s.execute("text.selectWord", &json!({"frame": fid, "point": empty_pt})).unwrap();
        assert_eq!(sel(&s), (6, 7));

        // The selected paragraph return produces a visible highlight quad on the empty line.
        {
            let cs = s.cache.get(&s.doc().unwrap().doc, designcraft_doc::StoryId(sid), None);
            let l = &cs.frames[0].lines[1];
            let range = s.doc().unwrap().selection.text.unwrap().range();
            let (a, e) = (range.start.max(l.range.start), range.end.min(l.range.end));
            let past = e == l.range.end && range.end > l.range.end;
            assert!(past);
            let quads = crate::compose::highlight_quads(l, a, e, past);
            assert_eq!(quads.len(), 1);
            assert!(quads[0][1].x > quads[0][0].x && quads[0][2].y > quads[0][0].y);
        }

        // Dragging after double- or triple-clicking an empty line extends across it in both directions.
        for unit in ["word", "line"] {
            s.execute("text.selectAt", &json!({"frame": fid, "point": line_pt(&s, 1), "unit": unit})).unwrap();
            s.execute("text.extendTo", &json!({"frame": fid, "point": line_pt(&s, 2), "unit": unit})).unwrap();
            assert_eq!(sel(&s), (6, text.len()), "extend forward unit={unit}");
            s.execute("text.extendTo", &json!({"frame": fid, "point": line_pt(&s, 0), "unit": unit})).unwrap();
            assert_eq!(sel(&s), (7, 0), "extend backward unit={unit}");
        }

        // Changing leading with the empty line selected updates the empty line's height.
        s.execute("text.selectAt", &json!({"frame": fid, "point": empty_pt, "unit": "word"})).unwrap();
        assert_eq!(sel(&s), (6, 7));
        s.execute("type.char", &json!({"attrs": {"leading": {"kind": "points", "value": 30.0}}})).unwrap();
        let wider = baselines(&s);
        assert!(wider[2] - wider[0] > default_gap, "wider leading must expand the gap: {wider:?} vs {base:?}");
        assert_eq!(s.execute("type.selectionAttrs", &json!({})).unwrap()["chars"]["leading"], json!({"kind": "points", "value": 30.0}));

        s.execute("type.char", &json!({"attrs": {"leading": {"kind": "points", "value": 6.0}}})).unwrap();
        let tighter = baselines(&s);
        assert!(tighter[2] - tighter[0] < default_gap, "tighter leading must shrink the gap: {tighter:?} vs {base:?}");

        // Empty first line, consecutive empty lines, trailing empty line, and empty story bounds.
        s.execute("story.setText", &json!({"story": sid, "text": "\n\nTail\n"})).unwrap();
        for unit in ["word", "line"] {
            s.execute("text.selectAt", &json!({"frame": fid, "point": line_pt(&s, 0), "unit": unit})).unwrap();
            assert_eq!(sel(&s), (0, 1), "leading empty line unit={unit}");
            s.execute("text.selectAt", &json!({"frame": fid, "point": line_pt(&s, 1), "unit": unit})).unwrap();
            assert_eq!(sel(&s), (1, 2), "second empty line unit={unit}");
            // Trailing empty paragraph has no return after it: stays safely collapsed at story end.
            s.execute("text.selectAt", &json!({"frame": fid, "point": line_pt(&s, 3), "unit": unit})).unwrap();
            assert_eq!(sel(&s), (7, 7), "trailing empty line unit={unit}");
        }

        // Empty story: stays safely collapsed at byte 0.
        s.execute("story.setText", &json!({"story": sid, "text": ""})).unwrap();
        for unit in ["word", "line"] {
            s.execute("text.selectAt", &json!({"frame": fid, "point": [80, 80], "unit": unit})).unwrap();
            assert_eq!(sel(&s), (0, 0), "empty story unit={unit}");
        }
    }
}

#[cfg(test)]
mod drag_text_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn drag_selected_text_to_move_or_copy_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 200], "content": "text", "text": "Hello brave world"})).unwrap();
        let (fid, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
        // Spread point of the glyph at byte `b`.
        let at = |s: &Session, b: usize| {
            let d = &s.doc().unwrap().doc;
            let cs = designcraft_compose::compose_story(d, designcraft_doc::StoryId(sid), &Default::default());
            let l = &cs.frames[0].lines[0];
            let g = l.glyphs.iter().find(|g| g.byte == b).unwrap();
            json!([g.x + g.adv * 0.25, l.baseline - 3.0])
        };
        let end = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let cs = designcraft_compose::compose_story(d, designcraft_doc::StoryId(sid), &Default::default());
            let l = &cs.frames[0].lines[0];
            json!([l.end_x + 2.0, l.baseline - 3.0])
        };
        s.execute("text.select", &json!({"story": sid, "anchor": 6, "focus": 12})).unwrap();
        let r = s.execute("text.placeCaret", &json!({"frame": fid, "point": at(&s, 8)})).unwrap();
        assert_eq!(r["dragging"], true);
        s.execute("text.extendTo", &json!({"frame": fid, "point": end(&s)})).unwrap();
        s.execute("text.release", &json!({"frame": fid, "point": end(&s), "moved": true})).unwrap();
        let text = |s: &Session| s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone();
        assert_eq!(text(&s), "Hello worldbrave ");
        // Alt-drag copies (the moved text is still selected).
        s.execute("text.placeCaret", &json!({"frame": fid, "point": at(&s, 12)})).unwrap();
        s.execute("text.release", &json!({"frame": fid, "point": at(&s, 0), "moved": true, "copy": true})).unwrap();
        assert_eq!(text(&s), "brave Hello worldbrave ");
        // A click inside the selection just places the caret.
        s.execute("text.placeCaret", &json!({"frame": fid, "point": at(&s, 2)})).unwrap();
        s.execute("text.release", &json!({"frame": fid, "point": at(&s, 2), "moved": false})).unwrap();
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!(t.anchor, t.focus);
    }
}

#[cfg(test)]
mod bidi_caret_tests {
    use designcraft_doc::{ItemId, StoryId, TextVariableSide, vars::var_char};
    use designcraft_geom::Point;
    use serde_json::json;

    use crate::Session;

    #[test]
    fn adjacent_text_variables_keep_the_visual_caret_side() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("variables.define", &json!({"name": "First", "type": "custom", "text": "אבג"})).unwrap();
        s.execute("variables.define", &json!({"name": "Second", "type": "custom", "text": "xדה"})).unwrap();
        let d = &s.active().unwrap().doc;
        let first = var_char(d.variable("First").unwrap()).unwrap();
        let second = var_char(d.variable("Second").unwrap()).unwrap();
        let text = format!("A{first}{second}Z\nabcdefghijklmnop");
        let shared = 1 + first.len_utf8();
        let frame = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": text})).unwrap();
        let fid = ItemId(frame["id"].as_u64().unwrap());
        let sid = StoryId(frame["story"].as_u64().unwrap());
        let d = &s.active().unwrap().doc;
        let loc = d.find(fid).unwrap();
        let xf = d.parent_xf(&loc) * d.text_xf(d.item_at(&loc).unwrap());
        let cs = s.cache.get(d, sid, None);
        let line = &cs.frames[0].lines[0];
        let second_line = &cs.frames[0].lines[1];
        let glyph = |value| line.glyphs.iter().find(|g| g.generated_text.as_deref() == Some(value)).unwrap();
        let (last, next) = (glyph("ג"), glyph("x"));
        assert!(last.rtl && !next.rtl);
        assert!((last.x - next.x).abs() > 0.01, "the two visual boundaries differ");
        let down_at = |x| crate::compose::hit(&cs, 0, Point::new(x, second_line.baseline - 1.0)).unwrap();
        assert_ne!(down_at(last.x), down_at(next.x), "the two visual columns land at different bytes");
        for (g, side) in [(last, TextVariableSide::After), (next, TextVariableSide::Before)] {
            let p = xf * Point::new(g.x + g.adv * 0.1, line.baseline);
            let at = s.execute("text.placeCaret", &json!({"frame": fid.0, "point": [p.x, p.y]})).unwrap();
            assert_eq!(at["pos"], shared);
            let sel = &s.active().unwrap().selection;
            assert_eq!(sel.text_variable_side(), Some(side));
            let (_, x, ..) = crate::compose::caret_with_variable_side(&cs, shared, sel.text_variable_side()).unwrap();
            assert!((x - g.x).abs() < 0.01, "caret at {x} after clicking into the boundary at {}", g.x);
            let down = s.execute("text.move", &json!({"dir": "down"})).unwrap();
            assert_eq!(down["pos"], down_at(x), "ArrowDown follows the displayed column");
            for (dir, sign) in [("left", -1.0), ("right", 1.0)] {
                s.execute("text.placeCaret", &json!({"frame": fid.0, "point": [p.x, p.y]})).unwrap();
                let step = s.execute("text.move", &json!({"dir": dir})).unwrap();
                let byte = step["pos"].as_u64().unwrap() as usize;
                let side = s.active().unwrap().selection.text_variable_side();
                let (_, after, ..) = crate::compose::caret_with_variable_side(&cs, byte, side).unwrap();
                assert!((after - x) * sign > 0.01, "Arrow {dir} moves from the displayed position {x}, got {after}");
            }
        }
        // Approach from the right: both markers start at the same visual x.
        for drag in [true, false] {
            s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
            if drag {
                let p = xf * Point::new(next.x + next.adv * 0.1, line.baseline);
                s.execute("text.extendTo", &json!({"frame": fid.0, "point": [p.x, p.y]})).unwrap();
            } else {
                let end = glyph("ה");
                let p = xf * Point::new(end.x + end.adv * 0.1, line.baseline);
                s.execute("text.extendTo", &json!({"frame": fid.0, "point": [p.x, p.y]})).unwrap();
                assert_eq!(s.active().unwrap().selection.text.unwrap().focus, shared + second.len_utf8());
                s.execute("text.move", &json!({"dir": "left", "extend": true})).unwrap();
            }
            let sel = &s.active().unwrap().selection;
            assert_eq!(sel.text.unwrap().focus, shared);
            assert_eq!(sel.text_variable_side(), Some(TextVariableSide::Before));
            let down = s.execute("text.move", &json!({"dir": "down", "extend": true})).unwrap();
            assert_eq!(down["pos"], down_at(next.x), "Shift+Down follows the focus column");
            assert_eq!(s.active().unwrap().selection.text.unwrap().anchor, 0);
        }
        s.execute("text.select", &json!({"story": sid.0, "anchor": shared, "focus": shared})).unwrap();
        assert_eq!(s.active().unwrap().selection.text_variable_side(), None);
    }

    #[test]
    fn home_and_end_use_the_clicked_variable_line_at_a_soft_wrap() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("variables.define", &json!({"name": "Label", "type": "custom", "text": "abc"})).unwrap();
        let marker = var_char(s.active().unwrap().doc.variable("Label").unwrap()).unwrap();
        let text = format!("A{marker}ZZZZZZZZZZ");
        let end = 1 + marker.len_utf8();
        let frame = s.execute("frame.create", &json!({"rect": [0, 0, 30, 200], "content": "text", "text": text})).unwrap();
        let fid = ItemId(frame["id"].as_u64().unwrap());
        let sid = StoryId(frame["story"].as_u64().unwrap());
        let d = &s.active().unwrap().doc;
        let loc = d.find(fid).unwrap();
        let xf = d.parent_xf(&loc) * d.text_xf(d.item_at(&loc).unwrap());
        let cs = s.cache.get(d, sid, None);
        let line = &cs.frames[0].lines[0];
        assert_eq!(line.range, 0..end);
        assert_eq!(cs.frames[0].lines[1].range.start, end);
        let g = line.glyphs.iter().find(|g| g.generated_text.as_deref() == Some("c")).unwrap();
        let p = xf * Point::new(g.x + g.adv * 0.9, line.baseline);
        for (dir, expected) in [("lineStart", 0), ("lineEnd", end)] {
            s.execute("text.placeCaret", &json!({"frame": fid.0, "point": [p.x, p.y]})).unwrap();
            assert_eq!(s.active().unwrap().selection.text_variable_side(), Some(TextVariableSide::After));
            assert_eq!(s.execute("text.move", &json!({"dir": dir})).unwrap()["pos"], expected);
        }
        assert!(s.line_end_held(s.active().unwrap().selection.text.unwrap()));
        assert_eq!(s.execute("text.move", &json!({"dir": "lineStart"})).unwrap()["pos"], 0);
    }

    #[test]
    fn arrow_keys_in_a_right_to_left_paragraph() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "سلام عليكم"})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        s.execute("type.para", &json!({"attrs": {"direction": "rightToLeft"}})).unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        // Left moves forward through right-to-left text, Right back.
        let p = s.execute("text.move", &json!({"dir": "left"})).unwrap()["pos"].as_u64().unwrap();
        assert_eq!(p, 'س'.len_utf8() as u64);
        let p = s.execute("text.move", &json!({"dir": "right"})).unwrap()["pos"].as_u64().unwrap();
        assert_eq!(p, 0);
        // By words too.
        let p = s.execute("text.move", &json!({"dir": "left", "word": true})).unwrap()["pos"].as_u64().unwrap();
        assert!(p >= "سلام".len() as u64, "{p}");
    }
}

#[cfg(test)]
mod vertical_caret_tests {
    use designcraft_doc::StoryId;
    use serde_json::json;

    use crate::Session;

    /// A story set in three or more lines; returns its id.
    fn story(s: &mut Session, vertical: bool) -> StoryId {
        s.execute("file.new", &json!({})).unwrap();
        let text = "一二三四五六七八九十".repeat(8);
        let rect = if vertical { [72, 72, 200, 400] } else { [72, 72, 400, 200] };
        let r = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text, "vertical": vertical})).unwrap();
        StoryId(r["story"].as_u64().unwrap())
    }

    fn mv(s: &mut Session, dir: &str, extend: bool, word: bool) -> usize {
        s.execute("text.move", &json!({"dir": dir, "extend": extend, "word": word})).unwrap()["pos"].as_u64().unwrap() as usize
    }

    /// (line index, position along the line) of the caret at `pos`.
    fn place(s: &Session, sid: StoryId, pos: usize) -> (usize, f64) {
        let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
        let (_, x, baseline, _, _) = crate::compose::caret(&cs, pos).unwrap();
        let line = cs.frames[0].lines.iter().position(|l| (l.baseline - baseline).abs() < 0.01).unwrap();
        (line, x)
    }

    #[test]
    fn arrow_keys_follow_vertical_lines() {
        let mut s = Session::new();
        let sid = story(&mut s, true);
        assert!(s.cache.get(&s.doc().unwrap().doc, sid, None).frames[0].lines.len() >= 3);
        let c = '一'.len_utf8();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 3 * c, "focus": 3 * c})).unwrap();
        // Down and Up move along the line, a character at a time.
        assert_eq!(mv(&mut s, "down", false, false), 4 * c);
        assert_eq!(mv(&mut s, "up", false, false), 3 * c);
        // Left moves to the next line (lines follow each other right to left), keeping the
        // position along the line; Right comes back.
        let (line, x) = place(&s, sid, 3 * c);
        let next = mv(&mut s, "left", false, false);
        let (nline, nx) = place(&s, sid, next);
        assert_eq!(nline, line + 1);
        assert!((nx - x).abs() < 0.5, "{x} {nx}");
        assert_eq!(mv(&mut s, "right", false, false), 3 * c);
        // Shift extends.
        assert_eq!(mv(&mut s, "down", true, false), 4 * c);
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((t.anchor, t.focus), (3 * c, 4 * c));
        let p = mv(&mut s, "left", true, false);
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((t.anchor, t.focus), (3 * c, p));
        assert_eq!(place(&s, sid, p).0, line + 1);
        // With a selection, Up collapses it to its start.
        assert_eq!(mv(&mut s, "up", false, false), 3 * c);
        // By words: Alt+Down is the vertical Alt+Right.
        let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
        assert_eq!(mv(&mut s, "down", false, true), super::next_word(&text, 3 * c));
    }

    #[test]
    fn arrow_keys_in_horizontal_lines() {
        let mut s = Session::new();
        let sid = story(&mut s, false);
        let c = '一'.len_utf8();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 3 * c, "focus": 3 * c})).unwrap();
        assert_eq!(mv(&mut s, "right", false, false), 4 * c);
        assert_eq!(mv(&mut s, "left", false, false), 3 * c);
        let (line, x) = place(&s, sid, 3 * c);
        let next = mv(&mut s, "down", false, false);
        let (nline, nx) = place(&s, sid, next);
        assert_eq!(nline, line + 1);
        assert!((nx - x).abs() < 0.5, "{x} {nx}");
        assert_eq!(mv(&mut s, "up", false, false), 3 * c);
    }
}

#[cfg(test)]
mod sentence_selection_tests {
    use super::{para_bounds, sentence_bounds};

    fn sentence(s: &str, at: &str) -> String {
        let i = s.find(at).unwrap();
        let (a, b) = sentence_bounds(s, i);
        s[a..b].to_string()
    }

    #[test]
    fn sentences_end_at_a_stop_before_a_space_or_the_paragraph_end() {
        let s = "It costs 3.5 euros. \u{201C}Really?\u{201D} (Twice!) Yes\u{2026} fine.\nNext one. Last";
        assert_eq!(sentence(s, "costs"), "It costs 3.5 euros. ");
        assert_eq!(sentence(s, "Really"), "\u{201C}Really?\u{201D} ");
        assert_eq!(sentence(s, "Twice"), "(Twice!) ");
        assert_eq!(sentence(s, "Yes"), "Yes\u{2026} ");
        assert_eq!(sentence(s, "fine"), "fine.");
        assert_eq!(sentence(s, "one"), "Next one. ");
        assert_eq!(sentence(s, "Last"), "Last");
        // The caret at the very end of a paragraph is in its last sentence.
        let end = s.find('\n').unwrap();
        assert_eq!(sentence_bounds(s, end), (s.find("fine").unwrap(), end));
    }

    #[test]
    fn cjk_full_stops_end_sentences_without_a_space() {
        let s = "これは文です。次の文！最後";
        assert_eq!(sentence(s, "次"), "次の文！");
        assert_eq!(sentence(s, "最後"), "最後");
    }

    #[test]
    fn paragraphs_stop_at_returns() {
        let s = "One.\nTwo two.\n";
        assert_eq!(para_bounds(s, 6), (5, 13));
        assert_eq!(para_bounds(s, 0), (0, 4));
        assert_eq!(para_bounds(s, s.len()), (s.len(), s.len()));
    }
}

#[cfg(test)]
mod thai_caret_tests {
    use serde_json::json;

    use super::{next_char, next_word, prev_char};
    use crate::Session;

    #[test]
    fn next_char_ends_the_cluster_of_the_whole_text() {
        // Backspace removed the second flag letter, leaving a caret between `A` and `C`, which now
        // pair up: Delete takes the `C` alone, the rest of that pair, not the `C` and the `D` after it.
        let text = "\u{1F1E6}\u{1F1E8}\u{1F1E9}";
        let i = "\u{1F1E6}".len();
        assert_eq!(next_char(text, i), "\u{1F1E6}\u{1F1E8}".len());
        assert_eq!(next_char(text, 0), "\u{1F1E6}\u{1F1E8}".len());
        assert_eq!(next_char("กี่ป", 0), "กี่".len());
        assert_eq!(next_char("กี่", "กี่".len()), "กี่".len());
    }

    #[test]
    fn a_long_story_is_not_segmented_from_its_start() {
        // 200 000 Thai clusters before the caret: the helpers read only around it.
        let head = "กี่".repeat(200_000);
        let text = format!("{head}กี่ปี น้ำ");
        let at = head.len();
        for _ in 0..20 {
            assert_eq!(next_char(&text, at), at + "กี่".len());
            assert_eq!(next_word(&text, at + "ก".len()), at + "กี่ปี".len());
        }
        // A caret inside a flag run: the pair is found without reading the text before it.
        let flags = format!("{head}\u{1F1E6}\u{1F1E8}\u{1F1E9}");
        let i = head.len() + "\u{1F1E6}".len();
        assert_eq!(next_char(&flags, i), head.len() + "\u{1F1E6}\u{1F1E8}".len());
    }

    #[test]
    fn a_story_marker_is_one_character_even_before_a_mark() {
        // A page break followed by a Thai vowel mark would otherwise form one cluster: Delete
        // takes the marker alone, and the mark does not make a word of it.
        let marker = designcraft_doc::PAGE_BREAK;
        let text = format!("ก{marker}\u{E33}ข");
        let at = "ก".len();
        assert_eq!(next_char(&text, at), at + marker.len_utf8());
        assert_eq!(next_word(&text, 0), "ก".len());
        // Left steps back over the mark, then over the marker.
        let end = "ก".len() + marker.len_utf8() + "\u{E33}".len();
        assert_eq!(prev_char(&text, end), at + marker.len_utf8());
        assert_eq!(prev_char(&text, at + marker.len_utf8()), at);
    }

    #[test]
    fn punctuation_with_a_mark_does_not_join_the_words_around_it() {
        let text = "foo,\u{E33}bar";
        assert_eq!(next_word(text, 0), "foo".len());
        assert_eq!(next_word(text, "foo".len()), text.len());
        // A leading prepend character (U+0600) still belongs to the word it starts.
        assert_eq!(next_word("\u{600}1 x", 0), "\u{600}1".len());
    }

    #[test]
    fn next_word_from_inside_a_cluster_ends_the_current_word() {
        // Backspace left the caret between the base letter and its vowel/tone marks: the word
        // that letter belongs to ends at its own end, not at the end of the next word.
        let text = "กี่ปี น้ำ";
        let base = "ก".len();
        assert_eq!(next_word(text, base), "กี่ปี".len());
        assert_eq!(next_word(text, "กี".len()), "กี่ปี".len());
        assert_eq!(next_word("กี่ น้ำ", base), "กี่".len());
        assert_eq!(next_word(text, "กี่ปี น".len()), text.len());
        assert_eq!(next_word(text, text.len()), text.len());
    }

    /// The caret steps over a Thai letter with its vowel and tone mark as one character, by
    /// character and by word, and Delete removes all of it; Backspace removes only the last mark,
    /// so a mistyped vowel or tone mark can be fixed without retyping its letter.
    #[test]
    fn thai_letters_with_their_marks_move_and_delete_as_one() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 200], "content": "text", "text": "กี่ปี น้ำ"})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        let at = |s: &mut Session, pos: usize| {
            s.execute("text.select", &json!({"story": sid, "anchor": pos})).unwrap();
        };
        let mv = |s: &mut Session, dir: &str, word: bool| {
            s.execute("text.move", &json!({"dir": dir, "word": word})).unwrap()["pos"].as_u64().unwrap() as usize
        };
        let text = |s: &Session| s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone();
        at(&mut s, 0);
        assert_eq!(mv(&mut s, "right", false), "กี่".len());
        assert_eq!(mv(&mut s, "right", false), "กี่ปี".len());
        assert_eq!(mv(&mut s, "left", false), "กี่".len());
        at(&mut s, 0);
        assert_eq!(mv(&mut s, "right", true), "กี่ปี".len(), "the tone mark doesn't end the word");
        at(&mut s, "กี่ปี น้ำ".len());
        assert_eq!(mv(&mut s, "left", true), "กี่ปี ".len());
        at(&mut s, 0);
        s.execute("text.delete", &json!({"forward": true})).unwrap();
        assert_eq!(text(&s), "ปี น้ำ");
        at(&mut s, "ปี น้ำ".len());
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(text(&s), "ปี น้");
    }
}
