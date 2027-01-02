//! `file.printLayout`: where a print job's sheets land on the paper, worked out from the page boxes of the PDF the job
//! sends ([`page_sheets`]). Nothing is drawn, exported or sent.

use std::borrow::Cow;
use std::sync::Arc;

use designcraft_doc::Document;
use designcraft_geom::{Affine, Point, Rect};
use designcraft_pdf::sheets::{PaperSheet, TOLERANCE, cut, place_on_paper, turned_margins};
use designcraft_pdf::{MarkShapes, PageSheet, PdfOptions, mark_shapes, page_sheets};
use serde_json::{Value, json};

use super::color::{ColorMode, ColorPlan};
use super::graphics::{Fonts, SendData};
use super::paper::{Ask, Laid, SHEETS_AS_PAGES, SheetKeys, Sheets};
use super::selection::{self, JobList};
use super::separation::Film;
use super::{PageOrder, build_job, groups, run, scope};
use crate::cmd::preflight::Gate;
use crate::cmd::{bad, export, str_param};
use crate::{EngineError, Result, Session};

const ID: &str = "file.printLayout";

/// The warning for a job whose paper nobody named.
const PAPER_UNKNOWN: &str = "The paper size is not known; the preview assumes paper that exactly fits the page";
const OFF_PAPER: &str = "The page, bleed or marks do not fit the paper";
const OFF_PRINTABLE: &str = "Part of the page falls outside the printable area";
/// The warnings that say what a sheet's `overflow` shows.
pub const OVERFLOW_WARNINGS: [&str; 2] = [OFF_PAPER, OFF_PRINTABLE];

/// The refusal of margins that cover the paper.
pub(super) const NO_PRINTABLE: &str = "`imageable` leaves nothing of the paper to print on";

/// Papers whose sides differ by no more than this many points are one size: printers list whole points.
pub(super) const SAME_PAPER: f64 = 1.0;

/// Unprintable edges in points: left, top, right, bottom.
type Margins = [f64; 4];

/// The paper a job prints on, in points.
#[derive(Clone, Debug, PartialEq)]
pub struct PrintPaper {
    pub width: f64,
    pub height: f64,
    /// The printer's name for it.
    pub label: Option<String>,
    /// The edges the printer can't print on: left, top, right, bottom. `None`: not known.
    pub margins: Option<Margins>,
}

impl PrintPaper {
    /// The default paper among the papers `catalog` of a Windows printer, with the margins its driver reports.
    #[cfg(windows)]
    pub fn default_in(catalog: &craft_print::WindowsPaperCatalog) -> Option<Self> {
        let paper = catalog.papers.iter().find(|paper| Some(&paper.key) == catalog.default_key.as_ref())?;
        let [width, height] = [paper.width, paper.height].map(|um| points_of(f64::from(um) / 1000.0));
        Some(Self { width, height, label: Some(paper.name.clone()), margins: paper.margins.map(margins_of) })
    }

    fn area(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }

    /// The part the printer can print on, when its margins are known and leave any.
    pub fn printable(&self) -> Option<Rect> {
        let [left, top, right, bottom] = self.margins.filter(|margins| margins.iter().all(|edge| *edge >= 0.0))?;
        let (x1, y1) = (self.width - right, self.height - bottom);
        (left < x1 && top < y1).then(|| Rect::new(left, top, x1, y1))
    }

    /// The margins of this paper as the edges of a sheet of `size` points on it: a printer may list a paper lying on its side.
    /// `None` when they aren't known or the paper has another size.
    pub fn margins_on(&self, [width, height]: [f64; 2]) -> Option<Margins> {
        let near = |a: f64, b: f64| (a - b).abs() <= SAME_PAPER;
        let margins = self.margins?;
        if near(self.width, width) && near(self.height, height) {
            Some(margins)
        } else {
            (near(self.width, height) && near(self.height, width)).then(|| turned_margins(margins, width > height))
        }
    }

    /// The paper as `page` lies on it: printers turn a page that is wider than tall a quarter on paper that isn't, and the
    /// other way round.
    fn turned_for(&self, page: Rect) -> Self {
        let wider = |width: f64, height: f64| width > height + TOLERANCE;
        let landscape = wider(page.width(), page.height());
        let across = (landscape && wider(self.height, self.width)) || (wider(page.height(), page.width()) && wider(self.width, self.height));
        if !across {
            return self.clone();
        }
        let margins = self.margins.map(|margins| turned_margins(margins, landscape));
        Self { width: self.height, height: self.width, label: self.label.clone(), margins }
    }
}

/// The document whose pages a print with the parameters `p` draws, for a preview of them: `doc`, or a copy with its form
/// fields as artwork ([`designcraft_pdf::with_printed_fields`]), with the parent pages laid after its own
/// ([`Document::laid_parent_pages`]), with [Paper] in the white that the job's PDF has for it
/// ([`designcraft_pdf::with_white_paper`]) or with the layers and non-printing objects that print shown. Guides that print are
/// not in it.
pub fn drawn_document(doc: &Arc<Document>, p: &Value) -> Result<Arc<Document>> {
    let printed = selection::printed_document(doc, p)?;
    let applied = ColorPlan::parse("file.print", p)?.apply(p);
    let standard = export::options_for("file.print", &applied, printed.page_count())?.standard;
    let printed = designcraft_pdf::with_white_paper(&printed, standard).map_or(printed, Arc::new);
    let scoped = match scope::scope("file.print", p)?.document(&printed) {
        Cow::Borrowed(_) => None,
        Cow::Owned(scoped) => Some(Arc::new(scoped)),
    };
    Ok(scoped.unwrap_or(printed))
}

/// `file.printLayout`. The parameters are read by the functions [`run::print`] reads them with, in the same order, so the
/// ones that command refuses are refused here in the same words, under this command's name.
pub(super) fn print_layout(s: &mut Session, given: &Value) -> Result<Value> {
    layout(s, given).map_err(|e| match e {
        EngineError::BadParams { msg, .. } => bad(ID, msg),
        e => e,
    })
}

fn layout(s: &Session, given: &Value) -> Result<Value> {
    let p = &selection::params(s, given)?;
    Gate::read("file.print", p)?;
    let colors = ColorPlan::parse("file.print", p)?;
    let p = &colors.apply(p);
    let keys = SheetKeys::parse("file.print", p)?;
    let p = &keys.page_params(p);
    let doc = &selection::printed_document(&s.doc()?.doc, p)?;
    let mut opts = export::options_for("file.print", p, doc.page_count())?;
    let order = PageOrder::parse("file.print", p, opts.spreads)?;
    let job = build_job("file.print", p, String::new(), craft_print::backend())?;
    SendData::parse("file.print", p)?;
    Fonts::parse("file.print", p)?;
    let run::Checked { per_job, separation, .. } = run::check(p, &job)?;
    let film = separation.film;
    // With `paperSize` the caller has asked the printer, and only one that is named is asked here.
    let named = str_param(p, "printer").is_some_and(|name| !name.trim().is_empty());
    let ask = if named && p.get("paperSize").is_none_or(Value::is_null) { Ask::Printer } else { Ask::Nobody };
    let sheets = Sheets::find("file.print", p, &keys, ask, craft_print::backend())?;
    let printers_own = if sheets.is_none() { paper(ID, p)? } else { None };
    let jobs = selection::visible_jobs(doc, &s.cache, p, &opts, &order)?;
    // The browser prints nothing, so there `file.print` doesn't come this far.
    #[cfg(not(target_arch = "wasm32"))]
    let on_both_sides = {
        let inks = separation.inks("file.print", &colors.document(doc))?;
        opts.ink_name_room = separation.ink_name_room(&inks);
        separation.check_pages("file.print", &inks, &job_sheets(doc, &opts, &jobs.list)?)?;
        separation.plates_on_both_sides(&inks, groups::two_sided(&job))
    };
    #[cfg(target_arch = "wasm32")]
    let on_both_sides = None::<&str>;
    let mut out = match sheets {
        Some(sheets) => {
            let mut laid = Vec::new();
            let sharing = groups::Sharing { keys: &keys, sheets: Some(&sheets), opts: &opts, film };
            for (_, pages) in jobs.list.into_iter().flat_map(|(title, pages)| sharing.split(doc, title, pages, per_job)) {
                laid.push(sheets.lay_out(doc, &PdfOptions { pages, ..opts.clone() }, film, None)?);
            }
            planned(doc, p, &opts, &sheets, &laid)?
        }
        None => {
            let shrink = matches!(job.scaling, craft_print::Scaling::ShrinkToFit);
            fitted_by_printer((doc, &opts), p, &job_sheets(doc, &opts, &jobs.list)?, printers_own.as_ref(), shrink, film)?
        }
    };
    if let Some(warnings) = out["warnings"].as_array_mut() {
        warnings.extend(keys.warnings().into_iter().map(Value::from));
        warnings.extend(on_both_sides.map(Value::from));
    }
    out["outputMode"] = json!(output_mode(&colors));
    out["flip"] = json!({"horizontal": film.horizontal, "vertical": film.vertical});
    out["sheets"][0]["position"] = json!(keys.position_id());
    out["skippedBlank"] = json!(jobs.skipped_blank.iter().map(|&page| selection::position(doc, page)).collect::<Vec<_>>());
    out["sizes"] = json!(jobs.sizes);
    Ok(export::with_skipped(out, jobs.skipped_hidden))
}

/// The layout of a job that goes out as the PDF of its pages, which the printer puts on its paper, `given_paper` when that is
/// known.
fn fitted_by_printer(
    of: (&Document, &PdfOptions),
    p: &Value,
    sheets: &[PageSheet],
    given_paper: Option<&PrintPaper>,
    shrink: bool,
    film: Film,
) -> Result<Value> {
    let shown = shown_sheet(p, sheets.len())?;
    let sheet = sheets.get(shown).ok_or_else(|| bad(ID, "nothing to print"))?;
    let mut warnings = Vec::new();
    if given_paper.is_none() {
        warnings.push(PAPER_UNKNOWN);
    }
    let on_paper = given_paper.map(|paper| paper.turned_for(sheet.media));
    let (to_paper, scale) = place(sheet.media, on_paper.as_ref(), shrink);
    let areas = on_paper.as_ref().map(|paper| (paper.area(), paper.printable().unwrap_or(paper.area())));
    let (mut entry, warning) = sheet_entry(of, sheet, to_paper * mirror(sheet.media, film), areas);
    warnings.extend(warning);
    let paper = match &on_paper {
        Some(paper) => json!({"width": paper.width, "height": paper.height, "source": "printer", "label": paper.label}),
        None => json!({"width": sheet.media.width(), "height": sheet.media.height(), "source": "document", "label": null}),
    };
    let imageable = on_paper.as_ref().and_then(|paper| paper.printable().and(paper.margins));
    let scales = sheets.iter().map(|sheet| place(sheet.media, given_paper.map(|paper| paper.turned_for(sheet.media)).as_ref(), shrink).1);
    entry["number"] = json!(shown + 1);
    entry["scale"] = json!(scale);
    entry["scaleHeight"] = json!(scale);
    entry["turned"] = json!(0);
    entry["orientation"] = json!(standing(paper["width"].as_f64() > paper["height"].as_f64()));
    Ok(json!({
        "paper": paper,
        "imageable": imageable.map(edges),
        "sheets": [entry],
        "sheetCount": sheets.len(),
        "pageCount": sheets.iter().map(|sheet| sheet.pages.len()).sum::<usize>(),
        "fitPercent": if shrink && given_paper.is_some() { percents(scales) } else { Value::Null },
        "warnings": warnings,
        "custom": null,
    }))
}

/// The layout of the jobs `laid`, whose pages the engine puts on `sheets`.
fn planned(doc: &Document, p: &Value, opts: &PdfOptions, sheets: &Sheets<'_>, laid: &[Laid]) -> Result<Value> {
    let count = laid.iter().map(|job| job.plan.sheets.len()).sum();
    let shown = shown_sheet(p, count)?;
    // The job of the sheet shown, and the sheet's place in it.
    let mut at = shown;
    let found = laid.iter().find_map(|job| {
        let sheet = job.plan.sheets.get(at).map(|sheet| (job, sheet));
        if sheet.is_none() {
            at -= job.plan.sheets.len();
        }
        sheet
    });
    let (job, sheet) = found.ok_or_else(|| bad(ID, "nothing to print"))?;
    let thumbnails = sheet.cells.iter().any(|cell| cell.outline.is_some());
    let mut entry = if thumbnails { thumbnails_entry(doc, job, sheet) } else { planned_entry((doc, opts), job, at, sheet)? };
    let [width, height] = sheet.size;
    let mut warnings: Vec<String> = Vec::new();
    if sheets.source() == "document" {
        warnings.push(PAPER_UNKNOWN.to_owned());
    }
    for warning in laid.iter().flat_map(|job| &job.plan.warnings) {
        // The preview has said so in its own words.
        if warning != SHEETS_AS_PAGES && !warnings.contains(warning) {
            warnings.push(warning.clone());
        }
    }
    let area = sheet.area;
    let imageable = job.margins_known().then(|| edges([area.x0, area.y0, width - area.x1, height - area.y1]));
    entry["number"] = json!(shown + 1);
    entry["orientation"] = json!(standing(width > height));
    Ok(json!({
        "paper": {"width": width, "height": height, "source": sheets.source(), "label": sheets.paper_name()},
        "imageable": imageable,
        "sheets": [entry],
        "sheetCount": count,
        "pageCount": laid.iter().flat_map(|job| &job.pages).map(|page| page.pages.len()).sum::<usize>(),
        "fitPercent": percents(laid.iter().filter_map(|job| job.plan.fit).flat_map(|(least, most)| [least, most])),
        "warnings": warnings,
        "custom": sheets.custom(),
    }))
}

/// The entry of `sheet`, the `at`th of `job`, with one page or a tile of it. The tiles of the page are listed where they lie
/// around this one. The plan's own warnings say what is cut off.
fn planned_entry(of: (&Document, &PdfOptions), job: &Laid, at: usize, sheet: &PaperSheet) -> Result<Value> {
    let missing = || bad(ID, "nothing to print");
    let cell = sheet.cells.first().ok_or_else(missing)?;
    let (page, page_box) = job.pages.get(cell.page).zip(job.boxes.get(cell.page)).ok_or_else(missing)?;
    let to_sheet = cell.matrix * page_box.turned_over() * Affine::translate(-page.media.origin().to_vec2());
    // A tile is meant to show a part of the page.
    let whole = Rect::new(0.0, 0.0, sheet.size[0], sheet.size[1]);
    let (mut entry, _) = sheet_entry(of, page, to_sheet, sheet.grid.is_none().then_some((whole, cell.clip)));
    let [a, b, c, d, ..] = cell.matrix.as_coeffs();
    entry["scale"] = json!(a.hypot(b));
    entry["scaleHeight"] = json!(c.hypot(d));
    entry["turned"] = json!(turned(cell.matrix));
    if let (Some((columns, rows)), Some((column, row))) = (sheet.grid, cell.tile) {
        let first = at.saturating_sub(row * columns + column);
        let from_page = cell.matrix;
        let windows = job.plan.sheets.iter().skip(first).take(columns * rows).filter_map(|sheet| sheet.cells.first());
        // From another tile's sheet over the page to this one.
        let windows = windows.map(|other| xywh((from_page * other.matrix.inverse()).transform_rect_bbox(other.clip)));
        entry["tiles"] = json!(windows.collect::<Vec<_>>());
        entry["tile"] = json!({"column": column + 1, "row": row + 1, "columns": columns, "rows": rows});
    }
    Ok(entry)
}

/// The entry of a sheet of thumbnails: each page with its rectangle; the page's own rectangles are those of all of them
/// together.
fn thumbnails_entry(doc: &Document, job: &Laid, sheet: &PaperSheet) -> Value {
    let (mut names, mut positions, mut boxes, mut cells) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut all: Option<Rect> = None;
    let (mut scale, mut turn) = (1.0_f64, 0);
    for cell in &sheet.cells {
        let Some((page, page_box)) = job.pages.get(cell.page).zip(job.boxes.get(cell.page)) else { continue };
        let to_sheet = cell.matrix * page_box.turned_over() * Affine::translate(-page.media.origin().to_vec2());
        for &position in &page.pages {
            let Some(shown) = doc.page(position) else { continue };
            names.push(doc.page_name(position));
            positions.push(selection::position(doc, position));
            boxes.push(xywh(to_sheet.transform_rect_bbox(shown.bounds())));
        }
        cells.push(xywh(cell.clip));
        all = Some(all.map_or(cell.clip, |all| all.union(cell.clip)));
        let [a, b, ..] = cell.matrix.as_coeffs();
        scale = scale.min(a.hypot(b));
        turn = turned(cell.matrix);
    }
    let all = all.map(xywh);
    json!({
        "pages": names, "positions": positions, "pageBoxes": boxes, "trim": all, "bleed": all, "marks": null, "markShapes": null, "slug": null, "content": all,
        "scale": scale, "scaleHeight": scale, "turned": turn, "tiles": null, "tile": null, "thumbnails": cells, "overflow": [],
    })
}

/// By how many degrees `to_sheet` turns a page clockwise, a multiple of 90.
fn turned(to_sheet: Affine) -> u32 {
    let [across, down, ..] = to_sheet.as_coeffs();
    match (across.abs() >= down.abs(), across >= 0.0, down >= 0.0) {
        (true, true, _) => 0,
        (true, false, _) => 180,
        (false, _, true) => 90,
        (false, _, false) => 270,
    }
}

/// `portrait` or `landscape`.
fn standing(landscape: bool) -> &'static str {
    if landscape { "landscape" } else { "portrait" }
}

fn edges([left, top, right, bottom]: Margins) -> Value {
    json!({"left": left, "top": top, "right": right, "bottom": bottom})
}

/// The smallest and the largest of `scales` in percent, null without any.
fn percents(scales: impl Iterator<Item = f64>) -> Value {
    let range = scales.fold(None, |range: Option<(f64, f64)>, scale| {
        let (least, most) = range.unwrap_or((scale, scale));
        Some((least.min(scale), most.max(scale)))
    });
    range.map_or(Value::Null, |(least, most)| json!([least * 100.0, most * 100.0]))
}

/// The sheets of `jobs`, in the order they print.
fn job_sheets(doc: &Document, opts: &PdfOptions, jobs: &JobList) -> Result<Vec<PageSheet>> {
    let mut sheets = Vec::new();
    for (_, pages) in jobs {
        let opts = PdfOptions { pages: pages.clone(), ..opts.clone() };
        sheets.extend(page_sheets(doc, &opts).map_err(|e| bad(ID, e.to_string()))?);
    }
    Ok(sheets)
}

/// The 0-based sheet `previewSheet` (1-based, the first when left out) names; a number past either end is the nearest one.
fn shown_sheet(p: &Value, count: usize) -> Result<usize> {
    let Some(v) = p.get("previewSheet").filter(|v| !v.is_null()) else { return Ok(0) };
    let number = v.as_f64().filter(|n| n.fract() == 0.0).ok_or_else(|| bad(ID, format!("`previewSheet` must be a whole number, not {v}")))?;
    // The cast stops at the ends of the integer's range.
    Ok((number.max(1.0) as usize).min(count).saturating_sub(1))
}

/// What must not be cut off: the page with its bleed, marks and slug.
pub(super) fn extent(sheet: &PageSheet) -> Rect {
    [sheet.slug, sheet.marks].into_iter().flatten().fold(sheet.bleed, |all, extent| all.union(extent))
}

/// The page or spread `sheet` where `to_paper` puts it, in points from the paper's top left corner. `areas` are the paper and
/// the part of it that prints: what of the sheet misses them is its overflow, with the warning for it.
fn sheet_entry(
    (doc, opts): (&Document, &PdfOptions),
    sheet: &PageSheet,
    to_paper: Affine,
    areas: Option<(Rect, Rect)>,
) -> (Value, Option<&'static str>) {
    let on_paper = |r: Rect| to_paper.transform_rect_bbox(r);
    let printed = on_paper(extent(sheet));
    let (overflow, warning) = match areas {
        None => (Vec::new(), None),
        Some((paper, printable)) => {
            let overflow = cut(&[printed], printable.intersect(paper));
            let warning = if !cut(&[printed], paper).is_empty() { Some(OFF_PAPER) } else { (!overflow.is_empty()).then_some(OFF_PRINTABLE) };
            (overflow, warning)
        }
    };
    let page_boxes: Vec<_> = sheet.pages.iter().filter_map(|&page| doc.page(page)).map(|page| xywh(on_paper(page.bounds()))).collect();
    let entry = json!({
        "pages": sheet.pages.iter().map(|&page| doc.page_name(page)).collect::<Vec<_>>(),
        "positions": sheet.pages.iter().map(|&page| selection::position(doc, page)).collect::<Vec<_>>(),
        "pageBoxes": page_boxes,
        "trim": xywh(on_paper(sheet.trim)),
        "bleed": xywh(on_paper(sheet.bleed)),
        "marks": sheet.marks.map(|marks| xywh(on_paper(marks))),
        "markShapes": sheet.marks.map(|_| shapes(&mark_shapes(opts, sheet, &doc.title), to_paper)),
        "slug": sheet.slug.map(|slug| xywh(on_paper(slug))),
        "content": xywh(on_paper(sheet.media)),
        "tiles": null,
        "tile": null,
        "thumbnails": null,
        "overflow": overflow.into_iter().map(xywh).collect::<Vec<_>>(),
    });
    (entry, warning)
}

/// The marks where `to_paper` puts them.
fn shapes(marks: &MarkShapes, to_paper: Affine) -> Value {
    let [across, down, ..] = to_paper.as_coeffs();
    let scale = across.hypot(down);
    let line = |[a, b]: [Point; 2]| {
        let (a, b) = (to_paper * a, to_paper * b);
        [a.x, a.y, b.x, b.y]
    };
    let circle = |(center, radius): (Point, f64)| {
        let center = to_paper * center;
        [center.x, center.y, radius * scale]
    };
    let box_of = |r: Rect| xywh(to_paper.transform_rect_bbox(r));
    json!({
        "lines": marks.lines.iter().copied().map(line).collect::<Vec<_>>(),
        "circles": marks.circles.iter().copied().map(circle).collect::<Vec<_>>(),
        "bars": marks.bars.iter().map(|(bar, cmyk)| json!({"rect": box_of(*bar), "cmyk": cmyk})).collect::<Vec<_>>(),
        "info": marks.info.map(box_of),
        "weight": marks.weight * scale,
    })
}

/// Takes `content` to its place on the paper, and by which factor it scales it: shrunk to fit and centred on the printable
/// area (the whole paper when that isn't known) with `shrink`, else at its size and centred on the paper.
fn place(content: Rect, paper: Option<&PrintPaper>, shrink: bool) -> (Affine, f64) {
    let area = paper.map(|paper| if shrink { paper.printable().unwrap_or(paper.area()) } else { paper.area() });
    let placed = place_on_paper((content.width(), content.height()), area.map(|area| (area.width(), area.height())), shrink);
    let corner = area.map_or(Affine::IDENTITY, |area| Affine::translate(area.origin().to_vec2()));
    (corner * placed.matrix() * Affine::translate(-content.origin().to_vec2()), placed.scale)
}

/// Turns what is on `media` over within it.
fn mirror(media: Rect, film: Film) -> Affine {
    let side = |on: bool, ends: f64| if on { (-1.0, ends) } else { (1.0, 0.0) };
    let ((a, e), (d, f)) = (side(film.horizontal, media.x0 + media.x1), side(film.vertical, media.y0 + media.y1));
    Affine::new([a, 0.0, 0.0, d, e, f])
}

fn xywh(r: Rect) -> [f64; 4] {
    [r.x0, r.y0, r.width(), r.height()]
}

fn output_mode(colors: &ColorPlan) -> &'static str {
    match colors.mode {
        ColorMode::Unchanged => "composite",
        mode => mode.id(),
    }
}

/// The paper `p` names for command `id`: `paperSize`, else the paper `media` of the printer, else the printer's default one;
/// `None` when nothing says. Without `paperSize` this asks the printer, and may wait for it.
pub(super) fn paper(id: &str, p: &Value) -> Result<Option<PrintPaper>> {
    let positive = |size: &[f64; 2]| size.iter().all(|n| *n > 0.0);
    let size = numbers(id, p, "paperSize", positive, PAPER_SIZE)?;
    let margins = given_margins(id, p)?;
    let paper = match size {
        Some([width, height]) => Some(PrintPaper { width, height, label: None, margins }),
        None => match str_param(p, "printer").filter(|name| !name.trim().is_empty()) {
            Some(printer) => printer_paper(printer, str_param(p, "media"), margins).map_err(|why| bad(id, why))?,
            None => None,
        },
    };
    match paper {
        Some(paper) if margins.is_some() && paper.printable().is_none() => Err(bad(id, NO_PRINTABLE)),
        paper => Ok(paper),
    }
}

/// `imageable`, the unprintable edges the caller knows of.
pub(super) fn given_margins(id: &str, p: &Value) -> Result<Option<Margins>> {
    let edges = |edges: &Margins| edges.iter().all(|n| *n >= 0.0);
    numbers(id, p, "imageable", edges, IMAGEABLE)
}

const PAPER_SIZE: &str = "`paperSize` must be [width, height] in points";
const IMAGEABLE: &str = "`imageable` must be the unprintable margins [left, top, right, bottom] in points";

/// Refuses a `paperSize` or `imageable` that isn't such a list, also where the job's own paper leaves them without an effect.
pub(super) fn check_paper_types(id: &str, p: &Value) -> Result<()> {
    numbers::<2>(id, p, "paperSize", |_| true, PAPER_SIZE)?;
    numbers::<4>(id, p, "imageable", |_| true, IMAGEABLE)?;
    Ok(())
}

/// `N` finite numbers in the parameter `key` that are `valid`, `None` without the key; anything else is refused with
/// `refusal`.
fn numbers<const N: usize>(id: &str, p: &Value, key: &str, valid: impl Fn(&[f64; N]) -> bool, refusal: &str) -> Result<Option<[f64; N]>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let list: Option<Vec<f64>> = v.as_array().and_then(|list| list.iter().map(|n| n.as_f64().filter(|n| n.is_finite())).collect());
    let numbers = list.and_then(|list| <[f64; N]>::try_from(list).ok()).filter(valid);
    numbers.map(Some).ok_or_else(|| bad(id, refusal))
}

/// The paper `media` of the queue `printer`, or its default one, with `margins` or the ones the queue reports. A queue whose
/// default paper is not in its own list has not said which it is; a `media` it doesn't list is refused.
#[cfg(unix)]
fn printer_paper(printer: &str, media: Option<&str>, margins: Option<Margins>) -> std::result::Result<Option<PrintPaper>, &'static str> {
    let catalog = craft_print::cups::media_catalog(printer);
    let Some(key) = media.or(catalog.default.as_deref()) else { return Ok(None) };
    let size = catalog.sizes.iter().find(|size| size.key == key);
    let Some(size) = size else {
        return if media.is_some() { Err("`media`: the selected printer does not advertise this paper") } else { Ok(None) };
    };
    let measured =
        || craft_print::cups::paper_margins(printer, key, size.width, size.height).map(|[left, bottom, right, top]| [left, top, right, bottom]);
    Ok(Some(PrintPaper { width: size.width, height: size.height, label: Some(size.label.clone()), margins: margins.or_else(measured) }))
}

/// The default paper of the queue `printer`, with `margins` or the ones its driver reports. `file.print` takes no `media`
/// here.
#[cfg(windows)]
fn printer_paper(printer: &str, _: Option<&str>, margins: Option<Margins>) -> std::result::Result<Option<PrintPaper>, &'static str> {
    let paper = craft_print::windows_paper_catalog(printer).as_ref().and_then(PrintPaper::default_in);
    Ok(paper.map(|paper| PrintPaper { margins: margins.or(paper.margins), ..paper }))
}

/// `mm` millimetres in points.
#[cfg(any(windows, test))]
fn points_of(mm: f64) -> f64 {
    mm * 72.0 / 25.4
}

/// The margins craft-print reports for a Windows paper: left, bottom, right and top in millimetres.
#[cfg(any(windows, test))]
fn margins_of([left, bottom, right, top]: [f64; 4]) -> Margins {
    [left, top, right, bottom].map(points_of)
}

/// The margins of a sheet of `size` points on the Windows printer with the papers `catalog`: `None` when it lists none of that
/// size, `Some(None)` when it doesn't report them. Any of several forms of the size may be the one the job goes on, so each
/// edge is the widest among them, and not known unless it is for all.
#[cfg(any(windows, test))]
pub fn windows_margins(catalog: &craft_print::WindowsPaperCatalog, size: [f64; 2]) -> Option<Option<Margins>> {
    // The cast stops at the ends of the integer's range.
    let [width, height] = size.map(|points| (points * 25.4 / 72.0 * 1000.0).round() as u32);
    let sheet = craft_print::WindowsPaper { key: String::new(), name: String::new(), width, height, margins: Some([0.0; 4]) };
    let forms: Vec<_> = catalog.papers.iter().filter(|paper| paper.same_size(&sheet)).collect();
    let known = forms.iter().all(|paper| paper.margins.is_some());
    (!forms.is_empty()).then(|| known.then(|| margins_of(sheet.conservative_margins(&catalog.papers))))
}

#[cfg(not(any(unix, windows)))]
fn printer_paper(_: &str, _: Option<&str>, _: Option<Margins>) -> std::result::Result<Option<PrintPaper>, &'static str> {
    Ok(None)
}
