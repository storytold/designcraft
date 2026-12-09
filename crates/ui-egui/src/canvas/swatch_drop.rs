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
    let layout = CanvasLayout::new(&st.doc, st.editing_parents);
    let (spread, sp) = layout.spread_at(xf.to_canvas(at))?;
    let tol = EDGE_PX / v.zoom.max(1e-6);
    let id = match spread {
        designcraft_doc::SpreadRef::Doc(si) => st.doc.hit_item(si, sp, tol)?,
        designcraft_doc::SpreadRef::Parent(_) => st.doc.hit_parent_item(spread, sp, tol)?,
    };
    // A group is coloured through the member under the pointer, as its own fill and stroke never show.
    let (mut it, mut p, mut parent) = (st.doc.item(id)?, sp, designcraft_geom::Affine::IDENTITY);
    while it.is_group() && !it.has_nested_items() {
        let inner = it.xf.inverse() * p;
        let Some(member) = it.children().iter().rev().find(|c| !c.hidden && designcraft_doc::edit_hit(c, inner, tol)) else { break };
        parent *= it.xf;
        (it, p) = (member.as_ref(), inner);
    }
    if it.locked || st.doc.item(id).is_some_and(|top| top.locked) {
        return None;
    }
    let mark = xf.rect((layout.xf(spread) * parent).transform_rect_bbox(it.bounds()));
    Some(Landing { id: it.id, stroke: on_edge(it, p, tol), mark })
}

/// Whether `p` (in the space `it` sits in) is on `it`'s edge: within `tol` of its outline, beside half its stroke. An
/// open path has only its stroke to colour; a group, whose members carry the outlines, takes the swatch as its fill.
fn on_edge(it: &Item, p: Point, tol: f64) -> bool {
    if matches!(it.content, Content::Group { .. }) && !it.has_nested_items() {
        return false;
    }
    if !it.path.is_closed() {
        return true;
    }
    let inner = it.xf.inverse() * p;
    designcraft_geom::hit::distance_to_outline(&it.path.to_bezpath(), inner) <= it.stroke.weight.max(1.0) / 2.0 + tol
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
