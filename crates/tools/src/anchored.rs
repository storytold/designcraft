//! Anchored objects on the canvas: where composition placed them, so the Selection tool can
//! select and resize them (they live in the text, not on a spread).

use designcraft_compose::{Cache, FrameText, PlacedObject};
use designcraft_doc::{AnchoredSel, CellAddr, Document, SpreadRef, Story, StoryId};
use designcraft_geom::{Affine, Point, Rect, Vec2};

use crate::layout::CanvasLayout;

/// An anchored object as placed: its spread, its bounds there and on the canvas, and whether its
/// frame turns it (a turned object is selected but not resized by its handles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub sel: AnchoredSel,
    pub spread: SpreadRef,
    pub spread_rect: Rect,
    pub canvas_rect: Rect,
    /// The part of `canvas_rect` a click selects: all of it, except for an object in a nested
    /// table, whose part outside the container cells is hidden.
    pub hit_rect: Rect,
    pub turned: bool,
    /// The text frame it was composed in.
    pub frame: designcraft_doc::ItemId,
}

/// The anchored objects of `story` (every story's when `None`) composed in frames on the
/// canvas's spreads, in the order they are drawn: each frame's table cell objects (a cell's nested
/// tables' objects before its own), then the frame's own objects in text order. Objects in
/// footnotes, and in the part of a nested table its container cell hides, are not included.
pub fn placed(doc: &Document, cache: &Cache, layout: &CanvasLayout, story: Option<StoryId>) -> Vec<Placed> {
    let mut out = Vec::new();
    // A table's cells may hold objects.
    let may_hold = |s: &Story| !s.objects.is_empty() || !s.tables.is_empty();
    let stories: Vec<StoryId> = match story {
        Some(s) => vec![s],
        None => doc.stories.iter().filter(|(_, s)| may_hold(s)).map(|(id, _)| *id).collect(),
    };
    for sid in stories {
        if doc.story(sid).is_none_or(|s| !may_hold(s)) {
            continue;
        }
        let cs = cache.get(doc, sid, None);
        for ft in &cs.frames {
            if ft.objects.is_empty() && ft.tables.is_empty() {
                continue;
            }
            let (Some(loc), Some(frame)) = (doc.find(ft.frame), doc.item(ft.frame)) else { continue };
            // Hidden or locked ancestor groups suppress their text frame's anchors too.
            let mut ancestor = loc.clone();
            let mut editable = true;
            while !ancestor.path.is_empty() {
                editable &= doc
                    .item_at(&ancestor)
                    .is_some_and(|item| !item.hidden && !item.locked && doc.layer(item.layer).is_none_or(|layer| layer.visible && !layer.locked));
                ancestor.path.pop();
            }
            if !editable {
                continue;
            }
            let Some(slot) = layout.slot(loc.spread) else { continue };
            let xf = doc.parent_xf(&loc) * doc.text_xf(frame);
            let [a, b, c, d, _, _] = xf.as_coeffs();
            let turned = b.abs() > 1e-9 || c.abs() > 1e-9 || a <= 0.0 || d <= 0.0;
            let mut push = |o: &PlacedObject, origin: Point, cell: Option<CellAddr>, clip: Option<Rect>| {
                // A locked object (or one on a locked layer) can't be selected, as other items; a
                // hidden one isn't drawn, so it can't be clicked.
                let it = &o.object.item;
                if it.hidden || it.locked || doc.layer(it.layer).is_some_and(|l| !l.visible || l.locked) {
                    return;
                }
                let r = Affine::translate(origin.to_vec2()).transform_rect_bbox(it.bounds());
                let spread_rect = xf.transform_rect_bbox(r);
                if ![spread_rect.x0, spread_rect.y0, spread_rect.x1, spread_rect.y1].iter().all(|v| v.is_finite()) {
                    return;
                }
                out.push(Placed {
                    sel: AnchoredSel { story: sid, index: o.index, cell },
                    spread: loc.spread,
                    spread_rect,
                    canvas_rect: slot.xf.transform_rect_bbox(spread_rect),
                    hit_rect: slot.xf.transform_rect_bbox(xf.transform_rect_bbox(clip.map_or(r, |k| k.intersect(r)))),
                    turned,
                    frame: ft.frame,
                });
            };
            cell_objects(ft, Vec2::ZERO, None, 0, &mut |o, origin, cell, clip| push(o, origin, Some(cell), clip));
            for o in &ft.objects {
                push(o, o.origin, None, None);
            }
        }
    }
    out
}

/// Visit the anchored objects in the cells of `ft`'s tables, nested tables included, in the order
/// the renderer draws them (cell by cell, a cell's nested tables' objects before its own), each
/// with its top-left in frame inner space (`offset` moves `ft`'s coordinates there) and its cell.
/// `clip` is where `ft` shows (the intersection of its container cells' rectangles); an object
/// entirely outside it is hidden, so it is left out. A graphic cell hides its text and objects.
fn cell_objects(ft: &FrameText, offset: Vec2, clip: Option<Rect>, depth: usize, f: &mut impl FnMut(&PlacedObject, Point, CellAddr, Option<Rect>)) {
    for t in &ft.tables {
        for c in t.cells.iter().filter(|c| c.graphic.is_none()) {
            let Some(inner) = c.text.frames.first() else { continue };
            let at = offset + c.origin.to_vec2();
            if depth < designcraft_doc::TABLE_LOOKUP_DEPTH && !inner.tables.is_empty() {
                let shown = c.rect + offset;
                cell_objects(inner, at, Some(clip.map_or(shown, |k| k.intersect(shown))), depth + 1, f);
            }
            let cell = CellAddr { table: t.table, row: c.row, col: c.col };
            for o in &inner.objects {
                let origin = o.origin + at;
                let r = Affine::translate(origin.to_vec2()).transform_rect_bbox(o.object.item.bounds());
                if clip.is_none_or(|k| k.intersect(r).area() > 0.0) {
                    f(o, origin, cell, clip);
                }
            }
        }
    }
}

/// The params naming `sel` in an `anchored.*` command: `story, index`, with `table, row, col`
/// for an object in a table cell.
pub fn params(sel: AnchoredSel) -> serde_json::Value {
    let mut v = serde_json::json!({"story": sel.story.0, "index": sel.index});
    if let Some(c) = sel.cell {
        v["table"] = serde_json::json!(c.table);
        v["row"] = serde_json::json!(c.row);
        v["col"] = serde_json::json!(c.col);
    }
    v
}

/// The selected anchored object, as placed (`None` when it isn't shown on these spreads).
pub fn selected(doc: &Document, cache: &Cache, layout: &CanvasLayout, sel: Option<AnchoredSel>) -> Option<Placed> {
    let sel = sel?;
    placed(doc, cache, layout, Some(sel.story)).into_iter().find(|p| p.sel == sel)
}

/// The anchored object under canvas point `p` (the last placed, so an object drawn over another
/// wins).
pub fn at(doc: &Document, cache: &Cache, layout: &CanvasLayout, p: designcraft_geom::Point) -> Option<Placed> {
    placed(doc, cache, layout, None).into_iter().rev().find(|o| o.hit_rect.contains(p))
}
