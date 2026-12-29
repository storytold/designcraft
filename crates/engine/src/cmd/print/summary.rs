//! `file.printSummary`: every setting a print job would run with, as lines to read, grouped as the
//! Print dialog's sections are. Nothing is exported or sent.
//!
//! A section's lines come from one `lines_<section>` function, listed in [`GROUPS`]; a setting added
//! to `file.print` adds its line to the function of its section.

use designcraft_doc::{Document, FlattenerSettings, OutputKind};
use designcraft_geom::format_measure;
use designcraft_pdf::{PdfOptions, Standard};
use serde_json::{Value, json};

use super::color::{ColorMode, ColorPlan, Handling, PageColors, Pictures};
use super::graphics::{Fonts, SendData, output_resolution};
use super::{PageOrder, bitmap, build_job, groups, run};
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
    pub(super) doc: &'a Document,
    /// The parameters as given, before stored settings and page names are resolved.
    pub(super) given: &'a Value,
    /// The parameters the job runs with.
    pub(super) params: &'a Value,
    pub(super) opts: &'a PdfOptions,
    pub(super) colors: &'a ColorPlan,
    /// What `flatten` resolves to: the name to report and the settings.
    pub(super) flatten: Option<&'a (String, FlattenerSettings)>,
    pub(super) order: &'a PageOrder,
    pub(super) job: &'a craft_print::Job,
    /// The 0-based pages of every job, in the order they print.
    pub(super) pages: &'a [usize],
    /// How many PDF pages the jobs have together: a spread is one when spreads print.
    pub(super) sheets: usize,
    /// The pages of the job that has the most, with `pagesPerJob`.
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

/// `file.printSummary`. The parameters are read by the functions `file.print` reads them with, in the
/// same order, so what that command refuses is refused here with its message.
pub(super) fn print_summary(s: &mut Session, given: &Value) -> Result<Value> {
    let p = &export::effective_params(s, "file.print", OutputKind::Print, given)?;
    let doc = &s.doc()?.doc;
    let page_count = doc.page_count();
    let colors = ColorPlan::parse("file.print", p)?;
    let applied = colors.apply(p);
    let opts = export::options(&applied, page_count)?;
    let order = PageOrder::parse("file.print", p, opts.spreads)?;
    let job = build_job("file.print", p, doc.title.clone(), craft_print::backend())?;
    let (mut pages, mut sheets) = (Vec::new(), 0);
    let per_job = groups::check("file.print", p, &job)?.1;
    let jobs = run::visible_jobs(doc, p, &opts, &order)?.0;
    let two_sided = groups::two_sided(&job);
    let largest_group = per_job.and_then(|_| {
        let parts = jobs.iter().flat_map(|(_, pages)| groups::split(doc, String::new(), pages.clone(), per_job, opts.spreads, two_sided));
        parts.map(|(_, pages)| pages.map_or(page_count, |pages| pages.len())).max()
    });
    // The checks each job's PDF makes, under the id it makes them.
    export::check_pdf_options(s, "file.exportPdf", &applied, page_count)?;
    let flatten = crate::flattener::resolve(s, "file.exportPdf", applied.get("flatten"))?;
    designcraft_pdf::check_colors(doc, &opts).map_err(|e| EngineError::Other(e.to_string()))?;
    for (_, resolved) in jobs {
        let sheet_opts = PdfOptions { pages: resolved.clone(), spreads: opts.spreads, ..PdfOptions::default() };
        sheets += designcraft_pdf::sheet_spreads(doc, &sheet_opts).len();
        pages.extend(resolved.unwrap_or_else(|| (0..page_count).collect()));
    }
    let cx = SummaryCx {
        doc,
        given,
        params: p,
        opts: &opts,
        colors: &colors,
        flatten: flatten.as_ref(),
        order: &order,
        job: &job,
        pages: &pages,
        sheets,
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
    let count = cx.sheets.to_string();
    let mut lines = vec![
        Line::new("copies", "Copies", cx.job.copies.to_string()),
        Line::on_off("collate", "Collate", cx.job.collate),
        Line::on_off("reverseOrder", "Reverse Order", cx.order.reversed()),
        typed.map_or_else(|| Line::new("pages", "Pages", count.as_str()), |text| Line::named("pages", "Pages", format!("{count} ({text})"))),
    ];
    if let Some(names) = layouts {
        lines.push(Line::named_or("layouts", "Layouts", Some(&names.join(", ")), "All"));
        if cx.params.get("separateJobs").and_then(Value::as_bool).unwrap_or(false) {
            lines.push(Line::on_off("separateJobs", "Print each layout separately", true));
        }
    }
    lines.extend([Line::new("sequence", "Sequence", cx.order.sequence_label()), Line::on_off("spreads", "Spreads", cx.opts.spreads)]);
    Ok(lines)
}

fn lines_setup(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let scaling = match cx.job.scaling {
        craft_print::Scaling::Exact => "Actual Size",
        _ => "Shrink to Fit",
    };
    let sides = match cx.job.duplex {
        None => "Printer default",
        Some(craft_print::Duplex::Off) => "One-sided",
        Some(craft_print::Duplex::LongEdge) => "Long edge",
        Some(craft_print::Duplex::ShortEdge) => "Short edge",
    };
    Ok(vec![
        Line::named_or("media", "Paper Size", str_param(cx.params, "media"), "Printer default"),
        Line::new("scaling", "Scaling", scaling),
        Line::new("duplex", "Two-sided", sides),
    ])
}

fn lines_marks_and_bleed(cx: &SummaryCx<'_>) -> Result<Vec<Line>> {
    let marks = &cx.opts.marks;
    let bleed = if cx.opts.bleed { bleed_value(cx) } else { "Off".to_owned() };
    Ok(vec![
        Line::new("bleed", "Include document bleed", bleed),
        Line::on_off("marksCrop", "Crop Marks", marks.crop),
        Line::on_off("marksBleed", "Bleed Marks", marks.bleed),
        Line::on_off("marksPageInfo", "Page Information", marks.page_info),
        Line::new("marksWeight", "Weight", cx.measure(marks.weight)),
        Line::new("marksOffset", "Offset", cx.measure(marks.offset)),
        Line::new("slug", "Slug", "Not printed"),
    ])
}

/// The document's bleed: one measure when the four sides share it.
fn bleed_value(cx: &SummaryCx<'_>) -> String {
    let [top, bottom, inside, outside] = cx.doc.settings.bleed.map(|side| cx.measure(side));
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
    };
    let mut lines = vec![Line::new("colorMode", "Color", color)];
    if cx.colors.text_as_black {
        lines.push(Line::on_off("textAsBlack", "Text As Black", true));
    }
    lines.push(Line::new("standard", "Standard", standard));
    // Settings stored with the document that have no control in the dialog still print.
    let others: Vec<&str> = ["compression", "output", "tagged"].into_iter().filter(|key| cx.params.get(key).is_some_and(|v| !v.is_null())).collect();
    if !others.is_empty() {
        lines.push(Line::named("otherSettings", "Other PDF settings", others.join(", ")));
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
    match sent.pictures {
        Some(pictures) => {
            lines.push(Line::new("pictures", "Pages sent as", if pictures == Pictures::Gray { "Gray pictures" } else { "RGB pictures" }));
        }
        None => lines.extend(sent.profile(cx.doc).map(|name| Line::named("printerProfile", "Printer Profile", name))),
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
    if let Some(dpi) = bitmap::resolution("file.print", cx.params)? {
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
    let changed = cx.params.get("driverOptions").and_then(Value::as_object).map_or(0, |options| options.len());
    if changed > 0 {
        lines.push(Line::new("driverOptions", "Printer options changed", changed.to_string()));
    }
    if let Some(pages) = cx.largest_group {
        lines.push(Line::new("pagesPerJob", "Pages in each job", pages.to_string()));
    }
    Ok(lines)
}

/// What to know before sending the job, one text each.
fn warnings(cx: &SummaryCx<'_>) -> Vec<&'static str> {
    let mut out = cx.colors.warnings();
    let marks = &cx.opts.marks;
    if (marks.crop || marks.bleed || marks.page_info) && cx.doc.settings.bleed.iter().all(|side| *side <= 0.0) {
        out.push("Marks are on but the document has no bleed set");
    }
    let mut sizes = cx.pages.iter().filter_map(|&page| cx.doc.page(page)).map(|page| (page.width, page.height));
    if let Some((width, height)) = sizes.next()
        && sizes.any(|(w, h)| (w - width).abs() > 0.01 || (h - height).abs() > 0.01)
    {
        out.push("The pages differ in size; the printer's scaling is applied to each");
    }
    out.extend(crate::flattener::unapplied(cx.params.get("flatten")));
    out.extend(SendData::parse("file.print", cx.params).ok().and_then(SendData::warning));
    if let Ok(Some(dpi)) = bitmap::resolution("file.print", cx.params)
        && bitmap::printer_resolution(cx.job).is_some_and(|printer| printer < dpi)
    {
        out.push("Printer resolution is lower than the bitmap resolution");
    }
    out
}
