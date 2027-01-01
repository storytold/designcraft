//! How the Print dialog's preview looks: the sheet, its numbers or its paper, with the pager and the choice of view.

use craft_theme::variant::Tone;
use craft_ui_widgets::buttons::IconButton;
use craft_ui_widgets::choice::Segmented;
use craft_ui_widgets::contract::{
    Bind, Entry, Gap, LeastWidth, Politeness, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, TooltipSpec, announce,
};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::style::TypeRole;
use designcraft_geom::format_measure;
use egui::{Align2, Color32, CursorIcon, FontId, Key, Mesh, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::{Fit, PagePicture, PreviewModel, Shown, corners};
use crate::i18n::tr;
use crate::theme::Tokens;

/// The room of the picture, which is the same in every view, so the list over it stays where it is.
const WIDTH: u16 = 208;
const HEIGHT: f32 = 208.0;

/// The least height of the picture.
const LEAST_HEIGHT: f32 = 90.0;

/// The height of the picture in a window `window` high: what a window lower than [`shell::SIZE`](super::super::shell::SIZE) lacks
/// comes off it down to [`LEAST_HEIGHT`], for the buttons and the lines under it.
pub(super) fn height_in(window: Option<f32>) -> f32 {
    let lacks = window.map_or(0.0, |window| (super::super::shell::SIZE.y - window).max(0.0));
    (HEIGHT - lacks).max(LEAST_HEIGHT).round()
}

/// The room between the picture's frame and what it shows, and what the Paper view's sizes take beside the paper.
const INSET: f32 = 8.0;
const SIZES: Vec2 = vec2(46.0, 16.0);

/// How much of what misses the paper is shown on each side, as a share of the paper's own side: more would leave the paper
/// too small to see.
const BEYOND: f32 = 0.5;

/// What a zoom button multiplies the scale by or divides it by.
const ZOOM_STEP: f32 = 1.5;

/// The most the paper is enlarged: this many times its own size, and a small one this many times its size as a whole sheet.
const MOST_ZOOM: f32 = 4.0;

/// How far an arrow key moves the picture, as a share of its room.
const ARROW_STEP: f32 = 0.25;

/// The room between two lines of a hatch, and the thinnest stroke that can be seen.
const HATCH: f32 = 5.0;
const THIN: f32 = 0.75;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum View {
    /// The pages on the paper, with marks, bleed and slug.
    #[default]
    Standard,
    /// The settings in numbers.
    Text,
    /// The paper with its printable area, without the pages.
    Paper,
}

impl View {
    /// Each view's name in the draft and on its button.
    const ALL: [(View, &str, &str); 3] = [(View::Standard, "standard", "Standard"), (View::Text, "text", "Text"), (View::Paper, "paper", "Paper")];

    pub(super) fn key(self) -> &'static str {
        Self::ALL.into_iter().find(|(view, ..)| *view == self).map_or("standard", |(_, key, _)| key)
    }

    /// The view named `key`, the standard one for any other name.
    pub(super) fn named(key: &str) -> Self {
        Self::ALL.into_iter().find(|(_, name, _)| *name == key).map(|(view, ..)| view).unwrap_or_default()
    }
}

/// How far the picture is zoomed in, and on what.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Zoom {
    /// The scale as a multiple of the whole sheet's, which is the least.
    factor: f32,
    /// The point of the paper in the middle of the picture; `None`: the middle of the sheet.
    middle: Option<Pos2>,
}

impl Default for Zoom {
    /// The whole sheet.
    fn default() -> Self {
        Zoom { factor: 1.0, middle: None }
    }
}

impl Zoom {
    fn is_whole(self) -> bool {
        self.factor <= 1.0
    }
}

/// What of the sheet is seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Seen {
    /// Screen pixels to a point of the paper.
    pub(super) pixels: f32,
    /// The part of the paper, in its points.
    pub(super) paper: Rect,
}

/// What the user did with the preview in this pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Used {
    /// The sheet asked for, from 1.
    pub(super) sheet: Option<usize>,
    pub(super) view: Option<View>,
    pub(super) zoom: Option<Zoom>,
    /// Screen pixels to a point of the paper in the standard view of the whole sheet.
    pub(super) pixels: Option<f32>,
    /// What the standard view shows.
    pub(super) seen: Option<Seen>,
}

/// Shows `model` as `view`, `zoom`ed, with the pictures of each of its pages.
pub(super) fn show(ui: &mut Ui, lang: &str, model: &PreviewModel, pictures: &[Shown], (view, zoom): (View, Zoom), height: f32) -> Used {
    let mut used = Used::default();
    let failed = pictures.iter().any(|page| page.whole == PagePicture::Failed);
    Stack::new().width(LeastWidth::Points(WIDTH)).gap(Gap::Item).show(ui, |ui, _| {
        let mut frame = None;
        match view {
            View::Text if model.message.is_none() => rows(ui, lang, model, failed, height),
            _ => (used, frame) = picture(ui, lang, model, pictures, (view, zoom), height),
        }
        let views = View::ALL.map(|(view, _, name)| Entry::new(view, tr(lang, name).to_owned()));
        let picked = Segmented::new(tr(lang, "Preview view").to_owned(), Bind::given(view), &views).id_salt("print_preview_view").show(ui);
        used.view = picked.events.committed().copied().filter(|picked| *picked != view);
        // Over the lines, so the arrows stay in place while the number of lines changes from sheet to sheet.
        Row::new().gap(Gap::Item).wrap(true).show(ui, |ui, _| {
            if model.message.is_none() && model.count > 1 {
                used.sheet = pager(ui, lang, model.number, model.count);
            }
            let now = used.zoom.unwrap_or(zoom);
            used.zoom = zoom_buttons(ui, lang, frame.filter(|_| model.message.is_none()), now).or(used.zoom);
        });
        if !model.readout.is_empty() {
            let line = Text::new(model.readout.clone()).role(TypeRole::Caption).sizing(Sizing::FillWidth);
            if matches!(model.fit, Some(Fit::OffPaper | Fit::OffPrintable)) { line.tone(Tone::Bad) } else { line.shade(Shade::Muted) }.show(ui);
        }
        for note in &model.notes {
            Text::new(note.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        }
    });
    used
}

/// A button under the picture; `why` says why it is out of use. With a reason it stays a stop for the keyboard: one that lost
/// the focus by its own last step would leave the next Enter to the dialog, which prints.
fn step_button(ui: &mut Ui, lang: &str, icon: &'static str, name: &str, why: Option<&str>) -> bool {
    let name = tr(lang, name).to_owned();
    let mut button = IconButton::new(IconSpec::svg(craft_behavior::IconId::new(icon))).label(name.clone()).id_salt(icon);
    if let Some(why) = why {
        button = button.enabled(false).tooltip(TooltipSpec::new(name).disabled_text(tr(lang, why).to_owned()));
    }
    button.show(ui).clicked()
}

/// The buttons to the sheets before and after the sheet `number` of `count`.
fn pager(ui: &mut Ui, lang: &str, number: usize, count: usize) -> Option<usize> {
    let mut to = None;
    Row::new().gap(Gap::Item).show(ui, |ui, _| {
        if step_button(ui, lang, "chevron_left", "Previous", (number <= 1).then_some("This is the first sheet")) {
            to = Some(number - 1);
        }
        Text::new(tr(lang, "{n} of {count}").replace("{n}", &number.to_string()).replace("{count}", &count.to_string())).show(ui);
        if step_button(ui, lang, "chevron_right", "Next", (number >= count).then_some("This is the last sheet")) {
            to = Some(number + 1);
        }
    });
    to
}

/// The buttons that zoom the picture in its `frame`, out of use without one.
fn zoom_buttons(ui: &mut Ui, lang: &str, frame: Option<Frame>, zoom: Zoom) -> Option<Zoom> {
    let mut to = None;
    Row::new().id_salt("print_preview_zoom").gap(Gap::Tight).show(ui, |ui, _| {
        let none = frame.is_none().then_some("There is no picture to zoom");
        let largest = frame.is_some_and(|frame| zoom.factor >= frame.most()).then_some("The zoom is at its largest");
        let whole = zoom.is_whole().then_some("The whole sheet is shown");
        let by = |by: f32| move |frame: Frame| frame.zoomed(zoom, by, frame.room.center());
        let mut button = |ui: &mut Ui, icon: &'static str, name: &str, why: Option<&str>, zoomed: &dyn Fn(Frame) -> Zoom| {
            if step_button(ui, lang, icon, name, none.or(why))
                && let Some(frame) = frame
            {
                let next = zoomed(frame);
                announce(ui.ctx(), frame.in_words(lang, next), Politeness::Polite);
                to = Some(next);
            }
        };
        button(ui, "zoom_out", "Zoom Out", whole, &by(1.0 / ZOOM_STEP));
        button(ui, "zoom_in", "Zoom In", largest, &by(ZOOM_STEP));
        button(ui, "scan", "Show Whole Sheet", whole, &|_| Zoom::default());
    });
    to
}

/// The Text view: what the job is set to, a line for each.
fn rows(ui: &mut Ui, lang: &str, model: &PreviewModel, failed: bool, height: f32) {
    Stack::new().fill_width().room_height(height).show(ui, |ui, _| {
        Stack::new().fill().gap(Gap::Item).scroll(Scroll::vertical()).show(ui, |ui, _| {
            let failure = failed.then(|| (tr(lang, "Warning:").to_owned(), tr(lang, "The page preview could not be drawn").to_owned()));
            for (label, value) in model.rows.iter().chain(&failure) {
                let label = label.trim_end_matches(':');
                Text::new(format!("{label}: {value}")).role(TypeRole::Caption).sizing(Sizing::FillWidth).show(ui);
            }
        });
    });
}

/// The picture of the Standard or the Paper view, and the frame a zoom of it acts on. A pinch or a turn of the wheel with Cmd
/// or Ctrl zooms at the pointer; dragging, the wheel and the arrow keys move a picture that is zoomed in.
fn picture(ui: &mut Ui, lang: &str, model: &PreviewModel, pictures: &[Shown], (view, zoom): (View, Zoom), height: f32) -> (Used, Option<Frame>) {
    let tokens = Tokens::get(ui.ctx());
    let (_, room) = ui.allocate_space(vec2(f32::from(WIDTH), height));
    // The run that measures the dialog has the picture at another place: only the one that is shown takes the pointer.
    if craft_ui::runtime::measure::active(ui.ctx()) {
        return (Used::default(), None);
    }
    let paper = view == View::Paper && model.message.is_none();
    let frame = if paper { paper_frame(room, model) } else { Frame { area: shown_area(model), room: room.shrink(INSET) } };
    let before = if model.message.is_none() { zoom } else { Zoom::default() };
    let sense = if before.is_whole() { Sense::hover() } else { Sense::drag() | Sense::focusable_noninteractive() };
    let response = ui.interact(room, ui.scope_id().with("print_preview_picture"), sense);
    let zoom = if model.message.is_none() && ui.is_enabled() { gestures(ui, &response, &frame, before) } else { before };
    let mut used = Used { zoom: Some(zoom).filter(|now| *now != before), ..Used::default() };

    let said = match view {
        View::Paper => paper_in_words(lang, model),
        _ => model.message.clone().unwrap_or_else(|| model.readout.clone()),
    };
    let said = if zoom.is_whole() { said } else { format!("{said}. {}", frame.in_words(lang, zoom)) };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), format!("{}: {said}", tr(lang, "Preview"))));
    let edge = if response.has_focus() { Stroke::new(2.0, tokens.accent) } else { Stroke::new(1.0, tokens.border) };
    ui.painter_at(room).rect(room, f32::from(tokens.radius), tokens.well, edge, StrokeKind::Inside);
    let painter = ui.painter_at(room.shrink(edge.width));
    let place = frame.placed(zoom);
    if paper {
        paint_paper(&painter, room, &place, lang, model, &tokens);
        return (used, Some(frame));
    }
    let pixels = ui.ctx().pixels_per_point();
    used.pixels = Some(frame.placed(Zoom::default()).scale * pixels);
    used.seen = Some(Seen { pixels: place.scale * pixels, paper: place.on_paper(painter.clip_rect()) });
    paint_sheet(&painter, &place, model, pictures, &tokens);
    if let Some(text) = &model.message {
        let on = place.rect(Rect::from_min_size(Pos2::ZERO, model.paper)).shrink(INSET);
        let text = painter.layout(text.clone(), FontId::proportional(11.0), Color32::from_gray(60), on.width().max(60.0));
        painter.galley(on.center() - text.size() / 2.0, text, Color32::BLACK);
    }
    (used, Some(frame))
}

/// The zoom after what the pointer and the arrow keys do in this pass to the picture `response`.
fn gestures(ui: &Ui, response: &Response, frame: &Frame, mut zoom: Zoom) -> Zoom {
    if let Some(at) = response.hover_pos() {
        let (by, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
        if by != 1.0 {
            zoom = frame.zoomed(zoom, by, at);
        } else if scroll != Vec2::ZERO {
            zoom = frame.moved(zoom, scroll);
        }
    }
    if zoom.is_whole() {
        return zoom;
    }
    if response.dragged() {
        zoom = frame.moved(zoom, response.drag_delta());
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    if response.has_focus() {
        // Tab and Escape stay with the dialog.
        let arrows = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, arrows));
        // The picture goes the other way than what is seen of it.
        let keys = [(Key::ArrowLeft, Vec2::X), (Key::ArrowRight, -Vec2::X), (Key::ArrowUp, Vec2::Y), (Key::ArrowDown, -Vec2::Y)];
        for (key, way) in keys {
            let times = ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key));
            if times > 0 {
                zoom = frame.moved(zoom, way * frame.room.size() * ARROW_STEP * times as f32);
            }
        }
    }
    zoom
}

/// The part of the sheet, in points of the paper, that the whole sheet shows: the paper and what misses it, as far as
/// [`BEYOND`].
fn shown_area(model: &PreviewModel) -> Rect {
    let paper = Rect::from_min_size(Pos2::ZERO, model.paper);
    let shown = model.pages.iter().map(|page| page.at).chain(model.bleed).chain(model.slug).chain(model.tiles.iter().copied());
    let shown = shown.chain(model.overflow.iter().copied()).fold(paper, Rect::union);
    shown.intersect(paper.expand2(paper.size() * BEYOND))
}

/// What a zoom acts on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    /// The part of the sheet that is shown as a whole, in points of the paper.
    pub(super) area: Rect,
    /// Its room on the screen.
    pub(super) room: Rect,
}

impl Frame {
    /// The area in the room: as a whole in the middle and as large as it fits, or zoomed in without leaving room beside it.
    pub(super) fn placed(&self, zoom: Zoom) -> Placement {
        let whole = Placement::fit(self.area, self.room);
        let Some(middle) = zoom.middle.filter(|_| !zoom.is_whole()) else { return whole };
        let scale = whole.scale * zoom.factor.min(self.most());
        let mut origin = self.room.center() - middle.to_vec2() * scale;
        for axis in 0..2 {
            let (from, to) = (self.area.min[axis] * scale, self.area.max[axis] * scale);
            origin[axis] = if to - from <= self.room.size()[axis] {
                self.room.center()[axis] - (from + to) / 2.0
            } else {
                origin[axis].max(self.room.max[axis] - to).min(self.room.min[axis] - from)
            };
        }
        Placement { origin, scale }
    }

    /// The largest factor.
    fn most(&self) -> f32 {
        (MOST_ZOOM / Placement::fit(self.area, self.room).scale).max(MOST_ZOOM)
    }

    /// `zoom` times `by`, with what is at `at` on the screen staying there as far as the area fills the room.
    pub(super) fn zoomed(&self, zoom: Zoom, by: f32, at: Pos2) -> Zoom {
        let before = self.placed(zoom);
        let factor = (zoom.factor * by).min(self.most());
        // What is left of the factor when steps in and out have been rounded is no zoom.
        if factor < 1.01 {
            return Zoom::default();
        }
        let scale = Placement::fit(self.area, self.room).scale * factor;
        let middle = before.on_paper(Rect::from_min_max(at, at)).min + (self.room.center() - at) / scale;
        self.settled(Zoom { factor, middle: Some(middle) })
    }

    /// `zoom` with the picture moved `by` points on the screen.
    pub(super) fn moved(&self, zoom: Zoom, by: Vec2) -> Zoom {
        let scale = self.placed(zoom).scale;
        self.settled(Zoom { middle: zoom.middle.map(|middle| middle - by / scale), ..zoom })
    }

    /// `zoom` with the middle it is shown with, so a way past the edge isn't kept and gone back first.
    fn settled(&self, zoom: Zoom) -> Zoom {
        let center = self.room.center();
        Zoom { middle: zoom.middle.map(|_| self.placed(zoom).on_paper(Rect::from_min_max(center, center)).min), ..zoom }
    }

    /// How large the paper is shown with `zoom`, in percent of its own size.
    fn in_words(&self, lang: &str, zoom: Zoom) -> String {
        if zoom.is_whole() {
            return tr(lang, "Whole sheet").to_owned();
        }
        tr(lang, "Zoom {n}%").replace("{n}", &format!("{:.0}", self.placed(zoom).scale * 100.0))
    }
}

/// Where the points of the paper are on the screen.
#[derive(Clone, Copy, Debug)]
pub(super) struct Placement {
    origin: Pos2,
    pub(super) scale: f32,
}

impl Placement {
    fn fit(area: Rect, room: Rect) -> Self {
        let scale = (room.width() / area.width().max(1.0)).min(room.height() / area.height().max(1.0));
        Placement { origin: room.center() - area.center().to_vec2() * scale, scale }
    }

    /// What of the paper is at `r` on the screen.
    pub(super) fn on_paper(&self, r: Rect) -> Rect {
        let at = |p: Pos2| ((p - self.origin) / self.scale).to_pos2();
        Rect::from_min_max(at(r.min), at(r.max))
    }

    fn at(&self, p: Pos2) -> Pos2 {
        self.origin + p.to_vec2() * self.scale
    }

    pub(super) fn rect(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.at(r.min), self.at(r.max))
    }
}

fn paint_sheet(painter: &Painter, place: &Placement, model: &PreviewModel, pictures: &[Shown], tokens: &Tokens) {
    let paper = place.rect(Rect::from_min_size(Pos2::ZERO, model.paper));
    painter.rect(paper, 0.0, Color32::WHITE, Stroke::new(1.0, tokens.border), StrokeKind::Outside);
    if model.message.is_some() {
        return;
    }
    // What the printer puts on the paper ends where it can't print.
    let printed = model.printable.map_or(paper, |area| place.rect(area).intersect(paper));
    let ink = painter.with_clip_rect(printed.intersect(painter.clip_rect()));
    for (at, page) in model.pages.iter().enumerate() {
        let area = place.rect(page.at);
        match pictures.get(at) {
            Some(Shown { whole: PagePicture::Ready(texture), tiles }) => {
                let page = OnSheet::new(area, model);
                ink.add(Shape::mesh(page.mesh(*texture, Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0)))));
                for tile in tiles {
                    ink.add(Shape::mesh(page.mesh(tile.texture, tile.part)));
                }
            }
            _ => {
                ink.text(area.center(), Align2::CENTER_CENTER, &page.name, FontId::proportional(11.0), Color32::from_gray(90));
            }
        }
    }
    paint_marks(&ink, place, model);
    if model.printable.is_some() {
        for line in unprintable(paper, printed).into_iter().flat_map(|part| hatch_lines(part.intersect(painter.clip_rect()), HATCH, false)) {
            painter.line_segment(line, Stroke::new(THIN, Color32::from_gray(170)));
        }
    }
    for page in &model.pages {
        painter.rect_stroke(place.rect(page.at), 0.0, Stroke::new(1.0, Color32::from_gray(110)), StrokeKind::Middle);
    }
    if let Some(bleed) = model.bleed {
        painter.rect_stroke(place.rect(bleed), 0.0, Stroke::new(1.0, tokens.accent), StrokeKind::Middle);
    }
    for (area, dash, color) in
        model.slug.iter().map(|slug| (slug, 2.0, tokens.accent)).chain(model.tiles.iter().map(|tile| (tile, 5.0, Color32::from_gray(70))))
    {
        // Dashes that can't be seen are left out: on a sheet zoomed in there are many.
        let area = place.rect(*area).intersect(painter.clip_rect().expand(10.0));
        if !area.is_positive() {
            continue;
        }
        let mut around = corners(area).to_vec();
        around.push(around[0]);
        painter.extend(Shape::dashed_line(&around, Stroke::new(1.0, color), dash, 2.5));
    }
    // Hatched as well as red, so the color isn't the only sign.
    for area in model.overflow.iter().map(|area| place.rect(*area)) {
        painter.rect_filled(area, 0.0, tokens.bad.gamma_multiply(0.3));
        for line in hatch_lines(area.intersect(painter.clip_rect()), HATCH, true) {
            painter.line_segment(line, Stroke::new(1.0, tokens.bad));
        }
    }
}

/// The marks at their place and size, no stroke thinner than can be seen.
fn paint_marks(ink: &Painter, place: &Placement, model: &PreviewModel) {
    let marks = &model.marks;
    let stroke = Stroke::new((marks.weight * place.scale).max(THIN), Color32::BLACK);
    for (area, cmyk) in &marks.bars {
        let area = place.rect(*area);
        ink.rect(area, 0.0, on_screen(*cmyk, model.gray), Stroke::new(0.5, Color32::from_gray(120)), StrokeKind::Inside);
    }
    for [from, to] in &marks.lines {
        ink.line_segment([place.at(*from), place.at(*to)], stroke);
    }
    for (center, radius) in &marks.circles {
        ink.circle_stroke(place.at(*center), radius * place.scale, stroke);
    }
    // The page information is too small to read here: a line stands for it.
    if let Some(info) = marks.info {
        let line = place.rect(info);
        ink.rect_filled(Rect::from_center_size(line.center(), vec2(line.width(), (line.height() * 0.5).max(1.0))), 0.0, Color32::from_gray(150));
    }
}

/// How a page lies on the sheet: turned by quarters clockwise, and flipped left to right and top to bottom.
pub(super) struct OnSheet {
    /// Where the page's top left corner is.
    origin: Pos2,
    /// The ways along its top and down its left side.
    across: Vec2,
    down: Vec2,
}

impl OnSheet {
    /// The page of `model` over `area`.
    pub(super) fn new(area: Rect, model: &PreviewModel) -> Self {
        let mut around = corners(area);
        around.rotate_left(model.quarters % 4);
        let [mut origin, top_right, _, bottom_left] = around;
        let (mut across, mut down) = (top_right - origin, bottom_left - origin);
        if model.flipped.0 {
            origin += across;
            across = -across;
        }
        if model.flipped.1 {
            origin += down;
            down = -down;
        }
        OnSheet { origin, across, down }
    }

    /// How many times the page's `size` its width and its height are.
    pub(super) fn enlarged(&self, size: Vec2) -> Vec2 {
        vec2(self.across.length(), self.down.length()) / size
    }

    /// The part of the page, as shares of its sides, that is under `sheet`.
    pub(super) fn of_page(&self, sheet: Rect) -> Rect {
        let along = |p: Pos2, way: Vec2| (p - self.origin).dot(way) / way.length_sq().max(f32::EPSILON);
        let at = |p: Pos2| pos2(along(p, self.across), along(p, self.down));
        Rect::from_two_pos(at(sheet.min), at(sheet.max))
    }

    /// `texture`, which shows `part` of the page, in its place.
    fn mesh(&self, texture: egui::TextureId, part: Rect) -> Mesh {
        let mut mesh = Mesh::with_texture(texture);
        for (at, uv) in corners(part).into_iter().zip(corners(Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)))) {
            let pos = self.origin + self.across * at.x + self.down * at.y;
            mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: Color32::WHITE });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        mesh
    }
}

/// `cmyk`, each from 0 to 1, as a screen shows it.
fn on_screen([c, m, y, k]: [f32; 4], gray: bool) -> Color32 {
    let light = |ink: f32| (1.0 - ink.clamp(0.0, 1.0)) * (1.0 - k.clamp(0.0, 1.0));
    let [r, g, b] = [c, m, y].map(light);
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    let [r, g, b] = if gray { [luma; 3] } else { [r, g, b] }.map(|v| (v * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// The height of the lines under the paper in the Paper view.
fn foot_height(model: &PreviewModel) -> f32 {
    INSET + if model.feed.is_empty() { 18.0 } else { 46.0 }
}

/// The room of the paper in the Paper view: what its sizes and the lines under it leave of `room`.
fn paper_frame(room: Rect, model: &PreviewModel) -> Frame {
    let mut inside = room.shrink(INSET);
    inside.min.y += SIZES.y;
    inside.max.x -= SIZES.x;
    inside.max.y = room.max.y - foot_height(model);
    Frame { area: Rect::from_min_size(Pos2::ZERO, model.paper), room: inside }
}

/// The Paper view: the paper with its sizes, its printable area with the margins around it, how a custom paper is fed, and
/// the inks the job uses.
fn paint_paper(painter: &Painter, room: Rect, place: &Placement, lang: &str, model: &PreviewModel, tokens: &Tokens) {
    let whole = painter;
    let foot = Rect::from_min_max(pos2(room.min.x, room.max.y - foot_height(model)), room.max);
    let painter = &whole.with_clip_rect(Rect::from_min_max(room.min, foot.right_top()).intersect(whole.clip_rect()));
    let small = FontId::proportional(10.0);
    let measure = |points: f32| format_measure(f64::from(points), model.unit);
    let paper = place.rect(Rect::from_min_size(Pos2::ZERO, model.paper));
    painter.rect(paper, 0.0, Color32::WHITE, Stroke::new(1.0, tokens.border), StrokeKind::Outside);
    if model.paper_known {
        painter.text(paper.center_top() - vec2(0.0, 3.0), Align2::CENTER_BOTTOM, measure(model.paper.x), small.clone(), tokens.text);
        painter.text(paper.right_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, measure(model.paper.y), small.clone(), tokens.text);
    } else {
        let text = painter.layout(tr(lang, "The paper size is not known").to_owned(), small.clone(), Color32::from_gray(60), paper.width() - 8.0);
        painter.galley(paper.center() - text.size() / 2.0, text, Color32::BLACK);
    }
    if let Some(area) = model.printable {
        let printed = place.rect(area).intersect(paper);
        for line in unprintable(paper, printed).into_iter().flat_map(|part| hatch_lines(part.intersect(painter.clip_rect()), HATCH, false)) {
            painter.line_segment(line, Stroke::new(THIN, Color32::from_gray(150)));
        }
        painter.rect_stroke(printed, 0.0, Stroke::new(1.0, Color32::from_gray(90)), StrokeKind::Inside);
        let dark = Color32::from_gray(40);
        let edges = margins(model.paper, area);
        painter.text(printed.center_top() + vec2(0.0, 2.0), Align2::CENTER_TOP, measure(edges[0]), small.clone(), dark);
        painter.text(printed.center_bottom() - vec2(0.0, 2.0), Align2::CENTER_BOTTOM, measure(edges[2]), small.clone(), dark);
        // Those of the sides on lines of their own, so they don't meet on a narrow paper.
        painter.text(printed.left_center() + vec2(3.0, -7.0), Align2::LEFT_CENTER, measure(edges[3]), small.clone(), dark);
        painter.text(printed.right_center() + vec2(-3.0, 7.0), Align2::RIGHT_CENTER, measure(edges[1]), small.clone(), dark);
    }
    let painter = whole;
    let line = pos2(room.min.x + INSET, room.max.y - INSET - 5.0);
    let inks = mode_inks(&model.mode);
    for (at, ink) in inks.iter().enumerate() {
        // Plates stand apart, the inks of a composite overlap.
        let step = if model.mode == "separations" { 11.0 } else { 6.0 };
        let sign = Rect::from_center_size(line + vec2(4.0 + at as f32 * step, 0.0), Vec2::splat(9.0));
        painter.rect(sign, 1.0, *ink, Stroke::new(THIN, tokens.text_dim), StrokeKind::Inside);
    }
    painter.text(line + vec2(52.0, 0.0), Align2::LEFT_CENTER, &model.mode_name, small.clone(), tokens.text);
    // The largest paper on a line of its own, how it is fed under it.
    if let Some((largest, feed)) = model.feed.split_first() {
        let feed = feed.iter().map(|(name, value)| format!("{name} {value}")).collect::<Vec<_>>().join("  ");
        painter.text(line - vec2(0.0, 28.0), Align2::LEFT_CENTER, format!("{} {}", largest.0, largest.1), small.clone(), tokens.text);
        painter.text(line - vec2(0.0, 14.0), Align2::LEFT_CENTER, feed, small, tokens.text);
    }
}

/// What [`paint_paper`] shows, for a screen reader.
fn paper_in_words(lang: &str, model: &PreviewModel) -> String {
    let measure = |points: f32| format_measure(f64::from(points), model.unit);
    if let Some(text) = &model.message {
        return text.clone();
    }
    let mut said = vec![if model.paper_known {
        format!("{} {} × {}", tr(lang, "Paper"), measure(model.paper.x), measure(model.paper.y))
    } else {
        tr(lang, "The paper size is not known").to_owned()
    }];
    if let Some(area) = model.printable {
        let edges = margins(model.paper, area);
        said.extend(["Top", "Right", "Bottom", "Left"].iter().zip(edges).map(|(side, edge)| format!("{} {}", tr(lang, side), measure(edge))));
    }
    said.extend(model.feed.iter().map(|(name, value)| format!("{name} {value}")));
    said.push(model.mode_name.clone());
    said.join(", ")
}

/// The margins of the printable `area` of `paper`: top, right, bottom, left.
fn margins(paper: Vec2, area: Rect) -> [f32; 4] {
    [area.min.y, paper.x - area.max.x, paper.y - area.max.y, area.min.x]
}

/// The colors that stand for an output mode.
fn mode_inks(mode: &str) -> Vec<Color32> {
    let [cyan, magenta, yellow, black] =
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]].map(|ink| on_screen(ink, false));
    match mode {
        "gray" => vec![Color32::from_gray(128)],
        "rgb" => vec![Color32::from_rgb(230, 40, 40), Color32::from_rgb(40, 170, 60), Color32::from_rgb(50, 80, 220)],
        "cmyk" | "separations" => vec![cyan, magenta, yellow, black],
        _ => vec![Color32::WHITE],
    }
}

/// The parts of `paper` outside `printable`: above, below, left and right of it; the whole paper when the two do not meet.
fn unprintable(paper: Rect, printable: Rect) -> Vec<Rect> {
    let inside = printable.intersect(paper);
    if !inside.is_positive() {
        return vec![paper];
    }
    vec![
        Rect::from_min_max(paper.min, pos2(paper.max.x, inside.min.y)),
        Rect::from_min_max(pos2(paper.min.x, inside.max.y), paper.max),
        Rect::from_min_max(pos2(paper.min.x, inside.min.y), pos2(inside.min.x, inside.max.y)),
        Rect::from_min_max(pos2(inside.max.x, inside.min.y), pos2(paper.max.x, inside.max.y)),
    ]
}

/// The lines of a hatch over `area`, `step` apart: rising to the right, or falling with `falling`. Every line is one of a
/// set fixed on the screen, so the hatches of areas that touch run on into each other.
fn hatch_lines(area: Rect, step: f32, falling: bool) -> Vec<[Pos2; 2]> {
    if !(area.is_finite() && area.is_positive() && step > 0.0) {
        return Vec::new();
    }
    // Lines `step` apart stand this far apart along the x axis.
    let pace = step * std::f32::consts::SQRT_2;
    // A rising line is x + y = c on a screen whose y grows downwards, a falling one x - y = c.
    let (low, high) = if falling { (area.min.x - area.max.y, area.max.x - area.min.y) } else { (area.min.x + area.min.y, area.max.x + area.max.y) };
    let first = (low / pace).ceil();
    let count = ((high / pace).floor() - first + 1.0).max(0.0) as usize;
    (0..count)
        .map(|at| {
            let c = (first + at as f32) * pace;
            if falling {
                let (from, to) = (area.min.x.max(c + area.min.y), area.max.x.min(c + area.max.y));
                [pos2(from, from - c), pos2(to, to - c)]
            } else {
                let (from, to) = (area.min.x.max(c - area.max.y), area.max.x.min(c - area.min.y));
                [pos2(from, c - from), pos2(to, c - to)]
            }
        })
        .collect()
}
