//! The colour label of a page or a parent: a bar under its thumbnail.

use designcraft_doc::PageLabel;
use egui::{Color32, Rect, Stroke, StrokeKind, vec2};

use crate::theme::Tokens;

pub(super) const BAR_H: f32 = 4.0;
/// The least contrast a graphic needs against what it lies on.
const GRAPHIC_CONTRAST: f64 = 3.0;

#[derive(Clone, Copy)]
pub(super) struct LabelBar {
    fill: Color32,
    /// Drawn round a colour too close to the panel's.
    outline: Option<Color32>,
}

impl LabelBar {
    /// The bar of `label` on the panel of `t`; none for [`PageLabel::None`].
    pub(super) fn new(label: &PageLabel, t: &Tokens) -> Option<LabelBar> {
        let [r, g, b] = label.rgb()?;
        let [pr, pg, pb, _] = t.panel.to_array();
        let contrast = craft_theme::contrast_ratio(craft_theme::Rgba([r, g, b, 255]), craft_theme::Rgba([pr, pg, pb, 255]));
        Some(LabelBar { fill: Color32::from_rgb(r, g, b), outline: (contrast < GRAPHIC_CONTRAST).then_some(t.text) })
    }

    /// Where the bar of the thumbnail `thumb` lies.
    pub(super) fn under(thumb: Rect) -> Rect {
        Rect::from_min_size(thumb.left_bottom(), vec2(thumb.width(), BAR_H))
    }

    pub(super) fn paint(self, painter: &egui::Painter, rect: Rect) {
        painter.rect_filled(rect, 0.0, self.fill);
        if let Some(ink) = self.outline {
            painter.rect_stroke(rect, 0.0, Stroke::new(1.0, ink), StrokeKind::Inside);
        }
    }
}
