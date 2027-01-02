//! Link badges: a small mark at the top-left corner of a graphic frame whose linked file changed
//! (an amber triangle with `!`) or is missing (a red octagon with `?`), as the reference app marks
//! them. Clicking a modified badge updates the graphic (one undo step); clicking a missing one
//! asks for the file to relink to, as the Links panel's Relink… does (its start folder, and the
//! other missing graphics beside the new file with Search for Missing Links in the Chosen Folder
//! on). The badge stays the same size on screen at any zoom.
//!
//! They show with the frame edges and View › Extras › Show Link Badge (hiding either hides them)
//! and not in the preview screen modes, exports or prints: they are drawn over the canvas, never rendered into
//! the page. What they show comes from [`crate::link_watch`], so drawing them reads no file.

use crate::link_watch::LinkState;
use designcraft_doc::{Content, Item};
use egui::{Align2, Pos2, Rect, Shape, Stroke, pos2, vec2};

use super::{Affine, DesignApp, Tokens, Xf};

/// The badge's side, in points on screen.
pub const SIZE: f32 = 16.0;
/// How far inside the frame's top-left corner it sits. It starts to the right of the corner
/// handle's hit square (the selection tool's 6.5 px), so a press on that handle still resizes.
const INSET: egui::Vec2 = egui::vec2(7.0, 3.0);

/// A badge on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Badge {
    pub rect: Rect,
    pub asset: u64,
    pub state: LinkState,
}

/// The badges the canvas shows now, in drawing order (the frontmost last).
pub(crate) fn badges(app: &DesignApp, xf: &Xf, screen: Rect) -> Vec<Badge> {
    let mut out = Vec::new();
    if !app.ui.frame_edges || !app.ui.link_badge || app.ui.screen_mode != crate::ScreenMode::Normal {
        return out;
    }
    let Some(st) = app.session.active() else { return out };
    let w = &app.link_watch;
    // Most frames: nothing to mark, nothing to walk.
    if !w.flagged(st.uid) {
        return out;
    }
    let doc = &st.doc;
    // The layout the canvas paints with, so each spread sits where its own pasteboard puts it.
    let layout = st.canvas_layout();
    for slot in &layout.slots {
        let Some(sp) = doc.spread(slot.spread) else { continue };
        let mut state = |asset| w.state(st.uid, asset);
        let pasteboard = xf.rect(slot.pasteboard);
        let mut found = Vec::new();
        // Parent items shown on the pages (not those a page overrides), as the frame edges find them.
        for (pi, page) in sp.pages.iter().enumerate() {
            let overridden = doc.overridden_parent_items(slot.spread, pi);
            for (ppi, ppg) in doc.shown_parent_pages(slot.spread, pi) {
                let Some(parent) = doc.parents.get(ppi) else { continue };
                let Some(ppage) = parent.pages.get(ppg) else { continue };
                let dx = page.x - ppage.x;
                for it in &parent.items {
                    if (parent.pages.len() > 1 && parent.page_at_x(it.bounds().center().x) != Some(ppg)) || overridden.contains(&it.id) {
                        continue;
                    }
                    collect(doc, it, slot.xf * Affine::translate((dx, 0.0)), xf, screen, &mut state, &mut found);
                }
            }
        }
        for it in &sp.items {
            collect(doc, it, slot.xf, xf, screen, &mut state, &mut found);
        }
        // The canvas clips a spread's drawing to its pasteboard: a badge whose centre is outside it
        // is hidden there and must not take clicks over a neighbouring spread.
        out.extend(found.into_iter().filter(|b| pasteboard.contains(b.rect.center())));
    }
    out
}

fn collect(
    doc: &designcraft_doc::Document,
    it: &Item,
    a: Affine,
    xf: &Xf,
    screen: Rect,
    state: &mut impl FnMut(u64) -> Option<LinkState>,
    out: &mut Vec<Badge>,
) {
    if it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return;
    }
    match &it.content {
        Content::Group { .. } => {
            for c in it.shown_children() {
                collect(doc, c, a * it.xf, xf, screen, state, out);
            }
        }
        Content::Graphic(g) => {
            let Some(s) = state(g.asset.0).filter(|s| matches!(s, LinkState::Modified | LinkState::Missing)) else { return };
            let frame = xf.rect((a * it.xf).transform_rect_bbox(it.inner_bounds()));
            if !frame.is_finite() || !frame.intersects(screen) {
                return;
            }
            let rect = Rect::from_min_size(frame.min + INSET, vec2(SIZE, SIZE));
            out.push(Badge { rect, asset: g.asset.0, state: s });
        }
        _ => {}
    }
}

/// The frontmost badge at screen point `p`.
pub(crate) fn badge_at(app: &DesignApp, xf: &Xf, screen: Rect, p: Pos2) -> Option<Badge> {
    badges(app, xf, screen).into_iter().rev().find(|b| b.rect.contains(p))
}

/// The badge under the pointer at `p`, with no button down and no menu open: shows a pointing hand and what a click
/// does. Returns whether there is one.
pub(super) fn hover(app: &DesignApp, ui: &egui::Ui, resp: &egui::Response, xf: &Xf, screen: Rect, p: Pos2) -> bool {
    if ui.input(|i| i.pointer.any_down()) || super::context_menu_open(ui.ctx()) {
        return false;
    }
    let Some(b) = badge_at(app, xf, screen, p) else { return false };
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    resp.clone().on_hover_text_at_pointer(crate::i18n::tr(&app.ui.language, tip(b.state)));
    true
}

/// Draws the badges.
pub(super) fn draw(app: &DesignApp, painter: &egui::Painter, xf: &Xf, screen: Rect, t: &Tokens) {
    for b in badges(app, xf, screen) {
        paint(painter, b, t);
    }
}

/// One badge, drawn in code.
pub(crate) fn paint(painter: &egui::Painter, b: Badge, t: &Tokens) {
    let r = b.rect;
    let c = r.center();
    let glyph = egui::TextStyle::Body.resolve(&painter.ctx().global_style());
    let edge = Stroke::new(1.0, t.link_badge_edge);
    match b.state {
        LinkState::Modified => {
            let tri = vec![pos2(c.x, r.min.y + 1.0), pos2(r.max.x - 0.5, r.max.y - 1.5), pos2(r.min.x + 0.5, r.max.y - 1.5)];
            painter.add(Shape::convex_polygon(tri, t.link_modified, edge));
            painter.text(pos2(c.x, c.y + 2.0), Align2::CENTER_CENTER, "!", glyph, t.link_modified_ink);
        }
        _ => {
            // A stop sign: an octagon with flat top and sides.
            let r8 = SIZE / 2.0 - 0.5;
            let octagon = (0..8)
                .map(|k| {
                    let a = std::f32::consts::FRAC_PI_8 + k as f32 * std::f32::consts::FRAC_PI_4;
                    pos2(c.x + r8 * a.cos(), c.y + r8 * a.sin())
                })
                .collect();
            painter.add(Shape::convex_polygon(octagon, t.link_missing, edge));
            painter.text(c, Align2::CENTER_CENTER, "?", glyph, t.link_missing_ink);
        }
    }
}

/// The hover tooltips (translated where they are shown).
pub(crate) const TIP_MODIFIED: &str = "The linked file was changed. Click to update it.";
pub(crate) const TIP_MISSING: &str = "The linked file is missing. Click to relink it.";

/// The hover tooltip's text.
pub(crate) fn tip(state: LinkState) -> &'static str {
    match state {
        LinkState::Modified => TIP_MODIFIED,
        _ => TIP_MISSING,
    }
}

/// A badge was clicked: update a modified graphic, relink a missing one.
pub(crate) fn activate(app: &mut DesignApp, b: Badge) {
    match b.state {
        LinkState::Modified => {
            crate::link_watch::update_one(app, b.asset);
        }
        // As the Links panel's Relink…: the start folder, the remembered pick and the search beside the new file.
        LinkState::Missing => crate::panels::properties::relink_link(app, b.asset, false),
        _ => {}
    }
}
