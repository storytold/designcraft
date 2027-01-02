//! The divider between the parents and the pages: dragged, or moved with the arrow keys once Tab reaches it.

use craft_behavior::{Axis, Metrics, PartKey, Sense};
use craft_ui_panels::docking::DockSizes;
use craft_ui_panels::docking::divider::{self, Divider, Drag};
use craft_ui_widgets::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Role};
use craft_ui_widgets::runtime::focus::KeyUse;
use craft_ui_widgets::style::{ComponentStyle, FocusLook, StyleCx};
use egui::{Color32, Rect, Vec2, vec2};

const LINE: PartKey = PartKey::new("line");

/// The look of the divider: the framework marks the focused line; the panel gives the line's colours.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PanesDividerStyle {
    focus: FocusLook,
}

impl ComponentStyle for PanesDividerStyle {
    fn focus(&self) -> Option<&FocusLook> {
        Some(&self.focus)
    }

    fn metrics(&self) -> Metrics {
        Metrics::new()
    }
}

#[derive(Debug)]
pub(super) struct PanesDividerOutput {
    pub response: egui::Response,
    /// How far down it was moved in this pass.
    pub moved: Option<f32>,
}

impl Outcome for PanesDividerOutput {
    type Value = NoValue;

    fn response(&self) -> &egui::Response {
        &self.response
    }
}

#[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
#[component(content_painter)]
pub(super) struct PanesDivider {
    #[common]
    common: Common,
    name: String,
    /// How far up and down it can go.
    room: (f32, f32),
    sizes: DockSizes,
    /// The line's colour, and under the pointer or the keyboard.
    colors: (Color32, Color32),
    moved: Option<f32>,
}

impl PanesDivider {
    pub(super) fn new(name: String, room: (f32, f32), sizes: DockSizes, colors: (Color32, Color32)) -> Self {
        PanesDivider { common: Common::new(), name, room, sizes, colors, moved: None }
    }

    fn line(&self, rect: Rect) -> Divider {
        let y = rect.center().y;
        Divider::new(Axis::Y, y, rect, (y - self.room.0, y + self.room.1), rect.height())
    }
}

impl Component for PanesDivider {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::SPLITTER;
    const OVERLAYS: bool = false;
    type Style = PanesDividerStyle;
    type Output = PanesDividerOutput;

    fn style(cx: &StyleCx<'_>, _: PanesDividerStyleKey) -> PanesDividerStyle {
        PanesDividerStyle { focus: cx.focus_look() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        divider::declare(cx, rect, LINE, 0, &self.line(rect));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let line = self.line(cx.rect);
        let dragged = divider::pointer(cx, LINE, 0, &line).and_then(Drag::coord);
        // A screen reader sets the place the line's node tells.
        let set = cx.intents().take_set_value_at(LINE.at(0)).map(|y| (y as f32).clamp(line.lo, line.hi));
        let stepped = divider::keys(cx, LINE, &[(0, line)], self.sizes.step, self.sizes.jump).map(|(_, y)| y);
        self.moved = dragged.or(set).or(stepped).map(|y| y - line.at);
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        divider::describe(access, LINE, 0, &self.line(cx.rect), &self.name, self.sizes.step);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let line = cx.part(LINE.at(0));
        let focused = cx.focus_visible() && cx.active_part().is_some();
        let lit = line.hovered || line.press.phase.button_down() || focused;
        let rect = Rect::from_center_size(cx.rect.center(), vec2(cx.rect.width(), 1.5));
        ui.content_painter(cx).painter.rect_filled(rect, 0.0, if lit { self.colors.1 } else { self.colors.0 });
    }

    fn finish(self, cx: Cx<'_, Self>) -> PanesDividerOutput {
        PanesDividerOutput { response: cx.response.clone(), moved: self.moved }
    }
}
