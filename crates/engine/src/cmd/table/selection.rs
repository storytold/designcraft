use super::target::{Tgt, edit_table, target};
use super::{CellAddr, CellRange, Result, Selection, Session, StoryId, TableSel, TextSel, Value, bad, json, ok, str_param};

// ---------- selection ----------

pub(super) fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.select")?;
    let (nr, nc, h, f, hc) = {
        let st = s.doc()?;
        let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad("table.select", "no table"))?;
        (t.nrows(), t.ncols(), t.header_rows(), t.footer_rows(), t.header_col_block())
    };
    let mut r = g.range;
    match str_param(p, "what") {
        Some("table") => r = CellRange { r0: 0, c0: 0, r1: nr - 1, c1: nc - 1 },
        Some(section @ ("header" | "body" | "footer")) => {
            let (first, count) = section_rows(section, h, f, nr).unwrap_or((0, 0));
            if count == 0 {
                return Err(bad("table.select", format!("the table has no {section} rows")));
            }
            r = CellRange { r0: first, c0: 0, r1: first + count - 1, c1: nc - 1 };
        }
        Some("headerColumns") => {
            if hc.0 == hc.1 {
                return Err(bad("table.select", "the table has no header columns"));
            }
            r = CellRange { r0: 0, c0: hc.0, r1: nr - 1, c1: hc.1 - 1 };
        }
        Some("row") => {
            r.c0 = 0;
            r.c1 = nc - 1;
        }
        Some("column") => {
            r.r0 = 0;
            r.r1 = nr - 1;
        }
        _ => {}
    }
    let explicit_frame = match p.get("frame") {
        None => None,
        Some(v) => {
            let fid = designcraft_doc::ItemId(v.as_u64().ok_or_else(|| bad("table.select", "`frame` must be a nonnegative integer"))?);
            let st = s.doc()?;
            let in_story = st.doc.story(g.story).is_some_and(|story| story.frames.contains(&fid));
            if !in_story {
                return Err(bad("table.select", format!("frame {} is not in story {}", fid.0, g.story.0)));
            }
            // A nested table shows in a frame only where a container cell holding it does.
            let cs = s.cache.get(&st.doc, g.story, None);
            let shows_table = cs.frame(fid).is_some_and(|ft| !super::compose::placed_table_frags(ft, g.table).is_empty());
            if !shows_table {
                return Err(bad("table.select", format!("frame {} does not show table {}", fid.0, g.table)));
            }
            Some(fid)
        }
    };
    let st = s.doc_mut()?;
    // The caret goes in the cell that covers the range's first position, a merged one included.
    let (row, col) = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).map_or((r.r0, r.c0), |t| t.owner(r.r0, r.c0));
    // The caret's frame is kept only within the same story.
    let frame = explicit_frame.or_else(|| st.selection.text.filter(|t| t.story == g.story).and_then(|t| t.frame));
    st.selection = Selection {
        cells: Some(TableSel { story: g.story, table: g.table, range: r }),
        text: Some(TextSel { story: g.story, anchor: 0, focus: 0, frame, cell: Some(CellAddr { table: g.table, row, col }) }),
        ..Default::default()
    };
    st.bump_revision();
    Ok(json!({"story": g.story.0, "table": g.table, "range": r}))
}

/// The first row and the row count of section `section` (header, body or footer) of a table with
/// `h` header rows, `f` footer rows and `nr` rows in all; `None` for another name.
fn section_rows(section: &str, h: usize, f: usize, nr: usize) -> Option<(usize, usize)> {
    match section {
        "header" => Some((0, h)),
        "body" => Some((h, nr.saturating_sub(h + f))),
        "footer" => Some((nr.saturating_sub(f), f)),
        _ => None,
    }
}

/// `enabled` of Table › Select › Header Rows, Body Rows and Footer Rows: a table is targeted and
/// its `section` has rows.
pub(super) fn has_section_rows(s: &Session, section: &str) -> std::result::Result<(), String> {
    super::target::in_table(s)?;
    let st = s.active().ok_or("no document open")?;
    let g = target(s, &Value::Null, "table.select").map_err(|e| e.to_string())?;
    let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or("no table")?;
    match section_rows(section, t.header_rows(), t.footer_rows(), t.nrows()) {
        Some((_, n)) if n > 0 => Ok(()),
        _ => Err(format!("the table has no {section} rows")),
    }
}

/// `enabled` of Table › Select › Header Columns: a table is targeted and has header columns.
pub(super) fn has_header_columns(s: &Session) -> std::result::Result<(), String> {
    super::target::in_table(s)?;
    let st = s.active().ok_or("no document open")?;
    let g = target(s, &Value::Null, "table.select").map_err(|e| e.to_string())?;
    let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or("no table")?;
    let (b0, b1) = t.header_col_block();
    if b0 == b1 { Err("the table has no header columns".into()) } else { Ok(()) }
}

/// Table › Go to Row…: select row `row` (from 1) of the header, body or footer rows.
/// Whether `r` (a nested table's own coordinates, placed by `place`) shows inside `clip`, the part
/// of the frame its container cells show (none: all of it).
pub(super) fn shown_in_clip(place: designcraft_geom::Affine, clip: Option<designcraft_geom::Rect>, r: designcraft_geom::Rect) -> bool {
    let r = place.transform_rect_bbox(r);
    let v = clip.map_or(r, |k| k.intersect(r));
    v.width() > 0.0 && v.height() > 0.0
}

pub(super) fn go_to_row(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.goToRow";
    // Only the table comes from `p`: `row` here counts within a section, not from the table's top.
    let mut at = serde_json::Map::new();
    for key in ["story", "table"] {
        if let Some(v) = p.get(key) {
            at.insert(key.into(), v.clone());
        }
    }
    let g = target(s, &Value::Object(at), ID)?;
    let n = p.get("row").and_then(Value::as_u64).filter(|&n| n >= 1).ok_or_else(|| bad(ID, "row must be a whole number from 1"))?;
    let (index, owners, nc) = {
        let st = s.doc()?;
        let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
        let section = str_param(p, "section").unwrap_or("body");
        let (first, count) = section_rows(section, t.header_rows(), t.footer_rows(), t.nrows())
            .ok_or_else(|| bad(ID, format!("unknown section `{section}` (header, body or footer)")))?;
        if count == 0 {
            return Err(bad(ID, format!("the table has no {section} rows")));
        }
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        if n > count {
            return Err(bad(ID, format!("row {n} is past the last of the table's {count} {section} rows")));
        }
        (first + n - 1, t.owners(), t.ncols())
    };
    let r = select(s, &json!({"story": g.story.0, "table": g.table, "rows": [index, index], "what": "row"}))?;
    // The page of the frame that shows the row: the cells that start in it or reach it from above.
    let start = index.saturating_mul(nc);
    let cells: Vec<(usize, usize)> = owners.get(start..start.saturating_add(nc)).map(<[_]>::to_vec).unwrap_or_default();
    let st = s.doc()?;
    let cs = s.cache.get(&st.doc, g.story, None);
    // The part of the table that shows the row, its frame, and the cells that cover the row there.
    // A nested table's fragment and cells are in its container cell's coordinates, turned with
    // turned cell text; `place` maps them into the frame's inner space, and `clip` is the part of
    // the frame its containers show. A cell its containers hide entirely is left out.
    let placed = cs.frames.iter().find_map(|ft| {
        super::compose::placed_table_frags(ft, g.table).into_iter().find_map(|(t, place, clip)| {
            let covering: Vec<designcraft_geom::Rect> = t
                .cells
                .iter()
                .filter(|c| !c.repeated && cells.contains(&(c.row, c.col)) && shown_in_clip(place, clip, c.rect))
                .map(|c| c.rect)
                .collect();
            (!covering.is_empty()).then_some((ft.frame, t, place, clip, covering))
        })
    });
    let frame = placed.as_ref().map(|(f, ..)| *f);
    let on_spread = frame.and_then(|f| frame_on_spread(&st.doc, &s.cache, g.story, f));
    // The document page under the row's first cell: a frame can span two pages of a spread.
    let page = placed.as_ref().zip(on_spread).and_then(|((_, _, place, clip, covering), (spread, xf))| {
        let designcraft_doc::SpreadRef::Doc(si) = spread else { return None };
        // The visible part of the first cell.
        let first = place.transform_rect_bbox(*covering.first()?);
        let at = xf * clip.map_or(first, |k| k.intersect(first)).center();
        Some(st.doc.first_page_of_spread(si) + st.doc.spreads.get(si)?.page_at_x(at.x).unwrap_or(0) + 1)
    });
    // The row on its spread: across, the cells that cover it; from top to bottom, the row alone, also
    // inside cells merged across several rows.
    let bounds = placed.as_ref().zip(on_spread).and_then(|((_, t, place, clip, covering), (_, xf))| {
        let across = covering.iter().copied().reduce(|a, b| a.union(b))?;
        let &(_, top, bottom) = t.rows.iter().find(|r| r.0 == index)?;
        let row = place.transform_rect_bbox(designcraft_geom::Rect::new(across.x0, top, across.x1, bottom));
        Some(xf.transform_rect_bbox(clip.map_or(row, |k| k.intersect(row))))
    });
    let spread = on_spread.map(|(si, _)| si);
    // The caret is shown in the frame that shows the row, and in no frame when the row is overset.
    if let Some(t) = s.doc_mut()?.selection.text.as_mut() {
        t.frame = frame;
    }
    Ok(json!({
        "story": r["story"],
        "table": r["table"],
        "range": r["range"],
        "page": page,
        "spread": spread,
        "rowBounds": bounds.map(|b| [b.x0, b.y0, b.x1, b.y1]),
    }))
}

/// The spread (a document or parent spread) that text frame `frame` of story `sid` is on, and the
/// transform from the frame's inner space to that spread's coordinates. An anchored frame is where
/// its host story places it.
pub(super) fn frame_on_spread(
    doc: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    sid: StoryId,
    frame: designcraft_doc::ItemId,
) -> Option<(designcraft_doc::SpreadRef, designcraft_geom::Affine)> {
    let (spread, parent, it) = match doc.find(frame) {
        Some(loc) => (loc.spread, doc.parent_xf(&loc), doc.item_at(&loc)?),
        None => {
            let p = cache.placement(doc, sid, frame)?;
            (p.spread, p.xf, doc.anchored_item(frame)?)
        }
    };
    Some((spread, parent * doc.text_xf(it)))
}

/// Move the caret to the next/previous cell (Tab / Shift-Tab), selecting its text. Tab in the last
/// cell adds a row; Shift-Tab in the first cell wraps to the last one.
pub(crate) fn step_cell(s: &mut Session, forward: bool) -> Result<Value> {
    let t = s.doc()?.selection.text.ok_or_else(|| bad("table.nextCell", "no caret"))?;
    let c = t.cell.ok_or_else(|| bad("table.nextCell", "not in a cell"))?;
    let (owners, nr, nc) = {
        let st = s.doc()?;
        let tb = st.doc.story(t.story).and_then(|x| x.find_table(c.table)).ok_or_else(|| bad("table.nextCell", "no table"))?;
        (tb.owners(), tb.nrows(), tb.ncols())
    };
    let cur = c.row * nc + c.col;
    let is_owner = |&i: &usize| owners[i] == (i / nc, i % nc);
    let next = if forward {
        (cur + 1..nr * nc).find(is_owner)
    } else {
        // Wraps to the last owner cell; a one-cell table wraps onto its own cell.
        (0..cur).rev().find(is_owner).or_else(|| (cur..nr * nc).rev().find(is_owner))
    };
    let (row, col) = match next {
        Some(i) => (i / nc, i % nc),
        None if forward => {
            let g = Tgt { story: t.story, table: c.table, range: CellRange::cell(nr - 1, 0) };
            edit_table(s, &g, "table.nextCell", |tb| {
                tb.check_growth(1, 0).map_err(|e| bad("table.nextCell", e))?;
                tb.insert_rows(nr, 1);
                ok()
            })?;
            (nr, 0)
        }
        None => return ok(),
    };
    let st = s.doc_mut()?;
    let len = st.doc.text_story(t.story, Some(CellAddr { table: c.table, row, col })).map_or(0, |x| x.len());
    st.selection = entering(&st.doc, TextSel { anchor: 0, focus: len, cell: Some(CellAddr { table: c.table, row, col }), ..t });
    st.bump_revision();
    Ok(json!({"row": row, "col": col}))
}

/// What typing or pasting text into a graphic cell answers.
pub(crate) const GRAPHIC_CELL_HOLDS_NO_TEXT: &str = "a graphic cell holds no text; use Table › Convert Cell to Text Cell first";

/// Whether `cell` of story `sid` is a table cell (a merged cell's owner counts) that holds a
/// graphic. Footnote text never is.
pub(crate) fn is_graphic_cell(doc: &designcraft_doc::Document, sid: StoryId, cell: Option<CellAddr>) -> bool {
    let Some(c) = cell.filter(|c| c.footnote_id().is_none()) else { return false };
    doc.story(sid)
        .and_then(|x| x.find_table(c.table))
        .and_then(|t| {
            let (row, col) = t.owner(c.row, c.col);
            t.cell(row, col)
        })
        .is_some_and(|x| x.graphic.is_some())
}

/// The selection for text selection `text` entering its cell: a graphic cell, which has no text to
/// hold a caret, is selected as a cell (a merged one whole) with the caret at its start.
pub(super) fn entering(doc: &designcraft_doc::Document, text: TextSel) -> Selection {
    let graphic_cell = text.cell.filter(|c| is_graphic_cell(doc, text.story, Some(*c))).and_then(|c| {
        let tb = doc.story(text.story)?.find_table(c.table)?;
        Some(TableSel { story: text.story, table: c.table, range: tb.expand_range(CellRange::cell(c.row, c.col)) })
    });
    match graphic_cell {
        Some(cells) => Selection { cells: Some(cells), text: Some(TextSel { anchor: 0, focus: 0, ..text }), ..Default::default() },
        None => Selection::text(text),
    }
}

/// With one text cell selected (a merged one counts as one), select its whole text instead, so
/// what is typed next replaces it. Other selections, and a selected graphic cell, are left as
/// they are.
pub(crate) fn one_selected_cell_to_text(s: &mut Session) -> Result<()> {
    let st = s.doc_mut()?;
    let (Some(cs), Some(t)) = (st.selection.cells, st.selection.text) else { return Ok(()) };
    let Some(tb) = st.doc.story(cs.story).and_then(|x| x.find_table(cs.table)) else { return Ok(()) };
    let (row, col) = tb.owner(cs.range.r0, cs.range.c0);
    if tb.owner(cs.range.r1, cs.range.c1) != (row, col) || tb.cell(row, col).is_some_and(|c| c.graphic.is_some()) {
        return Ok(());
    }
    let cell = CellAddr { table: cs.table, row, col };
    let len = st.doc.text_story(cs.story, Some(cell)).map_or(0, |x| x.len());
    st.selection = Selection::text(TextSel { story: cs.story, anchor: 0, focus: len, cell: Some(cell), ..t });
    Ok(())
}

/// Esc in a table: text in a cell becomes that cell's selection, and selected cells the text of
/// the first one. When the first one is a graphic cell, which has no text, the cells stay selected.
pub(super) fn toggle_selection(s: &mut Session) -> Result<Value> {
    const ID: &str = "table.toggleSelection";
    let st = s.doc_mut()?;
    let t = st.selection.text.ok_or_else(|| bad(ID, "no caret"))?;
    let c = t.cell.filter(|c| c.footnote_id().is_none()).ok_or_else(|| bad(ID, "not in a cell"))?;
    let cells = match st.selection.cells {
        Some(cs) => {
            // A merged cell's text belongs to the cell at its top left.
            let (row, col) = st
                .doc
                .story(cs.story)
                .and_then(|x| x.find_table(cs.table))
                .map_or((cs.range.r0, cs.range.c0), |tb| tb.owner(cs.range.r0, cs.range.c0));
            let cell = CellAddr { table: cs.table, row, col };
            if is_graphic_cell(&st.doc, cs.story, Some(cell)) {
                return Ok(json!({"cells": true}));
            }
            let len = st.doc.text_story(cs.story, Some(cell)).map_or(0, |x| x.len());
            st.selection = Selection::text(TextSel { story: cs.story, anchor: 0, focus: len, cell: Some(cell), ..t });
            false
        }
        None => {
            st.selection = Selection {
                cells: Some(TableSel { story: t.story, table: c.table, range: CellRange::cell(c.row, c.col) }),
                text: Some(TextSel { anchor: 0, focus: 0, ..t }),
                ..Default::default()
            };
            true
        }
    };
    st.bump_revision();
    Ok(json!({"cells": cells}))
}

/// The table cell under spread point `pt` in text frame `frame`: (story, table, row, col).
pub(super) fn cell_at(s: &Session, frame: designcraft_doc::ItemId, pt: designcraft_geom::Point) -> Option<(StoryId, u64, usize, usize)> {
    let st = s.active()?;
    let loc = st.doc.find(frame)?;
    let it = st.doc.item_at(&loc)?;
    let sid = it.text_frame()?.story;
    let inner = (st.doc.parent_xf(&loc) * st.doc.text_xf(it)).inverse() * pt;
    let cs = s.cache.get(&st.doc, sid, None);
    let fi = cs.frames.iter().position(|f| f.frame == frame)?;
    let (table, row, col, _) = designcraft_compose::hit_cell(&cs, fi, inner)?;
    Some((sid, table, row, col))
}

pub(super) fn move_rc(s: &mut Session, p: &Value, rows: bool) -> Result<Value> {
    const ID: &str = "table.move";
    let g = target(s, p, ID)?;
    let from = p.get("from").and_then(Value::as_u64).map_or(if rows { g.range.r0 } else { g.range.c0 }, |v| v as usize);
    let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(ID, "`to` required"))? as usize;
    edit_table(s, &g, ID, |t| {
        if rows { t.move_row(from, to) } else { t.move_col(from, to) }.map_err(|e| bad(ID, e))?;
        Ok(json!({"from": from, "to": to}))
    })
}

#[cfg(test)]
mod go_to_row_tests {
    use designcraft_doc::CellRange;
    use serde_json::json;

    use crate::Session;

    /// A table of 1 header, 3 body and 1 footer rows, 2 columns wide, with the caret in its first cell.
    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 3, "cols": 2, "headerRows": 1, "footerRows": 1})).unwrap();
        s
    }

    fn selected(s: &Session) -> CellRange {
        s.doc().unwrap().selection.cells.unwrap().range
    }

    #[test]
    fn go_to_row_selects_a_row_counted_within_its_section() {
        let mut s = session();
        let r = s.execute("table.goToRow", &json!({"row": 2})).unwrap();
        assert_eq!(selected(&s), CellRange { r0: 2, c0: 0, r1: 2, c1: 1 }, "the second body row, under the header row");
        assert_eq!(r["page"], 1);
        s.execute("table.goToRow", &json!({"row": 1, "section": "header"})).unwrap();
        assert_eq!(selected(&s), CellRange { r0: 0, c0: 0, r1: 0, c1: 1 });
        s.execute("table.goToRow", &json!({"row": 1, "section": "footer"})).unwrap();
        assert_eq!(selected(&s), CellRange { r0: 4, c0: 0, r1: 4, c1: 1 });
        s.execute("table.goToRow", &json!({"row": 3, "section": "body"})).unwrap();
        assert_eq!(selected(&s), CellRange { r0: 3, c0: 0, r1: 3, c1: 1 });
        // The caret goes to the row's first cell.
        assert_eq!(s.doc().unwrap().selection.text.and_then(|t| t.cell).map(|c| (c.row, c.col)), Some((3, 0)));
    }

    #[test]
    fn go_to_row_refuses_rows_outside_the_section() {
        let mut s = session();
        s.execute("table.goToRow", &json!({"row": 1})).unwrap();
        let before = selected(&s);
        for p in [
            json!({"row": 4}),
            json!({"row": 0}),
            json!({"row": -1}),
            json!({"row": "2"}),
            json!({}),
            json!({"row": 2, "section": "footer"}),
            json!({"row": 1, "section": "side"}),
        ] {
            assert!(s.execute("table.goToRow", &p).is_err(), "{p}");
            assert_eq!(selected(&s), before, "{p} leaves the selection");
        }
        s.execute("table.options", &json!({"headerRows": 0, "footerRows": 0})).unwrap();
        assert!(s.execute("table.goToRow", &json!({"row": 1, "section": "header"})).is_err());
        assert!(s.execute("table.goToRow", &json!({"row": 1, "section": "footer"})).is_err());
    }

    #[test]
    fn go_to_row_selects_a_row_of_a_named_table_outside_the_selection() {
        let mut s = session();
        let t = s.execute("table.get", &json!({})).unwrap();
        let other = s.execute("frame.create", &json!({"rect": [72, 720, 500, 760], "content": "text", "text": "Notes"})).unwrap();
        // A click in the other frame: the caret is shown in that frame.
        s.execute("text.placeCaret", &json!({"frame": other["id"], "point": [80, 730]})).unwrap();
        assert_eq!(s.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0), other["id"].as_u64());
        assert!(s.execute("table.goToRow", &json!({"row": 2})).is_err(), "no table named and none selected");
        s.execute("table.goToRow", &json!({"story": t["story"], "table": t["table"], "row": 2})).unwrap();
        assert_eq!(selected(&s), CellRange { r0: 2, c0: 0, r1: 2, c1: 1 });
        let frame = s.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0);
        assert_ne!(frame, other["id"].as_u64(), "the caret is not left in the other story's frame");
        // table.select naming the table from another story does not keep that story's frame either.
        s.execute("text.placeCaret", &json!({"frame": other["id"], "point": [80, 730]})).unwrap();
        s.execute("table.select", &json!({"story": t["story"], "table": t["table"], "what": "table"})).unwrap();
        let frame = s.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0);
        assert_ne!(frame, other["id"].as_u64());
    }

    #[test]
    fn go_to_row_names_the_page_that_shows_the_row() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
        let b = s.execute("frame.create", &json!({"spread": 1, "rect": [72, 72, 400, 600], "content": "unassigned"})).unwrap();
        s.execute("text.thread", &json!({"from": a["id"], "to": b["id"]})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 20, "cols": 2, "headerRows": 1})).unwrap();
        for row in 0..21 {
            s.execute("table.setRowHeight", &json!({"row": row, "height": 20, "mode": "exactly"})).unwrap();
        }
        assert_eq!(s.execute("table.goToRow", &json!({"row": 1})).unwrap()["page"], 1);
        assert_eq!(s.execute("table.goToRow", &json!({"row": 20})).unwrap()["page"], 2);
        let frame = s.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0);
        assert_eq!(frame, b["id"].as_u64(), "the caret is in the frame that shows the row");
        // The row on its spread: one row tall, in the frame on the second spread.
        let r = s.execute("table.goToRow", &json!({"row": 20})).unwrap();
        assert_eq!(r["spread"], json!({"kind": "doc", "index": 1}));
        let at: Vec<f64> = r["rowBounds"].as_array().map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect()).unwrap_or_default();
        assert!(at.len() == 4 && (at[3] - at[1] - 20.0).abs() < 1e-6 && at[0] >= 72.0 && at[2] <= 401.0 && at[1] >= 72.0 && at[3] <= 600.0, "{at:?}");
        // The header row repeats on page 2; the row itself is the one on page 1.
        assert_eq!(s.execute("table.goToRow", &json!({"row": 1, "section": "header"})).unwrap()["page"], 1);
    }

    #[test]
    fn go_to_row_leaves_no_caret_frame_for_an_overset_row() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 20, "cols": 2})).unwrap();
        for row in 0..20 {
            s.execute("table.setRowHeight", &json!({"row": row, "height": 20, "mode": "exactly"})).unwrap();
        }
        let frame = |s: &Session| s.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0);
        s.execute("table.goToRow", &json!({"row": 1})).unwrap();
        assert_eq!(frame(&s), a["id"].as_u64());
        let r = s.execute("table.goToRow", &json!({"row": 20})).unwrap();
        assert_eq!((r["page"].clone(), r["spread"].clone()), (json!(null), json!(null)), "{r}");
        assert_eq!(frame(&s), None, "no frame shows the overset row");
    }

    #[test]
    fn go_to_row_puts_the_caret_in_a_merged_cell_that_covers_the_row() {
        let mut s = session();
        // Body rows 1 and 2 (table rows 1 and 2) share one merged cell in column 0.
        s.execute("table.merge", &json!({"rows": [1, 2], "col": 0})).unwrap();
        s.execute("table.goToRow", &json!({"row": 2})).unwrap();
        assert_eq!(selected(&s), CellRange { r0: 2, c0: 0, r1: 2, c1: 1 });
        assert_eq!(s.doc().unwrap().selection.text.and_then(|t| t.cell).map(|c| (c.row, c.col)), Some((1, 0)));
    }

    #[test]
    fn go_to_row_bounds_a_row_inside_cells_merged_across_rows() {
        let mut s = session();
        for (row, height) in [20, 10, 40, 20, 20].into_iter().enumerate() {
            s.execute("table.setRowHeight", &json!({"row": row, "height": height, "mode": "exactly"})).unwrap();
        }
        // Every column's cell covers body rows 1 to 3 (table rows 1 to 3), so no cell starts in body row 2.
        s.execute("table.merge", &json!({"rows": [1, 3], "cols": [0, 0]})).unwrap();
        s.execute("table.merge", &json!({"rows": [1, 3], "cols": [1, 1]})).unwrap();
        let bounds = |s: &mut Session, p: serde_json::Value| -> Vec<f64> {
            let r = s.execute("table.goToRow", &p).unwrap();
            r["rowBounds"].as_array().map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect()).unwrap_or_default()
        };
        let header = bounds(&mut s, json!({"row": 1, "section": "header"}));
        let row = bounds(&mut s, json!({"row": 2}));
        assert_eq!((header.len(), row.len()), (4, 4));
        assert!((row[1] - (header[3] + 10.0)).abs() < 1e-6 && (row[3] - row[1] - 40.0).abs() < 1e-6, "{header:?} {row:?}");
        assert_eq!((row[0], row[2]), (header[0], header[2]), "the row spans the table across");
    }

    #[test]
    fn go_to_row_finds_a_row_in_an_anchored_text_frame() {
        use designcraft_doc::{AnchorPosition, AnchoredObject, Content, Item, ItemId, Shape, Story, StoryId, TextFrame};
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": "Host text"})).unwrap();
        // A text frame anchored in the host's text, its own story holding the table.
        let sid = {
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let (fid, sid) = (ItemId(d.alloc()), StoryId(d.alloc()));
            let mut story = Story::with_text(sid, "", Default::default());
            story.frames.push(fid);
            d.stories.insert(sid, std::sync::Arc::new(story));
            let layer = d.item(ItemId(host["id"].as_u64().unwrap())).unwrap().layer;
            let mut it =
                Item::new(fid, layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(0.0, 0.0, 200.0, 100.0)));
            it.content = Content::Text(TextFrame { story: sid, options: Default::default() });
            let host_story = StoryId(host["story"].as_u64().unwrap());
            d.story_mut(host_story).unwrap().insert_object(4, AnchoredObject::new(it, AnchorPosition::default()));
            sid
        };
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        let r = s.execute("table.goToRow", &json!({"row": 2})).unwrap();
        assert_eq!((r["page"].clone(), r["spread"].clone()), (json!(1), json!({"kind": "doc", "index": 0})), "{r}");
        assert_eq!(r["rowBounds"].as_array().map(Vec::len), Some(4), "{r}");
    }

    #[test]
    fn go_to_row_finds_a_row_on_a_parent_spread() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 72, 400, 400], "content": "text", "text": ""}))
            .unwrap();
        s.execute("text.select", &json!({"story": f["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        let r = s.execute("table.goToRow", &json!({"row": 2})).unwrap();
        assert_eq!((r["page"].clone(), r["spread"].clone()), (json!(null), json!({"kind": "parent", "index": 0})), "{r}");
        assert_eq!(r["rowBounds"].as_array().map(Vec::len), Some(4), "{r}");
    }

    #[test]
    fn table_get_without_cells_reads_the_rows_alone() {
        // The Go to Row dialog reads the row counts and the selection, not every cell's text.
        let mut s = session();
        s.execute("table.goToRow", &json!({"row": 2})).unwrap();
        let t = s.execute("table.get", &json!({"cells": false})).unwrap();
        assert!(t.get("cells").is_none(), "{t}");
        assert_eq!((t["headerRows"].clone(), t["footerRows"].clone(), t["range"]["r0"].clone()), (json!(1), json!(1), json!(2)));
        assert_eq!(t["rows"].as_array().map(Vec::len), Some(5));
        assert_eq!(s.execute("table.get", &json!({})).unwrap()["cells"].as_array().map(Vec::len), Some(10));
    }

    #[test]
    fn go_to_row_names_the_page_under_the_row_in_a_frame_across_the_spine() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        // Pages 2 and 3 meet at x = 612; the frame's center is on page 3, the narrow table on page 2.
        let f = s.execute("frame.create", &json!({"spread": 1, "rect": [400, 72, 900, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": f["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        s.execute("table.setColumnWidth", &json!({"cols": [0, 1], "width": 50})).unwrap();
        assert_eq!(s.execute("table.goToRow", &json!({"row": 2})).unwrap()["page"], 2);
    }

    #[test]
    fn go_to_row_bounds_a_row_of_a_table_nested_in_turned_cell_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].clone();
        s.execute("table.setColumnWidth", &json!({"cols": [0, 1], "width": 120})).unwrap();
        s.execute("table.setRowHeight", &json!({"row": 0, "height": 300, "mode": "exactly"})).unwrap();
        // The caret is in the outer table's first cell, so the second table goes into that cell.
        let inner = s.execute("table.insert", &json!({"rows": 2, "cols": 1})).unwrap()["table"].clone();
        s.execute("table.setCell", &json!({"table": outer, "row": 0, "col": 0, "rotation": 90})).unwrap();
        let bounds = |s: &mut Session, table: &serde_json::Value| -> Vec<f64> {
            let r = s.execute("table.goToRow", &json!({"table": table, "row": 1})).unwrap();
            r["rowBounds"].as_array().map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect()).unwrap_or_default()
        };
        let (cell_row, row) = (bounds(&mut s, &outer), bounds(&mut s, &inner));
        assert_eq!((cell_row.len(), row.len()), (4, 4), "{cell_row:?} {row:?}");
        // The container cell is the outer row's left half.
        let (x0, y0, x1, y1) = (cell_row[0], cell_row[1], (cell_row[0] + cell_row[2]) / 2.0, cell_row[3]);
        let eps = 1e-6;
        assert!(row[0] >= x0 - eps && row[1] >= y0 - eps && row[2] <= x1 + eps && row[3] <= y1 + eps, "{row:?} in {cell_row:?}");
        assert!(row[3] - row[1] > row[2] - row[0], "the turned row runs down the cell: {row:?}");
    }
}
