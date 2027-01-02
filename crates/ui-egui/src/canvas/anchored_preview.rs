use std::sync::Arc;

use super::render::{DisplayKey, display_key, screen_options};
use super::{Affine, CanvasLayout, Color32, DesignApp, Document, Overlay, Rect, Xf};

#[derive(Clone, PartialEq)]
struct Key {
    document: u64,
    revision: u64,
    pasteboard_revision: u64,
    images: u64,
    links: u64,
    color_management: u64,
    display: DisplayKey,
    scale_strokes: bool,
    background: Color32,
    view: Affine,
    size: (u32, u32),
    graphic: Overlay,
}

/// Repaint the part of the canvas the dragged graphic occupies. Composition and the normal
/// canvas texture stay in place, so moving a corner never reflows text or dirties the document.
pub(super) fn paint(
    app: &mut DesignApp,
    painter: &egui::Painter,
    xf: &Xf,
    doc: &Arc<Document>,
    layout: &CanvasLayout,
    overlays: &[Overlay],
    background: Color32,
) {
    let Some(overlay @ Overlay::AnchoredResize { anchor, from, to, content, area }) =
        overlays.iter().find(|overlay| matches!(overlay, Overlay::AnchoredResize { .. }))
    else {
        return;
    };
    let Some(original) = anchor.object(doc).map(|object| &object.item) else { return };
    let Some(item) = app.session.anchored_resize_preview(*anchor, *from, *to, *content) else { return };
    let Some(placed) = designcraft_tools::anchored::selected(doc, &app.session.cache, layout, Some(*anchor)) else { return };
    let bounds = area
        .union(designcraft_render::preview_item_bounds(doc, original, placed.parent_to_canvas))
        .union(designcraft_render::preview_item_bounds(doc, &item, placed.parent_to_canvas));
    let Some(slot) = layout.slot(placed.spread) else { return };
    let bounds = designcraft_render::preview_host_bounds(doc, placed.frame, slot.xf, bounds);
    let rect = xf.rect(bounds.inflate(2.0, 2.0)).intersect(painter.clip_rect());
    if !rect.is_positive() || !rect.is_finite() {
        return;
    }
    // A bounded raster is enough for the live crop. The ordinary full-resolution canvas takes
    // over on release, after the new geometry is composed.
    let scale = (640.0 / f64::from(rect.width().max(rect.height()))).min(1.0);
    let size = ((f64::from(rect.width()) * scale).ceil() as u32, (f64::from(rect.height()) * scale).ceil() as u32);
    let view = xf.affine(scale, rect.min);
    let Some(state) = app.session.active() else { return };
    let key = Key {
        document: state.uid,
        revision: state.revision,
        pasteboard_revision: state.pasteboard_revision,
        images: designcraft_render::images::generation(),
        links: designcraft_doc::asset_data::link_generation(),
        color_management: designcraft_color::cms::generation(),
        display: display_key(app),
        scale_strokes: app.session.prefs.scale_strokes,
        background,
        view,
        size,
        graphic: overlay.clone(),
    };
    let ctx = painter.ctx();
    let cache_id = egui::Id::unique(("anchored-resize-preview", ctx.viewport_id(), app.pane));
    let cached = ctx.data(|data| data.get_temp::<(Key, egui::TextureHandle)>(cache_id));
    let texture = if let Some((_, texture)) = cached.as_ref().filter(|(old, _)| old == &key) {
        texture.clone()
    } else {
        let spreads: Vec<_> = layout.slots.iter().map(|slot| designcraft_render::Placed { spread: slot.spread, xf: slot.xf }).collect();
        let mut options = screen_options(app, layout, false, scale);
        options.background = Some(background.to_array());
        options.anchored_preview = Some((placed.frame, Arc::new(item)));
        let image = app.canvas.patcher.render(doc, &app.session.cache, &spreads, size, view, &options);
        let pixels = egui::ColorImage::from_rgba_premultiplied([image.width as usize, image.height as usize], &image.pixels);
        let texture = match cached {
            Some((_, mut texture)) => {
                texture.set(pixels, egui::TextureOptions::LINEAR);
                texture
            }
            None => ctx.load_texture("anchored-resize-preview", pixels, egui::TextureOptions::LINEAR),
        };
        ctx.data_mut(|data| data.insert_temp(cache_id, (key, texture.clone())));
        texture
    };
    painter.image(texture.id(), rect, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
}
