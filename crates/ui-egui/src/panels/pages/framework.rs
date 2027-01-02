//! The Pages panel on the craft framework: the parents as a list or as tiles, the spreads with their page thumbnails, the
//! divider between them, the footer and the menus.
//!
//! The framework has no component for a page thumbnail laid out in spreads (pages of their own size centred on the spine,
//! a label under each spread, a column for each alternate layout), so [`PageCell`] is the app's own leaf: a button
//! that paints what the panel gives it and takes the drags and drops of pages and parents. Everything it reports goes
//! through the engine commands.

use std::borrow::Cow;
use std::ops::Range;

use craft_behavior::{
    CursorIcon, CursorPriority, DisplayOrder, ItemSource, Metrics, PointerButton, PressPhase, Selection, SelectionChange, Sense, SizeHint,
};
use craft_ui_panels::sections::DropAction;
use craft_ui_widgets::buttons::{Button, IconButton};
use craft_ui_widgets::contract::overlay::Anchor;
use craft_ui_widgets::contract::{
    Access, Bind, CollectionEvent, Common, Component, Cx, DisabledLook, DropMark, DropOperation, DropTarget, Focus as _, LeadSource, ListDrag,
    MeasureCx, NoValue, Outcome, PaintUi, Pointer as _, PopupKind, Props, Role, Scroll, SelectMode, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing, Trigger,
};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::list::{List, ListRow, ThumbAspect};
use craft_ui_widgets::menu::{Menu, MenuItem};
use craft_ui_widgets::primitives::{FacePaint, IconSpec, PaintShape};
use craft_ui_widgets::runtime::drag::{self, DragPreview, DropZone};
use craft_ui_widgets::runtime::env::{Direction, Label, with_env};
use craft_ui_widgets::style::{ComponentStyle, Flags, FocusLook, StyleColor, StyleCx, TypeRole, Variant};
use designcraft_doc::{LabelSource, PageLabel, SpreadId, SpreadRef};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, Pos2, Rect, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use serde_json::json;

use super::flow::{HEAD_H, SIDE, flow};
use super::island::{ShownLabel, shown_label};
use super::label_bar::{BAR_H, LabelBar};
use super::menu::{Checked, go_to_page_clicked, section_options};
use super::spread_drop::{BESIDE, PageDrop, SpreadDropTarget, TrailingDropTarget, apply_drop, single_spread_copyable};
use super::state_icons::{self, COLUMN_W, Slots, StateIcon, eye_size, paint_crossed_eye, paint_slots};
use super::{
    Act, BADGE, ByName, DIVIDER_H, FOOTER_H, LAYOUT_HEADER_H, MenuEntry, NEW_PARENT_H, NamedList, Naming, PageDrag, ParentRow, Plan, SELECTED_TINT,
    ThumbOf, clear_page_selection, empty_entries, explicit_selection, layout_entries, layout_index, layout_size, open_create_alternate,
    open_layout_options, page_entries, parent_menu_entries, select_by_name_entries, select_page_range, select_parent, select_single_page,
    select_spread_pages, spread_range, thumb, tile_width, toggle_page_selection, truncate,
};
use crate::DesignApp;
use crate::theme::Tokens;

/// What a [`PageCell`] is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A button: a page, a spread's label, a section marker, a layout's header, a parent's tile.
    Button,
    /// The divider's handle: a drag reports how far it moved.
    Handle,
    /// Shows only: a parent's icon in its row, the empty part of the panel a menu hangs from.
    Plain,
}

/// How a cell shows in this pass.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Look {
    /// The pointer is over it.
    pub hovered: bool,
    /// A press is held on it.
    pub held: bool,
    /// A drag it takes is over it.
    pub over: bool,
}

/// A click on a cell: the second click of a double click, or the keyboard or a screen reader activating it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Click {
    pub double: bool,
    pub by_key: bool,
    pub mods: craft_keymap::Mods,
}

/// What a cell paints: the painter clipped to its rect, the rect and how the cell shows.
type Paint<'a> = Box<dyn FnOnce(&egui::Painter, Rect, Look) + 'a>;

/// The look of a cell: it has no surface of its own; the panel paints what the cell shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PageCellStyle {
    focus: FocusLook,
    /// The fill of a chosen cell that asks for it: the framework's selected-row colour.
    selected: StyleColor,
}

impl ComponentStyle for PageCellStyle {
    fn focus(&self) -> Option<&FocusLook> {
        Some(&self.focus)
    }

    fn metrics(&self) -> Metrics {
        Metrics::new()
    }
}

/// What a cell reports.
#[derive(Debug)]
pub(super) struct PageCellOutput {
    pub response: egui::Response,
    pub click: Option<Click>,
    /// The page or parent dropped on the cell, and whether the drop copies (Alt).
    pub dropped: Option<(PageDrag, DropOperation)>,
    /// How far a handle was dragged in this pass.
    pub moved: Option<f32>,
}

impl Outcome for PageCellOutput {
    type Value = NoValue;

    fn response(&self) -> &egui::Response {
        &self.response
    }
}

/// Where a drop on a cell lands: the cell.
struct OnCell {
    rect: Rect,
    accepts: fn(&PageDrag) -> bool,
    allow_copy: bool,
    over: std::cell::Cell<bool>,
}

impl DropTarget<PageDrag> for OnCell {
    type Drop = (PageDrag, DropOperation);

    fn accept(&self, payload: &PageDrag, at: Pos2, op: DropOperation) -> Option<Self::Drop> {
        if matches!(payload, PageDrag::Pages(_)) && op == DropOperation::Copy && !self.allow_copy {
            return None;
        }
        let ok = (self.accepts)(payload);
        self.over.set(ok && self.rect.contains(at));
        ok.then(|| (payload.clone(), op))
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::Into(self.rect)
    }
}

/// A leaf of the Pages panel: it paints what the panel gives it, senses a click (a double click, the keyboard) and,
/// when the panel says so, drags a page or a parent and takes drops of them.
#[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
#[component(content_painter)]
pub(super) struct PageCell<'a> {
    #[common]
    common: Common,
    kind: Kind,
    selected: bool,
    size: Vec2,
    drag: Option<(PageDrag, Label)>,
    takes: Option<(fn(&PageDrag) -> bool, bool)>,
    paint: Option<Paint<'a>>,
    look: Look,
    click: Option<Click>,
    dropped: Option<(PageDrag, DropOperation)>,
    moved: Option<f32>,
    follow: bool,
    /// A chosen cell is filled with the selection colour: how far it is inset from the cell's rect, and its corner radius.
    fills: Option<(Vec2, u8)>,
}

impl<'a> PageCell<'a> {
    fn new(label: impl Into<Label>, kind: Kind) -> Self {
        PageCell {
            common: Common::new(),
            kind,
            selected: false,
            size: Vec2::ZERO,
            drag: None,
            takes: None,
            paint: None,
            look: Look::default(),
            click: None,
            dropped: None,
            moved: None,
            follow: false,
            fills: None,
        }
        .label(label)
    }

    /// A button named `label`.
    pub(super) fn button(label: impl Into<Label>) -> Self {
        Self::new(label, Kind::Button)
    }

    /// The divider's handle, named `label`.
    pub(super) fn handle(label: impl Into<Label>) -> Self {
        Self::new(label, Kind::Handle)
    }

    /// A cell that only shows.
    pub(super) fn plain() -> Self {
        Self::new(Label::Empty, Kind::Plain)
    }

    /// The size a cell measures when it is laid out in a flow.
    pub(super) fn sized(mut self, size: Vec2) -> Self {
        self.size = size;
        self
    }

    /// Whether the cell is the page or parent the panel has chosen.
    pub(super) fn chosen(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }

    /// A drag that starts on the cell carries `payload`, shown as the badge `name`. None starts while `naming` holds the
    /// press for Select by Name.
    pub(super) fn drags(mut self, naming: Naming, payload: PageDrag, name: impl Into<Label>) -> Self {
        self.drag = (!naming.held).then(|| (payload, name.into()));
        self
    }

    /// The cell takes the drops `accepts` takes. `allow_copy` enables Alt-drop spread duplication.
    pub(super) fn takes(mut self, accepts: fn(&PageDrag) -> bool, allow_copy: bool) -> Self {
        self.takes = Some((accepts, allow_copy));
        self
    }

    /// The cell, while chosen, is filled with the framework's selection colour, `inset` from its rect and with corners of
    /// `radius`.
    pub(super) fn fills_selection(mut self, inset: Vec2, radius: u8) -> Self {
        self.fills = Some((inset, radius));
        self
    }

    /// The cell asks the scroll region around it to bring it into view, in each pass it is shown with this on.
    pub(super) fn following(mut self) -> Self {
        self.follow = true;
        self
    }

    /// What the cell paints.
    pub(super) fn painted(mut self, paint: impl FnOnce(&egui::Painter, Rect, Look) + 'a) -> Self {
        self.paint = Some(Box::new(paint));
        self
    }
}

impl Component for PageCell<'_> {
    const ROLE: Role = Role::BUTTON;
    const ALT_ROLES: &'static [Role] = &[Role::SPLITTER, Role::None];
    const OVERLAYS: bool = false;
    const PARTS: bool = false;
    // The thumbnails are data: they dim with the cell.
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = PageCellStyle;
    type Output = PageCellOutput;

    fn style(cx: &StyleCx<'_>, _: PageCellStyleKey) -> PageCellStyle {
        PageCellStyle { focus: cx.focus_look(), selected: cx.color(cx.tokens.color.state.selected) }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.size
    }

    fn sense(&self) -> Sense {
        match self.kind {
            Kind::Button if self.drag.is_some() => Sense::CLICK | Sense::DRAG | Sense::FOCUS,
            Kind::Button => Sense::CLICK | Sense::FOCUS,
            Kind::Handle => Sense::DRAG | Sense::HOVER,
            Kind::Plain => Sense::HOVER,
        }
    }

    fn flags(&self) -> Flags {
        if self.selected { Flags::SELECTED } else { Flags::empty() }
    }

    /// A press that moves starts the cell's drag, or, for the handle, reports how far it moved; a click, the second
    /// click of a double click and the keyboard are reported as a click; a drag the cell takes is over it or drops on it.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.follow {
            let rect = cx.rect;
            cx.reveal(rect);
        }
        let phase = cx.press().phase;
        self.look.hovered = cx.hit();
        self.look.held = phase.button_down();
        match phase {
            PressPhase::DragStart { start, pos, .. } if start.button == PointerButton::Primary => {
                if self.kind == Kind::Handle {
                    self.moved = Some(pos.y - start.origin.y);
                } else if let Some((payload, name)) = self.drag.clone() {
                    cx.start_drag(payload, DragPreview::Badge(name));
                }
            }
            PressPhase::Drag { delta, .. } if self.kind == Kind::Handle => self.moved = Some(delta.y),
            _ => {}
        }
        if self.kind == Kind::Handle && (self.look.hovered || self.look.held) {
            cx.cursor(CursorIcon::ResizeVertical, CursorPriority::Hover);
        }
        if let Some(activation) = cx.activation() {
            let double = !activation.by_key && matches!(phase, PressPhase::Release { start, .. } if start.clicks == 2);
            self.click = Some(Click { double, by_key: activation.by_key, mods: activation.mods });
        }
        if let Some((accepts, allow_copy)) = self.takes {
            let target = OnCell { rect: cx.rect, accepts, allow_copy, over: std::cell::Cell::new(false) };
            self.dropped = cx.drop_target::<PageDrag, _>(&target);
            self.look.over = target.over.get();
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        match self.kind {
            Kind::Button => {}
            Kind::Handle => {
                access.role(Role::SPLITTER);
            }
            Kind::Plain => {
                access.role(Role::None);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let (true, Some((inset, radius))) = (self.selected, self.fills) {
            let shape = PaintShape::Rect(cx.rect.shrink2(inset), egui::CornerRadius::same(radius));
            ui.draw().fill(&shape, cx.style.selected);
        }
        let Some(paint) = self.paint.take() else { return };
        let content = ui.content_painter(cx);
        paint(&content.painter, cx.rect, self.look);
    }

    fn finish(self, cx: Cx<'_, Self>) -> PageCellOutput {
        PageCellOutput { response: cx.response.clone(), click: self.click, dropped: self.dropped, moved: self.moved }
    }
}

fn full_uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

/// A page thumbnail only accepts parent drops directly onto itself; page reorder drops target insertion slots
/// between and around pages on the spread row.
fn takes_parent(drag: &PageDrag) -> bool {
    matches!(drag, PageDrag::Parent { .. })
}

/// A parent's icon: its rendered spread, or blank pages when it has none, the outline of each of its pages, its state icons
/// beside it and, under it, its colour label.
struct ParentIcon {
    tex: Option<egui::TextureHandle>,
    /// Page outlines (left, width) and the icon's width, for an icon 1 high.
    pages: Vec<(f32, f32)>,
    unit_w: f32,
    h: f32,
    border: Color32,
    slots: Slots,
    label: Option<LabelBar>,
    label_room: f32,
    /// What it shows, in words ([`Told`]).
    told: String,
}

impl ParentIcon {
    fn new(app: &DesignApp, ctx: &egui::Context, doc: &designcraft_doc::Document, p: &Plan, row: &ParentRow, visible: bool) -> ParentIcon {
        let parent = row.parent.filter(|_| visible);
        let slots = parent.map(|(i, _)| state_icons::shown(ctx, doc, p.version, SpreadRef::Parent(i), &p.opts)).unwrap_or_default();
        let label = parent.and_then(|(i, _)| doc.parents.get(i)?.parent.as_ref()?.color_label.as_ref());
        let label = label.map(|l| (l, LabelSource::Own));
        let icons = state_icons::any(&slots);
        let targeted = row.parent.is_some_and(|(i, _)| p.cur_parent == Some(i));
        let told = Told { selected: row.chosen(p), targeted, label, icons, hidden: false }.words(&app.ui.language);
        let t = Tokens::get(ctx);
        ParentIcon {
            tex: parent.filter(|_| p.parent_thumbnails).and_then(|(_, id)| thumb(app, ctx, ThumbOf::Parent(id), p.icon_h)),
            pages: row.pages.clone(),
            unit_w: row.unit_w,
            h: p.icon_h,
            border: t.border,
            slots: icons,
            label: label.and_then(|(l, _)| LabelBar::new(l, &t)),
            label_room: if p.parent_labels { BAR_H } else { 0.0 },
            told,
        }
    }

    fn size(&self) -> Vec2 {
        vec2(self.unit_w * self.h, self.h + self.label_room)
    }

    /// The room its state icons take beside it.
    fn icons_w(&self) -> f32 {
        if self.slots.contains(&true) { COLUMN_W } else { 0.0 }
    }

    /// Paints the icon with its top left corner at `at`, its state icons before `end`.
    fn paint(self, painter: &egui::Painter, at: Pos2, end: f32, t: &Tokens) {
        let rect = Rect::from_min_size(at, vec2(self.unit_w * self.h, self.h));
        match &self.tex {
            Some(tex) => {
                painter.image(tex.id(), rect, full_uv(), Color32::WHITE);
            }
            None => {
                painter.rect_filled(rect, 0.0, Color32::WHITE);
            }
        }
        for (x, w) in &self.pages {
            let page = Rect::from_min_size(pos2(rect.min.x + x * self.h, rect.min.y), vec2(w * self.h, self.h));
            painter.rect_stroke(page, 0.0, Stroke::new(0.5, self.border), StrokeKind::Inside);
        }
        paint_slots(painter, state_icons::column(rect, end), self.slots, t);
        if let Some(label) = self.label {
            label.paint(painter, LabelBar::under(rect));
        }
    }
}

/// Shows `entries` as the rows of a menu's body; the entry run is put in `picked`.
fn menu_rows(ui: &mut Ui, entries: &[MenuEntry], picked: &mut Option<Act>) {
    for (at, entry) in entries.iter().enumerate() {
        match entry {
            MenuEntry::Sep => {
                Divider::horizontal().show(ui);
            }
            MenuEntry::Item { label, enabled, check, hint, act } => {
                let item = MenuItem::new(crate::menus::row_label(label)).id_salt(at).enabled(*enabled);
                let item = match check {
                    None => item,
                    Some(Checked::Mixed) => item.check(false).mixed(),
                    Some(check) => item.check(*check == Checked::On),
                };
                let item = match hint {
                    None => item,
                    Some(hint) if *enabled => item.tooltip(hint.clone()),
                    Some(reason) => item.disabled_reason(reason.clone()),
                };
                if item.show(ui).ran {
                    *picked = Some(act.clone());
                }
            }
            MenuEntry::Choice { label, enabled, chosen, rgb, act } => {
                let mut item = MenuItem::new(crate::menus::row_label(label)).id_salt(at).enabled(*enabled).radio_mark(*chosen);
                if let Some([r, g, b]) = *rgb {
                    let chip = FacePaint::new(u64::from(u32::from_be_bytes([0, r, g, b])), move |cx, rect| {
                        cx.painter.rect_filled(rect, 0.0, Color32::from_rgb(r, g, b));
                    });
                    item = item.sample(ThumbAspect::SQUARE, chip);
                }
                if item.show(ui).ran {
                    *picked = Some(act.clone());
                }
            }
            MenuEntry::Sub { label, enabled, items } => {
                Menu::submenu_row_enabled(ui, label.clone(), *enabled, |ui, _| menu_rows(ui, items, picked));
            }
        }
    }
}

/// The panel menu's rows, `entries`, in the framework `Menu` the dock's menu button opens: the entry run does what its
/// command does, and the menu closes.
pub(super) fn panel_menu(
    app: &mut DesignApp,
    ui: &mut Ui,
    (doc, layouts): (&designcraft_doc::Document, &[designcraft_doc::LayoutRange]),
    entries: &[MenuEntry],
) {
    let mut picked = None;
    menu_rows(ui, entries, &mut picked);
    if let Some(act) = picked {
        act.run(app, doc, layouts);
    }
}

/// A context menu named `label` over `opener`, with the entries `entries` makes while it is open: the entry run.
fn context_menu(ui: &mut Ui, label: String, opener: &egui::Response, mut entries: impl FnMut() -> Vec<MenuEntry>) -> Option<Act> {
    let mut picked = None;
    let _ = Menu::context(label, opener).id(opener.id.with("menu")).show(ui, |ui, _| menu_rows(ui, &entries(), &mut picked));
    picked
}

// ---------------------------------------------------------------------------------------------------------------------
// The panel

pub(super) fn show(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &mut Plan) {
    let direction = if crate::i18n::is_rtl(&app.ui.language) { Direction::Rtl } else { Direction::Ltr };
    let mut drop: Option<PageDrop> = None;
    with_env(
        ui,
        |scope| scope.direction = Some(direction),
        |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if p.opts.pages_on_top {
                pages(app, ui, doc, p, &mut drop);
                divider(app, ui, p);
                parents(app, ui, doc, p);
            } else {
                parents(app, ui, doc, p);
                divider(app, ui, p);
                pages(app, ui, doc, p, &mut drop);
            }
            ui.spacing_mut().item_spacing.y = 4.0;
            footer_contents(app, ui, doc, p.cur);
        },
    );
    apply_drop(app, doc, drop);
    if app.ui.pages_select_by_name.is_some() {
        ui.ctx().request_repaint();
    }
}

/// The divider: drag it to show more or fewer parents.
fn divider(app: &mut DesignApp, ui: &mut Ui, p: &Plan) {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), DIVIDER_H));
    let t = Tokens::get(ui.ctx());
    let (idle, lit) = (t.section_divider, t.text_dim);
    let out = PageCell::handle("Parents and pages divider")
        .id_salt("pages_divider")
        .painted(move |painter, rect, look| {
            let line = Rect::from_center_size(rect.center(), vec2(rect.width() + 20.0, 1.5));
            painter.rect_filled(line, 0.0, if look.hovered || look.held { lit } else { idle });
        })
        .show_at(ui, rect);
    if let Some(dy) = out.moved {
        let dy = dy * if p.opts.pages_on_top { -1.0 } else { 1.0 };
        app.ui.pages_parents_height = Some([(p.parents_h + dy).clamp(p.parents_min, p.parents_max), p.space]);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Parents

fn parents(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &mut Plan) {
    if p.opts.parents_vertical {
        parents_list(app, ui, doc, p);
    } else {
        parent_tiles(app, ui, doc, p);
    }
}

/// A row of the parents list: [None], a parent, or New Parent under them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ParentKey {
    None,
    Parent(SpreadId),
    New,
}

/// The rows of the parents list.
struct ParentRows {
    keys: Vec<ParentKey>,
    /// What a typed name selects a row by: a parent's label.
    names: Vec<Option<String>>,
    row_h: f32,
}

impl DisplayOrder<ParentKey> for ParentRows {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> ParentKey {
        self.keys[at]
    }

    fn index_of(&self, key: &ParentKey) -> Option<usize> {
        self.keys.iter().position(|held| held == key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.names.get(at)?.as_deref().map(Cow::Borrowed)
    }
}

impl ItemSource<ParentKey> for ParentRows {
    fn size_hint(&self, at: usize) -> SizeHint {
        SizeHint::Height(if self.keys[at] == ParentKey::New { NEW_PARENT_H } else { self.row_h })
    }
}

/// The parents as a list: [None] and each parent with its icon at the end, and the New Parent row. A click picks a
/// parent, a double click edits it, a drag carries it to a page, and its menu is the parent commands.
fn parents_list(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &Plan) {
    let ctx = ui.ctx().clone();
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    // [None] and New Parent have no name to type: New Parent makes a parent when it is picked.
    let (mut keys, mut names) = (vec![ParentKey::None], vec![None]);
    for row in &p.rows {
        if let Some((_, id)) = row.parent {
            keys.push(ParentKey::Parent(id));
            names.push(Some(row.label.clone()));
        }
    }
    keys.push(ParentKey::New);
    names.push(None);
    let source = ParentRows { keys, names, row_h: p.row_h };
    let active = p.rows.iter().find_map(|row| {
        let (_, id) = row.parent?;
        row.chosen(p).then_some(ParentKey::Parent(id))
    });
    let mut selected = active.map_or_else(Selection::default, Selection::single);
    let by_name = ByName::begin(app, ui, NamedList::Parents, p.parents_h);
    let rect = by_name.rect;
    let new_label = tr("New Parent");
    let drag_pages = p.selected_pages.clone();
    let mut out = ui
        .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_min_size(rect.size());
            let mut list = List::<ParentKey>::new(tr("Parent Pages"))
                .id(by_name.list)
                .select(SelectMode::Single)
                .arrows_select(true)
                .type_ahead(by_name.armed())
                .sizing(Sizing::Fill)
                .selection(Bind::bound(&mut selected));
            if !by_name.held {
                list = list.drag_payload(move |drag: &ListDrag<ParentKey>| match drag.grabbed {
                    ParentKey::None => Some(PageDrag::Parent { parent: None, pages: drag_pages.clone() }),
                    ParentKey::Parent(id) => Some(PageDrag::Parent { parent: Some(id), pages: drag_pages.clone() }),
                    ParentKey::New => None,
                });
            }
            list.show_items(ui, &source, &mut |key, _| {
                if *key == ParentKey::New {
                    return ListRow::new(new_label.clone()).icon(IconSpec::svg(crate::icons::id("plus")));
                }
                let row = match key {
                    ParentKey::Parent(id) => p.rows.iter().find(|row| row.parent.is_some_and(|(_, held)| held == *id)),
                    _ => p.rows.first(),
                };
                let Some(row) = row else { return ListRow::new(Label::Empty) };
                let mut icon = ParentIcon::new(app, &ctx, doc, p, row, true);
                let told = std::mem::take(&mut icon.told);
                let t = Tokens::get(&ctx);
                let icon = PageCell::plain()
                    .id_salt("pages_parent_icon")
                    .sized(icon.size() + vec2(icon.icons_w(), 0.0))
                    .painted(move |painter, rect, _| icon.paint(painter, rect.min, rect.max.x, &t));
                described(ListRow::new(row.label.clone()), told).trailing_field(icon, |_| {})
            })
        })
        .inner;
    if by_name.held {
        out.events.clear();
    }
    by_name.end(ui);
    let mut picked = None;
    let mut edit = None;
    let mut menu = None;
    // An arrow key that moves the selection over New Parent does not make a parent; a click or Enter on it does.
    let by_keys = out.events.iter().any(|event| matches!(event, CollectionEvent::LeadMoved { by: LeadSource::Keys, .. }));
    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(key) = keys.last().copied().filter(|key| !(by_keys && *key == ParentKey::New)) {
                    picked = Some(key);
                }
            }
            CollectionEvent::Activate(key) => {
                picked = Some(key);
                edit = Some(key);
            }
            CollectionEvent::ContextMenu(request) => menu = Some(request),
            _ => {}
        }
    }
    match picked {
        Some(ParentKey::None) => {
            select_parent(app, None);
            clear_page_selection(app);
        }
        Some(ParentKey::Parent(id)) => select_parent(app, Some(id)),
        // New Parent in one click: the next free prefix (B, C…), named Parent.
        Some(ParentKey::New) => {
            if let Ok(made) = app.run("layout.parents.new", json!({})) {
                select_parent(app, made.get("id").and_then(serde_json::Value::as_u64).map(SpreadId));
            }
        }
        None => {}
    }
    if let Some(ParentKey::Parent(id)) = edit {
        let _ = app.run("layout.parents.edit", json!({"on": true, "parent": id.0}));
    }
    // The menu of the parent a context request named hangs where the request was made until it closes.
    let menu_id = out.response.id.with("parent-menu");
    if let Some(request) = menu
        && let ParentKey::Parent(id) = request.key
    {
        ctx.data_mut(|d| d.insert_temp(menu_id, (id, request.at)));
    }
    if let Some((id, at)) = ctx.data(|d| d.get_temp::<(SpreadId, Pos2)>(menu_id)) {
        let mut open = true;
        let mut chosen = None;
        let _ = Menu::new(tr("Parent Pages"))
            .id(menu_id.with("menu"))
            .opened_by(&out.response, Trigger::Manual)
            .anchor(Anchor::Point(at))
            .open(Bind::bound(&mut open))
            .show(ui, |ui, _| menu_rows(ui, &parent_menu_entries(&lang, doc, id), &mut chosen));
        if !open || chosen.is_some() {
            ctx.data_mut(|d| d.remove_temp::<(SpreadId, Pos2)>(menu_id));
        }
        if let Some(act) = chosen {
            act.run(app, doc, &p.layouts);
        }
    }
}

/// The parents side by side (Show Vertically off): a tile of the icon and the prefix each, wrapping, and the New Parent
/// button under them.
fn parent_tiles(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &mut Plan) {
    let lang = app.ui.language.clone();
    let mut by_name = ByName::begin(app, ui, NamedList::Parents, p.parents_h);
    // As in the list, [None] has no name to type.
    let label = |at: usize| p.rows.get(at).filter(|row| row.parent.is_some()).map(|row| row.label.clone()).unwrap_or_default();
    let named = by_name.typed(ui, "Parent Pages", p.rows.len(), label, || p.rows.iter().position(|row| row.chosen(p)));
    if let Some(row) = named.and_then(|at| p.rows.get(at)) {
        select_parent(app, row.parent.map(|(_, id)| id));
        by_name.say_selected(ui, &row.label);
        ui.ctx().request_repaint();
    }
    p.tiles_naming = Naming { held: by_name.held, reveal: named };
    let p = &*p;
    let height = by_name.rect.height();
    Stack::new().id_salt("pages_parents").fill_width().scroll(Scroll::vertical()).room_height(height).show(ui, |ui, _| {
        let width = ui.available_width();
        let tile_h = p.icon_h + 22.0;
        let (mut x, mut y) = (0.0_f32, 0.0_f32);
        let mut places = Vec::with_capacity(p.rows.len());
        for row in &p.rows {
            let w = tile_width(p.icon_h, row.unit_w);
            if x > 0.0 && x + w > width {
                x = 0.0;
                y += tile_h;
            }
            places.push(vec2(x, y));
            x += w + 6.0;
        }
        let (_, area) = ui.allocate_space(vec2(width, y + tile_h));
        for (k, (row, at)) in p.rows.iter().zip(places).enumerate() {
            let tile = Rect::from_min_size(area.min + at, vec2(tile_width(p.icon_h, row.unit_w), tile_h));
            if p.tiles_naming.reveal == Some(k) {
                PageCell::plain().id_salt("pages_parent_named").following().show_at(ui, tile);
            }
            parent_tile(app, ui, doc, p, row, tile, &lang);
        }
        let (_, new) = ui.allocate_space(vec2(ui.available_width(), NEW_PARENT_H));
        let label = crate::i18n::tr(&lang, "New Parent").to_owned();
        if Button::new(label).id_salt("pages_new_parent").variant(Variant::GHOST).show_at(ui, new).clicked()
            && !p.tiles_naming.held
            && let Ok(made) = app.run("layout.parents.new", json!({}))
        {
            select_parent(app, made.get("id").and_then(serde_json::Value::as_u64).map(SpreadId));
        }
    });
    by_name.end(ui);
}

/// One parent's tile.
fn parent_tile(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &Plan, row: &ParentRow, tile: Rect, lang: &str) {
    let ctx = ui.ctx().clone();
    let t = Tokens::get(&ctx);
    let id = row.parent.map(|(_, id)| id);
    let active = row.chosen(p);
    let mut icon = ParentIcon::new(app, &ctx, doc, p, row, ui.is_rect_visible(tile));
    let short = row.prefix.clone().unwrap_or_else(|| row.label.clone());
    let (hover_fill, ink) = (t.hover, t.text_strong);
    let cell = described(PageCell::button(row.label.clone()), std::mem::take(&mut icon.told));
    let held = p.tiles_naming.held;
    let out = cell
        .drags(p.tiles_naming, PageDrag::Parent { parent: id, pages: p.selected_pages.clone() }, row.label.clone())
        .id_salt(("pages_parent", id.map(|id| id.0)))
        .chosen(active)
        .fills_selection(Vec2::ZERO, 0)
        .tooltip(row.label.clone())
        .painted(move |painter, rect, look| {
            // The selection's fill is the cell's (`fills_selection`); the pointer's tint shows on the others.
            if !active && look.hovered {
                painter.rect_filled(rect, 0.0, hover_fill);
            }
            let at = pos2(rect.center().x - icon.size().x / 2.0, rect.min.y + 3.0);
            icon.paint(painter, at, rect.max.x, &t);
            painter.text(pos2(rect.center().x, rect.max.y - 9.0), egui::Align2::CENTER_CENTER, short, egui::FontId::proportional(11.0), ink);
        })
        .show_at(ui, tile);
    if let Some(click) = out.click.filter(|_| !held) {
        select_parent(app, id);
        if id.is_none() {
            clear_page_selection(app);
        }
        if click.double
            && let Some(id) = id
        {
            let _ = app.run("layout.parents.edit", json!({"on": true, "parent": id.0}));
        }
    }
    if let Some(id) = id
        && let Some(act) = context_menu(ui, crate::i18n::tr(lang, "Parent Pages").to_owned(), &out.response, || parent_menu_entries(lang, doc, id))
    {
        act.run(app, doc, &p.layouts);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Pages

/// The document's spreads, each with its page thumbnails, as InDesign's, in a scroll area of their own. Alternate layouts
/// stand side by side, each a column with its header.
fn pages(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &mut Plan, drop: &mut Option<PageDrop>) {
    let mut by_name = ByName::begin(app, ui, NamedList::Pages, p.pages_h);
    let named = by_name.typed(ui, "Pages", doc.page_count(), |abs| app.session.page_label(abs), || last_picked(app, doc, p));
    if let Some(abs) = named {
        // Selected as a click selects it: the page in view stays the target.
        select_parent(app, None);
        select_single_page(app, doc, abs);
        by_name.say_selected(ui, &crate::i18n::tr(&app.ui.language, "Page {n}").replace("{n}", &app.session.page_label(abs)));
        ui.ctx().request_repaint();
    }
    p.pages_naming = Naming { held: by_name.held, reveal: named };
    let p = &*p;
    let height = by_name.rect.height();
    let scroll = if p.columns { Scroll::both() } else { Scroll::vertical() };
    let room = Rect::from_min_size(ui.available_rect_before_wrap().min, vec2(ui.available_width(), height));
    Stack::new().id_salt("pages_spreads").scroll(scroll).show_at_taking_room(ui, room, |ui, _| {
        ui.add_space(4.0);
        let trailing = if p.columns { layout_columns(app, ui, doc, p, drop) } else { spreads(app, ui, doc, p, 0..doc.spreads.len(), drop) };
        // Right-click on the empty part of the panel: the short menu. The content takes a strip under the last spread; the
        // rest of the view below it is empty too, but no content, so it gives the region nothing to scroll to.
        let (_, strip) = ui.allocate_space(vec2(0.0, 8.0));
        let view = ui.clip_rect();
        let empty = Rect::from_x_y_ranges(view.x_range(), strip.min.y..=strip.max.y.max(view.max.y));
        let out = PageCell::plain().id_salt("pages_empty").show_at(ui, empty);
        if let Some(line) = trailing {
            let visible_empty = empty.intersect(ui.clip_rect());
            if visible_empty.is_positive() {
                let target = TrailingDropTarget { doc, line, copyable: single_spread_copyable(ui.ctx(), doc) };
                if let Some(resolved) =
                    drag::zone_target::<PageDrag, _>(ui, ui.scope_id().with("pages_empty_drop"), DropZone::new(ui.layer_id(), visible_empty), &target)
                {
                    *drop = Some(resolved);
                }
            }
        }
        let lang = app.ui.language.clone();
        let label = crate::i18n::tr(&lang, "Pages").to_owned();
        if let Some(act) = context_menu(ui, label, &out.response, || empty_entries(&lang, &p.selected_pages, p.cur)) {
            act.run(app, doc, &p.layouts);
        }
    });
    if p.pages_naming.held {
        *drop = None;
    }
    by_name.end(ui);
}

/// The selected page a typed name goes on from: the one picked last, else the first.
fn last_picked(app: &DesignApp, doc: &designcraft_doc::Document, p: &Plan) -> Option<usize> {
    let anchor = app.ui.pages_selection.as_ref().and_then(|selection| selection.anchor);
    let picked = anchor.and_then(|id| p.selected_pages.iter().copied().find(|abs| doc.page(*abs).is_some_and(|page| page.id == id)));
    picked.or_else(|| p.selected_pages.first().copied())
}

/// The alternate layouts side by side, as InDesign's: a column each, its header over it, and a column to add one more,
/// returning the trailing outer edge `(x, y0, y1)` of the final layout's last spread when visible.
fn layout_columns(
    app: &mut DesignApp,
    ui: &mut Ui,
    doc: &designcraft_doc::Document,
    p: &Plan,
    drop: &mut Option<PageDrop>,
) -> Option<(f32, f32, f32)> {
    let scale = p.scale(doc);
    let current = layout_index(&p.layouts, p.cur);
    let mut trailing = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
        for (k, l) in p.layouts.iter().enumerate() {
            let range = spread_range(doc, l);
            let widest = doc.spreads.get(range.clone()).unwrap_or_default().iter().map(|sp| sp.bounds().width() as f32).fold(0.0, f32::max);
            let col_w = (widest * scale + 24.0).max(super::LAYOUT_COL_MIN);
            ui.vertical(|ui| {
                ui.set_width(col_w);
                layout_header(app, ui, doc, p, k, k == current);
                let edge = spreads(app, ui, doc, p, range, drop);
                if k + 1 == p.layouts.len() {
                    trailing = edge;
                }
            });
        }
        let (_, rect) = ui.allocate_space(vec2(28.0, LAYOUT_HEADER_H));
        let label = crate::i18n::tr(&app.ui.language, "Create Alternate Layout…").to_owned();
        let add = IconButton::new(IconSpec::svg(crate::icons::id("plus")))
            .label(label.clone())
            .id_salt("pages_create_layout")
            .variant(Variant::GHOST)
            .tooltip(label)
            .show_at(ui, rect);
        if add.response.clicked() && !p.pages_naming.held {
            open_create_alternate(app, doc, &p.layouts, current);
        }
    });
    trailing
}

/// An alternate layout column's header: its name and page size, and a menu (the arrow, or a right-click) to create,
/// duplicate, change or delete layouts. Double-click: Alternate Layout Options.
fn layout_header(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &Plan, k: usize, current: bool) {
    let Some(l) = p.layouts.get(k) else { return };
    let lang = app.ui.language.clone();
    let t = Tokens::get(ui.ctx());
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), LAYOUT_HEADER_H));
    let (w, h) = layout_size(doc, l);
    let (name, size) = (l.name.clone(), format!("{} × {}", w.round(), h.round()));
    let (rest, strong, dim) = (t.panel_darker, t.text_strong, t.text_dim);
    let header = PageCell::button(l.name.clone())
        .id_salt(("pages_layout", k))
        .chosen(current)
        // The current layout's header is filled with the selection colour (`fills_selection`); the others at rest.
        .fills_selection(vec2(0.0, 2.0), 2)
        .painted(move |painter, rect, _| {
            if !current {
                painter.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 2.0, rest);
            }
            let galley = painter.layout(name.clone(), crate::theme::semibold(11.0), strong, (rect.width() - 26.0).max(8.0));
            let galley =
                if galley.rows.len() > 1 { painter.layout_no_wrap(truncate(&name, 14), crate::theme::semibold(11.0), strong) } else { galley };
            painter.galley(rect.min + vec2(6.0, 6.0), galley, strong);
            painter.text(rect.min + vec2(6.0, 21.0), egui::Align2::LEFT_TOP, size, egui::FontId::proportional(10.0), dim);
        })
        .show_at(ui, rect);
    let label = crate::i18n::tr(&lang, "Layout Options").to_owned();
    let arrow_at = Rect::from_min_size(pos2(rect.max.x - 20.0, rect.min.y + 4.0), vec2(18.0, LAYOUT_HEADER_H - 8.0));
    let arrow = IconButton::new(IconSpec::svg(crate::icons::id("chevron-down")))
        .label(format!("{label}: {}", l.name))
        .id(header.response.id.with("menu-button"))
        .variant(Variant::GHOST)
        .popup(PopupKind::Menu)
        .show_at(ui, arrow_at)
        .response;
    let mut chosen = None;
    let _ = Menu::new(label)
        .id(header.response.id.with("layout-menu"))
        .opened_by(&arrow, if p.pages_naming.held { Trigger::Manual } else { Trigger::Click })
        .opened_by(&header.response, Trigger::Context)
        .show(ui, |ui, _| menu_rows(ui, &layout_entries(&lang, p.layouts.len(), k), &mut chosen));
    if let Some(act) = chosen {
        act.run(app, doc, &p.layouts);
    }
    if let Some(click) = header.click.filter(|_| !p.pages_naming.held) {
        if click.double {
            open_layout_options(app, doc, &p.layouts, k);
        } else {
            // As a page click: leave Edit Parents first, so the view moves on document pages.
            go_to_page_clicked(app, l.start);
        }
    }
}

/// The document's spreads `range`, one to a row or side by side ([`flow`]), returning the trailing outer edge
/// `(x, y0, y1)` of its last spread when visible.
fn spreads(
    app: &mut DesignApp,
    ui: &mut Ui,
    doc: &designcraft_doc::Document,
    p: &Plan,
    range: Range<usize>,
    drop: &mut Option<PageDrop>,
) -> Option<(f32, f32, f32)> {
    let followed_id = egui::Id::unique("pages_panel_followed");
    // One scale for the whole document: each spread is as tall as its tallest page.
    let scale = p.scale(doc);
    let copyable = single_spread_copyable(ui.ctx(), doc);
    let mut last_edge = None;
    let (width, gap) = (ui.available_width(), ui.spacing().item_spacing.y);
    let flow = flow(doc, range.clone(), (scale, p.th * 0.25), width, gap, p.opts.pages_vertical);
    let (_, area) = ui.allocate_space(vec2(width, flow.height));
    for cell in flow.cells {
        let (si, first) = (cell.si, cell.first);
        let sp = &doc.spreads[si];
        let shown = cell.rect.translate(area.min.to_vec2());
        // The spread's drops land anywhere in `row`.
        let row = cell.zone.translate(area.min.to_vec2());
        let spine_at = area.min.x + cell.spine;
        let row_h = cell.thumbs_h;
        let spine = sp.spine_x() as f32;
        let top = shown.min.y + HEAD_H;
        if p.cur_spread == Some(si) && !p.editing_parents {
            let key = (p.version.0, p.cur);
            if ui.data(|d| d.get_temp::<(u64, usize)>(followed_id)) != Some(key) {
                // The scroll region around brings the current spread into view, once for each page the panel follows.
                PageCell::plain().id_salt(("pages_follow", si)).following().show_at(ui, shown);
                ui.data_mut(|d| d.insert_temp(followed_id, key));
            }
        }
        let named = p.pages_naming.reveal.and_then(|abs| abs.checked_sub(first)).and_then(|pi| sp.pages.get(pi));
        if let Some(pg) = named {
            // Across, only the page itself: a spread can be wider than the panel.
            let left = spine_at + (pg.x as f32 - spine) * scale;
            let at = Rect::from_x_y_ranges(left..=left + pg.width as f32 * scale, shown.y_range());
            PageCell::plain().id_salt("pages_named").following().show_at(ui, at);
        }
        // Only the spreads in view are shown: their thumbnails, markers and menus.
        if !ui.is_rect_visible(shown) {
            continue;
        }
        let icons = state_icons::shown(ui.ctx(), doc, p.version, SpreadRef::Doc(si), &p.opts);
        let mut slots = Vec::with_capacity(sp.pages.len());
        for (pi, pg) in sp.pages.iter().enumerate() {
            let abs = first + pi;
            let x0 = spine_at + (pg.x as f32 - spine) * scale;
            let at = Rect::from_min_size(pos2(x0, top), vec2(pg.width as f32 * scale, pg.height as f32 * scale));
            slots.push((abs, at));
            // The parent's prefix, in the outer top corner (black on white).
            let prefix = pg
                .parent
                .and_then(|pid| doc.parents.iter().find(|x| x.id == pid))
                .map(|pp| (pp.parent.as_ref().map(|i| i.prefix.clone()).unwrap_or_default(), pg.side == designcraft_doc::PageSide::Left));
            let icons = icons.get(pi).copied().unwrap_or_default();
            page(app, ui, doc, p, Thumbnail { abs, si, at, prefix, icons }, drop);
            if abs == 0 || doc.sections.iter().any(|s| s.start == abs) {
                section_marker(app, ui, p, abs, pos2(at.center().x, shown.min.y + 4.0));
            }
        }
        let thumbs = slots.iter().fold(Rect::NOTHING, |all, (_, at)| all.union(*at));
        let icons = state_icons::any(&icons);
        if icons.contains(&true) && thumbs.is_positive() {
            let t = Tokens::get(ui.ctx());
            PageCell::plain()
                .id_salt(("pages_state_icons", si))
                .painted(move |painter, rect, _| paint_slots(painter, rect, icons, &t))
                .show_at(ui, state_icons::column(thumbs, area.max.x));
        }
        if sp.hidden && thumbs.is_positive() {
            let t = Tokens::get(ui.ctx());
            PageCell::plain()
                .id_salt(("pages_hidden", si))
                .painted(move |painter, rect, _| paint_crossed_eye(painter, rect, &t))
                .show_at(ui, Rect::from_center_size(thumbs.center(), eye_size(thumbs.height())));
        }
        spread_badge(app, ui, doc, p, (si, first), pos2(area.min.x + cell.label_x, top + row_h + 11.0), (area.x_range(), cell.label_room));
        if !slots.is_empty() {
            slots.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
            let rtl_spread = match (slots.first(), slots.last()) {
                (Some(a), Some(b)) if slots.len() > 1 => a.0 > b.0,
                _ => doc.settings.facing_pages && doc.settings.right_to_left_binding,
            };
            let clip = ui.clip_rect();
            let visible_row = row.intersect(clip);
            if si + 1 == range.end {
                // Pages dropped after a spread that doesn't shuffle don't go into it.
                let off = if sp.allow_shuffle { BESIDE } else { SIDE };
                let edge = if rtl_spread {
                    slots.first().map(|(_, r)| ((r.min.x - off).max(row.min.x + 1.0), r.min.y, r.max.y))
                } else {
                    slots.last().map(|(_, r)| ((r.max.x + off).min(row.max.x - 1.0), r.min.y, r.max.y))
                };
                if let Some((x, y_top, y_bot)) = edge {
                    let y0 = (y_top - 2.0).max(clip.min.y);
                    let y1 = (y_bot + 2.0).min(clip.max.y);
                    if x >= clip.min.x && x <= clip.max.x && y1 > y0 {
                        last_edge = Some((x, y0, y1));
                    }
                }
            }
            if visible_row.is_positive() {
                let stacked = p.opts.pages_vertical;
                let gaps = (area.min.x + cell.gaps.0, area.min.x + cell.gaps.1);
                let target = SpreadDropTarget { doc, si, first, slots, rtl_spread, stacked, row, gaps, clip, copyable };
                if let Some((resolved, _)) = drag::zone_target::<PageDrag, _>(
                    ui,
                    ui.scope_id().with(("pages_spread_drop", si)),
                    DropZone::new(ui.layer_id(), visible_row),
                    &target,
                ) {
                    *drop = Some(resolved);
                }
            }
        }
    }
    last_edge
}

/// `shown` with `words` as its accessible description, when there are any.
fn described<C: Props>(shown: C, words: String) -> C {
    if words.is_empty() { shown } else { shown.description(words) }
}

/// The height of the parent's prefix in a thumbnail's corner.
const PREFIX_H: f32 = 10.0;
/// How much of its strength the picture of a page on a hidden spread keeps.
const HIDDEN_FADE: f32 = 0.35;

/// What a thumbnail shows about its page or parent, in words for a screen reader.
struct Told<'a> {
    selected: bool,
    targeted: bool,
    label: Option<(&'a PageLabel, LabelSource)>,
    icons: Slots,
    /// Its spread is hidden.
    hidden: bool,
}

impl Told<'_> {
    fn words(&self, lang: &str) -> String {
        let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
        let label = self.label.filter(|(label, _)| **label != PageLabel::None).map(|(label, from)| {
            let pattern = if from == LabelSource::Parent { "colour label {name} from parent" } else { "colour label {name}" };
            tr(pattern).replace("{name}", &tr(label.name()))
        });
        let icons = StateIcon::ALL.into_iter().zip(self.icons).filter(|(_, on)| *on).map(|(icon, _)| tr(icon.words()));
        let mut words: Vec<String> = Vec::new();
        words.extend(self.selected.then(|| tr("selected")));
        words.extend(self.targeted.then(|| tr("targeted")));
        words.extend(label);
        words.extend(icons);
        words.extend(self.hidden.then(|| tr("Hidden")));
        words.join(", ")
    }
}

/// A page's thumbnail as the panel places it: the page and its spread, where it lies, its parent's prefix with
/// whether the badge is at the left, and its state icons, which show beside the spread.
struct Thumbnail {
    abs: usize,
    si: usize,
    at: Rect,
    prefix: Option<(String, bool)>,
    icons: Slots,
}

/// One page's thumbnail: a single click selects it (with Shift/Cmd range and toggle selection),
/// a double click (or Enter/Space) navigates to it, a drag moves or copies the dragged pages,
/// a parent dropped on it applies, and its menu acts on the selection.
fn page(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, p: &Plan, shown: Thumbnail, drop: &mut Option<PageDrop>) {
    let Thumbnail { abs, si, at, prefix, icons } = shown;
    let ctx = ui.ctx().clone();
    let selected = p.selected_pages.contains(&abs);
    let name = app.session.page_label(abs);
    let drag_pages = if selected && p.selected_pages.len() > 1 { p.selected_pages.clone() } else { vec![abs] };
    let badge = if drag_pages.len() > 1 { crate::i18n::count_label(&app.ui.language, "pages", drag_pages.len()) } else { name.clone() };
    let shown_page = doc.page(abs);
    let id = shown_page.map(|page| page.id);
    let hidden = doc.spreads.get(si).is_some_and(|sp| sp.hidden);
    let label = shown_page.map(|page| doc.page_color_label(page)).and_then(|(label, from)| Some((label?, from)));
    let told = Told { selected, targeted: p.target == Some(abs), label, icons, hidden }.words(&app.ui.language);
    let label = label.and_then(|(label, _)| LabelBar::new(label, &Tokens::get(&ctx)));
    let tex = (p.thumbnails && ui.is_rect_visible(at)).then_some(id).flatten().and_then(|id| thumb(app, &ctx, ThumbOf::Page(id), p.th));
    let held = p.pages_naming.held;
    let out = described(PageCell::button(format!("Page {name}")), told)
        .drags(p.pages_naming, PageDrag::Pages(drag_pages), badge)
        .id_salt(("pages_page", abs))
        .chosen(selected)
        .takes(takes_parent, false)
        .painted(move |painter, rect, look| {
            let tint = if selected { SELECTED_TINT } else { Color32::WHITE };
            let tint = if hidden { tint.gamma_multiply(HIDDEN_FADE) } else { tint };
            match &tex {
                Some(tex) => {
                    painter.image(tex.id(), rect, full_uv(), tint);
                }
                None => {
                    painter.rect_filled(rect, 0.0, tint);
                }
            }
            painter.rect_stroke(rect, 0.0, Stroke::new(0.5, crate::canvas::marks::PAGE_EDGE), StrokeKind::Inside);
            if let Some((prefix, left)) = prefix {
                let galley = painter.layout_no_wrap(prefix, crate::theme::semibold(9.5), Color32::BLACK);
                let w = galley.size().x + 2.0;
                let badge = if left {
                    Rect::from_min_size(rect.left_top(), vec2(w, PREFIX_H))
                } else {
                    Rect::from_min_size(rect.right_top() - vec2(w, 0.0), vec2(w, PREFIX_H))
                };
                painter.rect_filled(badge, 0.0, Color32::WHITE);
                painter.galley(badge.min + vec2(1.0, -0.5), galley, Color32::BLACK);
            }
            if look.over {
                painter.rect_stroke(rect, 0.0, Stroke::new(2.0, BADGE), StrokeKind::Inside);
            }
        })
        .show_at(ui, at);
    if let Some(label) = label {
        let bar = PageCell::plain().id_salt(("pages_label", abs)).painted(move |painter, rect, _| label.paint(painter, rect));
        bar.show_at(ui, LabelBar::under(at));
    }
    if let Some(click) = out.click.filter(|_| !held) {
        let goes = !click.mods.shift && !click.mods.cmd && (click.double || click.by_key);
        let pick = |app: &mut DesignApp| {
            select_parent(app, None);
            if click.mods.shift {
                select_page_range(app, doc, p.cur, abs, click.mods.cmd, p.editing_parents);
            } else if click.mods.cmd {
                toggle_page_selection(app, doc, p.cur, abs, p.editing_parents);
            } else {
                select_single_page(app, doc, abs);
            }
        };
        if goes {
            // One action: Cancel, when the page is hidden, gives back what was picked before.
            crate::canvas::hidden::action(app, "", |app| {
                pick(app);
                go_to_page_clicked(app, abs);
            });
        } else {
            pick(app);
        }
    }
    if let Some((PageDrag::Parent { parent, pages }, _)) = out.dropped {
        *drop = Some(PageDrop::ApplyParent { parent, pages, target: abs });
    }
    let label = crate::i18n::tr(&app.ui.language, "Pages").to_owned();
    let entries = || {
        let mut entries = page_entries(app, (doc, &p.layouts), &p.selected_pages, (abs, si), true, None);
        entries.extend(select_by_name_entries(&app.ui.language, NamedList::Pages));
        entries
    };
    if let Some(act) = context_menu(ui, label, &out.response, entries) {
        act.run(app, doc, &p.layouts);
    }
}

/// The marker over the first page of a section: the keyboard, a screen reader or a double click opens the page's
/// numbering options (a single pointer click only selects, as on a page).
fn section_marker(app: &mut DesignApp, ui: &mut Ui, p: &Plan, abs: usize, center: Pos2) {
    let label =
        format!("{}: {}", crate::i18n::tr(&app.ui.language, "Numbering & Section Options…").trim_end_matches('…'), app.session.page_label(abs));
    let ink = Tokens::get(ui.ctx()).icon;
    let out = PageCell::button(label)
        .id_salt(("pages_section", abs))
        .painted(move |painter, rect, _| {
            let c = rect.center();
            painter.add(egui::Shape::convex_polygon(vec![c + vec2(-4.5, -3.0), c + vec2(4.5, -3.0), c + vec2(0.0, 3.0)], ink, Stroke::NONE));
        })
        .show_at(ui, Rect::from_center_size(center, vec2(12.0, 8.0)));
    if out.click.is_some_and(|click| click.double || click.by_key) && !p.pages_naming.held {
        section_options(app, abs);
    }
}

/// A spread's label under its thumbnails, with the badge on the spread of the targeted page; a click selects its pages
/// and goes to the spread (Shift/Cmd adjusts selection without navigating), and a drag carries all of them. A label
/// wider than `room` or the panel is cut short and shown whole in its tooltip.
fn spread_badge(
    app: &mut DesignApp,
    ui: &mut Ui,
    doc: &designcraft_doc::Document,
    p: &Plan,
    (si, first): (usize, usize),
    center: Pos2,
    (area, room): (egui::Rangef, f32),
) {
    let ShownLabel { text: label, spoken } = shown_label(app, doc, si);
    // White on the badge; the theme's text colour elsewhere, so it reads on a light panel.
    let badge = p.cur_spread == Some(si) && !p.editing_parents;
    let ink = if badge { Color32::WHITE } else { Tokens::get(ui.ctx()).text_strong };
    let mut job = LayoutJob::simple_singleline(label.clone(), crate::theme::semibold(11.0), ink);
    job.wrap = TextWrapping::truncate_at_width(room.min(area.span()) - 7.0);
    let galley = ui.painter().layout_job(job);
    let half = galley.size().x / 2.0 + 3.5;
    // A label wider than its page moves over to stay in the panel.
    let x = center.x.min(area.max - half).max(area.min + half);
    let at = Rect::from_center_size(pos2(x, center.y), vec2(2.0 * half, 12.5));
    let len = doc.spreads.get(si).map_or(1, |sp| sp.pages.len());
    let dragged = if len > 1 { crate::i18n::count_label(&app.ui.language, "pages", len) } else { label.clone() };
    let mut cell = PageCell::button(spoken.unwrap_or_else(|| label.clone())).id_salt(("pages_spread_label", si)).drags(
        p.pages_naming,
        PageDrag::Pages((first..first.saturating_add(len)).collect()),
        dragged,
    );
    if galley.elided {
        cell = cell.tooltip(label);
    }
    let out = cell
        .painted(move |painter, rect, _| {
            if badge {
                painter.rect_filled(rect, 0.0, BADGE);
            }
            let text_at = rect.center() - galley.size() / 2.0;
            painter.galley(text_at, galley, ink);
        })
        .show_at(ui, at);
    if let Some(click) = out.click.filter(|_| !p.pages_naming.held) {
        if click.mods.shift || click.mods.cmd {
            select_parent(app, None);
            select_spread_pages(app, doc, (first, len), (click.mods.shift, click.mods.cmd), (p.cur, p.editing_parents));
        } else {
            crate::canvas::hidden::action(app, "", |app| {
                select_parent(app, None);
                select_spread_pages(app, doc, (first, len), (false, false), (p.cur, p.editing_parents));
                go_to_page_clicked(app, first);
            });
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Footer

/// What a pick in the Edit page size menu does.
enum SizePick {
    /// A preset's size for the current page, in its orientation.
    Preset(f64, f64),
    /// Custom Page Size…, from the page's size.
    Custom(f64, f64),
}

/// An action of the footer.
fn footer_button(ui: &mut Ui, icon: &'static str, selected: bool, enabled: bool, label: &str, id: egui::Id, popup: bool) -> egui::Response {
    let mut button = IconButton::new(IconSpec::svg(crate::icons::id(icon)))
        .label(label.to_owned())
        .id(id)
        .size(craft_theme::ControlSize::Sm)
        .variant(Variant::GHOST)
        .enabled(enabled)
        .selected(selected)
        .tooltip(label.to_owned());
    if popup {
        button = button.popup(PopupKind::Menu);
    }
    button.show(ui).response
}

/// The rows of the Edit page size menu: InDesign's presets for page `cur`, in its orientation, then Custom Page Size….
fn size_rows(ui: &mut Ui, lang: &str, doc: &designcraft_doc::Document, cur: usize) -> Option<SizePick> {
    let (si, pi) = doc.page_loc(cur)?;
    let pg = &doc.spreads[si].pages[pi];
    let landscape = pg.width > pg.height;
    let current = crate::panels::properties::preset_name(pg.width, pg.height);
    let mut picked = None;
    for (name, w, h) in crate::panels::properties::PAGE_PRESETS {
        let (w, h) = if landscape { (h, w) } else { (w, h) };
        if MenuItem::new(crate::menus::row_label(crate::i18n::tr(lang, name))).id_salt(*name).radio_mark(current == *name).show(ui).ran {
            picked = Some(SizePick::Preset(*w, *h));
        }
    }
    Divider::horizontal().show(ui);
    if MenuItem::new(crate::menus::row_label(crate::i18n::tr(lang, "Custom Page Size…"))).id_salt("custom").show(ui).ran {
        picked = Some(SizePick::Custom(pg.width, pg.height));
    }
    picked
}

/// The footer in the interface language's direction, as the panel shows it: the entry the Pages footer workflow tests draw.
#[cfg(test)]
pub(super) fn footer(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, cur: usize) {
    let direction = if crate::i18n::is_rtl(&app.ui.language) { Direction::Rtl } else { Direction::Ltr };
    with_env(ui, |scope| scope.direction = Some(direction), |ui| footer_contents(app, ui, doc, cur));
}

/// The pages the footer's trash deletes: those selected, or page `cur` with no selection.
pub(super) fn trash_targets(app: &DesignApp, doc: &designcraft_doc::Document, cur: usize) -> Vec<usize> {
    explicit_selection(app, doc).unwrap_or_else(|| vec![cur])
}

fn footer_contents(app: &mut DesignApp, ui: &mut Ui, doc: &designcraft_doc::Document, cur: usize) {
    let delete_targets = trash_targets(app, doc, cur);
    let can_delete = !delete_targets.is_empty();
    let fallback_targets: Vec<usize> = explicit_selection(app, doc).filter(|v| !v.is_empty()).unwrap_or_else(|| vec![cur]);
    // A page has an absolute index: retire held input when its document, revision or current-page target changes.
    let target = app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision, st.editing_parents));
    let footer_id = ui.scope_id().with(("pages-footer", target, cur));
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let dragging = drag::active::<PageDrag>(ui.ctx()).is_some();
    ui.horizontal(|ui| {
        ui.set_min_height(FOOTER_H - 4.0);
        let counts = tr("{pages} Pages in {spreads} Spreads")
            .replace("{pages}", &doc.page_count().to_string())
            .replace("{spreads}", &doc.spreads.len().to_string());
        Text::new(counts).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if footer_button(ui, "trash", false, can_delete, &tr("Delete selected pages"), footer_id.with("trash"), false).clicked() && can_delete {
                let _ = crate::dialogs::delete_pages(app, delete_targets.clone());
            }
            // Create new page; pages dropped on it are duplicated at the end of the document.
            let create = tr("Create new page");
            let shown = DropAction::new(|payload: &PageDrag| matches!(payload, PageDrag::Pages(_)))
                .id(footer_id.with("plus-drop"))
                .show(ui, |ui, _| footer_button(ui, "plus", dragging, true, &create, footer_id.with("plus"), false));
            let plus = shown.inner.unwrap_or_else(|| shown.output.response.clone());
            match shown.output.dropped {
                Some(PageDrag::Pages(pages)) => {
                    let mut spreads: Vec<usize> = pages.iter().filter_map(|&p| doc.page_loc(p).map(|(si, _)| si)).collect();
                    spreads.sort_unstable();
                    spreads.dedup();
                    match spreads.as_slice() {
                        [si] => {
                            let _ = app.run("layout.pages.duplicateSpread", json!({"spread": si, "atEnd": true}));
                        }
                        [] => {}
                        _ => {
                            let _ = app.run("layout.pages.duplicateSpread", json!({"spreads": spreads, "atEnd": true}));
                        }
                    }
                }
                Some(PageDrag::Parent { .. }) => {}
                None => {
                    if plus.clicked() {
                        let after = fallback_targets.last().copied().unwrap_or(cur);
                        super::add_pages(app, after, 1);
                    }
                }
            }
            // Edit page size: InDesign's presets for the selected page(s), or Custom Page Size….
            let lead = fallback_targets.first().copied().unwrap_or(cur);
            let one_based: Vec<usize> = fallback_targets.iter().map(|&p| p + 1).collect();
            let size = footer_button(
                ui,
                "panel-pages",
                false,
                !super::selection::no_page(app, doc),
                &tr("Edit page size"),
                footer_id.with("panel-pages"),
                true,
            );
            let picked = Menu::new(tr("Edit page size"))
                .id(footer_id.with("size-menu"))
                .opened_by(&size, Trigger::Click)
                .show(ui, |ui, _| size_rows(ui, &lang, doc, lead))
                .inner
                .flatten();
            match picked {
                Some(SizePick::Preset(w, h)) => {
                    let _ = app.run("layout.pageSize", json!({"pages": one_based, "width": w, "height": h}));
                }
                Some(SizePick::Custom(width, height)) => {
                    app.ui.dialog =
                        Some(crate::dialogs::Dialog::new("cmd:layout.pageSize", json!({"pages": one_based, "width": width, "height": height})));
                }
                None => {}
            }
        });
    });
}
