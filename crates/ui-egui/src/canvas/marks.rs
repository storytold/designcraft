//! Colours of the marks drawn over the document: smart guides, measurement labels, live corners
//! and the Flattener Preview highlight.
//!
//! They follow the document convention (InDesign draws them the same way), not the interface
//! theme, so they have one value in every brightness and stay out of [`crate::theme::Tokens`].

use egui::Color32;

/// Smart guides and spacing marks drawn over the page.
pub(super) const SMART_GUIDE: Color32 = Color32::from_rgb(0x00, 0xc8, 0x53);
/// Live-corner widget and corner diamonds.
pub(super) const LIVE_CORNER: Color32 = Color32::from_rgb(0xff, 0xe5, 0x00);
/// Background of the measurement labels on the canvas (smart dimensions, gaps).
pub(super) const MEASURE_BG: Color32 = Color32::from_rgba_unmultiplied_const(70, 70, 70, 230);
/// Text and ink of the measurement labels.
pub(super) const MEASURE_TEXT: Color32 = Color32::WHITE;
/// Flattener Preview's highlight over the page.
pub(super) const FLATTENER_HIGHLIGHT: Color32 = Color32::from_rgba_unmultiplied_const(230, 30, 30, 110);
