//! `file.printSummary`: every setting a print job would run with, as lines to read, grouped as the
//! Print dialog's sections are. Nothing is exported or sent.
//!
//! A section's lines come from one `lines_<section>` function, listed in [`GROUPS`]; a setting added
//! to `file.print` adds its line to the function of its section.

use std::sync::Arc;

use designcraft_doc::{Document, FlattenerSettings};
use designcraft_geom::{Unit, format_measure};
use designcraft_pdf::{MarkStyle, PageSheet, PdfOptions, Slug, Standard, mark_warnings, page_sheets};
use serde_json::{Value, json};

use super::color::{self, ColorMode, ColorPlan, Handling, PageColors, Pictures};
use super::graphics::{Fonts, SendData, output_resolution};
use super::paper::{Ask, SheetKeys, Sheets};
use super::selection::{self, Jobs};
use super::separation::{JobInk, Pages};
use super::{PageOrder, bitmap, bool_opt, build_job, groups, run, scope};
use crate::cmd::preflight::Gate;
use crate::cmd::{export, str_param};
use crate::{EngineError, Result, Session};

/// One line: a stable key, its label and its value. Both texts are English, with lengths in the
/// document's ruler unit; the interface translates them, except a value that is a name.
pub(super) struct Line {
    key: &'static str,
    label: &'static str,
    value: String,
    /// The value is a name from outside the app's own texts (a printer, a layout, a profile), which
    /// may read like one of them.
    name: bool,
}

impl Line {
    pub(super) fn new(key: &'static str, label: &'static str, value: impl Into<String>) -> Self {
        Self { key, label, value: value.into(), name: false }
    }

    /// A line whose value is a name: see [`Line::name`].
    pub(super) fn named(key: &'static str, label: &'static str, value: impl Into<String>) -> Self {
        Self { name: true, ..Self::new(key, label, value) }
    }

    /// [`Line::named`] for a `name` that is there, else [`Line::new`] with our own words for none.
    pub(super) fn named_or(key: &'static str, label: &'static str, name: Option<&str>, none: &str) -> Self {
        name.filter(|name| !name.is_empty()).map_or_else(|| Self::new(key, label, none), |name| Self::named(key, label, name))
    }

    fn to_json(&self) -> Value {
        let mut line = json!({"key": self.key, "label": self.label, "value": self.value});
        if self.name {
            line["name"] = json!(true);
        }
        line
    }

    pub(super) fn on_off(key: &'static str, label: &'static str, on: bool) -> Self {
        Self::new(key, label, if on { "On" } else { "Off" })
    }
}

/// The job the lines describe, read as `file.print` reads it.
pub(super) struct SummaryCx<'a> {
    pub(super) doc: &'a Arc<Document>,
    /// The parameters as given, before stored settings and page names are resolved.
    pub(super) given: &'a Value,
    /// The parameters the job runs with.
    pub(super) params: &'a Value,
    pub(super) opts: &'a PdfOptions,
    pub(super) colors: &'a ColorPlan,
    pub(super) checked: &'a run::Checked,
    /// The inks of its separations, with what the job sets for them.
    pub(super) inks: &'a [JobInk],
    /// What `flatten` resolves to: the name to report and the settings.
    pub(super) flatten: Option<&'a (String, FlattenerSettings)>,
    pub(super) order: &'a PageOrder,
    pub(super) job: &'a craft_print::Job,
    /// The paper and how the pages go on it.
    pub(super) keys: &'a SheetKeys,
    pub(super) jobs: &'a Jobs,
    /// The PDF pages of the jobs together: a spread is one when spreads print.
    pub(super) sheets: &'a [PageSheet],
    /// How many sheets of paper they take, where that needs no answer of the printer, and what the user should know of them,
    /// when the engine makes them.
    pub(super) laid: Option<(Option<usize>, Vec<String>)>,
    /// The pages of the job that has the most, with `pagesPerJob`; the limit itself where the printer's answer decides which
    /// pages share a sheet of paper.
    pub(super) largest_group: Option<usize>,
}

impl SummaryCx<'_> {
    /// `points` in the document's ruler unit.
    pub(super) fn measure(&self, points: f64) -> String {
        format_measure(points, self.doc.settings.horizontal_units)
    }
}

type Lines = fn(&SummaryCx<'_>) -> Result<Vec<Line>>;

/// The groups in order: the dialog's section id, the heading and its lines. A setting the dialog has a control for
/// stands in the group of the control's section, in the order of its rows, under the control's own label.
const GROUPS: &[(&str, &str, Lines)] = &[
    ("printer", "Printer", lines_printer),
    ("general", "General", lines_general),
    ("setup", "Setup", lines_setup),
    ("marksAndBleed", "Marks and Bleed", lines_marks_and_bleed),
    ("output", "Output", lines_output),
    ("graphics", "Graphics", lines_graphics),
    ("colorManagement", "Color Management", lines_color_management),
    ("advanced", "Advanced", lines_advanced),
];

/// Said instead of a number of sheets that only the printer's answer would settle.
const COUNT_UNKNOWN: &str = "The number of sheets of paper isn't given: it depends on the printer's paper and margins, which are not known";

/// `file.printSummary`. The parameters are read by the functions `file.print` reads them with, in the
/// same order, so what that command refuses is refused here with its message.
pub(super) fn print_summary(s: &mut Session, given: &Value) -> Result<Value> {
    let p = &selection::params(s, given)?;
    Gate::read("file.print", p)?;
    let doc = &selection::printed_document(&s.doc()?.doc, p)?;
    let colors = ColorPlan::parse("file.print", p)?;
    let keys = &SheetKeys::parse("file.print", p)?;
    let p = &keys.page_params(p);
    let applied = colors.apply(p);
    let opts = export::options_for("file.print", &applied, doc.page_count())?;
    let order = PageOrder::parse("file.print", p, opts.spreads)?;
    let job = build_job("file.print", p, doc.title.clone(), craft_print::backend())?;
    let checked = &run::check(p, &job)?;
    let on_paper = Sheets::find("file.print", p, keys, Ask::Nobody, craft_print::backend())?;
    let jobs = &selection::visible_jobs(doc, &s.cache, p, &opts, &order)?;
    // The checks each job's PDF makes, under the id it makes them.
    export::check_pdf_options(s, "file.exportPdf", &applied, doc.page_count())?;
    let flatten = crate::flattener::resolve(s, "file.exportPdf", applied.get("flatten"))?;
    designcraft_pdf::check_colors(doc, &opts).map_err(|e| EngineError::Other(e.to_string()))?;
    let sharing = groups::Sharing { keys, sheets: on_paper.as_ref(), opts: &opts, film: checked.separation.film };
    let parts: Vec<_> = jobs.list.iter().cloned().flat_map(|(title, pages)| sharing.split(doc, title, pages, checked.per_job)).collect();
    let largest = || parts.iter().map(|(_, pages)| pages.as_ref().map_or(doc.page_count(), Vec::len)).max();
    let sharing_known = !keys.tiles_share_paper() || on_paper.as_ref().is_some_and(Sheets::count_known);
    let largest_group = checked.per_job.and_then(|limit| if sharing_known { largest() } else { Some(limit) });
    let ink_doc = color::with_all_spots(doc, colors.all_spots(doc));
    let inks = &checked.separation.inks("file.print", &ink_doc)?;
    let mut sheets = Vec::new();
    for (_, pages) in &jobs.list {
        let sheet_opts = PdfOptions { pages: pages.clone(), ..opts.clone() };
        sheets.extend(page_sheets(doc, &sheet_opts).unwrap_or_default());
    }
    checked.separation.check_pages("file.print", inks, &sheets)?;
    let mut laid = None;
    if let Some(on_paper) = &on_paper {
        let (mut count, mut warnings) = (0, Vec::new());
        for (_, pages) in &parts {
            let opts = PdfOptions { pages: pages.clone(), ..opts.clone() };
            let exported = page_sheets(doc, &opts).map_or(0, |pages| pages.len());
            let printed = checked.separation.most_plates(inks, exported);
            let plan = on_paper.lay_out(doc, &opts, checked.separation.film, printed.as_deref())?.plan;
            count += plan.sheets.len();
            warnings.extend(plan.warnings);
        }
        laid = Some((on_paper.count_known().then_some(count), warnings));
    } else if keys.tiled() {
        laid = Some((None, Vec::new()));
    }
    if let Some((None, warnings)) = &mut laid {
        warnings.push(COUNT_UNKNOWN.to_owned());
    }
    let flatten = flatten.as_ref();
    let cx = SummaryCx {
        doc,
        given,
        params: p,
        opts: &opts,
        colors: &colors,
        checked,
        inks,
        flatten,
        order: &order,
        job: &job,
        keys,
        jobs,
        sheets: &sheets,
        laid,
        largest_group,
    };
    let mut groups = Vec::new();
    for (id, label, lines) in GROUPS {
        let lines: Vec<Value> = lines(&cx)?.iter().map(Line::to_json).collect();
        groups.push(json!({"id": id, "label": label, "lines": lines}));
    }
    Ok(json!({"groups": groups, "warnings": warnings(&cx)}))
}

fn lines_printer(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    Ok(vec![Line::named_or("printer", "Printer", cx.job.printer.as_deref(), "System default")])
}

fn lines_general(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let layouts: Option<Vec<String>> = cx.params.get("layouts").and_then(|v| serde_json::from_value(v.clone()).ok());
    // The range as typed: page names are positions by the time the job reads them.
    let typed = str_param(cx.given, "pages").map(str::trim).filter(|text| !text.is_empty() && layouts.is_none());
    let sheets = cx.sheets.len();
    let count = match (sheets, cx.opts.spreads) {
        (1, false) => "1 page".to_owned(),
        (1, true) => "1 spread".to_owned(),
        (_, false) => format!("{sheets} pages"),
        (_, true) => format!("{sheets} spreads"),
    };
    // The label says pages, so a plain number is one of pages.
    let number = if cx.opts.spreads { count.clone() } else { sheets.to_string() };
    let blank = match cx.jobs.skipped_blank.len() {
        0 => None,
        1 => Some("1 blank page skipped".to_owned()),
        n => Some(format!("{n} blank pages skipped")),
    };
    let pages = match (typed, blank) {
        (None, None) => Line::new("pages", "Pages", number),
        (Some(text), None) => Line::named("pages", "Pages", format!("{number} ({text})")),
        (None, Some(blank)) => Line::new("pages", "Pages", format!("{count} ({blank})")),
        (Some(text), Some(blank)) => Line::named("pages", "Pages", format!("{count} ({text}; {blank})")),
    };
    let mut lines = vec![
        Line::new("copies", "Copies", cx.job.copies.to_string()),
        Line::on_off("collate", "Collate", cx.job.collate),
        Line::on_off("reverseOrder", "Reverse Order", cx.order.reversed()),
        pages,
    ];
    if let Some(names) = layouts {
        lines.push(Line::named_or("layouts", "Layouts", Some(&names.join(", ")), "All"));
        if cx.params.get("separateJobs").and_then(Value::as_bool).unwrap_or(false) {
            lines.push(Line::on_off("separateJobs", "Print each layout separately", true));
        }
    }
    let p = cx.params;
    if bool_opt("file.print", p, "separateSizes", false)? {
        lines.push(Line::on_off("separateSizes", "Print each page size as its own job", true));
    }
    lines.push(Line::new("sequence", "Sequence", cx.order.sequence_label()));
    lines.push(Line::on_off("spreads", "Spreads", cx.opts.spreads));
    match p.get("parentPages") {
        Some(Value::Bool(true)) => lines.push(Line::new("parentPages", "Print Parent Pages", "All")),
        Some(Value::Array(names)) => {
            lines.push(Line::named("parentPages", "Print Parent Pages", names.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
        }
        _ => {}
    }
    let guides = match (cx.opts.guides.rulers, cx.opts.guides.baseline_grid) {
        (false, false) => "Off",
        (true, false) => "Guides",
        (false, true) => "Baseline grid",
        (true, true) => "Guides and baseline grid",
    };
    lines.extend([
        Line::new("layers", "Print Layers", scope::layers_label(cx.opts.scope.layers)),
        Line::on_off("nonPrinting", "Print Non-printing Objects", cx.opts.scope.non_printing),
        Line::on_off("printBlankPages", "Print Blank Pages", bool_opt("file.print", p, "printBlankPages", true)?),
        Line::new("guides", "Print Visible Guides and Baseline Grids", guides),
    ]);
    Ok(lines)
}

fn lines_setup(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let (keys, measure) = (cx.keys, |points: f64| cx.measure(points));
    let mut lines = vec![
        match keys.paper_label(measure) {
            Some(paper) => Line::new("paper", "Paper Size", paper),
            None => Line::named_or("media", "Paper Size", str_param(cx.params, "media"), "Printer default"),
        },
        Line::new("orientation", "Orientation", keys.orientation_label()),
    ];
    lines.push(Line::new("scaling", "Scaling", keys.scale_label()));
    lines.extend(keys.position_label().map(|position| Line::new("position", "Page Position", position)));
    lines.extend(keys.thumbnails_label().map(|thumbnails| Line::new("thumbnails", "Thumbnails", thumbnails)));
    lines.extend(keys.tile_label(measure).map(|tile| Line::new("tile", "Tile", tile)));
    if let Some((Some(count), _)) = &cx.laid {
        // A plate without ink on a page doesn't print, which only making it shows.
        let label = if cx.checked.separation.pages == Pages::Plates { "Sheets of paper, at most" } else { "Sheets of paper" };
        lines.push(Line::new("sheets", label, count.to_string()));
    }
    let sides = match cx.job.duplex {
        None => "Printer default",
        Some(craft_print::Duplex::Off) => "One-sided",
        Some(craft_print::Duplex::LongEdge) => "Long edge",
        Some(craft_print::Duplex::ShortEdge) => "Short edge",
    };
    lines.push(Line::new("duplex", "Two-sided", sides));
    Ok(lines)
}

fn lines_marks_and_bleed(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let marks = &cx.opts.marks;
    let style = match marks.style {
        MarkStyle::Default => "Default",
        MarkStyle::Japanese => "Japanese",
    };
    let start = cx.sheets.iter().map(|sheet| sheet.mark_start(marks)).fold(marks.offset, f64::max);
    let mut offset = cx.measure(marks.offset);
    // More than the rounding of the boxes.
    if marks.any() && start > marks.offset + 0.001 {
        offset = format!("{offset} (raised to {} to clear the bleed)", cx.measure(start));
    }
    let slug = match cx.opts.slug {
        Slug::Off => "Off".to_owned(),
        Slug::Document => edges(cx, cx.doc.settings.slug),
        Slug::Own(own) => edges(cx, own),
    };
    let mut lines = vec![
        Line::on_off("marksCrop", "Crop Marks", marks.crop),
        Line::on_off("marksBleed", "Bleed Marks", marks.bleed),
        Line::on_off("marksRegistration", "Registration Marks", marks.registration),
        Line::on_off("marksColorBars", "Color Bars", marks.color_bars),
        Line::on_off("marksPageInfo", "Page Information", marks.page_info),
        Line::new("marksType", "Type", style),
        Line::new("marksWeight", "Weight", format_measure(marks.weight, Unit::Points)),
        Line::new("marksOffset", "Offset", offset),
    ];
    let own = cx.opts.bleed_override.filter(|_| cx.opts.bleed);
    let documents = if cx.opts.bleed && own.is_none() { edges(cx, cx.doc.settings.bleed) } else { "Off".to_owned() };
    lines.push(Line::new("bleed", "Use Document Bleed Settings", documents));
    lines.extend(own.map(|own| Line::new("ownBleed", "Bleed", edges(cx, own))));
    lines.push(Line::new("slug", "Include Slug Area", slug));
    Ok(lines)
}

/// The four sides of a bleed or slug: one measure when they share it.
fn edges(cx: &SummaryCx<'_>, sides: [f64; 4]) -> String {
    let [top, bottom, inside, outside] = sides.map(|side| cx.measure(side));
    if [&bottom, &inside, &outside].into_iter().all(|side| *side == top) {
        return top;
    }
    format!("Top {top}, Bottom {bottom}, Inside {inside}, Outside {outside}")
}

fn lines_output(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let standard = match cx.opts.standard {
        Standard::PdfX1a => "PDF/X-1a:2003",
        Standard::PdfX4 => "PDF/X-4",
        Standard::PdfA2b => "PDF/A-2b",
        Standard::None => "None",
    };
    let color = match cx.colors.mode {
        ColorMode::Unchanged => match (cx.colors.sent.pictures, &cx.colors.sent.pages) {
            (Some(_), _) => "Written as RGB pictures",
            (None, PageColors::Document) => "Composite Leave Unchanged",
            (None, PageColors::Srgb) => "Written as sRGB",
            (None, PageColors::Cmyk(_)) => "Written as CMYK",
        },
        ColorMode::Gray => "Composite Gray",
        ColorMode::Rgb => "Composite RGB",
        ColorMode::Cmyk => "Composite CMYK",
        ColorMode::Separations => "Separations",
    };
    let mut lines = vec![Line::new("colorMode", "Color", color)];
    if cx.colors.text_as_black {
        lines.push(Line::on_off("textAsBlack", "Text As Black", true));
    }
    lines.extend(lines_separation(cx)?);
    lines.push(Line::new("standard", "Standard", standard));
    // Settings stored with the document that have no control in the dialog still print.
    let others: Vec<&str> = ["compression", "output", "tagged"].into_iter().filter(|key| cx.params.get(key).is_some_and(|v| !v.is_null())).collect();
    if !others.is_empty() {
        lines.push(Line::named("otherSettings", "Other PDF settings", others.join(", ")));
    }
    Ok(lines)
}

/// Separations, Flip and Negative, and Simulate Overprint, where the job uses them.
fn lines_separation(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let separation = &cx.checked.separation;
    let inks = cx.inks;
    let mut lines = Vec::new();
    let dpi = separation.dpi;
    if matches!(separation.pages, Pages::Plates | Pages::Proof) {
        let plates = inks.iter().filter(|ink| ink.print && ink.own_plate()).count();
        let plates = if plates == 1 { "1 plate".to_owned() } else { format!("{plates} plates") };
        let proof = if separation.pages == Pages::Proof { ", proof" } else { "" };
        lines.push(Line::new("separations", "Separations", format!("{plates}, {dpi} dpi{proof}")));
        if separation.pages == Pages::Plates {
            lines.push(Line::new("screening", "Screening", separation.screening(inks)));
        }
    }
    lines.extend(cx.colors.own_all_spots().map(|on| Line::on_off("allSpotsToProcess", "Convert All Spots to Process", on)));
    if separation.pages == Pages::Plates || separation.mode == ColorMode::Gray {
        lines.push(Line::new("flip", "Flip", separation.film.flip_label()));
        lines.push(Line::on_off("negative", "Negative", separation.film.negative));
        lines.push(Line::new("film", "Film", separation.film.reading()));
    }
    if separation.pages == Pages::Overprint {
        lines.push(Line::new("simulateOverprint", "Simulate Overprint", format!("{dpi} dpi")));
    }
    Ok(lines)
}

fn lines_graphics(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let send = SendData::parse("file.print", cx.params)?;
    let mut lines = vec![Line::new("sendData", "Send Data", send.label())];
    // Named also where Send Data has no use for it: the dialog has no control for a stored one.
    let dpi = match send {
        SendData::Optimized(dpi) => Some(dpi),
        _ => output_resolution("file.print", cx.params)?,
    };
    lines.extend(dpi.map(|dpi| Line::new("outputResolution", "Output Resolution", format!("{dpi} dpi"))));
    lines.push(Line::on_off("compressImages", "Compress images", cx.opts.compress_images));
    lines.push(Line::new("fonts", "Download", Fonts::parse("file.print", cx.params)?.label()));
    Ok(lines)
}

/// Who converts the colours, and what the sent file holds when they are converted.
fn lines_color_management(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let sent = &cx.colors.sent;
    let handling = match cx.colors.handling {
        Handling::App => "Let DesignCraft Determine Colors",
        Handling::Printer => "Let Printer Determine Colors",
    };
    let mut lines = vec![Line::new("colorHandling", "Color Handling", handling)];
    let profile = || sent.profile(cx.doc).map(|name| Line::named("printerProfile", "Printer Profile", name));
    match sent.pictures {
        Some(pictures) => {
            let what = match pictures {
                Pictures::Gray => "Gray pictures",
                Pictures::Rgb | Pictures::Proof => "RGB pictures",
                Pictures::Cmyk => "CMYK pictures",
                Pictures::Plates => "Plates",
            };
            lines.push(Line::new("pictures", "Pages sent as", what));
            if pictures == Pictures::Cmyk {
                lines.extend(profile());
            }
        }
        None => lines.extend(profile()),
    }
    lines.extend(sent.preserved.map(|kept| match kept {
        // The PDF standard or the stored output keeps them: no control says so.
        _ if !cx.colors.preserve => Line::new("preserveNumbers", "Preserved numbers", kept),
        "RGB" => Line::on_off("preserveRgb", "Preserve RGB Numbers", true),
        _ => Line::on_off("preserveCmyk", "Preserve CMYK Numbers", true),
    }));
    Ok(lines)
}

fn lines_advanced(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    const FLATTENER: &str = "Transparency Flattener";
    let mut lines = Vec::new();
    if let Some(dpi) = cx.checked.bitmap {
        lines.push(Line::new("asBitmap", "Print as Bitmap", format!("{dpi} dpi")));
    }
    let flatten = |value: &str| Line::new("flatten", FLATTENER, value);
    lines.push(match cx.flatten {
        // PDF/X-1a has no transparency: its pages are flattened all the same.
        None if cx.opts.standard == Standard::PdfX1a => flatten(&format!("{} ppi", export::X1A_FLATTEN_PPI)),
        None => flatten("None"),
        // The built-in presets are named in brackets; the dialog names them without.
        Some((name, _)) if name.starts_with('[') => flatten(name.trim_matches(['[', ']'])),
        Some((name, _)) if name == "inline" && cx.params["flatten"].is_object() => flatten("Custom"),
        Some((name, _)) => Line::named("flatten", FLATTENER, name.as_str()),
    });
    if let Some(pages) = cx.largest_group {
        lines.push(Line::new("pagesPerJob", "Pages in each job", pages.to_string()));
    }
    let changed = cx.params.get("driverOptions").and_then(Value::as_object).map_or(0, |options| options.len());
    if changed > 0 {
        lines.push(Line::new("driverOptions", "Printer options changed", changed.to_string()));
    }
    Ok(lines)
}

/// What to know before sending the job, one text each.
fn warnings(cx: &SummaryCx<'_>) -> Vec<String> {
    let mut out: Vec<String> = cx.keys.warnings();
    for warning in cx.laid.iter().flat_map(|(_, warnings)| warnings) {
        if !out.contains(warning) {
            out.push(warning.clone());
        }
    }
    out.extend(job_warnings(cx).into_iter().map(str::to_owned));
    out
}

/// The warnings that aren't about the paper.
fn job_warnings(cx: &SummaryCx<'_>) -> Vec<&'static str> {
    let mut out = cx.colors.warnings();
    // Already read without a refusal when the jobs were made.
    out.extend(selection::plate_warnings(cx.params, cx.opts).unwrap_or_default());
    out.extend(cx.checked.separation.placed_spots_stay(&color::with_all_spots(cx.doc, cx.colors.all_spots(cx.doc))));
    out.extend(cx.keys.standard_lost(cx.opts.standard).filter(|_| !cx.colors.standard_lost()));
    out.extend(cx.checked.separation.plates_on_both_sides(cx.inks, groups::two_sided(cx.job)));
    let without = |bleed: &[f64; 4]| bleed.iter().all(|side| *side <= 0.0);
    if cx.opts.marks.any() && without(&cx.doc.settings.bleed) && without(&cx.opts.bleed_amounts(cx.doc)) {
        out.push("Marks are on but the document has no bleed set");
    }
    out.extend(mark_warnings(cx.opts, cx.sheets));
    if cx.jobs.mixed {
        out.push(cx.keys.sizes_differ());
    }
    out.extend(crate::flattener::unapplied(cx.params.get("flatten")));
    out.extend(SendData::parse("file.print", cx.params).ok().and_then(SendData::warning));
    if let (Ok(Some(dpi)), Some(printer)) = (bitmap::resolution("file.print", cx.params), bitmap::printer_resolution(cx.job))
        && printer < dpi
    {
        out.push("Printer resolution is lower than the bitmap resolution");
    }
    out
}
