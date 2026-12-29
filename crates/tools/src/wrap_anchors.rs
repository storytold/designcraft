//! Text wrap outlines as the Direct Selection, Pen, Add Anchor Point and Delete Anchor Point tools
//! edit them: each selected object's wrap (the one [`designcraft_doc::Item::wrap_edit_target`]
//! names for the selection's `content`), through the anchor commands with `wrap: true`. The
//! object's own path comes first wherever both are under the pointer.

use std::sync::Arc;

use designcraft_doc::{ItemId, SpreadRef};
use designcraft_geom::{Affine, PathData, Point};
use serde_json::{Value, json};

use crate::ToolContext;
use crate::select::path_anchor_at;

/// The outline of item `id`'s wrap to edit, and the transform from its space to the canvas.
pub fn wrap_path(cx: &ToolContext, id: ItemId) -> Option<(Arc<PathData>, Affine)> {
    let it = cx.doc.item(id)?;
    let target = it.wrap_edit_target(cx.selection.content)?;
    let path = cx.cache.wrap_edit_path(cx.doc, id, target)?;
    let g = if target { it.graphic()?.xf } else { Affine::IDENTITY };
    Some((path, cx.item_canvas_xf(id)? * it.xf * g))
}

/// The anchor commands' parameters that aim them at the wrap outline, merged into `p`.
pub fn wrap_params(cx: &ToolContext, mut p: Value) -> Value {
    p["wrap"] = json!(true);
    p["content"] = json!(cx.selection.content);
    p
}

/// A wrap outline anchor of one of `ids` under canvas point `p`, or a direction handle Direct
/// Selection shows: (item, subpath, anchor, handle).
pub fn wrap_anchor_at(cx: &ToolContext, ids: &[ItemId], p: Point) -> Option<(u64, usize, usize, Option<&'static str>)> {
    let tol = cx.tol(5.0);
    ids.iter().find_map(|&id| {
        let (path, m) = wrap_path(cx, id)?;
        let (si, ai, h) = path_anchor_at(&path, m, p, tol, |si, ai| cx.selection.wrap_anchors.contains(&(id, si, ai)))?;
        Some((id.0, si, ai, h))
    })
}

/// The first of `ids` whose wrap outline passes within 5 screen pixels of canvas point `p`.
pub fn wrap_segment_at(cx: &ToolContext, ids: &[ItemId], p: Point) -> Option<ItemId> {
    ids.iter().copied().find(|&id| {
        let Some((path, m)) = wrap_path(cx, id) else { return false };
        // Measured on the outline as drawn, so scaling that is not even keeps the pixel tolerance.
        path.transformed(m).nearest(p).is_some_and(|n| n.4 <= cx.tol(5.0))
    })
}

/// Canvas point `p` in the coordinates of the spread holding item `id`, where its commands take
/// points (the spread under the pointer may be another one).
pub fn spread_point_of_item(cx: &ToolContext, id: ItemId, p: Point) -> Option<Point> {
    Some(cx.layout.to_spread(cx.doc.find(id)?.spread, p))
}

/// The spread holding item `id`, and wrap anchor (`si`, `ai`) in that spread's coordinates.
pub fn wrap_anchor_spread_point(cx: &ToolContext, id: u64, si: usize, ai: usize) -> Option<(SpreadRef, Point)> {
    let id = ItemId(id);
    let spread = cx.doc.find(id)?.spread;
    let (path, m) = wrap_path(cx, id)?;
    let local = path.subpaths.get(si)?.anchors.get(ai)?.p;
    Some((spread, cx.layout.xf(spread).inverse() * (m * local)))
}
