//! The preview beside the Print and Export PDF settings: a sheet of the PDF the draft would write, drawn by
//! `file.outputPreview`.

use super::Dialog;
use crate::DesignApp;
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::layout_components::Row;
use egui::Ui;
use serde_json::{Value, json};

/// The draft's field for the sheet shown (from 1). It is not an export setting.
pub(super) const SHEET: &str = "previewSheet";
/// The widths of the settings and of the preview beside them, in points.
const SETTINGS_WIDTH: f32 = 300.0;
const PREVIEW_WIDTH: f32 = 300.0;
const PREVIEW_HEIGHT: f32 = 360.0;
/// The space left around the sheet inside the preview's well.
const MARGIN: f32 = 12.0;

/// The sheet last drawn, kept until the document or the settings change.
#[derive(Clone)]
struct Shown {
    key: String,
    drawn: Result<(egui::TextureHandle, u64), String>,
}

/// `settings` with the preview of `params` beside them, or under them where the dialog is narrow.
pub(super) fn beside(
    app: &mut DesignApp,
    ui: &mut Ui,
    d: &mut Dialog,
    params: fn(&Dialog) -> Value,
    settings: impl FnOnce(&mut DesignApp, &mut Ui, &mut Dialog),
) {
    // The window decides, not the dialog: the dialog is as wide as what is drawn here.
    if ui.ctx().content_rect().width() * 0.8 < SETTINGS_WIDTH + PREVIEW_WIDTH {
        settings(app, ui, d);
        preview(app, ui, d, params(d));
        return;
    }
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(SETTINGS_WIDTH);
            settings(app, ui, d);
        });
        ui.vertical(|ui| {
            ui.set_width(PREVIEW_WIDTH);
            preview(app, ui, d, params(d));
        });
    });
}

fn preview(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, mut params: Value) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let Some((uid, revision)) = app.session.active().map(|st| (st.uid, st.revision)) else { return };
    let sheet = d.fields.get(SHEET).and_then(Value::as_u64).unwrap_or(1).max(1);
    params["sheet"] = json!(sheet);
    // Pixels for a sharp image at the window's scale.
    params["maxSide"] = json!((PREVIEW_HEIGHT * ui.ctx().pixels_per_point()).round() as u64);
    let key = format!("{uid} {revision} {params}");
    let id = egui::Id::unique("designcraft-output-preview");
    let held = ui.ctx().data(|data| data.get_temp::<Shown>(id)).filter(|shown| shown.key == key);
    let shown = held.unwrap_or_else(|| {
        let drawn = draw(app, ui.ctx(), &params);
        let shown = Shown { key, drawn };
        ui.ctx().data_mut(|data| data.insert_temp(id, shown.clone()));
        shown
    });
    ui.vertical_centered(|ui| match shown.drawn {
        Ok((texture, sheets)) => {
            let caption = tr("Sheet {sheet} of {count}").replace("{sheet}", &sheet.to_string()).replace("{count}", &sheets.to_string());
            let size = texture.size_vec2();
            let scale = ((PREVIEW_WIDTH - 2.0 * MARGIN) / size.x.max(1.0)).min((PREVIEW_HEIGHT - 2.0 * MARGIN) / size.y.max(1.0));
            // A well of one size, so the dialog holds still between pages and spreads.
            let (well, _) = ui.allocate_exact_size(egui::vec2(PREVIEW_WIDTH, PREVIEW_HEIGHT), egui::Sense::hover());
            ui.painter().rect_filled(well, ui.visuals().widgets.noninteractive.corner_radius, ui.visuals().extreme_bg_color);
            let image = egui::Image::new((texture.id(), size * scale)).alt_text(format!("{}: {caption}", tr("Preview")));
            ui.put(egui::Rect::from_center_size(well.center(), size * scale), image);
            ui.add_space(MARGIN / 2.0);
            ui.label(&caption);
            let mut next = sheet;
            Row::new().id_salt("preview_buttons").show(ui, |ui, _| {
                if Button::new(tr("Previous Sheet")).id_salt("preview_previous").enabled(sheet > 1).show(ui).clicked() {
                    next = sheet - 1;
                }
                if Button::new(tr("Next Sheet")).id_salt("preview_next").enabled(sheet < sheets).show(ui).clicked() {
                    next = sheet.saturating_add(1);
                }
            });
            if next != sheet {
                d.fields.insert(SHEET.into(), json!(next));
                ui.ctx().request_repaint();
            }
        }
        Err(e) => {
            ui.label(tr("No preview"));
            ui.label(e);
            // A shorter page range can leave the sheet shown past the end.
            if sheet > 1 {
                d.fields.remove(SHEET);
                ui.ctx().request_repaint();
            }
        }
    });
}

fn draw(app: &mut DesignApp, ctx: &egui::Context, params: &Value) -> Result<(egui::TextureHandle, u64), String> {
    let r = app.session.execute("file.outputPreview", params).map_err(|e| e.to_string())?;
    let png = designcraft_engine::cmd::base64_decode(r["base64"].as_str().unwrap_or_default());
    let image = image::load_from_memory(&png).map_err(|e| e.to_string())?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    let texture = crate::widgets::load_texture(ctx, "output_preview", image, egui::TextureOptions::LINEAR);
    Ok((texture, r["sheets"].as_u64().unwrap_or(1)))
}
