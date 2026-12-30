//! Object › Anchored Object: items that flow with the text (inline or above the line).

use std::sync::Arc;

use designcraft_doc::{
    AnchorPosition, AnchoredObject, AnchoredSel, CellAddr, Content, Document, Item, ItemId, OBJECT_MARK, SpreadRef, Story, StoryId, TextSel,
    anchored::AnchorAlign, marks::ObjectKind,
};
use designcraft_geom::Affine;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "anchored.linkCaption",
            "Link Anchored Caption",
            [],
            None,
            "{image: item id, caption?: item id|null} — explicitly link or unlink a graphic and a text-frame caption in the same text scope",
            has_doc,
            link_caption
        ),
        cmd!(
            "anchored.contentTransform",
            "Transform Anchored Image Content",
            [],
            None,
            "{story?, index? (default: selected anchored object), table?, row?, col? (the cell holding it, all three or none), dx?, dy?, scale?} — move or scale graphic content while keeping its anchored frame unchanged",
            has_doc,
            transform_content
        ),
        cmd!(
            "anchored.insert",
            "Insert Anchored Object…",
            ["Object", "Anchored Object"],
            None,
            "{ids, story?, pos? (default: the text insertion point, in story text or a table cell), table?, row?, col? (a cell of `story`, all three or none), position?: inline|aboveLine|custom, yOffset?, align?: left|center|right, spaceBefore?, spaceAfter?, xRelative? | yRelative?: anchor|textFrame|columnEdge|pageMargin|pageEdge, xOffset?, objectPoint? | refPoint?: 0..8, keepWithinColumn?, spineRelative? (custom: the settings describe a left-hand page and mirror on a right-hand page)} — moves the items into the text",
            has_doc,
            insert
        ),
        cmd!(
            "anchored.moveBy",
            "Move Anchored Object",
            [],
            None,
            "{story?, index? (default: the selected anchored object), table?, row?, col? (the cell holding it, all three or none), dx, dy} — move a custom-positioned anchored object by (dx, dy): its X and Y offsets change and the text flows around its new place",
            has_doc,
            move_by
        ),
        cmd!(
            "anchored.options",
            "Anchored Object Options…",
            ["Object", "Anchored Object"],
            None,
            "{story?, index? (default: the selected anchored object, else the one at the insertion point), table?, row?, col? (the cell holding it, all three or none), position?: inline|aboveLine|custom, yOffset?, align?: left|center|right, spaceBefore?, spaceAfter?, xRelative? | yRelative?: anchor|textFrame|columnEdge|pageMargin|pageEdge, xOffset?, objectPoint? | refPoint?: 0..8, keepWithinColumn?, spineRelative? (custom: the settings describe a left-hand page and mirror on a right-hand page)}",
            has_doc,
            options
        ),
        cmd!(
            "anchored.release",
            "Release",
            ["Object", "Anchored Object"],
            Some("Cmd+Alt+R"),
            "{story?, index? (default: the selected anchored object, else the one at the insertion point), table?, row?, col? (the cell holding it, all three or none)} — puts the object back on the page where it is now and removes it from the text",
            has_doc,
            release
        ),
        cmd!(
            "anchored.reanchor",
            "Re-anchor Object",
            [],
            None,
            "{story?, index?, targetStory, pos, ...} — atomically moves an anchored object to a new anchor position",
            has_doc,
            reanchor
        ),
        cmd!(
            noundo "anchored.select",
            "Select Anchored Object",
            [],
            None,
            "{story, index, table?, row?, col? (the cell holding it, all three or none)} — selects the anchored object as an object (the Selection tool clicking it); Delete removes it from the text, anchored.resize / options / release act on it",
            has_doc,
            select
        ),
        cmd!(
            "anchored.resize",
            "Resize Anchored Object",
            [],
            None,
            "{story?, index? (default: the selected anchored object), table?, row?, col? (the cell holding it, all three or none), from: rect, to: rect (the object's bounds before and after, in its own space: [x0, y0, x1, y1]), content?: bool (scale its content with it; default: the frame alone resizes and crops it from the sides that moved)} — the text then places it again and reflows around it",
            has_doc,
            resize
        ),
        cmd!(query "anchored.list", "Anchored Objects", [], None, "{story?} → [{story, index, pos, position, size, table?, row?, col?}] in reading order (a table's cells at its anchor, row-major); index and pos are in the cell's story", has_doc, list),
    ]
}

/// Every anchored object, in each story's reading order: its text, and at each table anchor the
/// table's cells in row-major order, walked the same way. A cell's object carries the cell's
/// `table, row, col`, and its `index` and `pos` are in the cell's story.
fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    let only = p.get("story").and_then(Value::as_u64).map(StoryId);
    let mut out = Vec::new();
    for st in d.stories.values().filter(|st| only.is_none_or(|o| o == st.id)) {
        for at in st.points_in_reading_order::<ObjectKind>() {
            let Some(o) = st.cell_story(&at.cells).and_then(|x| x.objects.get(at.index)) else { continue };
            let mut v = json!({"story": st.id.0, "index": at.index, "pos": at.pos, "position": o.position, "size": o.size()});
            put_cell(&mut v, at.cells.last().copied());
            out.push(v);
        }
    }
    Ok(Value::Array(out))
}

/// Add a cell's `table, row, col` to a result.
fn put_cell(v: &mut Value, cell: Option<CellAddr>) {
    if let Some(c) = cell {
        v["table"] = json!(c.table);
        v["row"] = json!(c.row);
        v["col"] = json!(c.col);
    }
}

/// Why anchored commands refuse a graphic cell: it hides its text, and the objects in it.
const GRAPHIC_CELL: &str = "this cell holds a graphic; convert it to a text cell first";

/// The story and table cell `p` names: `story` with `table, row, col` (all three or none).
/// Without `story`, the one story whose tree holds `table`. `None` when `p` names neither.
/// A graphic cell is refused.
fn story_cell_param(d: &Document, p: &Value, cmd: &str) -> Result<Option<(StoryId, Option<CellAddr>)>> {
    let num = |v: u64| usize::try_from(v).unwrap_or(usize::MAX);
    // A cell key that is given but not a whole number is an error, not an absent key, so the
    // command never falls back to an object outside the cell the caller named.
    for k in ["table", "row", "col"] {
        if p.get(k).is_some_and(|v| !v.is_null() && v.as_u64().is_none()) {
            return Err(bad(cmd, format!("{k} must be a nonnegative integer")));
        }
    }
    let cell = match ["table", "row", "col"].map(|k| p.get(k).and_then(Value::as_u64)) {
        [None, None, None] => None,
        [Some(table), Some(row), Some(col)] => Some(CellAddr { table, row: num(row), col: num(col) }),
        _ => return Err(bad(cmd, "give table, row and col together")),
    };
    let sid = match (p.get("story").and_then(Value::as_u64), cell) {
        (Some(sid), _) => StoryId(sid),
        (None, None) => return Ok(None),
        (None, Some(c)) => {
            let mut found = d.stories.iter().filter(|(_, st)| st.find_table(c.table).is_some()).map(|(sid, _)| *sid);
            let first = found.next().ok_or_else(|| bad(cmd, "no such cell"))?;
            if found.next().is_some() {
                return Err(bad(cmd, format!("table {} exists in multiple stories; specify `story`", c.table)));
            }
            first
        }
    };
    // Footnote texts aren't table cells, though `text_story` reaches them by a cell address.
    let Some(c) = cell else { return Ok(Some((sid, None))) };
    if c.footnote_id().is_some() {
        return Err(bad(cmd, "no such cell"));
    }
    let t = d.story(sid).and_then(|st| st.find_table(c.table)).ok_or_else(|| bad(cmd, "no such cell"))?;
    if c.row >= t.nrows() || c.col >= t.ncols() {
        return Err(bad(cmd, format!("cell range out of bounds ({}×{} table)", t.nrows(), t.ncols())));
    }
    // A position covered by a merged cell names the cell that shows there.
    let (row, col) = t.owner(c.row, c.col);
    if t.cell(row, col).is_some_and(|x| x.graphic.is_some()) {
        return Err(bad(cmd, GRAPHIC_CELL));
    }
    Ok(Some((sid, Some(CellAddr { table: c.table, row, col }))))
}

/// Whether table cell `c` of story `sid` is a graphic cell (its text is hidden).
fn is_graphic_cell(d: &Document, sid: StoryId, c: CellAddr) -> bool {
    d.story(sid).and_then(|st| st.find_table(c.table)).and_then(|t| t.cell(c.row, c.col)).is_some_and(|x| x.graphic.is_some())
}

/// The story text of `sid`, or of its table cell `cell`, for an edit.
fn text_scope_mut(d: &mut Document, sid: StoryId, cell: Option<CellAddr>) -> Result<&mut Story> {
    if d.story(sid).is_none() {
        return Err(designcraft_doc::DocError::NoStory(sid).into());
    }
    d.text_story_mut(sid, cell).ok_or_else(|| bad("anchored", "no such cell"))
}

fn valid_graphic_transform(xf: Affine) -> bool {
    xf.as_coeffs().iter().all(|v| v.is_finite() && v.abs() <= 1.0e12) && xf.determinant().is_finite() && xf.determinant().abs() >= 1.0e-12
}

/// Associate only explicitly identified objects; adjacent paragraphs are never guessed as captions.
fn link_caption(s: &mut Session, p: &Value) -> Result<Value> {
    let image = ItemId(p.get("image").and_then(Value::as_u64).ok_or_else(|| bad("anchored.linkCaption", "missing image"))?);
    let caption = match p.get("caption") {
        None | Some(Value::Null) => None,
        Some(v) => Some(ItemId(v.as_u64().ok_or_else(|| bad("anchored.linkCaption", "caption must be an unsigned integer; omit to unlink"))?)),
    };
    if caption == Some(image) {
        return Err(bad("anchored.linkCaption", "caption cannot be image"));
    }
    s.edit(|d, _| {
        let story = d.anchored_scope_mut(image).ok_or_else(|| bad("anchored.linkCaption", "image not found"))?;
        let idx = story.objects.iter().position(|obj| obj.item.id == image).ok_or_else(|| bad("anchored.linkCaption", "image not found"))?;
        if !matches!(story.objects[idx].item.content, Content::Graphic(_)) {
            return Err(bad("anchored.linkCaption", "source is not a graphic"));
        }
        if let Some(cid) = caption {
            let other = story
                .objects
                .iter()
                .find(|o| o.item.id == cid)
                .ok_or_else(|| bad("anchored.linkCaption", "caption must be anchored in the same story"))?;
            if !matches!(other.item.content, Content::Text(_)) {
                return Err(bad("anchored.linkCaption", "caption must be an anchored text frame"));
            }
            if story.objects.iter().any(|o| o.item.id != image && o.caption_id == Some(cid)) {
                return Err(bad("anchored.linkCaption", "caption already linked to another image"));
            }
        }
        let mut obj = (*story.objects[idx]).clone();
        obj.caption_id = caption;
        story.objects[idx] = Arc::new(obj);
        Ok(json!({"image": image.0, "caption": caption.map(|c| c.0)}))
    })
}

/// Edit only the graphic-to-frame transform; the frame geometry, anchor and story stay intact.
fn transform_content(s: &mut Session, p: &Value) -> Result<Value> {
    let a = object_ref(s, p, "anchored.contentTransform")?;
    check_unlocked(s, a, "anchored.contentTransform")?;
    let id = a.object(&s.doc()?.doc).map(|object| object.item.id).ok_or_else(|| bad("anchored.contentTransform", "no such anchored object"))?;
    let read = |key: &str, default: f64| -> Result<f64> {
        let v = match p.get(key) {
            None => default,
            Some(value) => value.as_f64().ok_or_else(|| bad("anchored.contentTransform", format!("{key} must be numeric")))?,
        };
        if !v.is_finite() {
            return Err(bad("anchored.contentTransform", "non-finite transform"));
        }
        Ok(v)
    };
    if !["dx", "dy", "scale"].iter().any(|key| p.get(*key).is_some()) {
        return Err(bad("anchored.contentTransform", "provide dx, dy, or scale"));
    }
    let (dx, dy, scale) = (read("dx", 0.0)?, read("dy", 0.0)?, read("scale", 1.0)?);
    if dx.abs() > 1_000_000.0 || dy.abs() > 1_000_000.0 {
        return Err(bad("anchored.contentTransform", "movement exceeds 1000000 points"));
    }
    if !(0.01..=100.0).contains(&scale) {
        return Err(bad("anchored.contentTransform", "invalid scale"));
    }
    s.edit(|d, _| {
        let obj = d
            .anchored_scope_mut(id)
            .and_then(|story| story.objects.iter_mut().find(|obj| obj.item.id == id))
            .ok_or_else(|| bad("anchored.contentTransform", "anchored item not found"))?;
        let mut edited = obj.item.clone();
        let Content::Graphic(ref mut graphic) = edited.content else {
            return Err(bad("anchored.contentTransform", "not a graphic"));
        };
        // Scaling around the graphic's natural centre preserves its proportions.
        let cx = graphic.size.0 / 2.0;
        let cy = graphic.size.1 / 2.0;
        if edited.xf.determinant().abs() < 1e-12 {
            return Err(bad("anchored.contentTransform", "singular frame transform"));
        }
        let inner_delta = edited.xf.inverse() * designcraft_geom::Point::new(dx, dy) - edited.xf.inverse() * designcraft_geom::Point::ORIGIN;
        graphic.xf = Affine::translate(inner_delta) * graphic.xf * Affine::translate((cx, cy)) * Affine::scale(scale) * Affine::translate((-cx, -cy));
        if !valid_graphic_transform(graphic.xf) {
            return Err(bad("anchored.contentTransform", "invalid resulting graphic transform"));
        }
        *obj = Arc::new(AnchoredObject { item: edited, position: obj.position.clone(), caption_id: obj.caption_id });
        Ok(json!({"id": id.0}))
    })
}

fn position_param(p: &Value, base: &AnchorPosition) -> Result<AnchorPosition> {
    let f = |k: &str, d: f64| p.get(k).and_then(Value::as_f64).unwrap_or(d);
    let kind = str_param(p, "position").unwrap_or(match base {
        AnchorPosition::Inline { .. } => "inline",
        AnchorPosition::AboveLine { .. } => "aboveLine",
        AnchorPosition::Custom { .. } => "custom",
    });
    Ok(match (kind, base) {
        ("inline", AnchorPosition::Inline { y_offset }) => AnchorPosition::Inline { y_offset: f("yOffset", *y_offset) },
        ("inline", _) => AnchorPosition::Inline { y_offset: f("yOffset", 0.0) },
        ("aboveLine", b) => {
            let (a0, sb0, sa0) = match b {
                AnchorPosition::AboveLine { align, space_before, space_after } => (*align, *space_before, *space_after),
                _ => (AnchorAlign::Left, 0.0, 0.0),
            };
            let align = match str_param(p, "align") {
                Some("center") => AnchorAlign::Center,
                Some("right") => AnchorAlign::Right,
                Some("left") => AnchorAlign::Left,
                Some(o) => return Err(bad("anchored", format!("unknown align `{o}`"))),
                None => a0,
            };
            AnchorPosition::AboveLine { align, space_before: f("spaceBefore", sb0), space_after: f("spaceAfter", sa0) }
        }
        ("custom", b) => {
            use designcraft_doc::anchored::AnchorRelative as R;
            let (xr0, yr0, xo0, yo0, op0, rp0, k0, sr0) = match b {
                AnchorPosition::Custom {
                    x_relative,
                    y_relative,
                    x_offset,
                    y_offset,
                    object_point,
                    ref_point,
                    keep_within_column,
                    spine_relative,
                } => (*x_relative, *y_relative, *x_offset, *y_offset, *object_point, *ref_point, *keep_within_column, *spine_relative),
                _ => (R::TextFrame, R::Anchor, 0.0, 0.0, 0, 0, false, false),
            };
            let rel = |k: &str, d: R| -> Result<R> {
                match p.get(k) {
                    Some(v) => serde_json::from_value(v.clone())
                        .map_err(|_| bad("anchored", format!("`{k}`: anchor|textFrame|columnEdge|pageMargin|pageEdge"))),
                    None => Ok(d),
                }
            };
            let pt = |k: &str, d: u8| p.get(k).and_then(Value::as_u64).map_or(d, |v| v.min(8) as u8);
            AnchorPosition::Custom {
                x_relative: rel("xRelative", xr0)?,
                y_relative: rel("yRelative", yr0)?,
                x_offset: f("xOffset", xo0),
                y_offset: f("yOffset", yo0),
                object_point: pt("objectPoint", op0),
                ref_point: pt("refPoint", rp0),
                keep_within_column: p.get("keepWithinColumn").and_then(Value::as_bool).unwrap_or(k0),
                spine_relative: p.get("spineRelative").and_then(Value::as_bool).unwrap_or(sr0),
            }
        }
        (o, _) => return Err(bad("anchored", format!("unknown position `{o}`"))),
    })
}

/// Validate anchored frame threads and reject cycles before committing the edit.
fn check_anchored(d: &Document, cmd: &str) -> Result<()> {
    d.check().map_err(|e| bad(cmd, format!("these items cannot be anchored here: {e}")))
}

/// Anchor copies of `items` (in spread coordinates) at `pos` of `sid`, or of its table cell
/// `cell`; returns the end position.
pub(crate) fn anchor_items(
    d: &mut Document,
    sid: StoryId,
    cell: Option<CellAddr>,
    pos: usize,
    items: Vec<Item>,
    position: &AnchorPosition,
) -> Result<usize> {
    let count = items.len();
    let st = text_scope_mut(d, sid, cell)?;
    let start = designcraft_doc::story::floor_char_boundary(&st.text, pos.min(st.len()));
    let mut at = start;
    for it in items {
        st.insert_object(at, AnchoredObject::new(it, position.clone()));
        at += OBJECT_MARK.len_utf8();
    }
    // Text ranges (hyperlinks, bookmarks, conditions' spans) index the document story only.
    if cell.is_none() {
        d.adjust_text_ranges(sid, start..start, count * OBJECT_MARK.len_utf8());
    }
    Ok(at)
}

fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = super::ids_param(p, "ids").ok_or_else(|| bad("anchored.insert", "missing ids"))?;
    let position = position_param(p, &AnchorPosition::default())?;
    let st = s.doc()?;
    let (sid, cell, pos) = match story_cell_param(&st.doc, p, "anchored.insert")? {
        Some((sid, cell)) => (sid, cell, p.get("pos").and_then(Value::as_u64).map_or(usize::MAX, |v| usize::try_from(v).unwrap_or(usize::MAX))),
        None => {
            let t = st
                .selection
                .text
                .filter(|t| t.cell.is_none_or(|c| c.footnote_id().is_none()))
                .ok_or_else(|| bad("anchored.insert", "give `story` or place the insertion point in story text or a table cell"))?;
            (t.story, t.cell, t.range().start)
        }
    };
    if let Some(c) = cell
        && is_graphic_cell(&st.doc, sid, c)
    {
        return Err(bad("anchored.insert", GRAPHIC_CELL));
    }
    let mut items = Vec::new();
    for id in &ids {
        let loc = st.doc.find(*id).ok_or_else(|| bad("anchored.insert", format!("no item {}", id.0)))?;
        let it = st.doc.item(*id).ok_or_else(|| bad("anchored.insert", format!("no item {}", id.0)))?;
        // Into spread coordinates (items inside groups carry their parents' transforms).
        let mut it = it.clone();
        it.xf = st.doc.parent_xf(&loc) * it.xf;
        items.push(it);
    }
    let has_text = items.iter().any(|item| {
        let mut found = false;
        item.walk(&mut |i| found |= i.text_frame().is_some());
        found
    });
    let preserve = p.get("preservePosition").and_then(Value::as_bool).unwrap_or(false);
    let orig_bounds = items.first().map(|it| it.bounds());
    let target_id = items.first().map(|it| it.id);
    s.edit(|d, sel| {
        for id in &ids {
            d.take_item(*id)?;
        }
        let end = anchor_items(d, sid, cell, pos, items.clone(), &position)?;
        if has_text {
            check_anchored(d, "anchored.insert")?;
        }
        if preserve
            && items.len() == 1
            && cell.is_none()
            && matches!(position, AnchorPosition::Custom { .. })
            && let (Some(orig), Some(tid)) = (orig_bounds, target_id)
        {
            for _ in 0..5 {
                let cs = designcraft_compose::compose_story(d, sid, &Default::default());
                let placed = cs.frames.iter().find_map(|ft| {
                    let host = d.item(ft.frame)?;
                    let obj = ft.objects.iter().find(|o| {
                        d.story(sid).and_then(|s| s.objects.get(o.index)).is_some_and(|ao| ao.item.id == tid)
                    })?;
                    let r = designcraft_geom::Rect::new(obj.origin.x, obj.origin.y, obj.origin.x + obj.size.0, obj.origin.y + obj.size.1);
                    Some(host.xf.transform_rect_bbox(r))
                });
                let Some(placed) = placed else {
                    return Err(bad("anchored.insert", "anchored object is overset"));
                };
                let dx = orig.x0 - placed.x0;
                let dy = orig.y0 - placed.y0;
                if dx.hypot(dy) < 0.01 {
                    break;
                }
                if let Some(st) = d.story_mut(sid)
                    && let Some(ao) = st.objects.iter_mut().find(|o| o.item.id == tid)
                    && let AnchorPosition::Custom { x_offset, y_offset, .. } = &mut std::sync::Arc::make_mut(ao).position
                {
                    *x_offset += dx;
                    *y_offset += dy;
                }
            }
        }
        *sel = designcraft_doc::Selection::text(TextSel { story: sid, anchor: end, focus: end, frame: None, cell });
        let mut r = json!({"story": sid.0, "pos": end});
        put_cell(&mut r, cell);
        Ok(r)
    })
}

/// Whether anchored object `a` can't be selected or changed: it, or the text frame holding it, is
/// locked or on a locked layer (as for other page items).
fn is_locked(s: &Session, a: AnchoredSel) -> Result<bool> {
    let d = &s.doc()?.doc;
    let locked = |it: &designcraft_doc::Item| it.hidden || it.locked || d.layer(it.layer).is_some_and(|l| !l.visible || l.locked);
    let o = a.object(d).ok_or_else(|| bad("anchored", "no such anchored object"))?;
    if locked(&o.item) {
        return Ok(true);
    }
    // The frame composition placed it (or its cell) in; before that, any of the story's frames.
    let cs = s.cache.get(d, a.story, None);
    let host = match a.cell {
        None => cs.frames.iter().find(|ft| ft.objects.iter().any(|x| x.index == a.index)).map(|ft| ft.frame),
        Some(c) => designcraft_compose::find_cell_placed(&cs, c.table, c.row, c.col).and_then(|f| cs.frames.get(f.frame)).map(|ft| ft.frame),
    };
    let frames: Vec<designcraft_doc::ItemId> = match host {
        Some(f) => vec![f],
        None => d.story(a.story).map(|st| st.frames.clone()).unwrap_or_default(),
    };
    Ok(frames_locked(d, &s.cache, &frames))
}

/// Whether any of `frames` is hidden or locked, or on a hidden or locked layer, itself or a group
/// around it. A frame anchored in a story counts the anchored items around it and the frames
/// laying that story out, through any number of anchored hosts.
pub(crate) fn frames_locked(d: &Document, cache: &designcraft_compose::Cache, frames: &[ItemId]) -> bool {
    let locked = |it: &Item| it.hidden || it.locked || d.layer(it.layer).is_some_and(|l| !l.visible || l.locked);
    let mut todo = frames.to_vec();
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = todo.pop() {
        // Each item is looked at once, so a damaged document whose anchoring loops ends too.
        if !seen.insert(id) {
            continue;
        }
        if let Some(mut loc) = d.find(id) {
            while !loc.path.is_empty() {
                if d.item_at(&loc).is_none_or(locked) {
                    return true;
                }
                loc.path.pop();
            }
            continue;
        }
        let Some((owner, chain)) = anchored_chain(d, id) else { continue };
        if chain.into_iter().any(locked) {
            return true;
        }
        // Where composition laid it out; overset or in a note or cell, any frame of its story.
        match super::links::anchored_host(d, cache, id) {
            Some(host) => todo.push(host),
            None => todo.extend(d.story(owner).map(|st| st.frames.clone()).unwrap_or_default()),
        }
    }
    false
}

/// The top-level story holding item `id` as an anchored object (or inside one), in its own text,
/// its notes or its table cells, and the items from that object down to `id`.
fn anchored_chain(d: &Document, id: ItemId) -> Option<(StoryId, Vec<&Item>)> {
    let mut stories: Vec<(StoryId, &Story)> = d.stories.iter().map(|(k, st)| (*k, st.as_ref())).collect();
    while let Some((owner, st)) = stories.pop() {
        stories.extend(st.notes.iter().chain(&st.endnotes).map(|n| (owner, &n.text)));
        stories.extend(st.tables.values().flat_map(|t| t.cells.iter().map(|c| (owner, &c.text))));
        for o in &st.objects {
            // Depth-first with an explicit stack, so a deep group tree can't exhaust the call stack.
            let mut chain: Vec<&Item> = Vec::new();
            let mut stack: Vec<(&Item, usize)> = vec![(&o.item, 0)];
            while let Some((it, depth)) = stack.pop() {
                chain.truncate(depth);
                chain.push(it);
                if it.id == id {
                    return Some((owner, chain));
                }
                stack.extend(it.children().iter().map(|c| (c.as_ref(), depth + 1)));
            }
        }
    }
    None
}

/// [`is_locked`] as the error a command returns; an object in a graphic cell is refused too.
fn check_unlocked(s: &Session, a: AnchoredSel, cmd: &str) -> Result<()> {
    if let Some(c) = a.cell
        && is_graphic_cell(&s.doc()?.doc, a.story, c)
    {
        return Err(bad(cmd, GRAPHIC_CELL));
    }
    if is_locked(s, a)? {
        return Err(bad(cmd, "the anchored object or its frame is hidden, locked, or on an unavailable layer"));
    }
    Ok(())
}

pub(super) fn fit_available(s: &Session, anchor: AnchoredSel) -> bool {
    s.active().and_then(|st| anchor.object(&st.doc)).is_some_and(|object| object.item.graphic().is_some())
        && matches!(is_locked(s, anchor), Ok(false))
}

pub(super) fn fit_graphic(s: &mut Session, anchor: AnchoredSel) -> Result<Value> {
    const CMD: &str = "object.fit";
    check_unlocked(s, anchor, CMD)?;
    let object = anchor.object(&s.doc()?.doc).ok_or_else(|| bad(CMD, "no such anchored object"))?;
    let item = &object.item;
    let graphic = item.graphic().ok_or_else(|| bad(CMD, "the anchored object is not a graphic"))?;
    // Fit to the actual frame so existing fitting offsets cannot extend the image past its edge.
    let mut fitted = graphic.clone();
    fitted.crop = [0.0; 4];
    let xf = fitted
        .fitted(item.inner_bounds(), designcraft_doc::Fitting::FitProportionally)
        .filter(|&xf| valid_graphic_transform(xf))
        .ok_or_else(|| bad(CMD, "the image or frame has invalid dimensions for fitting"))?;
    if xf == graphic.xf {
        return super::ok();
    }

    s.edit(|d, _| {
        let object = d
            .text_story_mut(anchor.story, anchor.cell)
            .and_then(|story| story.objects.get_mut(anchor.index))
            .ok_or_else(|| bad(CMD, "no such anchored object"))?;
        let Content::Graphic(graphic) = &mut Arc::make_mut(object).item.content else {
            return Err(bad(CMD, "the anchored object is not a graphic"));
        };
        graphic.xf = xf;
        super::ok()
    })
}

/// `{story, index}` (with `table, row, col` for an object in a table cell), else the selected
/// anchored object, else the one at (or just before) the text insertion point, in story text or a
/// table cell. `story` or a cell without `index` is refused.
fn object_ref(s: &Session, p: &Value, cmd: &str) -> Result<AnchoredSel> {
    let st = s.doc()?;
    match p.get("index").and_then(Value::as_u64) {
        Some(k) => {
            if let Some((story, cell)) = story_cell_param(&st.doc, p, cmd)? {
                return Ok(AnchoredSel { story, index: usize::try_from(k).map_err(|_| bad(cmd, "index out of range"))?, cell });
            }
        }
        None if ["story", "table", "row", "col"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) => {
            return Err(bad(cmd, "give index with story or a cell"));
        }
        None => {}
    }
    if let Some(a) = st.selection.anchored {
        return Ok(a);
    }
    let t = st
        .selection
        .text
        .filter(|t| t.cell.is_none_or(|c| c.footnote_id().is_none()))
        .ok_or_else(|| bad(cmd, "give `story` and `index`, or put the insertion point next to an anchored object"))?;
    let story = st.doc.text_story(t.story, t.cell).ok_or_else(|| bad(cmd, "no such story"))?;
    let r = t.range();
    let at = [r.start, r.start.saturating_sub(OBJECT_MARK.len_utf8())]
        .into_iter()
        .chain(story.text[r.clone()].find(OBJECT_MARK).map(|i| r.start + i))
        .find(|&i| story.text.get(i..).is_some_and(|x| x.starts_with(OBJECT_MARK)))
        .ok_or_else(|| bad(cmd, "no anchored object at the insertion point"))?;
    Ok(AnchoredSel { story: t.story, index: story.text[..at].matches(OBJECT_MARK).count(), cell: t.cell })
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let (sid, cell) = story_cell_param(&s.doc()?.doc, p, "anchored.select")?.ok_or_else(|| bad("anchored.select", "missing story"))?;
    let k = p.get("index").and_then(Value::as_u64).and_then(|k| usize::try_from(k).ok()).ok_or_else(|| bad("anchored.select", "missing index"))?;
    let a = AnchoredSel { story: sid, index: k, cell };
    if a.object(&s.doc()?.doc).is_none() {
        return Err(bad("anchored.select", "no such anchored object"));
    }
    check_unlocked(s, a, "anchored.select")?;
    let st = s.doc_mut()?;
    st.selection = designcraft_doc::Selection { anchored: Some(a), ..Default::default() };
    st.bump_revision();
    Ok(Value::Null)
}

/// Resize an anchored object's frame from its bounds `from` to `to` (its own space): the content
/// keeps its place while the edges move, so a frame made narrower from the left crops the
/// picture's left side. Its top-left then returns to the origin, where composition places it,
/// and the text reflows around the new size.
fn resize(s: &mut Session, p: &Value) -> Result<Value> {
    let a = object_ref(s, p, "anchored.resize")?;
    check_unlocked(s, a, "anchored.resize")?;
    let from = super::rect_param(p, "from").ok_or_else(|| bad("anchored.resize", "missing from"))?;
    let to = super::rect_param(p, "to").ok_or_else(|| bad("anchored.resize", "missing to"))?;
    let finite = |r: designcraft_geom::Rect| [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite());
    if !finite(from) || !finite(to) || from.width().abs() < 1e-9 || from.height().abs() < 1e-9 {
        return Err(bad("anchored.resize", "degenerate or non-finite rect"));
    }
    // At least a point each way, at most the largest page InDesign allows.
    const MIN: f64 = 1.0;
    const MAX: f64 = 15552.0;
    let sx = to.width().abs().clamp(MIN, MAX) / from.width().abs();
    let sy = to.height().abs().clamp(MIN, MAX) / from.height().abs();
    // The dragged edges move and the content stays where it was on the page (InDesign crops a
    // picture from the side whose handle moved). Then the text places the object again by its
    // top-left, so after a left or top handle the frame and picture shift together.
    let m = Affine::translate((to.x0.min(to.x1), to.y0.min(to.y1))) * Affine::scale_non_uniform(sx, sy) * Affine::translate((-from.x0, -from.y0));
    let content = p.get("content").and_then(Value::as_bool).unwrap_or(false);
    let strokes = s.prefs.scale_strokes;
    s.edit(|d, _| {
        let st = text_scope_mut(d, a.story, a.cell)?;
        let o = st.objects.get_mut(a.index).ok_or_else(|| bad("anchored.resize", "no such anchored object"))?;
        let o = Arc::make_mut(o);
        let it = &mut o.item;
        if content {
            super::object::scale_item(it, m, (sx * sy).sqrt(), strokes);
        } else if matches!(it.content, Content::Group { .. }) {
            it.xf = m * it.xf;
        } else {
            let inner = it.xf.inverse() * m * it.xf;
            super::object::bake(it, inner);
            let r = it.inner_bounds();
            if let Content::Graphic(g) = &mut it.content
                && let Some(xf) = g.fitted(r, g.auto_fit)
            {
                g.xf = xf;
            }
        }
        // Composition places the object by its top-left: keep that at the origin.
        let b = it.bounds();
        it.xf = Affine::translate((-b.x0, -b.y0)) * it.xf;
        let size = o.size();
        st.rev = st.rev.wrapping_add(1);
        Ok(json!({"size": [size.0, size.1]}))
    })
}

/// Delete a selected anchored object: its mark leaves the text, and the object with it.
pub(crate) fn delete(s: &mut Session, a: AnchoredSel) -> Result<Value> {
    // A locked object keeps its place in the text (Delete does nothing to it, as to a locked item).
    check_unlocked(s, a, "edit.clear")?;
    let pos = {
        let st = s.doc()?.doc.text_story(a.story, a.cell).ok_or_else(|| bad("edit.clear", "no such story"))?;
        st.text.match_indices(OBJECT_MARK).nth(a.index).map(|(i, _)| i).ok_or_else(|| bad("edit.clear", "no such anchored object"))?
    };
    s.edit(|d, sel| {
        let st = text_scope_mut(d, a.story, a.cell)?;
        st.delete(pos..pos + OBJECT_MARK.len_utf8());
        *sel = designcraft_doc::Selection::default();
        Ok(json!({"deleted": 1}))
    })
}

fn move_by(s: &mut Session, p: &Value) -> Result<Value> {
    let a = object_ref(s, p, "anchored.moveBy")?;
    check_unlocked(s, a, "anchored.moveBy")?;
    let dx = p.get("dx").and_then(Value::as_f64).ok_or_else(|| bad("anchored.moveBy", "missing dx"))?;
    let dy = p.get("dy").and_then(Value::as_f64).ok_or_else(|| bad("anchored.moveBy", "missing dy"))?;
    if !dx.is_finite() || !dy.is_finite() || dx.abs() > 1_000_000.0 || dy.abs() > 1_000_000.0 {
        return Err(bad("anchored.moveBy", "dx and dy must be finite numbers within 1000000 points"));
    }
    let cur = a.object(&s.doc()?.doc).cloned().ok_or_else(|| bad("anchored.moveBy", "no such anchored object"))?;
    if !matches!(cur.position, AnchorPosition::Custom { .. }) {
        return Err(bad("anchored.moveBy", "only a custom-positioned anchored object can be moved; set its anchored object options to Custom first"));
    }
    s.edit(|d, _| {
        let st = text_scope_mut(d, a.story, a.cell)?;
        let o = st.objects.get_mut(a.index).ok_or_else(|| bad("anchored.moveBy", "no such anchored object"))?;
        let o = Arc::make_mut(o);
        let AnchorPosition::Custom { x_offset, y_offset, .. } = &mut o.position else {
            return Err(bad("anchored.moveBy", "only a custom-positioned anchored object can be moved"));
        };
        *x_offset += dx;
        *y_offset += dy;
        let (x, y) = (*x_offset, *y_offset);
        st.rev = st.rev.wrapping_add(1);
        Ok(json!({"xOffset": x, "yOffset": y}))
    })
}

fn options(s: &mut Session, p: &Value) -> Result<Value> {
    let a = object_ref(s, p, "anchored.options")?;
    check_unlocked(s, a, "anchored.options")?;
    let cur = a.object(&s.doc()?.doc).cloned().ok_or_else(|| bad("anchored.options", "no such anchored object"))?;
    let position = position_param(p, &cur.position)?;
    s.edit(|d, _| {
        let st = text_scope_mut(d, a.story, a.cell)?;
        let o = st.objects.get_mut(a.index).ok_or_else(|| bad("anchored.options", "no such anchored object"))?;
        Arc::make_mut(o).position = position.clone();
        st.rev = st.rev.wrapping_add(1);
        Ok(json!({"position": position}))
    })
}

fn release(s: &mut Session, p: &Value) -> Result<Value> {
    let a = object_ref(s, p, "anchored.release")?;
    check_unlocked(s, a, "anchored.release")?;
    let (sid, k) = (a.story, a.index);
    let d0 = s.doc()?.doc.clone();
    let st = d0.text_story(sid, a.cell).ok_or_else(|| bad("anchored.release", "no such story"))?;
    let obj = st.objects.get(k).cloned().ok_or_else(|| bad("anchored.release", "no such anchored object"))?;
    let pos = st.text.match_indices(OBJECT_MARK).nth(k).map(|(i, _)| i).ok_or_else(|| bad("anchored.release", "no mark"))?;
    // Where it shows now: its frame's transform and its placement (in a cell, its place in the
    // cell's text, which the cell turns and places in the frame).
    let cs = s.cache.get(&d0, sid, None);
    let placed = match a.cell {
        None => cs.frames.iter().find_map(|ft| ft.objects.iter().find(|o| o.index == k).map(|o| (ft.frame, Affine::translate(o.origin.to_vec2())))),
        Some(c) => designcraft_compose::find_cell_placed(&cs, c.table, c.row, c.col).and_then(|f| {
            let o = f.cell.text.frames.first()?.objects.iter().find(|o| o.index == k)?;
            Some((cs.frames.get(f.frame)?.frame, f.text_xf() * Affine::translate(o.origin.to_vec2())))
        }),
    };
    let (spread, xf) = match placed {
        Some((fid, at)) => {
            let frame = d0.item(fid).or_else(|| d0.anchored_item(fid)).ok_or_else(|| bad("anchored.release", "frame not found"))?;
            let (spread, parent) = if let Some(loc) = d0.find(fid) {
                (loc.spread, d0.parent_xf(&loc))
            } else {
                let placement = designcraft_compose::frame_placement_with(&d0, sid, fid, &mut |host| s.cache.get(&d0, host, None))
                    .ok_or_else(|| bad("anchored.release", "frame not found"))?;
                (placement.spread, placement.xf)
            };
            (spread, parent * d0.text_xf(frame) * at)
        }
        None => (SpreadRef::Doc(0), Affine::IDENTITY),
    };
    s.edit(|d, sel| {
        let mut it = obj.item.clone();
        // It keeps its id, as anchored.insert keeps it, so what names the object (button actions, hyperlinks, articles,
        // tags, captions) still does. Only an object that shares its id with another gets one of its own.
        if d.placed_items().iter().filter(|i| i.id == it.id).count() > 1 {
            it.id = ItemId(d.alloc());
        }
        it.xf = xf * it.xf;
        if d.layer(it.layer).is_none() {
            it.layer = d.default_layer();
        }
        // A text frame keeps its place in its story's thread, under a new id too.
        if let Some(st) = it.text_frame().and_then(|t| d.story_mut(t.story)) {
            match st.frames.iter_mut().find(|f| **f == obj.item.id) {
                Some(f) => *f = it.id,
                None => st.frames.push(it.id),
            }
        }
        let id = d.insert_item(spread, it, None)?;
        let st = text_scope_mut(d, sid, a.cell)?;
        let len = OBJECT_MARK.len_utf8();
        st.delete(pos..pos + len);
        if a.cell.is_none() {
            d.adjust_text_ranges(sid, pos..pos + len, 0);
        }
        *sel = designcraft_doc::Selection::items(vec![id]);
        Ok(json!({"id": id.0}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text frame whose story holds a 24 × 40 inline box: (session, story).
    fn inline_box() -> (Session, StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Before after and more words."})).unwrap();
        let sid = s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        let r = s.execute("frame.create", &json!({"rect": [450, 450, 474, 490]})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [r["id"]], "story": sid.0, "pos": 7})).unwrap();
        (s, sid)
    }

    #[test]
    fn a_locked_frame_counts_however_many_frames_the_story_has() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Threaded."})).unwrap();
        let first = ItemId(r["id"].as_u64().unwrap());
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let cache = designcraft_compose::Cache::new();
        let mut frames = vec![first];
        for _ in 0..300 {
            let mut next = d.item(first).unwrap().clone();
            next.id = ItemId(d.alloc());
            frames.push(d.insert_item(designcraft_doc::SpreadRef::Doc(0), next, None).unwrap());
        }
        assert!(!frames_locked(d, &cache, &frames));
        for at in [0, 150, 300] {
            d.item_mut(frames[at]).unwrap().locked = true;
            assert!(frames_locked(d, &cache, &frames), "frame {at} is locked");
            d.item_mut(frames[at]).unwrap().locked = false;
        }
    }

    #[test]
    fn native_resize_keeps_rotated_non_origin_graphic_content_and_stroke_scale() {
        use designcraft_geom::{Point, Rect, shapes};
        let (mut s, sid) = inline_box();
        s.edit(|d, _| {
            let object = Arc::make_mut(&mut d.story_mut(sid).unwrap().objects[0]);
            object.item.path = shapes::rectangle(Rect::new(17.0, 23.0, 117.0, 83.0));
            object.item.xf = Affine::rotate(0.4);
            object.item.stroke.weight = 3.0;
            object.item.content = Content::Graphic(designcraft_doc::Graphic {
                transparency: Default::default(),
                asset: designcraft_doc::AssetId(1),
                size: (100.0, 60.0),
                xf: Affine::translate((17.0, 23.0)),
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                layer_options: None,
                color: None,
            });
            *object = AnchoredObject::new(object.item.clone(), object.position.clone());
            Ok(Value::Null)
        })
        .unwrap();
        let before = s.doc().unwrap().doc.story(sid).unwrap().objects[0].item.clone();
        let Content::Graphic(g) = &before.content else { panic!("graphic") };
        let picture = before.xf * g.xf;
        let bounds = before.bounds();
        s.execute("anchored.resize",&json!({"story":sid.0,"index":0,"from":[bounds.x0,bounds.y0,bounds.x1,bounds.y1],"to":[bounds.x0+10.0,bounds.y0+5.0,bounds.x1,bounds.y1]})).unwrap();
        let after = &s.doc().unwrap().doc.story(sid).unwrap().objects[0].item;
        let Content::Graphic(g) = &after.content else { panic!("graphic") };
        assert_eq!(after.stroke.weight, before.stroke.weight);
        for (old, new) in before.xf.as_coeffs().into_iter().zip(after.xf.as_coeffs()).take(4) {
            assert!((old - new).abs() < 1e-8, "frame resize must not stretch/shear the outer stroke transform");
        }
        for point in [Point::ORIGIN, Point::new(50.0, 30.0)] {
            let expected = Affine::translate((-10.0, -5.0)) * picture * point;
            assert!((after.xf * g.xf * point - expected).hypot() < 1e-8);
        }
    }

    #[test]
    fn content_transform_preserves_native_anchored_selection_frame_and_undo() {
        let (mut s, sid) = inline_box();
        s.edit(|d, _| {
            let item = &mut Arc::make_mut(&mut d.story_mut(sid).unwrap().objects[0]).item;
            let bounds = item.inner_bounds();
            item.content = Content::Graphic(designcraft_doc::Graphic {
                transparency: Default::default(),
                asset: designcraft_doc::AssetId(1),
                size: (24.0, 40.0),
                xf: Affine::translate((bounds.x0, bounds.y0)),
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                layer_options: None,
                color: None,
            });
            Ok(Value::Null)
        })
        .unwrap();
        s.execute("anchored.select", &json!({"story":sid.0,"index":0})).unwrap();
        let selection = s.doc().unwrap().selection.clone();
        let original = s.doc().unwrap().doc.story(sid).unwrap().objects[0].clone();
        let before = serde_json::to_value(&*s.doc().unwrap().doc).unwrap();
        s.begin_interaction("Image content").unwrap();
        s.preview("anchored.contentTransform", json!({"dx":8.0,"dy":-3.0,"scale":1.2})).unwrap();
        s.commit_interaction().unwrap();
        let current = s.doc().unwrap().doc.story(sid).unwrap().objects[0].clone();
        assert_eq!(current.item.path, original.item.path);
        assert_eq!(current.item.xf, original.item.xf);
        assert_eq!(current.position, original.position);
        assert_ne!(current.item.content, original.item.content);
        assert_eq!(s.doc().unwrap().selection, selection);
        assert!(s.doc().unwrap().selection.items.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(serde_json::to_value(&*s.doc().unwrap().doc).unwrap(), before);
        let error = s.execute("anchored.contentTransform", &json!({"scale":0})).unwrap_err();
        assert!(error.to_string().contains("invalid scale"));
        assert_eq!(serde_json::to_value(&*s.doc().unwrap().doc).unwrap(), before);
    }

    #[test]
    fn explicit_caption_links_survive_text_copy_and_native_resize_and_clear_on_delete() {
        let (mut s, sid) = inline_box();
        s.edit(|d, _| {
            let obj = Arc::make_mut(&mut d.story_mut(sid).unwrap().objects[0]);
            obj.item.content = Content::Graphic(designcraft_doc::Graphic {
                transparency: Default::default(),
                asset: designcraft_doc::AssetId(1),
                size: (24.0, 40.0),
                xf: Affine::IDENTITY,
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                layer_options: None,
                color: None,
            });
            Ok(Value::Null)
        })
        .unwrap();
        let caption = s.execute("frame.create", &json!({"rect":[450,300,480,320],"content":"text","text":"Caption"})).unwrap();
        s.execute("anchored.insert", &json!({"ids":[caption["id"]],"story":sid.0,"pos":10})).unwrap();
        let image = s.doc().unwrap().doc.story(sid).unwrap().objects[0].item.id;
        let caption = ItemId(caption["id"].as_u64().unwrap());
        s.execute("anchored.linkCaption", &json!({"image":image.0,"caption":caption.0})).unwrap();
        s.execute("anchored.select", &json!({"story":sid.0,"index":0})).unwrap();
        s.execute("anchored.resize", &json!({"from":[0,0,24,40],"to":[0,0,20,30]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().objects[0].caption_id, Some(caption));
        let source = s.doc().unwrap().doc.story(sid).unwrap().clone();
        s.edit(|d, _| {
            let mut copy = source.extract(0..source.len());
            d.adopt_anchored_from(&mut copy, &d.clone());
            let graphic = copy.objects.iter().find(|o| matches!(o.item.content, Content::Graphic(_))).unwrap();
            let text = copy.objects.iter().find(|o| o.item.text_frame().is_some()).unwrap();
            assert_eq!(graphic.caption_id, Some(text.item.id));
            Ok(Value::Null)
        })
        .unwrap();
        s.execute("anchored.select", &json!({"story":sid.0,"index":1})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().objects[0].caption_id, None);
    }

    /// A real graphic and a valid text-frame caption for command rejection and edit tests.
    fn review_fixture() -> (Session, StoryId, ItemId, ItemId) {
        use designcraft_doc::{AssetId, Graphic, Shape};
        use designcraft_geom::{Rect, shapes};
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [72,72,400,500], "content":"text", "text":"Body"})).unwrap();
        let sid = StoryId(host["story"].as_u64().unwrap());
        let caption = s.execute("frame.create", &json!({"rect": [0,0,100,30], "content":"text", "text":"Caption"})).unwrap();
        let caption = ItemId(caption["id"].as_u64().unwrap());
        s.edit(|d, _| {
            let item = d.item(caption).unwrap().clone();
            for spread in &mut d.spreads {
                Arc::make_mut(spread).items.retain(|i| i.id != caption);
            }
            d.story_mut(sid).unwrap().insert_object(0, AnchoredObject::new(item, Default::default()));
            Ok(json!({}))
        })
        .unwrap();
        let id = ItemId(s.doc().unwrap().doc.next_id);
        let layer = s.doc().unwrap().doc.default_layer();
        let mut item = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 60.0)));
        item.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: AssetId(1),
            size: (100.0, 60.0),
            xf: Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        s.edit(|d, _| {
            d.alloc();
            d.story_mut(sid).unwrap().insert_object(0, AnchoredObject::new(item, Default::default()));
            Ok(json!({}))
        })
        .unwrap();
        s.execute("anchored.linkCaption", &json!({"image":id.0, "caption":caption.0})).unwrap();
        s.doc().unwrap().doc.check().unwrap();
        (s, sid, id, caption)
    }

    #[test]
    fn review_formatted_paste_remaps_caption_links() {
        for nested in [false, true] {
            let (mut s, mut sid, image, caption) = review_fixture();
            if nested {
                let host = s.doc().unwrap().doc.story(sid).unwrap().frames[0];
                let outer = s.execute("frame.create", &json!({"rect":[72,72,500,650],"content":"text","text":"Outer"})).unwrap();
                sid = StoryId(outer["story"].as_u64().unwrap());
                s.edit(|d, _| {
                    let item = d.item(host).unwrap().clone();
                    for spread in &mut d.spreads {
                        Arc::make_mut(spread).items.retain(|i| i.id != host);
                    }
                    d.story_mut(sid).unwrap().insert_object(0, AnchoredObject::new(item, Default::default()));
                    Ok(json!({}))
                })
                .unwrap();
            }
            let len = s.doc().unwrap().doc.story(sid).unwrap().len();
            s.doc_mut().unwrap().selection.text = Some(designcraft_doc::TextSel { story: sid, anchor: 0, focus: len, frame: None, cell: None });
            s.execute("edit.copy", &json!({})).unwrap();
            let target = s.execute("frame.create", &json!({"rect":[420,72,700,500],"content":"text"})).unwrap()["story"].as_u64().unwrap();
            let target = StoryId(target);
            s.doc_mut().unwrap().selection.text = Some(designcraft_doc::TextSel { story: target, anchor: 0, focus: 0, frame: None, cell: None });
            s.execute("edit.paste", &json!({})).unwrap();
            let d = &s.doc().unwrap().doc;
            let mut copied = d.story(target).unwrap();
            if nested {
                copied = d.story(copied.objects[0].item.text_frame().unwrap().story).unwrap();
            }
            let objects = &copied.objects;
            assert_ne!(objects[0].item.id, image);
            assert_ne!(objects[1].item.id, caption);
            assert_eq!(objects[0].caption_id, Some(objects[1].item.id));
            d.check().unwrap();
            designcraft_format::load(&designcraft_format::save(d).unwrap()).unwrap();
        }
    }

    /// A partial text copy must not retain a caption reference into the source document.
    #[test]
    fn review_adoption_clears_uncopied_caption_link() {
        let (s, sid, _, _) = review_fixture();
        let source = s.doc().unwrap().doc.clone();
        let mut slice = source.story(sid).unwrap().extract(0..OBJECT_MARK.len_utf8());
        let mut target = (*source).clone();
        target.adopt_anchored_from(&mut slice, &source);
        assert_eq!(slice.objects[0].caption_id, None);
        assert_ne!(slice.objects[0].item.id, source.story(sid).unwrap().objects[0].item.id);
        let mut slice = source.story(sid).unwrap().extract(0..source.story(sid).unwrap().len());
        target.adopt_anchored(&mut slice, &|id| source.stories.get(&id).cloned());
        assert_eq!(slice.objects[0].caption_id, Some(slice.objects[1].item.id));
    }

    #[test]
    fn linking_caption_never_guesses_body_text_or_accepts_non_graphics() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [72, 72, 400, 500], "content": "text", "text": "Caption\nBody text."})).unwrap();
        let sid = host["story"].as_u64().unwrap();
        let shape = s.execute("frame.create", &json!({"rect": [420, 72, 510, 150]})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [shape], "story": sid, "pos": 0})).unwrap();
        assert!(s.execute("anchored.linkCaption", &json!({"image": shape, "caption": shape})).is_err());
        assert!(s.execute("anchored.linkCaption", &json!({"image": shape, "caption": 999999})).is_err());
        let story = s.doc().unwrap().doc.story(StoryId(sid)).unwrap();
        assert!(story.text.contains("Caption\nBody text."));
        assert_eq!(story.objects.len(), 1);
        assert_eq!(story.objects[0].caption_id, None);
        s.doc().unwrap().doc.check().unwrap();
    }

    /// Review of #1195: an anchored selection follows its object through edits of the story. An
    /// object inserted before it moves it along; resizing it keeps it selected; deleting its
    /// text deletes it from the selection too, so Delete never takes another object.
    #[test]
    fn an_anchored_selection_follows_its_object() {
        let (mut s, sid) = inline_box();
        let id = |s: &Session, k: usize| s.doc().unwrap().doc.story(sid).unwrap().objects[k].item.id;
        s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
        let selected = id(&s, 0);
        // Another object anchored at the start of the story, before the selected one.
        let r = s.execute("frame.create", &json!({"rect": [450, 300, 470, 320]})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [r["id"]], "story": sid.0, "pos": 0})).unwrap();
        // The selected object is now the second.
        let st = s.doc_mut().unwrap();
        st.selection = designcraft_doc::Selection { anchored: Some(AnchoredSel { story: sid, index: 1, cell: None }), ..Default::default() };
        assert_eq!(id(&s, 1), selected);
        // An edit that inserts an object before it: the selection moves with it.
        s.edit(|d, _| {
            let st = d.story_mut(sid).unwrap();
            let first = (*st.objects[0]).clone();
            let mut copy = first;
            copy.item.id = ItemId(9_999);
            st.insert_object(0, copy);
            Ok(())
        })
        .unwrap();
        let a = s.doc().unwrap().selection.anchored.unwrap();
        assert_eq!((a.index, id(&s, a.index)), (2, selected), "follows its object");
        // Resizing keeps it selected.
        s.execute("anchored.resize", &json!({"from": [0, 0, 24, 40], "to": [0, 0, 30, 40]})).unwrap();
        assert_eq!(s.doc().unwrap().selection.anchored.map(|a| a.index), Some(2));
        // Its text deleted with the object: nothing stays selected, rather than another object.
        let pos = s.doc().unwrap().doc.story(sid).unwrap().text.match_indices(designcraft_doc::OBJECT_MARK).nth(2).unwrap().0;
        s.edit(|d, _| {
            d.story_mut(sid).unwrap().delete(pos..pos + designcraft_doc::OBJECT_MARK.len_utf8());
            Ok(())
        })
        .unwrap();
        assert_eq!(s.doc().unwrap().selection.anchored, None);
        let _ = s.execute("edit.clear", &json!({}));
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().objects.len(), 2, "Delete took nothing");
    }

    /// A locked anchored object, one on a locked layer, or one in a locked frame or a frame on a
    /// locked layer can't be selected, resized, deleted, changed in Anchored Object Options or
    /// released: it stays in the text with its marker.
    #[test]
    fn locked_anchored_objects_are_left_alone() {
        type Lock = fn(&mut designcraft_doc::Document, StoryId);
        let lock_object: Lock = |d, sid| Arc::make_mut(&mut d.story_mut(sid).unwrap().objects[0]).item.locked = true;
        let lock_object_layer: Lock = |d, sid| {
            let layer = d.story(sid).unwrap().objects[0].item.layer;
            d.layers.iter_mut().find(|l| l.id == layer).unwrap().locked = true;
        };
        let lock_frame: Lock = |d, sid| {
            let f = d.story(sid).unwrap().frames[0];
            d.item_mut(f).unwrap().locked = true;
        };
        let lock_frame_layer: Lock = |d, sid| {
            let f = d.story(sid).unwrap().frames[0];
            let layer = d.item(f).unwrap().layer;
            d.layers.iter_mut().find(|l| l.id == layer).unwrap().locked = true;
        };
        for (what, lock) in
            [("object", lock_object), ("its layer", lock_object_layer), ("its frame", lock_frame), ("its frame's layer", lock_frame_layer)]
        {
            let (mut s, sid) = inline_box();
            // Selected before it is locked, so Delete and Resize meet the lock themselves.
            s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
            s.edit(|d, _| {
                lock(d, sid);
                Ok(Value::Null)
            })
            .unwrap();
            assert!(s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).is_err(), "{what}: select");
            assert!(s.execute("anchored.resize", &json!({"from": [0, 0, 24, 40], "to": [0, 0, 24, 60]})).is_err(), "{what}: resize");
            assert!(s.execute("edit.clear", &json!({})).is_err(), "{what}: delete");
            // Anchored Object Options and Release (on the selected object, as from the menu).
            assert!(s.execute("anchored.options", &json!({"position": "aboveLine"})).is_err(), "{what}: options");
            assert!(s.execute("anchored.release", &json!({})).is_err(), "{what}: release");
            let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
            assert_eq!(st.objects.len(), 1, "{what}: the object stays");
            assert_eq!(st.text.matches(OBJECT_MARK).count(), 1, "{what}: and its marker");
            assert_eq!(st.objects[0].size(), (24.0, 40.0), "{what}: at its size");
            assert!(matches!(st.objects[0].position, AnchorPosition::Inline { .. }), "{what}: inline still");
        }
    }

    /// Placing a graphic selects the new frame alone: a selected anchored object is deselected.
    #[test]
    fn placing_a_graphic_deselects_an_anchored_object() {
        let (mut s, sid) = inline_box();
        s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
        // A video (any bytes: media is placed by its name) gets a media frame of its own.
        let b64 = crate::cmd::base64_encode(b"not really a video");
        let r = s.execute("file.place", &json!({"name": "clip.mp4", "base64": b64, "x": 500, "y": 500})).unwrap();
        let sel = s.doc().unwrap().selection.clone();
        assert_eq!(sel.items, [ItemId(r["id"].as_u64().unwrap())]);
        assert_eq!(sel.anchored, None, "not both the new frame and the anchored object");
    }

    #[test]
    fn a_selected_inline_object_resizes_and_the_line_follows() {
        let (mut s, sid) = inline_box();
        s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
        let sel = s.doc().unwrap().selection.clone();
        assert_eq!(sel.anchored, Some(AnchoredSel { story: sid, index: 0, cell: None }));
        assert!(sel.items.is_empty() && sel.text.is_none() && !sel.is_empty());
        // Taller by its bottom handle: the line grows to fit it; its top-left stays at the origin.
        let r = s.execute("anchored.resize", &json!({"from": [0, 0, 24, 40], "to": [0, 0, 24, 60]})).unwrap();
        assert_eq!(r["size"], json!([24.0, 60.0]));
        let d = s.doc().unwrap().doc.clone();
        let b = d.story(sid).unwrap().objects[0].item.bounds();
        assert!(b.x0.abs() < 1e-9 && b.y0.abs() < 1e-9, "{b:?}");
        let cs = s.cache.get(&d, sid, None);
        let o = &cs.frames[0].objects[0];
        assert!(cs.frames[0].lines[o.line].ascent >= 60.0);
        // Narrower from its left handle: still at the origin, 10 pt wide.
        s.execute("anchored.resize", &json!({"from": [0, 0, 24, 60], "to": [14, 0, 24, 60]})).unwrap();
        let o = s.doc().unwrap().doc.story(sid).unwrap().objects[0].clone();
        assert_eq!(o.size(), (10.0, 60.0));
        assert!(o.item.bounds().x0.abs() < 1e-9);
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().objects[0].size(), (24.0, 40.0));
    }

    #[test]
    fn a_left_or_top_handle_crops_that_side_of_the_picture() {
        let (mut s, sid) = inline_box();
        let graphic = designcraft_doc::Graphic {
            transparency: Default::default(),
            asset: designcraft_doc::AssetId(1),
            size: (24.0, 40.0),
            xf: Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            layer_options: Default::default(),
            color: None,
        };
        s.edit(|d, _| {
            let it = &mut Arc::make_mut(&mut d.story_mut(sid).unwrap().objects[0]).item;
            // At the frame's top-left, in its inner space.
            let inner = it.inner_bounds();
            it.content = Content::Graphic(designcraft_doc::Graphic { xf: Affine::translate((inner.x0, inner.y0)), ..graphic.clone() });
            Ok(Value::Null)
        })
        .unwrap();
        // The picture's top-left relative to the frame's.
        let offset = |s: &Session| {
            let it = s.doc().unwrap().doc.story(sid).unwrap().objects[0].item.clone();
            let Content::Graphic(g) = &it.content else { panic!() };
            let b = it.bounds();
            ((it.xf * g.xf) * designcraft_geom::Point::ORIGIN - designcraft_geom::Point::new(b.x0, b.y0), b)
        };
        s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
        // The left handle 10 pt right and the top handle 20 pt down: the picture stayed put while
        // those edges moved, so its left 10 and top 20 points are cropped.
        s.execute("anchored.resize", &json!({"from": [0, 0, 24, 40], "to": [10, 20, 24, 40]})).unwrap();
        let (d, b) = offset(&s);
        assert!((b.width() - 14.0).abs() < 1e-9 && (b.height() - 20.0).abs() < 1e-9 && b.x0.abs() < 1e-9 && b.y0.abs() < 1e-9, "{b:?}");
        assert!((d.x + 10.0).abs() < 1e-9 && (d.y + 20.0).abs() < 1e-9, "{d:?}");
        // The right and bottom handles leave the picture at the frame's top-left.
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("anchored.resize", &json!({"from": [0, 0, 24, 40], "to": [0, 0, 30, 50]})).unwrap();
        let (d, _) = offset(&s);
        assert!(d.x.abs() < 1e-9 && d.y.abs() < 1e-9, "{d:?}");
    }

    #[test]
    fn delete_removes_a_selected_anchored_object_from_the_text() {
        let (mut s, sid) = inline_box();
        let before = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
        s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
        assert_eq!(s.execute("edit.clear", &json!({})).unwrap()["deleted"], 1);
        let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
        assert!(st.objects.is_empty() && !st.text.contains(OBJECT_MARK));
        assert!(s.doc().unwrap().selection.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, before);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn options_and_release_act_on_the_selected_anchored_object() {
        let (mut s, sid) = inline_box();
        s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
        s.execute("anchored.options", &json!({"position": "aboveLine"})).unwrap();
        assert!(matches!(s.doc().unwrap().doc.story(sid).unwrap().objects[0].position, AnchorPosition::AboveLine { .. }));
        s.execute("anchored.release", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.story(sid).unwrap().objects.is_empty());
        assert_eq!(s.doc().unwrap().selection.items.len(), 1, "the released item is selected");
    }

    /// Moving a custom-positioned anchored object adds to its X and Y offsets; an inline or
    /// above-line one flows with the text and refuses the move.
    #[test]
    fn move_by_shifts_a_custom_anchored_objects_offsets() {
        let (mut s, sid) = inline_box();
        let target = json!({"story": sid.0, "index": 0});
        assert!(s.execute("anchored.moveBy", &json!({"story": sid.0, "index": 0, "dx": 5.0, "dy": 0.0})).is_err(), "inline cannot move");
        s.execute(
            "anchored.options",
            &json!({"story": sid.0, "index": 0, "position": "custom", "xRelative": "textFrame", "yRelative": "anchor", "xOffset": 10.0, "yOffset": 20.0}),
        )
        .unwrap();
        let r = s.execute("anchored.moveBy", &json!({"story": sid.0, "index": 0, "dx": 7.5, "dy": -12.0})).unwrap();
        assert_eq!(r, json!({"xOffset": 17.5, "yOffset": 8.0}));
        let AnchorPosition::Custom { x_offset, y_offset, .. } = s.doc().unwrap().doc.story(sid).unwrap().objects[0].position else { panic!("still custom") };
        assert!((x_offset - 17.5).abs() < 1e-9 && (y_offset - 8.0).abs() < 1e-9);
        // Selected, it moves without naming it again.
        s.execute("anchored.select", &target).unwrap();
        let r = s.execute("anchored.moveBy", &json!({"dx": -2.5, "dy": 2.0})).unwrap();
        assert_eq!(r, json!({"xOffset": 15.0, "yOffset": 10.0}));
    }

    /// An object in a cell whose text is turned is released where it is drawn, turned with the
    /// cell's text.
    #[test]
    fn release_from_a_turned_cell_keeps_the_object_where_it_is_drawn() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        s.execute("text.insert", &json!({"text": "Intro"})).unwrap();
        let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        s.execute("table.setCell", &json!({"table": table, "row": 1, "col": 0, "rotation": 90})).unwrap();
        let obj = s.execute("frame.create", &json!({"rect": [400, 36, 460, 156]})).unwrap()["id"].clone();
        let cell = json!({"story": sid.0, "table": table, "row": 1, "col": 0});
        let mut insert = cell.clone();
        insert["ids"] = json!([obj]);
        insert["pos"] = json!(0);
        s.execute("anchored.insert", &insert).unwrap();
        // Where it is drawn: the cell's text transform, in a frame with no transform of its own.
        let drawn = {
            let st = s.doc().unwrap();
            let cs = s.cache.get(&st.doc, sid, None);
            let f = designcraft_compose::find_cell_placed(&cs, table, 1, 0).unwrap();
            let o = &f.cell.text.frames[0].objects[0];
            let frame = st.doc.item(cs.frames[f.frame].frame).unwrap();
            o.object.item.bounds_under(st.doc.text_xf(frame) * f.text_xf() * Affine::translate(o.origin.to_vec2())).unwrap()
        };
        assert!(drawn.width() > drawn.height(), "the turned text turns the 60 × 120 object: {drawn:?}");
        let mut release = cell;
        release["index"] = json!(0);
        let id = ItemId(s.execute("anchored.release", &release).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let shown = d.item(id).unwrap().bounds_under(d.parent_xf(&d.find(id).unwrap())).unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(
            close(shown.x0, drawn.x0) && close(shown.y0, drawn.y0) && close(shown.x1, drawn.x1) && close(shown.y1, drawn.y1),
            "released at {shown:?}, drawn at {drawn:?}"
        );
    }

    #[test]
    fn selecting_items_drops_an_anchored_selection_and_bad_input_is_refused() {
        let (mut s, sid) = inline_box();
        assert!(s.execute("anchored.select", &json!({"story": sid.0, "index": 5})).is_err());
        assert!(s.execute("anchored.select", &json!({"story": 999_999, "index": 0})).is_err());
        s.execute("anchored.select", &json!({"story": sid.0, "index": 0})).unwrap();
        for bad in [
            json!({"from": [0, 0, 0, 40], "to": [0, 0, 24, 40]}),
            json!({"from": [0, 0, 24, 40], "to": [0, 0, "wide", 40]}),
            json!({"to": [0, 0, 1, 1]}),
        ] {
            assert!(s.execute("anchored.resize", &bad).is_err(), "{bad}");
        }
        // Dragged inside out or to nothing: at least a point each way.
        s.execute("anchored.resize", &json!({"from": [0, 0, 24, 40], "to": [24, 40, 24, 40]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().objects[0].size(), (1.0, 1.0));
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        assert!(s.doc().unwrap().selection.anchored.is_none());
    }

    #[test]
    fn inline_object_flows_with_text_and_releases() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Before after and more words."})).unwrap();
        let sid = s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        let r = s.execute("frame.create", &json!({"rect": [450, 450, 474, 490]})).unwrap();
        let box_id = r["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [box_id], "story": sid.0, "pos": 7})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ItemId(box_id)).is_none(), "moved into the text");
        let st = d.story(sid).unwrap();
        assert_eq!(st.objects.len(), 1);
        assert_eq!(st.objects[0].size(), (24.0, 40.0));
        let cs = s.cache.get(&d, sid, None);
        let ft = &cs.frames[0];
        assert_eq!(ft.objects.len(), 1);
        let o = &ft.objects[0];
        let line = &ft.lines[o.line];
        // Inline: bottom on the baseline, the line grows to fit it.
        assert!((o.origin.y + 40.0 - line.baseline).abs() < 1e-6);
        assert!(line.ascent >= 40.0);
        // The text after it moved right by its width.
        let after = line.glyphs.iter().find(|g| g.byte == 7 + OBJECT_MARK.len_utf8()).unwrap();
        assert!(after.x >= o.origin.x + 24.0 - 1e-6);
        // Typing before it moves it along.
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": "Words "})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let x2 = s.cache.get(&d, sid, None).frames[0].objects[0].origin.x;
        assert!(x2 > o.origin.x);
        // Above line: the object sits over its line, which moves down.
        s.execute("anchored.options", &json!({"story": sid.0, "index": 0, "position": "aboveLine", "align": "center", "spaceAfter": 4.0})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, None);
        let o = &cs.frames[0].objects[0];
        let line = &cs.frames[0].lines[o.line];
        assert!(o.origin.y + 40.0 + 4.0 <= line.baseline - 5.0, "{o:?} {}", line.baseline);
        // Release: back on the page where it was shown.
        s.execute("anchored.release", &json!({"story": sid.0, "index": 0})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(sid).unwrap().objects.is_empty());
        let id = s.doc().unwrap().selection.items[0];
        let b = d.item(id).unwrap().bounds();
        // (The frame's inner space is spread space here.)
        assert!((b.width() - 24.0).abs() < 1e-6 && (b.x0 - o.origin.x).abs() < 1e-6 && (b.y0 - o.origin.y).abs() < 1e-6, "{b:?}");
        d.check().unwrap();
    }
}

#[cfg(test)]
mod custom_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn custom_anchored_object_sits_in_the_page_margin_and_takes_no_space() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Side note here"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let end_before = s.cache.get(&s.doc().unwrap().doc, sid, None).frames[0].lines[0].end_x;
        let box_id = s.execute("frame.create", &json!({"rect": [0, 0, 30, 20], "content": "unassigned"})).unwrap()["id"].clone();
        // To the left of the page margin, top of the box on the anchor's baseline.
        s.execute(
            "anchored.insert",
            &json!({"ids": [box_id], "story": sid.0, "pos": 4, "position": "custom", "xRelative": "pageMargin", "yRelative": "anchor", "refPoint": 0, "objectPoint": 2, "xOffset": -6}),
        )
        .unwrap();
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, None);
        let ft = &cs.frames[0];
        assert!((ft.lines[0].end_x - end_before).abs() < 1e-6, "the marker takes no space");
        let o = &ft.objects[0];
        // The frame's inner space is the spread's here (no rotation or offset).
        let margin_x = d.spreads[0].pages[0].margin_rect().x0;
        assert!((o.origin.x + o.size.0 - (margin_x - 6.0)).abs() < 1e-6, "right edge 6 pt left of the margin: {:?}", o.origin);
        assert!((o.origin.y - ft.lines[0].baseline).abs() < 1e-6);
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
        let obj = back.stories.values().flat_map(|st| st.objects.iter()).next().unwrap();
        assert!(
            matches!(obj.position, designcraft_doc::AnchorPosition::Custom { x_offset, object_point: 2, .. } if x_offset == -6.0),
            "IDML Anchored position"
        );
        // Relative to Spine keeps the other custom settings.
        s.execute("anchored.options", &json!({"story": sid.0, "index": 0, "spineRelative": true})).unwrap();
        let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
        assert!(matches!(
            st.objects[0].position,
            designcraft_doc::AnchorPosition::Custom { spine_relative: true, x_offset, object_point: 2, .. } if x_offset == -6.0
        ));
    }
}

#[cfg(test)]
mod text_frame_tests {
    use designcraft_doc::{ParaFormat, StoryId};
    use designcraft_geom::Rect;
    use serde_json::json;

    use super::*;

    /// Anchor, at `pos` of `host`, a 200 × 40 pt text frame showing a new story with `text`.
    fn anchor(d: &mut Document, host: StoryId, pos: usize, text: &str) -> designcraft_doc::Result<(StoryId, ItemId)> {
        let layer = d.default_layer();
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 40.0), layer, text, ParaFormat::default())?;
        let item = d.item(fid).ok_or(designcraft_doc::DocError::NoItem(fid))?.clone();
        d.spread_mut(SpreadRef::Doc(0)).ok_or(designcraft_doc::DocError::NoItem(fid))?.items.retain(|i| i.id != fid);
        d.story_mut(host).ok_or(designcraft_doc::DocError::NoStory(host))?.insert_object(pos, AnchoredObject::new(item, AnchorPosition::default()));
        Ok((sid, fid))
    }

    /// A new document with a text frame whose story holds, after "Host ", an anchored text frame
    /// showing "Anchored words " and, in that, one showing "Deeper". Returns the host story, the
    /// anchored story and the anchored frame's id.
    fn session() -> (Session, StoryId, StoryId, ItemId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Host  end"})).unwrap();
        let host = StoryId(r["story"].as_u64().unwrap());
        let (sid, id) = s
            .edit(|d, _| {
                let (sid, id) = anchor(d, host, 5, "Anchored words ")?;
                anchor(d, sid, 15, "Deeper")?;
                Ok((sid, id))
            })
            .unwrap();
        s.doc().unwrap().doc.check().unwrap();
        (s, host, sid, id)
    }

    /// The document is valid (and opens again once saved); returns the texts its anchored text
    /// frames show, sorted, after checking each has a story of its own.
    fn shown(s: &Session) -> Vec<String> {
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        designcraft_format::load(&designcraft_format::save(d).unwrap()).unwrap();
        let stories: Vec<StoryId> = d.anchored_items().iter().filter_map(|(_, i)| i.text_frame()).map(|t| t.story).collect();
        let distinct: std::collections::HashSet<_> = stories.iter().collect();
        assert_eq!(distinct.len(), stories.len(), "a story of its own each");
        let mut texts: Vec<String> = stories.iter().map(|sid| d.story(*sid).unwrap().text.clone()).collect();
        texts.sort();
        texts
    }

    const SHOWN: [&str; 2] = ["Anchored words \u{E00E}", "Deeper"];

    #[test]
    fn releasing_an_anchored_text_frame_threads_its_story_to_it() {
        let (mut s, host, sid, _) = session();
        s.execute("anchored.release", &json!({"story": host.0, "index": 0})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        d.check().unwrap();
        let id = s.doc().unwrap().selection.items[0];
        assert_eq!(d.story(sid).unwrap().frames, vec![id]);
        assert_eq!(d.item(id).unwrap().text_frame().unwrap().story, sid);
        assert!(s.cache.get(&d, sid, None).frame(id).is_some_and(|f| !f.lines.is_empty()));
        assert_eq!(shown(&s), ["Deeper"]);
    }

    #[test]
    fn copied_anchored_text_frames_get_stories_of_their_own() {
        let (mut s, host, sid, id) = session();
        // Text copied and pasted in the same story.
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": 9})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let len = s.doc().unwrap().doc.story(host).unwrap().len();
        s.execute("text.select", &json!({"story": host.0, "anchor": len, "focus": len})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(shown(&s), ["Anchored words \u{E00E}", "Anchored words \u{E00E}", "Deeper", "Deeper"]);
        // The original keeps its frame and story.
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().frames, vec![id]);
        // The host frame duplicated.
        let frame = s.doc().unwrap().doc.story(host).unwrap().frames[0];
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        s.execute("edit.duplicate", &json!({})).unwrap();
        assert_eq!(shown(&s).len(), 8);
        // Text dragged with a copy.
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": 9})).unwrap();
        s.edit(|d, _| {
            let st = d.story_mut(host).ok_or(designcraft_doc::DocError::NoStory(host))?;
            let piece = st.extract(0..9);
            st.insert_story(0, &piece);
            Ok(())
        })
        .unwrap();
        assert_eq!(shown(&s).len(), 10);
    }

    /// The endnote frame lists the endnotes of anchored stories copied or deleted with their
    /// text at once: it used to be brought up to date before the copies were made.
    #[test]
    fn the_endnote_frame_follows_anchored_stories_copied_and_deleted() {
        let (mut s, host, sid, _) = session();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("endnote.insert", &json!({"text": "A note"})).unwrap();
        let notes = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            d.story(d.endnote_story.unwrap()).unwrap().text.matches("A note").count()
        };
        assert_eq!(notes(&s), 1);
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": 9})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let len = s.doc().unwrap().doc.story(host).unwrap().len();
        s.execute("text.select", &json!({"story": host.0, "anchor": len, "focus": len})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(notes(&s), 2, "copied");
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": 9})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        assert_eq!(notes(&s), 1, "deleted");
    }

    /// Text with an anchored text frame pasted into the generated endnote story is replaced when
    /// the endnotes are set again; the repair after it leaves no story threaded to the dropped frame.
    #[test]
    fn anchored_text_frames_pasted_into_the_endnote_story_leave_a_valid_document() {
        let (mut s, host, sid, _) = session();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("endnote.insert", &json!({"text": "A note"})).unwrap();
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": 9})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let notes = s.doc().unwrap().doc.endnote_story.unwrap();
        let len = s.doc().unwrap().doc.story(notes).unwrap().len();
        s.execute("text.select", &json!({"story": notes.0, "anchor": len, "focus": len})).unwrap();
        let _ = s.execute("edit.paste", &json!({}));
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn deleted_anchored_text_frames_take_their_stories_along() {
        let (mut s, host, sid, _) = session();
        let stories = s.doc().unwrap().doc.stories.len();
        // Cut with the text it is in, and pasted back.
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": 9})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        assert!(shown(&s).is_empty());
        assert!(s.doc().unwrap().doc.story(sid).is_none());
        assert_eq!(s.doc().unwrap().doc.stories.len(), stories - 2);
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(shown(&s), SHOWN);
        assert_eq!(s.doc().unwrap().doc.stories.len(), stories);
        // Deleted with the frame it is anchored in; undo brings it back.
        let frame = s.doc().unwrap().doc.story(host).unwrap().frames[0];
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        assert!(shown(&s).is_empty());
        assert!(s.doc().unwrap().doc.stories.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(shown(&s), SHOWN);
    }

    #[test]
    fn anchored_text_frames_paste_into_another_document() {
        let (mut s, host, _, _) = session();
        let frame = s.doc().unwrap().doc.story(host).unwrap().frames[0];
        // A second document, whose ids are those of the first one.
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Other "})).unwrap();
        let other = StoryId(r["story"].as_u64().unwrap());
        s.edit(|d, _| Ok(anchor(d, other, 6, "Elsewhere")?)).unwrap();
        // Copied text.
        s.set_active(0);
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": 9})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.set_active(1);
        let len = s.doc().unwrap().doc.story(other).unwrap().len();
        s.execute("text.select", &json!({"story": other.0, "anchor": len, "focus": len})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(shown(&s), ["Anchored words \u{E00E}", "Deeper", "Elsewhere"]);
        // A copied frame.
        s.set_active(0);
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.set_active(1);
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(shown(&s), ["Anchored words \u{E00E}", "Anchored words \u{E00E}", "Deeper", "Deeper", "Elsewhere"]);
    }

    /// Place a 4 × 4 pt graphic of grey `v`; returns its frame and its asset.
    fn place(s: &mut Session, v: u8) -> (ItemId, designcraft_doc::AssetId) {
        let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![v; 64] }.to_png();
        let r =
            s.execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&png), "name": format!("{v}.png"), "x": 72, "y": 72})).unwrap();
        (ItemId(r["id"].as_u64().unwrap()), designcraft_doc::AssetId(r["asset"].as_u64().unwrap()))
    }

    /// The files the graphics anchored in the active document show (in its anchored text frames'
    /// stories too), sorted; `None` for a graphic whose asset is missing.
    fn anchored_files(s: &Session) -> Vec<Option<Arc<Vec<u8>>>> {
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        let mut files: Vec<_> =
            d.anchored_items().iter().filter_map(|(_, i)| i.graphic()).map(|g| d.assets.get(&g.asset).map(|a| a.data.load().unwrap())).collect();
        files.sort();
        files
    }

    /// Copied text pasted into another document takes along the files of the graphics anchored
    /// in it and in the stories of its anchored text frames: their asset ids may name other files
    /// there, or none.
    #[test]
    fn pasted_text_takes_its_graphics_into_another_document() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let (inline, a) = place(&mut s, 10);
        let (nested, _) = place(&mut s, 20);
        let r = s.execute("frame.create", &json!({"rect": [72, 200, 400, 500], "content": "text", "text": "Host  end"})).unwrap();
        let host = StoryId(r["story"].as_u64().unwrap());
        let (sid, _) = s.edit(|d, _| Ok(anchor(d, host, 5, "Anchored words ")?)).unwrap();
        // A graphic in the copied text and one in its anchored text frame's story.
        s.execute("anchored.insert", &json!({"ids": [inline.0], "story": host.0, "pos": 0})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [nested.0], "story": sid.0, "pos": 0})).unwrap();
        let files = anchored_files(&s);
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(Option::is_some));
        let len = s.doc().unwrap().doc.story(host).unwrap().len();
        s.execute("text.select", &json!({"story": host.0, "anchor": 0, "focus": len})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let plain = s.text_clipboard.as_ref().unwrap().1.clone();

        // Another document whose own graphic has the asset id of the first copied one.
        s.execute("file.new", &json!({})).unwrap();
        let (_, b) = place(&mut s, 30);
        assert_eq!(a, b, "fresh documents allocate the same first asset id");
        let own = s.doc().unwrap().doc.assets.get(&b).unwrap().data.clone();
        let r = s.execute("frame.create", &json!({"rect": [72, 200, 400, 500], "content": "text", "text": "Other "})).unwrap();
        let other = StoryId(r["story"].as_u64().unwrap());
        // Into text.
        s.execute("text.select", &json!({"story": other.0, "anchor": 6, "focus": 6})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(anchored_files(&s), files);
        // Into a new text frame.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        s.execute("edit.paste", &json!({"text": plain})).unwrap();
        let twice: Vec<_> = files.iter().flat_map(|f| [f.clone(), f.clone()]).collect();
        assert_eq!(anchored_files(&s), twice);
        // The document's own graphic keeps its file.
        assert_eq!(s.doc().unwrap().doc.assets.get(&b).unwrap().data, own);
    }
}

#[cfg(test)]
mod anchored_text_frame_tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::Session;

    fn setup(text: &str) -> (Session, ItemId, StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": text})).unwrap();
        (s, ItemId(r["id"].as_u64().unwrap()), StoryId(r["story"].as_u64().unwrap()))
    }

    fn add_note(s: &mut Session, text: &str) -> (ItemId, StoryId) {
        let r = s.execute("frame.create", &json!({"rect": [72, 400, 140, 450], "content": "text", "text": text})).unwrap();
        (ItemId(r["id"].as_u64().unwrap()), StoryId(r["story"].as_u64().unwrap()))
    }

    fn anchor(s: &mut Session, note: ItemId, host: StoryId, pos: u64, extra: Value) {
        let mut p = json!({"ids": [note.0], "story": host.0, "pos": pos});
        if let (Some(dst), Some(src)) = (p.as_object_mut(), extra.as_object()) {
            dst.extend(src.clone());
        }
        s.execute("anchored.insert", &p).unwrap();
    }

    #[test]
    fn inline_anchored_text_frame_composes_and_moves_with_its_anchor() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note A\nNote B");
        let r = s.execute("anchored.insert", &json!({"ids": [note.0], "story": host_sid.0, "pos": 7})).unwrap();
        assert_eq!(r["pos"], json!(7 + OBJECT_MARK.len_utf8()));
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(note).is_none(), "moved into the text");
        assert!(d.anchored_item(note).is_some());
        assert_eq!(d.story(note_sid).unwrap().frames, [note]);
        d.check().unwrap();
        let host = s.cache.get(&d, host_sid, None);
        let first = host.frames[0].objects[0].origin;
        let note_frames = s.cache.get(&d, note_sid, None);
        assert_eq!(note_frames.frames.len(), 1);
        assert!(!note_frames.is_overset());
        assert!(note_frames.frames[0].lines.len() >= 2);
        // Typing before the anchor moves the anchored frame with its line.
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": "Words "})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let moved = s.cache.get(&d, host_sid, None).frames[0].objects[0].origin;
        assert!(moved.x > first.x + 1e-6, "{first:?} -> {moved:?}");
        let note_frames = s.cache.get(&d, note_sid, None);
        assert!(!note_frames.is_overset());
        d.check().unwrap();
    }

    #[test]
    fn anchored_text_frame_supports_inline_above_line_and_custom_positions() {
        let positions = [
            ("inline", json!({"position": "inline"})),
            ("aboveLine", json!({"position": "aboveLine", "align": "center", "spaceAfter": 4.0})),
            (
                "custom",
                json!({"position": "custom", "xRelative": "textFrame", "yRelative": "anchor", "xOffset": 190.0, "objectPoint": 0, "refPoint": 0}),
            ),
        ];
        for (name, position) in positions {
            let (mut s, _host, host_sid) = setup("Anchor line here");
            let (note, note_sid) = add_note(&mut s, "Note");
            anchor(&mut s, note, host_sid, 6, position);
            let d = s.doc().unwrap().doc.clone();
            d.check().unwrap();
            let cs = s.cache.get(&d, note_sid, None);
            assert_eq!(cs.frames.len(), 1, "{name}");
            assert!(!cs.is_overset(), "{name}");
            assert!(!cs.frames[0].lines.is_empty(), "{name}");
            assert_eq!(d.story(host_sid).unwrap().objects.len(), 1, "{name}");
            assert!(d.anchored_item(note).is_some(), "{name}");
        }
    }

    #[test]
    fn anchoring_keeps_the_text_frames_story_text_styles_corners_and_appearance() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note A\nNote B");
        let len = s.doc().unwrap().doc.story(note_sid).unwrap().len();
        s.execute("text.select", &json!({"story": note_sid.0, "anchor": 0, "focus": len})).unwrap();
        s.execute("type.char", &json!({"size": 18.0, "fontStyle": "Bold"})).unwrap();
        s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
        s.execute("object.cornerOptions", &json!({"ids": [note.0], "shape": "rounded", "size": 9.0})).unwrap();
        s.execute("object.fill", &json!({"ids": [note.0], "swatch": "[Black]"})).unwrap();
        s.execute("object.stroke", &json!({"ids": [note.0], "swatch": "[Black]", "weight": 3.0})).unwrap();
        let before = s.doc().unwrap().doc.item(note).unwrap().clone();
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let d = s.doc().unwrap().doc.clone();
        let after = d.anchored_item(note).unwrap();
        assert_eq!(d.story(note_sid).unwrap().text, "Note A\nNote B");
        let st = d.story(note_sid).unwrap();
        assert_eq!(st.char_format_at(0).over.size, Some(18.0));
        assert_eq!(st.char_format_at(0).over.font_style.as_deref(), Some("Bold"));
        assert_eq!(st.paras[0].para.align, Some(designcraft_doc::Align::Center));
        assert_eq!(after.corners, before.corners, "corner options");
        assert_eq!(after.fill, before.fill, "fill");
        assert_eq!(after.stroke, before.stroke, "stroke");
        d.check().unwrap();
    }

    #[test]
    fn an_anchored_text_frame_follows_its_anchor_across_a_page_break_and_undo_redo() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 300, "height": 300})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 264, 80], "content": "text", "text": "One\nTwo\nThree\nFour\nFive"})).unwrap();
        let host = ItemId(r["id"].as_u64().unwrap());
        let host_sid = StoryId(r["story"].as_u64().unwrap());
        let r = s.execute("frame.create", &json!({"spread": 1, "rect": [36, 36, 264, 260], "content": "unassigned"})).unwrap();
        let next = ItemId(r["id"].as_u64().unwrap());
        s.execute("text.thread", &json!({"from": host.0, "to": next.0})).unwrap();
        let (note, note_sid) = add_note(&mut s, "Note");
        let at = s.doc().unwrap().doc.story(host_sid).unwrap().text.find("Two").unwrap();
        anchor(
            &mut s,
            note,
            host_sid,
            at as u64,
            json!({"position": "custom", "xRelative": "pageEdge", "yRelative": "anchor", "xOffset": 5.0, "objectPoint": 0, "refPoint": 0}),
        );
        let placement = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            designcraft_compose::frame_placement(d, note_sid, note).expect("the note is placed by its host")
        };
        let first = placement(&s);
        assert_eq!(first.spread, designcraft_doc::SpreadRef::Doc(0));
        // Four extra lines push "Two" into the second frame on the next page.
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": "A\nB\nC\nD\n"})).unwrap();
        let moved = placement(&s);
        assert_eq!(moved.spread, designcraft_doc::SpreadRef::Doc(1));
        // Undo and redo restore the anchored position on the page it was on.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(placement(&s), first);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(placement(&s), moved);
        // Removing the text moves it back; undoing the removal moves it across again.
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": 0, "focus": "A\nB\nC\nD\n".len()})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        assert_eq!(placement(&s), first);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(placement(&s), moved);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn deleting_an_anchored_text_frames_mark_removes_the_frame_and_undo_restores_it() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark + OBJECT_MARK.len_utf8()})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(host_sid).unwrap().objects.is_empty());
        assert!(d.anchored_item(note).is_none());
        assert!(d.story(note_sid).is_none(), "the frame's story goes with it");
        d.check().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(host_sid).unwrap().objects[0].item.id, note);
        assert_eq!(d.story(note_sid).unwrap().text, "Note");
        assert_eq!(d.story(note_sid).unwrap().frames, [note]);
        d.check().unwrap();
        // Backspace after the mark removes it too.
        let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap() + OBJECT_MARK.len_utf8();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(host_sid).unwrap().objects.is_empty());
        assert!(d.anchored_item(note).is_none());
        d.check().unwrap();
        // Typing over the mark replaces it too.
        s.execute("edit.undo", &json!({})).unwrap();
        let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark + OBJECT_MARK.len_utf8()})).unwrap();
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(host_sid).unwrap().objects.is_empty());
        assert!(d.anchored_item(note).is_none());
        d.check().unwrap();
    }

    #[test]
    fn deleting_a_grouped_anchor_unthreads_the_text_frame_inside_it() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        let rect = s.execute("frame.create", &json!({"rect": [0, 0, 20, 20]})).unwrap()["id"].as_u64().unwrap();
        let group = s.execute("object.group", &json!({"ids": [note.0, rect]})).unwrap()["id"].as_u64().unwrap();
        anchor(&mut s, ItemId(group), host_sid, 7, json!({"position": "inline"}));
        let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark + OBJECT_MARK.len_utf8()})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.anchored_item(note).is_none());
        assert!(d.story(note_sid).is_none(), "the nested frame's story goes with it");
        d.check().unwrap();
        // Typing over the grouped anchor does the same.
        s.execute("edit.undo", &json!({})).unwrap();
        let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark + OBJECT_MARK.len_utf8()})).unwrap();
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.anchored_item(note).is_none());
        assert!(d.story(note_sid).is_none());
        d.check().unwrap();
    }

    #[test]
    fn removing_a_frame_unthreads_text_frames_anchored_in_its_story() {
        let (mut s, host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        s.execute("selection.set", &json!({"ids": [host.0]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(host_sid).is_none());
        assert!(d.anchored_item(note).is_none());
        assert!(d.story(note_sid).is_none(), "the nested frame's story goes too");
        d.check().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(host_sid).unwrap().objects[0].item.id, note);
        assert_eq!(d.story(note_sid).unwrap().text, "Note");
        d.check().unwrap();
    }

    #[test]
    fn pasting_objects_over_a_text_selection_unthreads_the_old_anchor() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let rect = s.execute("frame.create", &json!({"rect": [450, 450, 474, 490]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [rect]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark + OBJECT_MARK.len_utf8()})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(note_sid).is_none(), "the replaced anchor's story goes too");
        assert_eq!(d.story(host_sid).unwrap().objects.len(), 1);
        assert!(d.story(host_sid).unwrap().objects[0].item.text_frame().is_none());
        d.check().unwrap();
    }

    #[test]
    fn replacing_an_anchor_through_story_or_find_change_unthreads_its_story() {
        for find_change in [false, true] {
            let (mut s, _host, host_sid) = setup("Before after and more words.");
            let (note, note_sid) = add_note(&mut s, "Note");
            anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
            if find_change {
                s.execute("find.change", &json!({"find": "Before.*after", "grep": true, "change": "x", "scope": "story", "story": host_sid.0}))
                    .unwrap();
            } else {
                let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap();
                s.execute("story.replaceRange", &json!({"story": host_sid.0, "start": mark, "end": mark + OBJECT_MARK.len_utf8(), "text": ""}))
                    .unwrap();
            }
            let d = s.doc().unwrap().doc.clone();
            assert!(d.anchored_item(note).is_none(), "find_change={find_change}");
            assert!(d.story(note_sid).is_none(), "find_change={find_change}");
            d.check().unwrap();
        }
    }

    #[test]
    fn replacing_an_anchor_through_footnote_table_or_math_unthreads_it() {
        for kind in ["footnote", "table", "math"] {
            let (mut s, _host, host_sid) = setup("Before after and more words.");
            let (note, note_sid) = add_note(&mut s, "Note");
            anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
            let len = s.doc().unwrap().doc.story(host_sid).unwrap().len();
            s.execute("text.select", &json!({"story": host_sid.0, "anchor": 0, "focus": len})).unwrap();
            match kind {
                "footnote" => {
                    s.execute("footnote.insert", &json!({"text": "Source"})).unwrap();
                }
                "table" => {
                    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
                }
                _ => {
                    s.execute("math.insert", &json!({"latex": "x"})).unwrap();
                }
            }
            let d = s.doc().unwrap().doc.clone();
            assert!(d.anchored_item(note).is_none(), "{kind}");
            assert!(d.story(note_sid).is_none(), "{kind}");
            d.check().unwrap();
        }
    }

    #[test]
    fn delete_surrounding_unthreads_a_removed_anchor() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let after = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap() + OBJECT_MARK.len_utf8();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": after, "focus": after})).unwrap();
        s.execute("text.deleteSurrounding", &json!({"before": 1})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.anchored_item(note).is_none());
        assert!(d.story(note_sid).is_none());
        d.check().unwrap();
    }

    #[test]
    fn removing_a_story_text_removes_its_anchored_frames_and_the_frames_they_hold() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (outer, outer_sid) = add_note(&mut s, "Outer");
        anchor(&mut s, outer, host_sid, 7, json!({"position": "inline"}));
        let (inner, inner_sid) = add_note(&mut s, "Inner");
        anchor(&mut s, inner, outer_sid, 0, json!({"position": "inline"}));
        assert!(s.doc().unwrap().doc.story(inner_sid).is_some());
        s.execute("story.setText", &json!({"story": host_sid.0, "text": "Replaced"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(host_sid).unwrap().text, "Replaced");
        assert!(d.anchored_item(outer).is_none());
        assert!(d.story(outer_sid).is_none());
        assert!(d.story(inner_sid).is_none(), "an emptied story's own anchored frame is unthreaded too");
        d.check().unwrap();
    }

    #[test]
    fn nested_anchor_release_and_pdf_link() {
        let (mut s, _, host) = setup("Before after and more words.");
        let (outer, outer_sid) = add_note(&mut s, "Outer");
        let (inner, inner_sid) = add_note(&mut s, "Inner link");
        s.execute("text.select", &json!({"story": inner_sid.0, "anchor": 0, "focus": 10})).unwrap();
        s.execute("hyperlink.create", &json!({"url": "https://example.com/nested"})).unwrap();
        anchor(&mut s, outer, host, 7, json!({"position": "inline"}));
        anchor(&mut s, inner, outer_sid, 0, json!({"position": "inline"}));
        let d = s.doc().unwrap().doc.clone();
        let placement = designcraft_compose::frame_placement(&d, inner_sid, inner).unwrap();
        let expected_xf = placement.xf * d.anchored_item(inner).unwrap().xf;
        let pdf = s.execute("file.exportPdf", &json!({})).unwrap();
        let bytes = crate::cmd::base64_decode(pdf["base64"].as_str().unwrap());
        assert!(String::from_utf8_lossy(&bytes).contains("https://example.com/nested"));
        let released = s.execute("anchored.release", &json!({"story": outer_sid.0, "index": 0})).unwrap();
        let id = ItemId(released["id"].as_u64().unwrap());
        assert_eq!(s.doc().unwrap().doc.story(inner_sid).unwrap().frames, [id]);
        assert_eq!(s.doc().unwrap().doc.item(id).unwrap().xf, expected_xf);
        s.doc().unwrap().doc.check().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.anchored_item(inner).is_some());
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.item(id).is_some());
    }

    #[test]
    fn tracked_deletion_of_an_anchor_cleans_up_when_accepted() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        s.execute("changes.track", &json!({"on": true})).unwrap();
        let mark = s.doc().unwrap().doc.story(host_sid).unwrap().text.find(OBJECT_MARK).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark + OBJECT_MARK.len_utf8()})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        s.execute("changes.accept", &json!({"story": host_sid.0, "start": mark})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.anchored_item(note).is_none());
        assert!(d.story(note_sid).is_none());
        d.check().unwrap();
    }

    #[test]
    fn tracked_deletion_of_an_inserted_anchor_unthreads_it() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let st = d.story_mut(host_sid).unwrap();
        let mark = st.text.find(OBJECT_MARK).unwrap();
        st.format_chars(mark..mark + OBJECT_MARK.len_utf8(), |f| f.over.change = Some(designcraft_doc::ChangeMark::Inserted));
        s.execute("changes.track", &json!({"on": true})).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": mark, "focus": mark + OBJECT_MARK.len_utf8()})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.anchored_item(note).is_none());
        assert!(d.story(note_sid).is_none());
        d.check().unwrap();
    }

    #[test]
    fn overset_text_in_an_anchored_frame_is_reported() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let r = s
            .execute("frame.create", &json!({"rect": [0, 0, 50, 25], "content": "text", "text": "One two three four five six seven eight nine ten"}))
            .unwrap();
        let note = ItemId(r["id"].as_u64().unwrap());
        let note_sid = StoryId(r["story"].as_u64().unwrap());
        anchor(&mut s, note, host_sid, 7, json!({"position": "aboveLine"}));
        let d = s.doc().unwrap().doc.clone();
        assert!(s.cache.get(&d, note_sid, None).is_overset(), "the note's text doesn't fit its frame");
        let report = s.execute("preflight.run", &json!({})).unwrap();
        let overset: Vec<_> = report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "overset").collect();
        assert_eq!(overset.len(), 1, "{report}");
        assert!(overset[0]["message"].as_str().unwrap().contains("Overset text"), "{report}");
    }

    #[test]
    fn korean_text_in_an_anchored_frame_has_no_missing_glyphs_and_renders() {
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Anchored Korean", &['한']).unwrap());
        let (mut s, _host, host_sid) = setup("Latin body only.");
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 30, 30], "content": "text", "text": "한"})).unwrap();
        let note = ItemId(r["id"].as_u64().unwrap());
        let note_sid = StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": note_sid.0, "anchor": 0, "focus": "한".len()})).unwrap();
        s.execute("type.char", &json!({"fontFamily": "DC Test Anchored Korean", "language": "Korean"})).unwrap();
        anchor(
            &mut s,
            note,
            host_sid,
            6,
            json!({"position": "custom", "xRelative": "pageEdge", "yRelative": "anchor", "xOffset": 5.0, "objectPoint": 0, "refPoint": 0}),
        );
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, note_sid, None);
        let glyphs: Vec<_> = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && !g.rendered_char.is_whitespace()).collect();
        assert_eq!(glyphs.len(), 1);
        assert_ne!(glyphs[0].gid, 0, "the Korean glyph is drawn");
        assert_eq!(glyphs[0].face.family, "DC Test Anchored Korean");
        let report = s.execute("preflight.run", &json!({})).unwrap();
        assert!(!report["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "missingGlyphs"), "{report}");
        // It is drawn where the frame is placed, clear of the body text.
        let placed = designcraft_compose::frame_placement(&d, note_sid, note).unwrap();
        let bounds = placed.xf.transform_rect_bbox(d.anchored_item(note).unwrap().bounds());
        let image = designcraft_render::Renderer::new().render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        let dark = (bounds.x0.max(0.0) as u32..bounds.x1.max(0.0) as u32)
            .flat_map(|x| (bounds.y0.max(0.0) as u32..bounds.y1.max(0.0) as u32).map(move |y| (x, y)))
            .filter(|&(x, y)| x < image.width && y < image.height && image.pixel(x, y)[0] < 128)
            .count();
        assert!(dark > 0, "the anchored Korean text renders: {bounds:?}");
    }

    #[test]
    fn anchoring_a_text_frame_from_a_threaded_story_keeps_the_thread_valid() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "One\nTwo\nThree\nFour");
        let r = s.execute("frame.create", &json!({"rect": [300, 400, 500, 600], "content": "unassigned"})).unwrap();
        let next = ItemId(r["id"].as_u64().unwrap());
        s.execute("text.thread", &json!({"from": note.0, "to": next.0})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(note_sid).unwrap().frames, [note, next]);
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(note_sid).unwrap().frames, [note, next], "the rest of the thread stays");
        assert!(d.item(note).is_none(), "the anchored frame left the spread");
        assert!(d.item(next).is_some(), "the next frame stays on its spread");
        let cs = s.cache.get(&d, note_sid, None);
        assert_eq!(cs.frames.len(), 2);
        assert!(cs.frames.iter().any(|f| f.frame == note));
        assert!(cs.frames.iter().any(|f| f.frame == next));
        assert_eq!(cs.frames.iter().map(|f| f.range.end).max(), Some(d.story(note_sid).unwrap().len()), "the thread keeps its text");
        assert!(!cs.is_overset());
        d.check().unwrap();
    }

    #[test]
    fn a_group_holding_a_text_frame_anchors_and_composes_it() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        let rect = s.execute("frame.create", &json!({"rect": [0, 0, 20, 20]})).unwrap()["id"].as_u64().unwrap();
        let group = s.execute("object.group", &json!({"ids": [note.0, rect]})).unwrap()["id"].as_u64().unwrap();
        anchor(&mut s, ItemId(group), host_sid, 7, json!({"position": "inline"}));
        let d = s.doc().unwrap().doc.clone();
        d.check().unwrap();
        assert!(d.item(ItemId(group)).is_none());
        assert!(d.anchored_item(note).is_some());
        assert_eq!(d.story(note_sid).unwrap().frames, [note]);
        let cs = s.cache.get(&d, note_sid, None);
        assert_eq!(cs.frames.len(), 1);
        assert!(!cs.is_overset());
    }

    #[test]
    fn releasing_an_anchored_text_frame_keeps_its_story_threaded() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note");
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        s.execute("anchored.release", &json!({"story": host_sid.0, "index": 0})).unwrap();
        let id = s.doc().unwrap().selection.items[0];
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(host_sid).unwrap().objects.is_empty());
        assert!(d.anchored_item(note).is_none());
        assert_eq!(d.item(id).unwrap().text_frame().unwrap().story, note_sid);
        assert_eq!(d.story(note_sid).unwrap().frames, [id]);
        d.check().unwrap();
        // Undo puts the frame back in the text; redo releases it under its new id.
        s.execute("edit.undo", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(host_sid).unwrap().objects[0].item.id, note);
        assert_eq!(d.story(note_sid).unwrap().frames, [note]);
        d.check().unwrap();
        s.execute("edit.redo", &json!({})).unwrap();
        let id = s.doc().unwrap().selection.items[0];
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(note_sid).unwrap().frames, [id]);
        d.check().unwrap();
    }

    #[test]
    fn anchoring_a_text_frame_in_its_own_story_is_refused() {
        let (mut s, host, host_sid) = setup("Before after");
        let before = s.doc().unwrap().doc.clone();
        let e = s.execute("anchored.insert", &json!({"ids": [host.0], "story": host_sid.0, "pos": 0})).unwrap_err().to_string();
        assert!(e.contains("cyclic") || e.contains("cannot be anchored"), "{e}");
        assert_eq!(s.doc().unwrap().doc, before, "a refused edit changes nothing");
    }

    #[test]
    fn the_business_plan_case_round_trips_through_pdfx4_and_idml() {
        designcraft_fonts::FontDb::global()
            .add_font(designcraft_fonts::testing::font_with("DC Test Business Korean", &['성', '장', '한', '국', '어']).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 400, "height": 400})).unwrap();
        let sections: Vec<String> = (1..=10)
            .map(|i| format!("SECTION {i}\nThis is the flowing business plan text for section {i}. It is long enough to move through the thread and across the page break."))
            .collect();
        let body = sections.join("\n");
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 364, 160], "content": "text", "text": body})).unwrap();
        let host_sid = StoryId(r["story"].as_u64().unwrap());
        let first = ItemId(r["id"].as_u64().unwrap());
        s.execute("text.thread", &json!({"from": first.0, "rect": [36, 36, 364, 364], "spread": 1})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(host_sid).unwrap().frames.len(), 2);
        // A rounded stat card with Korean text and a hyperlink, anchored in the threaded host.
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 150, 70], "content": "text", "text": "성장\n+120%"})).unwrap();
        let card = ItemId(r["id"].as_u64().unwrap());
        let card_sid = StoryId(r["story"].as_u64().unwrap());
        let len = s.doc().unwrap().doc.story(card_sid).unwrap().len();
        let korean = "성장".len();
        s.execute("text.select", &json!({"story": card_sid.0, "anchor": 0, "focus": korean})).unwrap();
        s.execute("type.char", &json!({"fontFamily": "DC Test Business Korean", "language": "Korean", "size": 18.0})).unwrap();
        s.execute("text.select", &json!({"story": card_sid.0, "anchor": 0, "focus": len})).unwrap();
        s.execute("type.char", &json!({"size": 18.0})).unwrap();
        s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
        s.execute("object.cornerOptions", &json!({"ids": [card.0], "shape": "rounded", "size": 10.0})).unwrap();
        s.execute("hyperlink.create", &json!({"url": "https://example.com/plan"})).unwrap();
        let at = s.doc().unwrap().doc.story(host_sid).unwrap().text.find("SECTION 6").unwrap();
        anchor(&mut s, card, host_sid, at as u64, json!({"position": "aboveLine", "align": "right", "spaceAfter": 6.0}));
        let d = s.doc().unwrap().doc.clone();
        d.check().unwrap();
        let placed = designcraft_compose::frame_placement(&d, card_sid, card).unwrap();
        assert_eq!(placed.spread, designcraft_doc::SpreadRef::Doc(1));
        let cs = s.cache.get(&d, card_sid, None);
        assert!(!cs.is_overset());
        assert!(cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).any(|g| g.rendered_char == '성' && g.gid != 0));
        let report = s.execute("preflight.run", &json!({})).unwrap();
        assert!(!report["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "missingGlyphs"), "{report}");
        // PDF/X-4 keeps its real text and hyperlink.
        let r = s.execute("file.exportPdf", &json!({"standard": "x4"})).unwrap();
        let pdf = crate::cmd::base64_decode(r["base64"].as_str().unwrap());
        assert_eq!(designcraft_pdf::check_pdfx4(&pdf), Vec::<String>::new());
        let text = crate::tests::pdf_text(&pdf).join("\n");
        assert!(text.contains('성') && text.contains("+120%"), "{text}");
        let raw = String::from_utf8_lossy(&pdf);
        assert!(raw.contains("/Subtype/Link") && raw.contains("https://example.com/plan"));
        // IDML reopens the threaded host and the anchored frame with its text and corners.
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
        back.check().unwrap();
        let host = back.stories.values().find(|st| !st.objects.is_empty()).unwrap();
        assert_eq!(host.frames.len(), 2, "the host stays threaded");
        let anchored = &host.objects[0].item;
        let inner = anchored.text_frame().unwrap();
        assert_eq!(back.story(inner.story).unwrap().text, "성장\n+120%");
        assert_eq!(anchored.corners, d.anchored_item(card).unwrap().corners);
    }

    #[test]
    fn an_anchored_text_frame_exports_to_pdf_and_idml() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, _note_sid) = add_note(&mut s, "Note");
        s.execute("object.cornerOptions", &json!({"ids": [note.0], "shape": "rounded", "size": 9.0})).unwrap();
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let d = s.doc().unwrap().doc.clone();
        let corners = d.anchored_item(note).unwrap().corners;
        let pdf = designcraft_pdf::export_pdf(&d, &s.cache, &Default::default()).unwrap();
        let text = crate::tests::pdf_text(&pdf).join("\n");
        assert!(text.contains("Before") && text.contains("after"), "{text}");
        assert!(text.contains("Note"), "{text}");
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap();
        back.check().unwrap();
        let host = back.stories.values().find(|st| !st.objects.is_empty()).unwrap();
        assert_eq!(host.objects.len(), 1);
        let anchored = &host.objects[0].item;
        let inner = anchored.text_frame().unwrap();
        assert_eq!(back.story(inner.story).unwrap().text, "Note");
        assert!(back.story(inner.story).unwrap().frames.contains(&anchored.id));
        assert_eq!(anchored.corners, corners, "rounded corners survive IDML");
    }

    #[test]
    fn pdf_keeps_an_anchored_frames_text_and_hyperlink_and_passes_pdfx4() {
        let (mut s, _host, host_sid) = setup("Before after and more words.");
        let (note, note_sid) = add_note(&mut s, "Note link");
        let len = s.doc().unwrap().doc.story(note_sid).unwrap().len();
        s.execute("text.select", &json!({"story": note_sid.0, "anchor": 0, "focus": len})).unwrap();
        s.execute("hyperlink.create", &json!({"url": "https://example.com/anchored"})).unwrap();
        anchor(&mut s, note, host_sid, 7, json!({"position": "inline"}));
        let r = s.execute("file.exportPdf", &json!({"standard": "x4"})).unwrap();
        let bytes = crate::cmd::base64_decode(r["base64"].as_str().unwrap());
        let text = crate::tests::pdf_text(&bytes).join("\n");
        assert!(text.contains("Note link"), "{text}");
        let raw = String::from_utf8_lossy(&bytes);
        assert!(raw.contains("/Subtype/Link"), "the hyperlink annotation is written");
        assert!(raw.contains("https://example.com/anchored"), "the hyperlink target is written");
        assert_eq!(designcraft_pdf::check_pdfx4(&bytes), Vec::<String>::new());
    }
}

fn reanchor(s: &mut Session, p: &Value) -> Result<Value> {
    let a = object_ref(s, p, "anchored.reanchor")?;
    check_unlocked(s, a, "anchored.reanchor")?;
    let target_sid = StoryId(p.get("targetStory").and_then(Value::as_u64).ok_or_else(|| bad("anchored.reanchor", "missing targetStory"))?);
    let mut pos = p.get("pos").and_then(Value::as_u64).map_or(usize::MAX, |v| usize::try_from(v).unwrap_or(usize::MAX));
    let position = position_param(p, &AnchorPosition::default())?;
    let preserve = p.get("preservePosition").and_then(Value::as_bool).unwrap_or(false);

    let st = s.doc()?;
    let old_pos = st.doc.story(a.story).and_then(|st| {
        st.text.char_indices().filter(|(_, c)| *c == designcraft_doc::OBJECT_MARK).nth(a.index).map(|(i, _)| i)
    });
    if a.cell.is_none() && a.story == target_sid && old_pos.is_some_and(|op| pos > op) {
        pos = pos.saturating_sub(designcraft_doc::OBJECT_MARK.len_utf8());
    }

    s.edit(|d, sel| {
        let ao = a.object(d).ok_or_else(|| bad("anchored.reanchor", "no such anchored object"))?;
        let orig_item = ao.item.clone();
        let tid = orig_item.id;
        // Remove old marker & object from source story
        if let Some(src) = d.story_mut(a.story)
            && a.index < src.objects.len()
        {
            src.objects.remove(a.index);
            if let Some(old_p) = src.text.char_indices().filter(|(_, c)| *c == designcraft_doc::OBJECT_MARK).nth(a.index).map(|(i, _)| i) {
                let mark_len = designcraft_doc::OBJECT_MARK.len_utf8();
                src.text.replace_range(old_p..old_p + mark_len, "");
            }
        }
        let end = anchor_items(d, target_sid, None, pos, vec![orig_item.clone()], &position)?;
        if preserve && matches!(position, AnchorPosition::Custom { .. }) {
            let orig = orig_item.bounds();
            for _ in 0..5 {
                let cs = designcraft_compose::compose_story(d, target_sid, &Default::default());
                let placed = cs.frames.iter().find_map(|ft| {
                    let host = d.item(ft.frame)?;
                    let obj = ft.objects.iter().find(|o| {
                        d.story(target_sid).and_then(|s| s.objects.get(o.index)).is_some_and(|ao| ao.item.id == tid)
                    })?;
                    let r = designcraft_geom::Rect::new(obj.origin.x, obj.origin.y, obj.origin.x + obj.size.0, obj.origin.y + obj.size.1);
                    Some(host.xf.transform_rect_bbox(r))
                });
                let Some(placed) = placed else {
                    return Err(bad("anchored.reanchor", "anchored object is overset"));
                };
                let dx = orig.x0 - placed.x0;
                let dy = orig.y0 - placed.y0;
                if dx.hypot(dy) < 0.01 {
                    break;
                }
                if let Some(st) = d.story_mut(target_sid)
                    && let Some(ao) = st.objects.iter_mut().find(|o| o.item.id == tid)
                    && let AnchorPosition::Custom { x_offset, y_offset, .. } = &mut std::sync::Arc::make_mut(ao).position
                {
                    *x_offset += dx;
                    *y_offset += dy;
                }
            }
        }
        *sel = designcraft_doc::Selection::text(TextSel { story: target_sid, anchor: end, focus: end, frame: None, cell: None });
        Ok(json!({"story": target_sid.0, "pos": end}))
    })
}
