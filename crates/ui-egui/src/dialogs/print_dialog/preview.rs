//! The preview under the Print dialog's section list: `file.printLayout`'s sheet as a [`PreviewModel`], which [`view`]
//! draws; the pictures of the pages come from [`PageTextures`].

use std::sync::Arc;

use craft_ui_widgets::contract::{Politeness, announce};
use designcraft_doc::Document;
use designcraft_engine::EngineError;
use designcraft_engine::cmd::{PRINT_MARGINS_UNKNOWN, PRINT_OVERFLOW_WARNINGS, PRINT_PAPER_SIDES, print_drawn_document};
use designcraft_geom::{Unit, format_measure};
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use serde_json::{Value, json};

use super::setup::{PaperChoice, paper_choice};
use super::textures::{PagePicture, PageTextures, Pages, Tile};
use super::{add_paper, job_params, refusal, setup};
use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::dialogs::print_controls::{PaperDraft, paper};
use crate::i18n::tr;

#[path = "preview_view.rs"]
mod view;

use view::{OnSheet, Seen, Used, View, Zoom};

/// The draft's field for the sheet shown, from 1. The pager writes it, and the control channel may.
pub(super) const SHEET: &str = "previewSheet";

/// The draft's field for the view shown (see [`View::named`]). The buttons write it, and the control channel may.
pub(super) const VIEW: &str = "previewView";

/// The parameters that choose the job's pages: a change of one shows the first sheet again.
const PAGE_KEYS: [&str; 9] =
    ["pages", "pageNumbering", "layouts", "parentPages", "separateSizes", "printBlankPages", "sequence", "reverseOrder", "spreads"];

/// The parameters that [`print_drawn_document`] reads, which choose what of the document is drawn and the white that [Paper] is:
/// a change of one needs new pictures.
const DRAWN_KEYS: [&str; 4] = ["parentPages", "layers", "nonPrinting", "standard"];

/// The most pixels a page's picture has along its longer side, and the steps smaller ones come in, so a small change of
/// scale draws no new picture.
const PICTURE_SIDE: u32 = 512;
const PICTURE_STEP: u32 = 64;

/// The least pixels of the longer side of a page drawn in tiles, and the most. In between, each step is half as many again or
/// so, so a zoom under way asks for few sizes.
const TILED_SIDE: u32 = 128;
const MOST_TILED_SIDE: u32 = 1 << 16;

/// The most pixels of the part of a page that is seen: as many as 32 tiles have. Tiles that are seen in part are drawn whole, so
/// those drawn can be twice as many. Only a page much more enlarged along one side
/// than along the other would take more, as it has the pixels of the one along both.
const MOST_TILED_PIXELS: f32 = (1 << 23) as f32;

/// The least time between two announcements, in seconds.
const PAUSE: f64 = 0.5;

/// How far a rectangle may reach past the paper before it counts as off it, in points: the rounding `file.printLayout` allows.
const ROUNDING: f64 = 0.01;

/// The paper whose size a message takes when no sheet was shown before: US Letter, in points.
const NO_PAPER: Vec2 = vec2(612.0, 792.0);

/// The preview of the open dialog.
#[derive(Default)]
pub(super) struct Preview {
    /// The sheet shown and what it was made from.
    shown: Option<(Source, PreviewModel)>,
    /// The job's parameters and its paper as they were when every field could last be read.
    readable: Option<(Value, PaperChoice)>,
    /// The values of [`PAGE_KEYS`] it was made from.
    choice: Option<[Value; PAGE_KEYS.len()]>,
    /// The document as the job draws it, for the pictures.
    drawn: Option<Drawn>,
    pictures: PageTextures,
    /// The picture of each page of the sheet.
    ready: Vec<Shown>,
    view: View,
    zoom: Zoom,
    /// The sheet shown last: the document and the parameters it was made from, without its number, and its paper.
    sheet: Option<(((u64, u64), Value), Vec2)>,
    /// What was done with it in this pass.
    used: Used,
    /// Screen pixels to a point of the paper, as the whole sheet was drawn last.
    pixels: Option<f32>,
    /// What was seen of the sheet last.
    seen: Option<Seen>,
    said: Said,
}

/// The pictures of a page.
#[derive(Debug)]
struct Shown {
    whole: PagePicture,
    /// Those of the part seen, sharper than the whole page's.
    tiles: Vec<Tile>,
}

/// Everything a [`PreviewModel`] depends on.
#[derive(PartialEq)]
struct Source {
    /// The document and its revision.
    doc: (u64, u64),
    params: Value,
    paper: PaperDraft,
    language: String,
}

struct Drawn {
    /// The open document and its revision, and the values of [`DRAWN_KEYS`].
    from: ((u64, u64), [Value; DRAWN_KEYS.len()]),
    doc: Arc<Document>,
    version: u64,
}

impl Drawn {
    /// The page (from 0) of `doc` that `file.printLayout` reports at `position`: parent pages are counted among themselves.
    fn page(&self, position: usize) -> usize {
        let parents = self.doc.laid_parent_pages();
        if parents.is_empty() { position } else { parents.start + position }
    }
}

impl Preview {
    /// Makes the sheet the draft `d` stands for, for [`show`](Self::show).
    pub(super) fn update_in(&mut self, app: &mut DesignApp, ctx: &egui::Context, d: &mut Dialog) {
        let notes = setup::layout_notes(d);
        self.update(app, d);
        if notes != setup::layout_notes(d) {
            // The rows that show them were made before the layout.
            ctx.request_repaint();
            if let Some(news) = setup::layout_news(&app.ui.language, &notes, d) {
                announce(ctx, news, Politeness::Polite);
            }
        }
        let view = View::named(&d.s(VIEW));
        if view != self.view {
            self.view = view;
            self.zoom = Zoom::default();
        }
        self.used = Used::default();
        self.ready.clear();
        let Some((_, model)) = &self.shown else { return };
        self.pictures.begin(ctx);
        if let Some(drawn) = &self.drawn {
            let of = Pages { doc: &drawn.doc, cache: &app.session.cache, version: drawn.version };
            for page in &model.pages {
                let side = picture_side(Enlarged::of(page, drawn, model), self.pixels);
                let whole = self.pictures.get(of, drawn.page(page.position), side, model.gray);
                self.ready.push(Shown { whole, tiles: Vec::new() });
            }
            for (page, shown) in model.pages.iter().zip(&mut self.ready) {
                let Some(seen) = &self.seen else { break };
                let enlarged = Enlarged::of(page, drawn, model);
                if let Some(side) = tiled_side(enlarged, page.at, seen, picture_side(enlarged, self.pixels)) {
                    let part = OnSheet::new(page.at, model).of_page(seen.paper);
                    shown.tiles = self.pictures.tiles(of, drawn.page(page.position), side, part, model.gray);
                }
            }
        }
        // A page without a picture shows its name.
        self.ready.resize_with(model.pages.len(), || Shown { whole: PagePicture::Drawing, tiles: Vec::new() });
        self.pictures.finish(ctx);
        if let Some(text) = self.said.next(ctx, &app.ui.language, model) {
            announce(ctx, text, Politeness::Polite);
        }
    }

    /// Shows it. The run that is seen comes last, after those that only measure.
    pub(super) fn show(&mut self, ui: &mut egui::Ui, lang: &str, window: Option<f32>) {
        if let Some((_, model)) = &self.shown {
            self.used = view::show(ui, lang, model, &self.ready, (self.view, self.zoom), view::height_in(window));
        }
    }

    /// Takes what was done in the pass that showed it into the draft.
    pub(super) fn take_from(&mut self, ctx: &egui::Context, d: &mut Dialog) {
        let used = std::mem::take(&mut self.used);
        if used.pixels.is_some() && used.pixels != self.pixels {
            self.pixels = used.pixels;
            ctx.request_repaint();
        }
        if used.seen != self.seen {
            self.seen = used.seen;
            ctx.request_repaint();
        }
        if let Some(zoom) = used.zoom {
            self.zoom = zoom;
            ctx.request_repaint();
        }
        if let Some(sheet) = used.sheet {
            d.fields.insert(SHEET.into(), json!(sheet));
            ctx.request_repaint();
        }
        if let Some(view) = used.view {
            d.fields.insert(VIEW.into(), json!(view.key()));
            ctx.request_repaint();
        }
    }

    /// Makes the model again when something it depends on changed. While a field holds what can't be read, the settings are the
    /// last ones that could be.
    fn update(&mut self, app: &mut DesignApp, d: &mut Dialog) {
        let Some(doc) = super::document(app, d).map(|st| (st.uid, st.revision)) else {
            self.shown = None;
            return;
        };
        let readable = refusal(d).is_none();
        let (mut params, on) = match &self.readable {
            Some(last) if !readable => last.clone(),
            _ => (job_params(app, d), paper_choice(d)),
        };
        if readable {
            self.readable = Some((params.clone(), on.clone()));
        }
        let paper = paper(d, &on);
        let choice = PAGE_KEYS.map(|key| params.get(key).cloned().unwrap_or_default());
        if self.choice.as_ref().is_some_and(|before| *before != choice) {
            d.fields.insert(SHEET.into(), json!(1));
            self.said.sheet = None;
        }
        self.choice = Some(choice);
        params["previewSheet"] = json!(d.n(SHEET).unwrap_or(1.0).round());
        // The dialog has asked the printer already; with its name, the query would ask again and wait.
        params["printer"] = Value::Null;
        params["media"] = Value::Null;
        add_paper(&paper, &mut params);
        let source = Source { doc, params, paper, language: app.ui.language.clone() };
        if self.shown.as_ref().is_some_and(|(made_from, _)| *made_from == source) {
            return;
        }
        d.fields.remove(setup::FIT);
        d.fields.remove(setup::SHEETS);
        let mut layout = app.session.execute("file.printLayout", &source.params);
        // Refused without a paper that the job may find: only what is refused on the largest one too is wrong with the job.
        let mut lacks_paper = false;
        if layout.is_err() && source.paper.open() {
            let mut largest = source.params.clone();
            largest["paperSize"] = json!([PRINT_PAPER_SIDES.end(), PRINT_PAPER_SIDES.end()]);
            layout = app.session.execute("file.printLayout", &largest);
            lacks_paper = layout.is_ok();
        }
        let lang = source.language.as_str();
        let room = self.shown.as_ref().map_or(NO_PAPER, |(_, model)| model.paper);
        let model = match layout {
            Ok(_) if lacks_paper => {
                let why = if source.paper.waiting {
                    "Asking the printer for its paper size…"
                } else {
                    "The paper size is not known, so there is no preview."
                };
                PreviewModel::message(room, tr(lang, why).to_owned())
            }
            Ok(layout) => {
                d.fields.insert(setup::FIT.into(), layout["fitPercent"].clone());
                // Over how many sheets a page is tiled depends on the margins.
                let tiled = matches!(source.params["tile"]["mode"].as_str(), Some("auto" | "autoJustified"));
                if !tiled || !layout["imageable"].is_null() {
                    d.fields.insert(setup::SHEETS.into(), layout["sheetCount"].clone());
                }
                PreviewModel::new(&layout, &source, d.unit)
            }
            Err(why) => {
                let why = match why {
                    EngineError::BadParams { msg, .. } => msg,
                    other => other.to_string(),
                };
                PreviewModel::message(room, tr(lang, "No preview: {message}").replace("{message}", &why))
            }
        };
        if model.message.is_none() {
            self.draw_from(app, &source);
            // A number past the last sheet is the last one.
            d.fields.insert(SHEET.into(), json!(model.number));
            // The pager changes the paper too, as a sheet may be as large as its page or lie across, and keeps the zoom.
            let mut job = (source.doc, source.params.clone());
            job.1["previewSheet"] = Value::Null;
            if let Some((before, paper)) = &self.sheet
                && *before != job
                && *paper != model.paper
            {
                self.zoom = Zoom::default();
            }
            self.sheet = Some((job, model.paper));
        }
        self.shown = Some((source, model));
    }

    /// Keeps the document whose pages the job `source` draws. The layout has taken the parameters, so they are not refused here.
    fn draw_from(&mut self, app: &DesignApp, source: &Source) {
        let from = (source.doc, DRAWN_KEYS.map(|key| source.params.get(key).cloned().unwrap_or_default()));
        if self.drawn.as_ref().is_some_and(|drawn| drawn.from == from) {
            return;
        }
        let version = self.drawn.as_ref().map_or(0, |drawn| drawn.version + 1);
        let doc = app.session.active().and_then(|st| print_drawn_document(&st.doc, &source.params).ok());
        if let Some(doc) = doc {
            self.drawn = Some(Drawn { from, doc, version });
        }
    }
}

/// The size of a page, and how many times larger its width and its height are on the sheet.
#[derive(Clone, Copy, Debug)]
struct Enlarged {
    size: Vec2,
    by: Vec2,
}

impl Enlarged {
    fn of(page: &PlacedPage, drawn: &Drawn, model: &PreviewModel) -> Self {
        let size = drawn.doc.page(drawn.page(page.position)).map(|page| vec2(page.width as f32, page.height as f32));
        let size = size.unwrap_or(page.at.size()).max(Vec2::splat(f32::EPSILON));
        Enlarged { size, by: OnSheet::new(page.at, model).enlarged(size) }
    }

    /// How many pixels the longer side of the page's picture takes to be sharp when a point of the paper is drawn as `pixels`. A
    /// picture has one resolution along both sides, so it is that of the side enlarged more.
    fn sharp_side(self, pixels: f32) -> f32 {
        self.size.max_elem() * self.by.max_elem() * pixels
    }

    /// How many it takes when `seen`, a part of the page on the sheet, takes [`MOST_TILED_PIXELS`].
    fn most_side(self, seen: Vec2) -> f32 {
        self.size.max_elem() * (MOST_TILED_PIXELS * self.by.x * self.by.y / (seen.x * seen.y).max(f32::EPSILON)).sqrt()
    }
}

/// How many pixels the longer side of the picture of `page` takes when a point is drawn as `pixels`; the most when that isn't
/// known.
fn picture_side(page: Enlarged, pixels: Option<f32>) -> u32 {
    let Some(pixels) = pixels else { return PICTURE_SIDE };
    // The cast stops at the ends of the integer's range.
    let side = page.sharp_side(pixels).ceil() as u32;
    side.div_ceil(PICTURE_STEP).saturating_mul(PICTURE_STEP).clamp(PICTURE_STEP, PICTURE_SIDE)
}

/// How many pixels the longer side of `page`, which lies at `at`, takes to be sharp where it is `seen`, as far as the limits
/// allow; `None` when its picture of `has` pixels is enough or the sharpest there can be.
fn tiled_side(page: Enlarged, at: Rect, seen: &Seen, has: u32) -> Option<u32> {
    let steps = |side: f32| (side / TILED_SIDE as f32).log2() * 2.0;
    let sharp = page.sharp_side(seen.pixels);
    let most = page.most_side(seen.paper.size().min(at.size()));
    let steps = steps(sharp).ceil().min(steps(most).floor()).max(0.0);
    let side = ((TILED_SIDE as f32 * (steps / 2.0).exp2()).ceil() as u32).min(MOST_TILED_SIDE);
    (sharp > has as f32 && side > has).then_some(side)
}

/// Whether a sheet fits its paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    Fits,
    /// Part of it misses the paper.
    OffPaper,
    /// It is on the paper, and part of it where the printer can't print.
    OffPrintable,
}

impl Fit {
    /// The announcement, an i18n key: for a sheet that doesn't fit, the layout's own warning.
    fn news(self) -> &'static str {
        let [off_paper, off_printable] = PRINT_OVERFLOW_WARNINGS;
        match self {
            Fit::Fits => "The page fits",
            Fit::OffPaper => off_paper,
            Fit::OffPrintable => off_printable,
        }
    }

    /// The sign in the readout, an i18n key.
    fn sign(self) -> Option<&'static str> {
        match self {
            Fit::Fits => None,
            Fit::OffPaper => Some("Does not fit the paper"),
            Fit::OffPrintable => Some("Partly outside the printable area"),
        }
    }
}

/// A page on the sheet.
#[derive(Debug, PartialEq)]
struct PlacedPage {
    /// Its position in the document, or among the parent pages when they print, from 0.
    position: usize,
    name: String,
    at: Rect,
}

/// The marks of a sheet, in points of the paper.
#[derive(Debug, Default, PartialEq)]
struct Marks {
    lines: Vec<[Pos2; 2]>,
    /// The center and the radius of each.
    circles: Vec<(Pos2, f32)>,
    bars: Vec<(Rect, [f32; 4])>,
    /// Where the page information stands.
    info: Option<Rect>,
    weight: f32,
}

impl Marks {
    /// Those `file.printLayout` lists as a sheet's `markShapes`; none when it has none.
    fn listed(shapes: &Value) -> Self {
        let numbers = |v: &Value| list(v).iter().map(|n| number(n) as f32).collect::<Vec<_>>();
        let line = |v: &Value| match numbers(v)[..] {
            [x0, y0, x1, y1] => Some([pos2(x0, y0), pos2(x1, y1)]),
            _ => None,
        };
        let circle = |v: &Value| match numbers(v)[..] {
            [x, y, radius] => Some((pos2(x, y), radius)),
            _ => None,
        };
        Marks {
            lines: list(&shapes["lines"]).iter().filter_map(line).collect(),
            circles: list(&shapes["circles"]).iter().filter_map(circle).collect(),
            bars: list(&shapes["bars"]).iter().filter_map(|bar| Some((rect(&bar["rect"])?, numbers(&bar["cmyk"]).try_into().ok()?))).collect(),
            info: rect(&shapes["info"]),
            weight: number(&shapes["weight"]) as f32,
        }
    }
}

/// One result of `file.printLayout` as the preview shows it: rectangles in points from the paper's top left corner, texts
/// in the interface language.
#[derive(Debug)]
struct PreviewModel {
    paper: Vec2,
    /// It is the job's own, not a size taken from the document.
    paper_known: bool,
    printable: Option<Rect>,
    /// How large a custom paper can be and how it is fed: each name and value.
    feed: Vec<(String, String)>,
    /// `file.printLayout`'s `outputMode`, and in words.
    mode: String,
    mode_name: String,
    pages: Vec<PlacedPage>,
    /// The pages are turned over: left and right, top and bottom.
    flipped: (bool, bool),
    /// How many quarters the pages are turned clockwise.
    quarters: usize,
    gray: bool,
    /// The bleed, when the sheet has any.
    bleed: Option<Rect>,
    marks: Marks,
    slug: Option<Rect>,
    /// A rectangle for each sheet of paper of a tiled page.
    tiles: Vec<Rect>,
    /// What misses the paper or its printable area.
    overflow: Vec<Rect>,
    /// `None`: can't be said, as the paper isn't known, the printer has yet to answer, or the sheet is a tile, which shows only a
    /// part of the page.
    fit: Option<Fit>,
    /// The sheet's number, from 1.
    number: usize,
    count: usize,
    /// Which sheet and pages these are, in words.
    place: String,
    readout: String,
    notes: Vec<String>,
    rows: Vec<(String, String)>,
    unit: Unit,
    /// Why there is no sheet to show.
    message: Option<String>,
}

impl PreviewModel {
    /// No sheet, but `text` in a preview the size of `paper`.
    fn message(paper: Vec2, text: String) -> Self {
        PreviewModel {
            paper,
            paper_known: false,
            printable: None,
            feed: Vec::new(),
            mode: String::new(),
            mode_name: String::new(),
            pages: Vec::new(),
            flipped: (false, false),
            quarters: 0,
            gray: false,
            bleed: None,
            marks: Marks::default(),
            slug: None,
            tiles: Vec::new(),
            overflow: Vec::new(),
            fit: None,
            number: 1,
            count: 1,
            place: String::new(),
            readout: String::new(),
            notes: Vec::new(),
            rows: Vec::new(),
            unit: Unit::Points,
            message: Some(text),
        }
    }

    /// The first sheet `layout` lists. `source` is what it was asked for with; `unit` is the document's ruler unit.
    fn new(layout: &Value, source: &Source, unit: Unit) -> Self {
        let lang = source.language.as_str();
        let sheet = &layout["sheets"][0];
        let paper = &layout["paper"];
        let known = paper["source"] != "document";
        let size = vec2(number(&paper["width"]) as f32, number(&paper["height"]) as f32);
        let edges = &layout["imageable"];
        let edge = |key: &str| number(&edges[key]) as f32;
        let far_corner = (size - vec2(edge("right"), edge("bottom"))).to_pos2();
        let printable = edges.is_object().then(|| Rect::from_min_max(pos2(edge("left"), edge("top")), far_corner));
        let names: Vec<&str> = list(&sheet["pages"]).iter().filter_map(Value::as_str).collect();
        let pages = names
            .iter()
            .zip(list(&sheet["positions"]))
            .zip(rects(&sheet["pageBoxes"]))
            .map(|((name, position), at)| PlacedPage { position: whole(position).saturating_sub(1), name: (*name).to_owned(), at })
            .collect();
        let (shown, count) = (whole(&sheet["number"]).max(1), whole(&layout["sheetCount"]).max(1));
        // Both pages of a parent spread have the parent's name.
        let mut named = names.clone();
        named.dedup();
        let place = tr(lang, if named.len() > 1 { "sheet {n} of {count}: pages {names}" } else { "sheet {n} of {count}: page {names}" })
            .replace("{n}", &shown.to_string())
            .replace("{count}", &count.to_string())
            .replace("{names}", &named.join("–"));
        let mode_id = layout["outputMode"].as_str().unwrap_or_default();
        let mode = tr(lang, mode_name(mode_id));
        let label = source.paper.paper.as_ref().and_then(|paper| paper.label.clone());
        let label = label.or_else(|| paper["label"].as_str().map(|name| tr(lang, name).to_owned()));
        let paper_name = label.unwrap_or_else(|| tr(lang, if known { "Paper" } else { "Paper unknown" }).to_owned());
        let fed = &layout["custom"];
        let feed = if fed.is_object() {
            let length = |key: &str| format_measure(number(&fed[key]), unit);
            let transverse = tr(lang, if fed["transverse"] == true { "Yes" } else { "No" }).to_owned();
            let named = [
                ("Largest paper:", format!("{} × {}", length("maxWidth"), length("maxHeight"))),
                ("Offset:", length("offset")),
                ("Gap:", length("gap")),
                ("Transverse:", transverse),
            ];
            named.map(|(name, value)| (tr(lang, name).to_owned(), value)).into()
        } else {
            Vec::new()
        };
        let texts: Vec<&str> = list(&layout["warnings"]).iter().filter_map(Value::as_str).collect();
        // While the printer is asked, that its paper or its margins aren't known is no news. That a sheet doesn't fit stands in
        // the readout.
        let warned = |text: &&str| !source.paper.waiting || PRINT_OVERFLOW_WARNINGS.contains(text) || (known && *text != PRINT_MARGINS_UNKNOWN);
        let mut notes: Vec<String> =
            texts.iter().copied().filter(warned).filter(|text| !PRINT_OVERFLOW_WARNINGS.contains(text)).map(|text| warning(lang, text)).collect();
        if mode_id != "composite" {
            notes.push(tr(lang, "Preview thumbnails are not color proofs").to_owned());
        }
        let mut rows = rows(lang, layout, &paper_name, mode, unit);
        if known && !source.paper.waiting && printable.is_none() && !texts.contains(&PRINT_MARGINS_UNKNOWN) {
            rows.push((tr(lang, "Warning:").to_owned(), tr(lang, "The printable area could not be read").to_owned()));
        }
        let on_paper = |[x, y, w, h]: [f64; 4]| {
            let inside = |from: f64, length: f64, side: &str| from >= -ROUNDING && from + length <= number(&paper[side]) + ROUNDING;
            inside(x, w, "width") && inside(y, h, "height")
        };
        let missed: Vec<[f64; 4]> = list(&sheet["overflow"]).iter().filter_map(xywh).collect();
        let fit = (known && !source.paper.waiting && sheet["tile"].is_null()).then(|| {
            if missed.is_empty() {
                Fit::Fits
            } else if missed.into_iter().all(on_paper) {
                Fit::OffPrintable
            } else {
                Fit::OffPaper
            }
        });
        let sign = fit.and_then(Fit::sign).map(|sign| format!("{} · ", tr(lang, sign))).unwrap_or_default();
        rows.extend(texts.iter().copied().filter(warned).map(|text| (tr(lang, "Warning:").to_owned(), tr(lang, text).to_owned())));
        PreviewModel {
            paper: size,
            paper_known: known,
            printable,
            feed,
            mode: mode_id.to_owned(),
            mode_name: mode.to_owned(),
            pages,
            flipped: (layout["flip"]["horizontal"] == true, layout["flip"]["vertical"] == true),
            quarters: whole(&sheet["turned"]) / 90 % 4,
            gray: mode_id == "gray",
            bleed: rect(&sheet["bleed"]).filter(|_| sheet["bleed"] != sheet["trim"]),
            marks: Marks::listed(&sheet["markShapes"]),
            slug: rect(&sheet["slug"]),
            tiles: rects(&sheet["tiles"]).collect(),
            overflow: rects(&sheet["overflow"]).collect(),
            fit,
            number: shown,
            count,
            readout: format!("{sign}{paper_name} · {mode} · {place}"),
            place,
            notes,
            rows,
            unit,
            message: None,
        }
    }
}

/// What was announced last, so that a change away from the focus is said once, and not more often than each [`PAUSE`].
struct Said {
    fit: Fit,
    /// `None`: the sheet shown next is no news, as the user didn't step to it.
    sheet: Option<usize>,
    /// When, in egui's time.
    at: f64,
}

impl Default for Said {
    /// A sheet that fits is what is expected of the first one.
    fn default() -> Self {
        Said { fit: Fit::Fits, sheet: None, at: f64::NEG_INFINITY }
    }
}

/// What to say now.
#[derive(Debug, PartialEq)]
enum News {
    None,
    /// Something, in this many seconds.
    Later(f64),
    Now {
        sheet: bool,
        fit: bool,
    },
}

impl Said {
    /// The text to announce in this pass, if any.
    fn next(&mut self, ctx: &egui::Context, lang: &str, model: &PreviewModel) -> Option<String> {
        if model.message.is_some() {
            return None;
        }
        // Where the fit can't be said, what was said of it last stands.
        let current = model.fit.unwrap_or(self.fit);
        match self.news(ctx.input(|i| i.time), model.number, current) {
            News::None => None,
            News::Later(wait) => {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
                None
            }
            News::Now { sheet, fit } => {
                let fit = fit.then(|| tr(lang, current.news()));
                Some(sheet.then_some(model.place.as_str()).into_iter().chain(fit).collect::<Vec<_>>().join(". "))
            }
        }
    }

    fn news(&mut self, now: f64, sheet: usize, fit: Fit) -> News {
        let news = News::Now { sheet: *self.sheet.get_or_insert(sheet) != sheet, fit: self.fit != fit };
        if news == (News::Now { sheet: false, fit: false }) {
            return News::None;
        }
        let wait = self.at + PAUSE - now;
        if wait > 0.0 {
            return News::Later(wait);
        }
        *self = Said { fit, sheet: Some(sheet), at: now };
        news
    }
}

/// The Text view's list: the numbers of `layout` in `unit`, those of the page at its own size, before Scale.
fn rows(lang: &str, layout: &Value, paper_name: &str, mode: &str, unit: Unit) -> Vec<(String, String)> {
    let measure = |points: f64| format_measure(points, unit);
    let size = |width: f64, height: f64| format!("{} × {}", measure(width), measure(height));
    let sheet = &layout["sheets"][0];
    let (scale, tall) = (number(&sheet["scale"]), number(&sheet["scaleHeight"]));
    let [x, y, width, height] = xywh(&sheet["trim"]).unwrap_or_default();
    // On a sheet turned by an odd number of quarters the page's width runs down.
    let quarters = whole(&sheet["turned"]) / 90 % 4;
    let (across, down) = if quarters % 2 == 1 { (tall, scale) } else { (scale, tall) };
    // How far a rectangle reaches past the page on each side.
    let reach = |r: &Value| {
        let [left, top, w, h] = xywh(r)?;
        // Clockwise from the top of the sheet; the page's own sides are turned with it.
        let around = [(y - top) / down, (left + w - x - width) / across, (top + h - y - height) / down, (x - left) / across];
        let sides = [("Top", 0), ("Bottom", 2), ("Left", 3), ("Right", 1)];
        let sides = sides.map(|(side, at)| (tr(lang, side), measure(around[(at + quarters) % 4])));
        let first = &sides[0].1;
        if *first == measure(0.0) && sides.iter().all(|(_, reach)| reach == first) {
            return None;
        }
        Some(if sides.iter().all(|(_, reach)| reach == first) {
            first.clone()
        } else {
            sides.iter().map(|(side, reach)| format!("{side} {reach}")).collect::<Vec<_>>().join(", ")
        })
    };
    let (paper, edges) = (&layout["paper"], &layout["imageable"]);
    let paper_size = [number(&paper["width"]), number(&paper["height"])];
    let edge = |key: &str| number(&edges[key]);
    let none = || tr(lang, "None").to_owned();
    let mut rows = Vec::new();
    if paper["source"] != "document" {
        rows.push(("Paper", format!("{paper_name}, {}", size(paper_size[0], paper_size[1]))));
    }
    if edges.is_object() {
        rows.push(("Printable area", size(paper_size[0] - edge("left") - edge("right"), paper_size[1] - edge("top") - edge("bottom"))));
    }
    if let Some(cells) = sheet["thumbnails"].as_array() {
        rows.push(("Thumbnails", cells.len().to_string()));
    } else {
        let (width, height) = (width / across, height / down);
        rows.push(("Page", if quarters % 2 == 1 { size(height, width) } else { size(width, height) }));
        rows.push(("Bleed", reach(&sheet["bleed"]).unwrap_or_else(none)));
        rows.push(("Marks", reach(&sheet["marks"]).unwrap_or_else(none)));
    }
    rows.extend(reach(&sheet["slug"]).map(|slug| ("Slug", slug)));
    let percent = |scale: f64| format!("{}%", (scale * 1000.0).round() / 10.0);
    rows.push(("Scale", if percent(tall) == percent(scale) { percent(scale) } else { format!("{} × {}", percent(scale), percent(tall)) }));
    let position = match sheet["position"].as_str() {
        Some("topLeft") => "Upper Left",
        Some("centerHorizontally") => "Centered Horizontally",
        Some("centerVertically") => "Centered Vertically",
        _ => "Centered",
    };
    rows.push(("Position", tr(lang, position).to_owned()));
    rows.push(("Sheets", whole(&layout["sheetCount"]).to_string()));
    rows.push(("Output mode", mode.to_owned()));
    rows.into_iter().map(|(label, value)| (tr(lang, label).to_owned(), value)).collect()
}

/// `file.printLayout`'s `outputMode` in words, as the Color menu names the mode.
fn mode_name(id: &str) -> &'static str {
    match id {
        "gray" => "Composite Gray",
        "rgb" => "Composite RGB",
        "cmyk" => "Composite CMYK",
        "separations" => "Separations",
        _ => "Composite",
    }
}

fn warning(lang: &str, text: &str) -> String {
    format!("{} {}", tr(lang, "Warning:"), tr(lang, text))
}

/// The corners of `r` in the order of a picture's: from the top left, clockwise.
fn corners(r: Rect) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}

fn whole(v: &Value) -> usize {
    v.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or_default()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn xywh(v: &Value) -> Option<[f64; 4]> {
    match list(v) {
        [x, y, width, height] => Some([number(x), number(y), number(width), number(height)]),
        _ => None,
    }
}

fn rect(v: &Value) -> Option<Rect> {
    xywh(v).map(|[x, y, width, height]| Rect::from_min_size(pos2(x as f32, y as f32), vec2(width as f32, height as f32)))
}

fn rects(v: &Value) -> impl Iterator<Item = Rect> + '_ {
    list(v).iter().filter_map(rect)
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "preview_tests.rs"]
mod tests;
