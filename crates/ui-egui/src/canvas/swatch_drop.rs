//! A swatch dragged from the Swatches panel onto an object colours that object, as in InDesign: let go over its edge and
//! the swatch becomes its stroke, anywhere else inside it its fill. One command, so one undo step. A drop over no
//! object, or over a locked one, changes nothing, and the selection stays as it was.

use std::sync::Arc;

use craft_ui_widgets::contract::DropOperation;
use craft_ui_widgets::runtime::drag::{DropMark, DropTarget, DropZone, zone_target};
use craft_ui_widgets::runtime::env::Label;
use designcraft_doc::{Content, Item, ItemId};
use designcraft_geom::Point;
use designcraft_tools::CanvasLayout;
use egui::{Pos2, Rect};
use serde_json::json;

use super::{ScreenMode, Xf};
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
/// view rect the canvas maps through, `area` the part of the screen it shows: `rect` is `area` with its sides swapped
/// for a quarter turn of the view, and the same as it otherwise.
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
    // Preview, Bleed and Slug draw only what prints.
    let probe = Probe { doc, p: sp, tol, printing: app.ui.screen_mode != ScreenMode::Normal };
    // The object in front under the pointer, locked or not: a drop on a locked object is refused, never handed to the
    // object behind it.
    let front = front_item(&probe, spread)?;
    // A group is coloured through the member under the pointer, as its own fill and stroke never show. A locked group
    // on the way locks what it holds, and a group whose only member there is hidden takes nothing.
    let (mut it, mut parent, mut locked) = (front, designcraft_geom::Affine::IDENTITY, front.locked);
    while it.is_group() && !it.has_nested_items() {
        let group = parent * it.xf;
        // Only the children the canvas draws: a multi-state object's inactive states take no drop.
        let member = it.shown_children().filter(|c| probe.child_shown(c) && hits(&probe, c, group * c.xf)).last()?;
        parent = group;
        it = member.as_ref();
        locked |= it.locked || doc.layer(it.layer).is_some_and(|l| l.locked);
    }
    if locked || doc.layer(front.layer).is_some_and(|l| l.locked) {
        return None;
    }
    let to_spread = parent * it.xf;
    // The box of the object's path as the screen shows it, kept to the canvas: the mark is painted above every panel.
    let full = layout.xf(spread) * to_spread;
    let mark = xf.rect(it.path.transformed(full).bounds().unwrap_or(designcraft_geom::Rect::ZERO)).intersect(area);
    Some(Landing { id: it.id, stroke: on_edge(&probe, it, to_spread), mark })
}

/// What a drop at `p` (spread space) is tested against: the document, the edge tolerance in spread points, and whether
/// the screen shows only what prints.
struct Probe<'a> {
    doc: &'a designcraft_doc::Document,
    p: Point,
    tol: f64,
    printing: bool,
}

impl Probe<'_> {
    /// Whether the canvas draws the member `c` of a group (its own layer isn't looked at: a group paints its members).
    fn child_shown(&self, c: &Item) -> bool {
        !c.hidden && !(self.printing && c.nonprinting)
    }

    /// Whether the canvas draws the top-level item `it`.
    fn shown(&self, it: &Item) -> bool {
        let layer = self.doc.layer(it.layer);
        !it.hidden && layer.is_none_or(|l| l.visible) && !(self.printing && (it.nonprinting || layer.is_some_and(|l| !l.printable)))
    }
}

/// The frontmost shown object on spread `spread` under the probe's point, whether or not it or its layer is locked:
/// what a click there would hit, or an object whose visible stroke reaches it past that.
fn front_item<'a>(probe: &Probe<'a>, spread: designcraft_doc::SpreadRef) -> Option<&'a Item> {
    let doc = probe.doc;
    let mut items: Vec<&std::sync::Arc<Item>> = doc.spread(spread)?.items.iter().collect();
    items.sort_by_key(|it| doc.layer_rank(it.layer));
    items.into_iter().rev().find(|it| probe.shown(it) && hits(probe, it, it.xf)).map(|it| it.as_ref())
}

/// Whether the drop is on `it`, whose own space maps to the spread through `to_spread`: on its painted area (the inside
/// of a closed path, or of any path whose fill shows), on its visible stroke, or within the edge tolerance of the stroke
/// or of the outline. Unlike a click, a drop is refused where nothing is painted, even within the stroke's reach.
fn hits(probe: &Probe, it: &Item, to_spread: designcraft_geom::Affine) -> bool {
    use designcraft_geom::hit::{distance_to_outline, fill_contains};
    let (doc, p, tol) = (probe.doc, probe.p, probe.tol);
    // A group is hit through the members the canvas shows, each by its own painted stroke and at its own scale: a hidden
    // member doesn't block what is behind the group, and a member's outside stroke reaches as far as it does alone.
    if it.is_group() && !it.has_nested_items() {
        return it.shown_children().filter(|c| probe.child_shown(c)).any(|c| hits(probe, c, to_spread * c.xf));
    }
    // Most objects are nowhere near the pointer: leave them before expanding any outline, by the box the renderer culls
    // with (the path's box grown by the stroke's reach).
    let [a, b, c, d, ..] = to_spread.as_coeffs();
    let stretch = (a * a + b * b + c * c + d * d).sqrt();
    // A miter join's tip reaches half the weight times the miter limit past a corner, and an inside or outside stroke on
    // a closed path is painted from a band twice as wide.
    let st = &it.stroke;
    let band = if it.path.is_closed() && matches!(st.align, designcraft_doc::StrokeAlign::Inside | designcraft_doc::StrokeAlign::Outside) {
        2.0
    } else {
        1.0
    };
    let miter = if st.join == designcraft_doc::Join::Miter { st.weight.max(0.0) * st.miter_limit.max(1.0) / 2.0 * band } else { 0.0 };
    let reach = st.extent().max(miter) * stretch + tol;
    let bounds = to_spread.transform_rect_bbox(it.inner_bounds()).inflate(reach, reach);
    if p.x < bounds.x0 || p.x > bounds.x1 || p.y < bounds.y0 || p.y > bounds.y1 {
        return false;
    }
    let path = designcraft_render::stroked_path(it);
    let q = to_spread.inverse() * p;
    let area = it.path.is_closed() || !it.fill.is_none() && fill_painted(doc, it);
    area && fill_contains(&closed_subpaths(&path), designcraft_geom::FillRule::NonZero, q)
        || on_stroke(doc, it, &path, to_spread, p, tol)
        || distance_to_outline(&(to_spread * path), p) <= tol
}

/// `path` with every open subpath closed, as the renderer fills it: the winding rule adds a closing segment only for an
/// explicit close.
fn closed_subpaths(path: &designcraft_geom::BezPath) -> designcraft_geom::BezPath {
    use designcraft_geom::PathEl;
    let mut out = designcraft_geom::BezPath::new();
    let mut open = false;
    for el in path.elements() {
        match el {
            PathEl::MoveTo(_) => {
                if open {
                    out.close_path();
                }
                open = false;
            }
            PathEl::ClosePath => open = false,
            _ => open = true,
        }
        out.push(*el);
    }
    if open {
        out.close_path();
    }
    out
}

/// Whether the renderer paints `it`'s fill: its swatch resolves to a colour or a gradient.
fn fill_painted(doc: &designcraft_doc::Document, it: &Item) -> bool {
    doc.resolve_color(&it.fill.swatch, it.fill.tint).is_some()
        || designcraft_color::swatch::resolve_gradient(&doc.swatches, &it.fill.swatch).is_some()
}

/// Whether `p` (spread space) is on `it`'s visible stroke, or within `tol` of its edge: the bands the renderer paints,
/// with the stroke's type, caps, joins, dash pattern, gap colour and alignment, its corners and its arrowheads. `path`
/// is the path the renderer strokes, in the item's own space.
fn on_stroke(
    doc: &designcraft_doc::Document,
    it: &Item,
    path: &designcraft_geom::BezPath,
    to_spread: designcraft_geom::Affine,
    p: Point,
    tol: f64,
) -> bool {
    use designcraft_geom::hit::{distance_to_outline, fill_contains};
    let bands = designcraft_render::stroke_bands(doc, it);
    if bands.is_empty() {
        return false;
    }
    let q = to_spread.inverse() * p;
    let inside = fill_contains(path, designcraft_geom::FillRule::NonZero, q);
    bands.iter().any(|band| {
        band.side.is_none_or(|side| side == inside)
            && (fill_contains(&band.region, designcraft_geom::FillRule::NonZero, q)
                || distance_to_outline(&(to_spread * band.region.clone()), p) <= tol)
    })
}

/// Whether the drop is on `it`'s edge: on its visible stroke, or within the edge tolerance of it or of its outline, as
/// the screen shows it. An open path has only its stroke to colour; a group, whose members carry the outlines, takes
/// the swatch as its fill.
fn on_edge(probe: &Probe, it: &Item, to_spread: designcraft_geom::Affine) -> bool {
    if matches!(it.content, Content::Group { .. }) && !it.has_nested_items() {
        return false;
    }
    if !it.path.is_closed() {
        return true;
    }
    let path = designcraft_render::stroked_path(it);
    on_stroke(probe.doc, it, &path, to_spread, probe.p, probe.tol)
        || designcraft_geom::hit::distance_to_outline(&(to_spread * path), probe.p) <= probe.tol
}

/// The canvas as a target of swatches dragged from the Swatches panel.
struct SwatchTarget<'a> {
    app: &'a DesignApp,
    rect: Rect,
    area: Rect,
    /// The interface language, for the mark's name.
    lang: &'a str,
}

impl DropTarget<SwatchDrag> for SwatchTarget<'_> {
    type Drop = (String, Landing);

    fn accept(&self, payload: &SwatchDrag, at: Pos2, _: DropOperation) -> Option<Self::Drop> {
        landing(self.app, self.rect, self.area, at).map(|landing| (payload.0.clone(), landing))
    }

    fn mark(&self, drop: &Self::Drop) -> DropMark {
        DropMark::Into(drop.1.mark)
    }

    /// The mark as a read-only node: which object the drop would colour, and whether its fill or its stroke.
    fn mark_node(&self, drop: &Self::Drop) -> Option<(Arc<str>, Label)> {
        let (what, name) = if drop.1.stroke { ("stroke", "Swatch drop: stroke") } else { ("fill", "Swatch drop: fill") };
        Some((format!("canvas-swatch-drop-{}-{what}", drop.1.id.0).into(), Label::from(crate::i18n::tr(self.lang, name).to_owned())))
    }
}

/// Takes a swatch dropped on the canvas this pass and applies it to the object under it: `rect` is the view rect, `area`
/// the screen area the canvas shows.
pub(crate) fn take(app: &mut DesignApp, ui: &egui::Ui, rect: Rect, area: Rect) {
    let owner = egui::Id::unique(("canvas swatch drop", app.pane));
    let zone = DropZone::new(ui.layer_id(), area);
    let lang = app.ui.language.clone();
    let Some((swatch, at)) = zone_target::<SwatchDrag, _>(ui, owner, zone, &SwatchTarget { app, rect, area, lang: &lang }) else { return };
    crate::panels::remember_swatch(app, &swatch);
    if !at.stroke {
        let _ = app.run("object.fill", json!({"ids": [at.id.0], "swatch": swatch}));
        return;
    }
    // A stroke dropped on gets its full tint, as a fill does, and a weight when it has none to show the colour with.
    let mut params = json!({"ids": [at.id.0], "swatch": swatch, "tint": 1});
    if app.session.doc().ok().and_then(|d| d.doc.item(at.id)).is_some_and(|it| it.stroke.weight <= 0.0) {
        params["weight"] = json!(designcraft_doc::Stroke::default().weight);
    }
    let _ = app.run("object.stroke", params);
}
