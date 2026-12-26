//! Colours of the marks drawn over the document: selection and tool outlines, handles, the
//! marquee, text selection, overset and link badges, spelling marks, the page edge, smart guides,
//! measurement labels, live corners and the Flattener Preview highlight.
//!
//! They follow the document convention (InDesign draws them the same way), not the interface
//! theme, so they have one value in every theme and stay out of [`crate::theme::Tokens`].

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

/// Selection outlines, tool outlines and a guide on no layer.
pub(super) const SELECTION: Color32 = Color32::from_rgb(79, 153, 255);
/// A tool's outline of the object it will make.
pub(super) const OBJECT_PREVIEW: Color32 = Color32::from_rgb(43, 155, 255);
/// A tool's outline of the stroke it will draw.
pub(super) const STROKE_PREVIEW: Color32 = Color32::from_rgb(60, 120, 220);
/// What the Erase tool will remove.
pub(super) const ERASE: Color32 = Color32::from_rgb(220, 60, 60);
/// The Page tool's outline of the page it resizes.
pub(super) const PAGE_TOOL: Color32 = Color32::from_rgb(230, 40, 40);
/// Inside of handles, ports, anchors and liquid-layout pins.
pub(super) const HANDLE_FILL: Color32 = Color32::WHITE;
/// The overset "+" and the red out port of a frame with overset text.
pub(super) const OVERSET: Color32 = Color32::from_rgb(230, 20, 20);
/// Misspelled words' underline.
pub(super) const MISSPELLING: Color32 = Color32::from_rgb(230, 30, 30);
/// Marquee fill and dashes.
pub(super) const MARQUEE_FILL: Color32 = Color32::from_rgba_unmultiplied_const(80, 140, 255, 30);
pub(super) const MARQUEE_DASH: Color32 = Color32::from_gray(200);
/// Gap tool's highlight over the gap it will move: translucent slate fill, dual-tone border
/// (dark stroke + opaque white halo), and haloed directional arrows so it reads with >= 3:1
/// contrast over white paper, dark backgrounds, mid-tones, and both Light and Dark themes.
pub(super) const GAP_HIGHLIGHT_FILL: Color32 = Color32::from_rgba_unmultiplied_const(110, 115, 125, 90);
pub(super) const GAP_HIGHLIGHT_STROKE: Color32 = Color32::from_rgb(38, 42, 48);
pub(super) const GAP_HIGHLIGHT_INK: Color32 = Color32::from_rgb(38, 42, 48);
pub(super) const GAP_HIGHLIGHT_HALO: Color32 = Color32::WHITE;
/// Selected text, and selected table cells (a little lighter).
pub(super) const TEXT_SELECTION: Color32 = Color32::from_rgba_unmultiplied_const(80, 140, 255, 110);
pub(super) const CELL_SELECTION: Color32 = Color32::from_rgba_unmultiplied_const(80, 140, 255, 90);
/// The highlight where the inverse of what lies under it isn't at hand.
pub(super) const PLAIN_HIGHLIGHT: Color32 = Color32::from_rgba_premultiplied(35, 60, 110, 110);
/// The hairline around each spread and at its spine, where its pages meet: one dark grey on any
/// paper colour and in either theme, so the binding edge reads like the spread's own edge.
pub(crate) const PAGE_EDGE: Color32 = Color32::from_rgb(0x4a, 0x4a, 0x4a);
/// The light plate under a linked graphic's badge, so it reads over any picture.
pub(super) const BADGE_PLATE: Color32 = Color32::from_rgba_premultiplied(235, 235, 235, 235);
/// The white rim round the missing and modified badges.
pub(super) const BADGE_RIM: Color32 = Color32::WHITE;
/// Missing link: a red stop with a white question mark.
pub(super) const MISSING_LINK: Color32 = Color32::from_rgb(214, 38, 38);
pub(super) const MISSING_LINK_INK: Color32 = Color32::WHITE;
/// Modified link: a yellow warning with a black exclamation mark.
pub(super) const MODIFIED_LINK: Color32 = Color32::from_rgb(250, 200, 30);
pub(super) const MODIFIED_LINK_INK: Color32 = Color32::BLACK;
