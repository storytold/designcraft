//! The selection square at the end of a Layers row.

use craft_behavior::{Metrics, PressPhase, Sense};
use craft_ui_widgets::contract::{Common, Component, Cx, DragPreview, MeasureCx, PaintUi, Pointer as _, Props as _, Role};
use craft_ui_widgets::primitives::{PaintShape, StrokeWidth};
use craft_ui_widgets::runtime::env::Label;
use craft_ui_widgets::style::{ComponentStyle, DataColor, FocusLook, StyleCx};
use egui::{CornerRadius, Rect, Response, Vec2};

/// What a drag of a filled selection square carries: the selection, for the rows to take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DragSelection;

/// The look of the selection square.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SelectionSquareStyle {
    focus: FocusLook,
    /// The cell the square sits in, which a press on it takes.
    cell: f32,
    /// The square itself.
    mark: f32,
}

impl ComponentStyle for SelectionSquareStyle {
    fn focus(&self) -> Option<&FocusLook> {
        Some(&self.focus)
    }

    fn metrics(&self) -> Metrics {
        Metrics::new()
    }
}

/// The square at the end of a row, in the layer's colour: filled while the layer's objects (or the object) are
/// selected, outlined under the pointer otherwise. A click selects; a filled one on a layer row also drags the
/// selection to another layer.
#[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
pub(super) struct SelectionSquare {
    #[common]
    common: Common,
    color: DataColor,
    on: bool,
    /// The badge a drag from the square shows; the square drags only when it has one.
    drag: Option<Label>,
}

impl SelectionSquare {
    pub(super) fn new(name: String, color: DataColor, on: bool, drag: Option<Label>) -> Self {
        SelectionSquare { common: Common::new(), color, on, drag }.label(name)
    }
}

impl Component for SelectionSquare {
    const ROLE: Role = Role::BUTTON;
    const PARTS: bool = false;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = SelectionSquareStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: SelectionSquareStyleKey) -> SelectionSquareStyle {
        SelectionSquareStyle { focus: cx.focus_look(), cell: cx.tokens.size.icon.sm, mark: cx.tokens.size.icon.glyph_sm }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.cell)
    }

    fn sense(&self) -> Sense {
        if self.drag.is_some() { Sense::CLICK | Sense::DRAG | Sense::FOCUS } else { Sense::CLICK | Sense::FOCUS }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        if let Some(badge) = &self.drag
            && matches!(cx.press().phase, PressPhase::DragStart { .. })
        {
            cx.start_drag(DragSelection, DragPreview::Badge(badge.clone()));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let mark = Rect::from_center_size(cx.rect.center(), Vec2::splat(cx.style.mark));
        let shape = PaintShape::Rect(mark, CornerRadius::ZERO);
        let draw = ui.draw();
        if self.on {
            draw.data_fill(&shape, self.color);
        } else if cx.hit() {
            draw.stroke(&shape, StrokeWidth::Thin, self.color);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
