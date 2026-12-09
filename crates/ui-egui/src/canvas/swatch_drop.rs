//! A swatch dragged from the Swatches panel onto an object colours that object, as in InDesign: let go over its edge and
//! the swatch becomes its stroke, anywhere else inside it its fill. One command, so one undo step. A drop over no
//! object, or over a locked one, changes nothing, and the selection stays as it was.

use craft_ui_widgets::contract::DropOperation;
use craft_ui_widgets::runtime::drag::{DropMark, DropTarget, DropZone, zone_target};
use designcraft_doc::{Content, Item, ItemId};
use designcraft_geom::Point;
use designcraft_tools::CanvasLayout;
use egui::{Pos2, Rect};
use serde_json::json;

use super::Xf;
use crate::DesignApp;
use crate::panels::swatches::SwatchDrag;

/// How far from an object's outline, in screen pixels, a drop still lands on its edge (beside half the stroke's weight).
const EDGE_PX: f64 = 4.0;

/// Where a swatch dropped at a canvas point lands: the object, and whether on its stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Landing {
    pub id: ItemId,
    pub stroke: bool,
    /// The object's box on screen, which the drop outlines.
    pub mark: Rect,
}

/// Where a swatch let go at screen point `at` over the canvas lands; `None` over no object or a locked one. `rect` is the
/// view rect the canvas maps through, `area` the part of the screen it shows (larger than `rect` while the view is
/// rotated).
pub(crate) fn landing(app: &DesignApp, rect: Rect, area: Rect, at: Pos2) -> Option<Landing> {
    if !area.contains(at) {
        return None;
    }
    let v = app.view()?;
    let xf = Xf::new(rect, v);
    let st = app.session.active()?;
    let doc = &st.doc;
    let layout = CanvasLayout::new(doc, st.editing_parents);
    let (spread, sp) = layout.spread_at(xf.to_canvas(at))?;
    let tol = EDGE_PX / v.zoom.max(1e-6);
    // The object in front under the pointer, locked or not: a drop on a locked object is refused, never handed to the
    // object behind it.
    let front = front_item(doc, spread, sp, tol)?;
    // A group is coloured through the member under the pointer, as its own fill and stroke never show. A locked group
    // on the way locks what it holds, and a group whose only member there is hidden takes nothing.
    let (mut it, mut parent, mut locked) = (front, designcraft_geom::Affine::IDENTITY, front.locked);
    while it.is_group() && !it.has_nested_items() {
        let group = parent * it.xf;
        let member = it.children().iter().rev().find(|c| !c.hidden && hits(doc, c, group * c.xf, sp, tol))?;
        parent = group;
        it = member.as_ref();
        locked |= it.locked || doc.layer(it.layer).is_some_and(|l| l.locked);
    }
    if locked || doc.layer(front.layer).is_some_and(|l| l.locked) {
        return None;
    }
    let to_spread = parent * it.xf;
    let mark = xf.rect((layout.xf(spread) * parent).transform_rect_bbox(it.bounds()));
    Some(Landing { id: it.id, stroke: on_edge(doc, it, to_spread, sp, tol), mark })
}

/// The frontmost shown object on spread `spread` under `p` (spread space), whether or not it or its layer is locked:
/// what a click there would hit, or an object whose visible stroke reaches `p` past that.
fn front_item(doc: &designcraft_doc::Document, spread: designcraft_doc::SpreadRef, p: Point, tol: f64) -> Option<&Item> {
    let mut items: Vec<&std::sync::Arc<Item>> = doc.spread(spread)?.items.iter().collect();
    items.sort_by_key(|it| doc.layer_rank(it.layer));
    items
        .into_iter()
        .rev()
        .find(|it| !it.hidden && doc.layer(it.layer).is_none_or(|l| l.visible) && hits(doc, it, it.xf, p, tol))
        .map(|it| it.as_ref())
}

/// Whether a drop at `p` (spread space) is on `it`, whose own space maps to the spread through `to_spread`: what a
/// click there would hit, or its visible stroke, which reaches further where the stroke lies outside the outline or a
/// miter join rounds a corner.
fn hits(doc: &designcraft_doc::Document, it: &Item, to_spread: designcraft_geom::Affine, p: Point, tol: f64) -> bool {
    use designcraft_geom::hit::distance_to_outline;
    let q = to_spread.inverse() * p;
    // The tolerance is measured on screen, so it is `tol` in the spread and fewer units in a scaled object's own space.
    let scale = to_spread.determinant().abs().sqrt().max(1e-9);
    designcraft_doc::edit_hit(it, q, tol / scale) || on_stroke(doc, it, q) || distance_to_outline(&(to_spread * it.path.to_bezpath()), p) <= tol
}

/// Whether `q` (the item's own space) is on `it`'s visible stroke: the band the renderer paints, with the stroke's type,
/// caps, joins and dash pattern, cut to the inside or the outside of the outline by its alignment.
fn on_stroke(doc: &designcraft_doc::Document, it: &Item, q: Point) -> bool {
    use designcraft_doc::{Cap, Join, StrokeAlign, StrokeType};
    use designcraft_geom::hit::fill_contains;
    use designcraft_geom::kurbo;
    let (bp, st) = (it.path.to_bezpath(), &it.stroke);
    if st.is_none() || st.weight <= 0.0 {
        return false;
    }
    let closed = it.path.is_closed();
    let kind = doc.stroke_kind(&st.kind);
    // Stripes, wavy and hash strokes are filled outlines along the centre line, whatever their alignment.
    if let Some(region) = kind.outline(&bp, st.weight, 0.0) {
        return fill_contains(&region, designcraft_geom::FillRule::NonZero, q);
    }
    let mut stroke = kurbo::Stroke::new(st.weight)
        .with_caps(match st.cap {
            Cap::Butt => kurbo::Cap::Butt,
            Cap::Round => kurbo::Cap::Round,
            Cap::Projecting => kurbo::Cap::Square,
        })
        .with_join(match st.join {
            Join::Miter => kurbo::Join::Miter,
            Join::Round => kurbo::Join::Round,
            Join::Bevel => kurbo::Join::Bevel,
        })
        .with_miter_limit(st.miter_limit);
    let length = designcraft_doc::path_length_bound(&bp);
    match &kind {
        StrokeType::Dashed { .. } => {
            if let Some(p) = kind.dashes(st.weight).filter(|p| StrokeType::expandable_dashes(p, length)) {
                stroke = stroke.with_dashes(0.0, p);
            }
        }
        StrokeType::Dotted if StrokeType::expandable_dashes(&[0.0, st.weight * 2.0], length) => {
            stroke = stroke.with_dashes(0.0, vec![0.0, st.weight * 2.0]);
        }
        _ => {}
    }
    // An inside or outside stroke on a closed path is a double-width band cut to that side of the outline.
    let cut = match (st.align, closed) {
        (StrokeAlign::Inside, true) => Some(true),
        (StrokeAlign::Outside, true) => Some(false),
        _ => None,
    };
    let band = match cut {
        Some(_) => kurbo::Stroke { width: st.weight * 2.0, ..stroke },
        None => stroke,
    };
    let region = kurbo::stroke(bp.iter(), &band, &kurbo::StrokeOpts::default(), 0.05);
    fill_contains(&region, designcraft_geom::FillRule::NonZero, q)
        && cut.is_none_or(|inside| inside == fill_contains(&bp, designcraft_geom::FillRule::NonZero, q))
}

/// Whether `p` (spread space) is on `it`'s edge: on its visible stroke, or within `tol` of its outline, as the screen
/// shows it. An open path has only its stroke to colour; a group, whose members carry the outlines, takes the
/// swatch as its fill.
fn on_edge(doc: &designcraft_doc::Document, it: &Item, to_spread: designcraft_geom::Affine, p: Point, tol: f64) -> bool {
    if matches!(it.content, Content::Group { .. }) && !it.has_nested_items() {
        return false;
    }
    if !it.path.is_closed() {
        return true;
    }
    on_stroke(doc, it, to_spread.inverse() * p) || designcraft_geom::hit::distance_to_outline(&(to_spread * it.path.to_bezpath()), p) <= tol
}

/// The canvas as a target of swatches dragged from the Swatches panel.
struct SwatchTarget<'a> {
    app: &'a DesignApp,
    rect: Rect,
    area: Rect,
}

impl DropTarget<SwatchDrag> for SwatchTarget<'_> {
    type Drop = (String, Landing);

    fn accept(&self, payload: &SwatchDrag, at: Pos2, _: DropOperation) -> Option<Self::Drop> {
        landing(self.app, self.rect, self.area, at).map(|landing| (payload.0.clone(), landing))
    }

    fn mark(&self, drop: &Self::Drop) -> DropMark {
        DropMark::Into(drop.1.mark)
    }
}

/// Takes a swatch dropped on the canvas this pass and applies it to the object under it: `rect` is the view rect, `area`
/// the screen area the canvas shows.
pub(crate) fn take(app: &mut DesignApp, ui: &egui::Ui, rect: Rect, area: Rect) {
    let owner = egui::Id::unique(("canvas swatch drop", app.pane));
    let zone = DropZone::new(ui.layer_id(), area);
    let Some((swatch, at)) = zone_target::<SwatchDrag, _>(ui, owner, zone, &SwatchTarget { app, rect, area }) else { return };
    crate::panels::remember_swatch(app, &swatch);
    let _ = app.run(if at.stroke { "object.stroke" } else { "object.fill" }, json!({"ids": [at.id.0], "swatch": swatch}));
}
