//! How the Print dialog's preview looks: the sheet, its numbers or its paper, with the pager and the choice of view.

use craft_theme::variant::Tone;
use craft_ui_widgets::buttons::IconButton;
use craft_ui_widgets::choice::Segmented;
use craft_ui_widgets::contract::{Bind, Entry, Gap, LeastWidth, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::style::TypeRole;
use designcraft_geom::format_measure;
use egui::{Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::{Fit, PagePicture, PreviewModel, corners};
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

    fn next(self) -> Self {
        match self {
            View::Standard => View::Text,
            View::Text => View::Paper,
            View::Paper => View::Standard,
        }
    }
}

/// What the user did with the preview in this pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Used {
    /// The sheet asked for, from 1.
    pub(super) sheet: Option<usize>,
    pub(super) view: Option<View>,
    /// Screen pixels to a point of the paper in the standard view.
    pub(super) pixels: Option<f32>,
}

/// Shows `model` as `view`, with a picture for each of its pages.
pub(super) fn show(ui: &mut Ui, lang: &str, model: &PreviewModel, pictures: &[PagePicture], view: View, height: f32) -> Used {
    let mut used = Used::default();
    let failed = pictures.contains(&PagePicture::Failed);
    Stack::new().width(LeastWidth::Points(WIDTH)).gap(Gap::Item).show(ui, |ui, _| {
        match view {
            View::Text if model.message.is_none() => rows(ui, lang, model, failed, height),
            _ => used = picture(ui, lang, model, pictures, view, height),
        }
        let views = View::ALL.map(|(view, _, name)| Entry::new(view, tr(lang, name).to_owned()));
        let picked = Segmented::new(tr(lang, "Preview view").to_owned(), Bind::given(view), &views).id_salt("print_preview_view").show(ui);
        used.view = picked.events.committed().copied().filter(|picked| *picked != view).or(used.view);
        // Over the lines, so the arrows stay in place while the number of lines changes from sheet to sheet.
        if model.message.is_none() && model.count > 1 {
            used.sheet = pager(ui, lang, model.number, model.count);
        }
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

/// The buttons to the sheets before and after the sheet `number` of `count`.
fn pager(ui: &mut Ui, lang: &str, number: usize, count: usize) -> Option<usize> {
    let mut to = None;
    Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let mut step = |ui: &mut Ui, icon: &'static str, name: &str, target: Option<usize>| {
            let button = IconButton::new(IconSpec::svg(craft_behavior::IconId::new(icon))).label(tr(lang, name).to_owned()).enabled(target.is_some());
            if button.id_salt(icon).show(ui).clicked() {
                to = target;
            }
        };
        step(ui, "chevron_left", "Previous", number.checked_sub(1).filter(|to| *to > 0));
        Text::new(tr(lang, "{n} of {count}").replace("{n}", &number.to_string()).replace("{count}", &count.to_string())).show(ui);
        step(ui, "chevron_right", "Next", Some(number + 1).filter(|to| *to <= count));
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

/// The picture of the Standard or the Paper view. A click on it shows the next view, as the buttons under it do from the
/// keyboard.
fn picture(ui: &mut Ui, lang: &str, model: &PreviewModel, pictures: &[PagePicture], view: View, height: f32) -> Used {
    let tokens = Tokens::get(ui.ctx());
    let (_, room) = ui.allocate_space(vec2(f32::from(WIDTH), height));
    // The run that measures the dialog has the picture at another place: only the one that is shown takes the click.
    if craft_ui::runtime::measure::active(ui.ctx()) {
        return Used::default();
    }
    let response = ui.interact(room, ui.scope_id().with("print_preview_picture"), Sense::CLICK);
    let said = match view {
        View::Paper => paper_in_words(lang, model),
        _ => model.message.clone().unwrap_or_else(|| model.readout.clone()),
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), format!("{}: {said}", tr(lang, "Preview"))));
    let mut used = Used::default();
    if response.clicked() {
        used.view = Some(view.next());
    }
    let painter = ui.painter_at(room);
    painter.rect(room, f32::from(tokens.radius), tokens.well, Stroke::new(1.0, tokens.border), StrokeKind::Inside);
    if view == View::Paper && model.message.is_none() {
        paint_paper(&painter, room, lang, model, &tokens);
        return used;
    }
    let place = Placement::of(model, room.shrink(INSET));
    used.pixels = Some(place.scale * ui.ctx().pixels_per_point());
    paint_sheet(&painter, &place, model, pictures, &tokens);
    if let Some(text) = &model.message {
        let on = place.rect(Rect::from_min_size(Pos2::ZERO, model.paper)).shrink(INSET);
        let text = painter.layout(text.clone(), FontId::proportional(11.0), Color32::from_gray(60), on.width().max(60.0));
        painter.galley(on.center() - text.size() / 2.0, text, Color32::BLACK);
    }
    used
}

/// Where the points of the paper are on the screen.
#[derive(Clone, Copy, Debug)]
struct Placement {
    origin: Pos2,
    scale: f32,
}

impl Placement {
    /// The paper of `model` in the middle of `room`, as large as it and what misses it, as far as [`BEYOND`], fit.
    fn of(model: &PreviewModel, room: Rect) -> Self {
        let paper = Rect::from_min_size(Pos2::ZERO, model.paper);
        let shown = model.pages.iter().map(|page| page.at).chain(model.bleed).chain(model.slug).chain(model.tiles.iter().copied());
        let shown = shown.chain(model.overflow.iter().copied()).fold(paper, Rect::union);
        Self::fit(shown.intersect(paper.expand2(paper.size() * BEYOND)), room)
    }

    fn fit(area: Rect, room: Rect) -> Self {
        let scale = (room.width() / area.width().max(1.0)).min(room.height() / area.height().max(1.0));
        Placement { origin: room.center() - area.center().to_vec2() * scale, scale }
    }

    fn at(&self, p: Pos2) -> Pos2 {
        self.origin + p.to_vec2() * self.scale
    }

    fn rect(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.at(r.min), self.at(r.max))
    }
}

fn paint_sheet(painter: &Painter, place: &Placement, model: &PreviewModel, pictures: &[PagePicture], tokens: &Tokens) {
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
            Some(PagePicture::Ready(texture)) => {
                ink.add(Shape::mesh(page_mesh(*texture, area, model.quarters, model.flipped)));
            }
            _ => {
                ink.text(area.center(), Align2::CENTER_CENTER, &page.name, FontId::proportional(11.0), Color32::from_gray(90));
            }
        }
    }
    paint_marks(&ink, place, model);
    if model.printable.is_some() {
        for line in unprintable(paper, printed).into_iter().flat_map(|part| hatch_lines(part, HATCH, false)) {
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
        let mut around = corners(place.rect(*area)).to_vec();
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

/// The picture of a page over `area`, turned by `quarters` clockwise and `flipped` left to right and top to bottom.
fn page_mesh(texture: egui::TextureId, area: Rect, quarters: usize, (across, down): (bool, bool)) -> Mesh {
    let mut around = corners(area);
    around.rotate_left(quarters % 4);
    let mut mesh = Mesh::with_texture(texture);
    for (at, uv) in around.into_iter().zip(corners(Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)))) {
        let uv = pos2(if across { 1.0 - uv.x } else { uv.x }, if down { 1.0 - uv.y } else { uv.y });
        mesh.vertices.push(egui::epaint::Vertex { pos: at, uv, color: Color32::WHITE });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

/// `cmyk`, each from 0 to 1, as a screen shows it.
fn on_screen([c, m, y, k]: [f32; 4], gray: bool) -> Color32 {
    let light = |ink: f32| (1.0 - ink.clamp(0.0, 1.0)) * (1.0 - k.clamp(0.0, 1.0));
    let [r, g, b] = [c, m, y].map(light);
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    let [r, g, b] = if gray { [luma; 3] } else { [r, g, b] }.map(|v| (v * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// The Paper view: the paper with its sizes, its printable area with the margins around it, how a custom paper is fed, and
/// the inks the job uses.
fn paint_paper(painter: &Painter, room: Rect, lang: &str, model: &PreviewModel, tokens: &Tokens) {
    let small = FontId::proportional(10.0);
    let measure = |points: f32| format_measure(f64::from(points), model.unit);
    let foot = if model.feed.is_empty() { 18.0 } else { 46.0 };
    let mut inside = room.shrink(INSET);
    inside.min.y += SIZES.y;
    inside.max.x -= SIZES.x;
    inside.max.y -= foot;
    let place = Placement::fit(Rect::from_min_size(Pos2::ZERO, model.paper), inside);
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
        for line in unprintable(paper, printed).into_iter().flat_map(|part| hatch_lines(part, HATCH, false)) {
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
