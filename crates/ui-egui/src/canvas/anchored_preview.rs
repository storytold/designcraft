use std::sync::Arc;

use super::render::{screen_options, screen_post};
use super::{Affine, CanvasLayout, Color32, DesignApp, Document, Overlay, Rect, ScreenMode, Xf};

#[derive(Clone, PartialEq)]
struct Key {
    document: u64,
    revision: u64,
    images: u64,
    view: Affine,
    size: (u32, u32),
    graphic: Overlay,
    preview: bool,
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
    let preview = app.ui.screen_mode != ScreenMode::Normal;
    let Some((overlay, anchor, area, item)) = overlays.iter().find_map(|overlay| match overlay {
        Overlay::AnchoredResize { anchor, from, to, content, area } if !preview => {
            Some((overlay, anchor, area, app.session.anchored_resize_preview(*anchor, *from, *to, *content)?))
        }
        Overlay::AnchoredImageMove { anchor, delta, area } => Some((overlay, anchor, area, app.session.anchored_move_preview(*anchor, *delta)?)),
        _ => None,
    }) else {
        return;
    };
    let Some(original) = doc.story(anchor.story).and_then(|story| story.objects.get(anchor.index)).map(|object| &object.item) else { return };
    let outset = designcraft_render::effect_outset(original).max(designcraft_render::effect_outset(&item));
    let rect = xf.rect(area.inflate(outset + 2.0, outset + 2.0)).intersect(painter.clip_rect());
    if !rect.is_positive() || !rect.is_finite() {
        return;
    }
    // A bounded raster is enough for the live crop. The ordinary full-resolution canvas takes
    // over on release, after the new geometry is composed.
    let scale = (640.0 / f64::from(rect.width().max(rect.height()))).min(f64::from(painter.ctx().pixels_per_point()));
    let size = ((f64::from(rect.width()) * scale).ceil() as u32, (f64::from(rect.height()) * scale).ceil() as u32);
    let view = xf.affine(scale, rect.min);
    let Some(state) = app.session.active() else { return };
    let key = Key {
        document: state.uid,
        revision: state.revision,
        images: designcraft_render::images::generation(),
        view,
        size,
        graphic: overlay.clone(),
        preview,
    };
    let ctx = painter.ctx();
    let cache_id = egui::Id::unique(("anchored-resize-preview", app.pane, key.document));
    let cached = ctx.data(|data| data.get_temp::<(Key, egui::TextureHandle)>(cache_id));
    let texture = if let Some((_, texture)) = cached.as_ref().filter(|(old, _)| old == &key) {
        texture.clone()
    } else {
        let placed: Vec<_> = layout.slots.iter().map(|slot| designcraft_render::Placed { spread: slot.spread, xf: slot.xf }).collect();
        let mut options = screen_options(app, layout, preview, scale);
        options.background = Some(background.to_array());
        options.anchored_preview = Some(Arc::new(item));
        let mut image = app.canvas.patcher.render(doc, &app.session.cache, &placed, size, view, &options);
        screen_post(app, &mut image);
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
