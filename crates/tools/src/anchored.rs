//! Anchored objects on the canvas: where composition placed them, so the Selection tool can
//! select and resize them (they live in the text, not on a spread).

use designcraft_compose::{Cache, FrameText, PlacedObject};
use designcraft_doc::{AnchoredSel, CellAddr, Document, SpreadRef, Story, StoryId};
use designcraft_geom::{Affine, Rect};

use crate::layout::CanvasLayout;

/// An anchored object as placed: its spread, its bounds there and on the canvas, and whether its
/// frame or its cell's text turns it (a turned object is selected but not resized by its handles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub sel: AnchoredSel,
    pub spread: SpreadRef,
    pub spread_rect: Rect,
    pub canvas_rect: Rect,
    /// Maps the object’s parent coordinates into the canvas.
    pub parent_to_canvas: Affine,
    /// The part of `canvas_rect` a click selects: all of it, except for an object in a cell that
    /// clips its contents or in a nested table, whose part outside those cells is hidden.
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
            // `at` maps the object into frame inner space.
            let mut push = |o: &PlacedObject, at: Affine, cell: Option<CellAddr>, clip: Option<Rect>| {
                // A locked object (or one on a locked layer) can't be selected, as other items; a
                // hidden one isn't drawn, so it can't be clicked.
                let it = &o.object.item;
                if it.hidden || it.locked || doc.layer(it.layer).is_some_and(|l| !l.visible || l.locked) {
                    return;
                }
                let (Some(r), Some(spread_rect)) = (it.bounds_under(at), it.bounds_under(xf * at)) else { return };
                if ![spread_rect.x0, spread_rect.y0, spread_rect.x1, spread_rect.y1].iter().all(|v| v.is_finite()) {
                    return;
                }
                let [a, b, c, d, _, _] = (xf * at).as_coeffs();
                let turned = b.abs() > 1e-9 || c.abs() > 1e-9 || a <= 0.0 || d <= 0.0;
                out.push(Placed {
                    sel: AnchoredSel { story: sid, index: o.index, cell },
                    spread: loc.spread,
                    spread_rect,
                    canvas_rect: slot.xf.transform_rect_bbox(spread_rect),
                    parent_to_canvas: slot.xf * xf * at,
                    hit_rect: slot
                        .xf
                        .transform_rect_bbox(clip.map_or(spread_rect, |k| xf.transform_rect_bbox(k.intersect(r)).intersect(spread_rect))),
                    turned,
                    frame: ft.frame,
                });
            };
            cell_objects(ft, Affine::IDENTITY, None, 0, &mut |o, at, cell, clip| push(o, at, Some(cell), clip));
            for o in &ft.objects {
                push(o, Affine::translate(o.origin.to_vec2()), None, None);
            }
        }
    }
    out
}

/// Visit the anchored objects in the cells of `ft`'s tables, nested tables included, in the order
/// the renderer draws them (cell by cell, a cell's nested tables' objects before its own), each
/// with the map from its own space into frame inner space (`xf` maps `ft`'s space there; a cell's
/// text transform turns and places its objects), its cell, and the part of the frame where it
/// shows. `clip` is where `ft` shows (the intersection of its container cells' rectangles); a cell
/// that clips its contents also hides its objects' parts outside it. An object entirely hidden is
/// left out. A graphic cell hides its text and objects. A repeated header or footer cell is left
/// out, as in [`designcraft_compose::hit_cell`]: its objects are copies of the editable
/// placement's, and one selection must name one placement.
fn cell_objects(ft: &FrameText, xf: Affine, clip: Option<Rect>, depth: usize, f: &mut impl FnMut(&PlacedObject, Affine, CellAddr, Option<Rect>)) {
    for t in &ft.tables {
        for c in t.cells.iter().filter(|c| c.graphic.is_none() && !c.repeated) {
            let Some(inner) = c.text.frames.first() else { continue };
            let text_xf = xf * c.text_xf();
            let shown = xf.transform_rect_bbox(c.rect);
            let within = Some(clip.map_or(shown, |k| k.intersect(shown)));
            if depth < designcraft_doc::TABLE_LOOKUP_DEPTH && !inner.tables.is_empty() {
                cell_objects(inner, text_xf, within, depth + 1, f);
            }
            let own = if c.clip_contents { within } else { clip };
            let cell = CellAddr { table: t.table, row: c.row, col: c.col };
            for o in &inner.objects {
                let at = text_xf * Affine::translate(o.origin.to_vec2());
                let Some(r) = o.object.item.bounds_under(at) else { continue };
                if own.is_none_or(|k| k.intersect(r).area() > 0.0) {
                    f(o, at, cell, own);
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
