//! `file.print`: the PDF of each job, then its submission to the spooler.

#[cfg(not(target_arch = "wasm32"))]
use designcraft_doc::Document;
#[cfg(not(target_arch = "wasm32"))]
use designcraft_pdf::{PdfOptions, RasterBudget, mark_warnings, page_sheets};
use serde_json::Value;
#[cfg(not(target_arch = "wasm32"))]
use serde_json::json;

#[cfg(not(target_arch = "wasm32"))]
use super::bitmap;
#[cfg(not(target_arch = "wasm32"))]
use super::graphics::{Fonts, SendData};
#[cfg(not(target_arch = "wasm32"))]
use super::grayscale;
use super::paper::SheetKeys;
#[cfg(not(target_arch = "wasm32"))]
use super::paper::{Ask, Sheets};
use super::selection::{self, visible_jobs};
use super::separation::Separation;
#[cfg(not(target_arch = "wasm32"))]
use super::separation::{self, Pages, plates::PlateMaker};
use super::{PageOrder, build_job, color, groups};
use crate::cmd::{bad, export};
use crate::{Result, Session};

pub(super) fn print(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        let p = &selection::params(s, p)?;
        let p = &color::ColorPlan::parse("file.print", p)?.apply(p);
        let p = &SheetKeys::parse("file.print", p)?.page_params(p);
        let d = &selection::printed_document(&s.doc()?.doc, p)?;
        let opts = export::options_for("file.print", p, d.page_count())?;
        let order = PageOrder::parse("file.print", p, opts.spreads)?;
        let job = build_job("file.print", p, String::new(), craft_print::backend())?;
        check(p, &job)?;
        visible_jobs(d, &s.cache, p, &opts, &order)?;
        Err(bad("file.print", "printing isn't available on the web: export a PDF and print it"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    print_with(s, p, craft_print::submit)
}

/// What [`check`] reads.
pub(super) struct Checked {
    /// The resolution to print pages as bitmaps at, if they are.
    pub(super) bitmap: Option<f64>,
    /// The most pages a job may hold, if set.
    pub(super) per_job: Option<usize>,
    pub(super) separation: Separation,
}

/// Checks the keys that depend on each other or on the rest of `job`.
pub(super) fn check(p: &Value, job: &craft_print::Job) -> Result<Checked> {
    let (bitmap, per_job) = groups::check("file.print", p, job)?;
    Ok(Checked { bitmap, per_job, separation: Separation::parse("file.print", p)? })
}

#[cfg(windows)]
impl Session {
    /// Attaches settings returned by the native dialog to the next `file.print` command.
    /// The command consumes the settings on every result and uses them only for the chosen queue.
    /// The host clears the staging slot if it does not dispatch the command.
    pub fn stage_print_driver_settings(&mut self, settings: Option<craft_print::DriverSettings>) {
        if let Some(active) = self.active_mut() {
            active.staged_print_driver_settings.0 = settings;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn print_with(
    s: &mut Session,
    p: &Value,
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    print_with_backend(s, p, craft_print::backend(), submit)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn print_with_backend(
    s: &mut Session,
    p: &Value,
    backend: Option<craft_print::Backend>,
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    print_within(s, p, backend, PICTURE_LIMIT, submit)
}

/// The most compressed data the pages printed as pictures may hold, over every job of a print: all
/// jobs are made before the first is sent.
#[cfg(not(target_arch = "wasm32"))]
const PICTURE_LIMIT: usize = 1 << 30;

/// [`print_with_backend`] with at most `limit` bytes of compressed pictures.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn print_within(
    s: &mut Session,
    p: &Value,
    backend: Option<craft_print::Backend>,
    limit: usize,
    mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    #[cfg(windows)]
    let driver_settings = s.active_mut().and_then(|active| active.staged_print_driver_settings.0.take());
    // After the staged settings are taken, so a refused `preset` consumes them too.
    let base = separation::base(s, p);
    let p = &selection::params(s, p)?;
    let preflight = crate::cmd::preflight::gate(s, "file.print", p)?;
    let colors = color::ColorPlan::parse("file.print", p)?;
    let p = &colors.apply(p);
    let sheet_keys = SheetKeys::parse("file.print", p)?;
    let p = &sheet_keys.page_params(p);
    let d = &selection::printed_document(&s.doc()?.doc, p)?;
    let page_count = d.page_count();
    let mut opts = export::options_for("file.print", p, page_count)?;
    let order = PageOrder::parse("file.print", p, opts.spreads)?;
    let base_job = build_job("file.print", p, d.title.clone(), backend)?;
    let (send, fonts) = (SendData::parse("file.print", p)?, Fonts::parse("file.print", p)?);
    let Checked { bitmap, per_job, separation } = check(p, &base_job)?;
    #[cfg(unix)]
    if let Some((_, requested)) = base_job.options.iter().find(|(key, _)| key == "media")
        && let Some(printer) = &base_job.printer
        && !craft_print::cups::media_catalog(printer).sizes.iter().any(|paper| paper.key == *requested)
    {
        return Err(bad("file.print", "`media`: the selected printer does not advertise this paper"));
    }
    #[cfg(windows)]
    let base_job = {
        let driver_settings = driver_settings.filter(|settings| base_job.printer.as_deref() == Some(settings.printer()));
        craft_print::Job { driver_settings, ..base_job }
    };
    let sheets = Sheets::find("file.print", p, &sheet_keys, Ask::Printer, backend)?;
    // In groups of `pagesPerJob`.
    let jobs = visible_jobs(d, &s.cache, p, &opts, &order)?;
    let two_sided = groups::two_sided(&base_job);
    let mut parts: Vec<_> =
        jobs.list.into_iter().flat_map(|(title, pages)| groups::split(d, title, pages, per_job, opts.spreads, two_sided)).collect();
    groups::tell_apart(&mut parts);
    let dry = p.get("dryRun").and_then(Value::as_bool).unwrap_or(false);
    let ink_doc = colors.document(d);
    let inks = separation.inks("file.print", &ink_doc)?;
    opts.ink_name_room = separation.ink_name_room(&inks);
    let destination = colors.plates_into(d);
    let budget = &RasterBudget::new(limit);
    let maker = PlateMaker { doc: &ink_doc, settings: &separation, inks: &inks, destination, opts: &opts, budget };
    let mut pictures =
        Pictures { doc: d, maker, bitmap, spreads: opts.spreads, dry, sources: None, bitmap_pages: Vec::new(), plate_pages: Vec::new() };
    let mut out = Value::Null;
    let (mut total_pages, mut total_sheets, mut total_bytes) = (0usize, 0usize, 0usize);
    let mut paper = Value::Null;
    let (mut titles, mut warnings) = (Vec::new(), Warnings::default());
    if let Some(warning) = preflight {
        warnings.found(warning);
    }
    warnings.of_settings(colors.warnings());
    warnings.of_settings(selection::plate_warnings(p, &opts)?);
    warnings.of_settings(separation.placed_spots_stay(&ink_doc));
    warnings.of_settings(separation::left_out(base.as_ref(), p, &separation));
    warnings.of_settings(jobs.mixed.then(|| sheet_keys.sizes_differ()));
    warnings.of_settings(sheet_keys.warnings());
    warnings.of_settings(sheet_keys.standard_lost(opts.standard).filter(|_| !colors.standard_lost()));
    warnings.of_settings(separation.plates_on_both_sides(&inks, two_sided));
    let mut pages = Vec::new();
    for (_, part) in &parts {
        let of_part = PdfOptions { pages: part.clone(), ..opts.clone() };
        pages.extend(page_sheets(d, &of_part).map_err(|e| bad("file.print", e.to_string()))?);
    }
    separation.check_pages("file.print", &inks, &pages)?;
    warnings.of_settings(mark_warnings(&opts, &pages));
    // Every job's PDF first, so a failing one sends nothing.
    let mut ready = Vec::new();
    let mut replaced = 0;
    let mut subset_fallbacks = Vec::new();
    for (title, resolved_pages) in parts {
        let mut job = craft_print::Job { title: title.clone(), ..base_job.clone() };
        // The PDF that Export PDF writes with these settings, on the job's pages, in the job's colours.
        let mut params = p.clone();
        if let (Some(pages), Some(o)) = (&resolved_pages, params.as_object_mut()) {
            o.insert("pages".into(), json!(pages.iter().map(|p| p.saturating_add(1)).collect::<Vec<_>>()));
        }
        let mut pdf = colors.export(s, d, &params, opts.ink_name_room)?;
        // The warnings Export PDF gives for it: text left out of the file, missing glyphs.
        pdf.warnings.extend(export::content_warnings(d, &s.cache, &params, std::mem::take(&mut pdf.widget_frames))?);
        if send == SendData::None {
            let opts = export::options_for("file.print", &params, page_count)?;
            replaced += designcraft_pdf::drawn_graphics(d, &s.cache, &opts).map_err(|e| bad("file.print", e.to_string()))?;
        }
        for font in std::mem::take(&mut pdf.subset_fallbacks) {
            if !subset_fallbacks.contains(&font) {
                subset_fallbacks.push(font);
            }
        }
        pictures.convert(&mut pdf, &mut job, resolved_pages).map_err(|error| {
            let error = if budget.passed() { format!("{error}: {}", pictures.smaller()) } else { error };
            bad("file.print", error)
        })?;
        // On paper, unless none of the job's pages has ink.
        if let Some(sheets) = sheets.as_ref().filter(|_| pdf.pages > 0) {
            let opts = export::options_for("file.print", &params, page_count)?;
            let made = sheets.make((d, &opts, separation.film), pictures.sources.take().as_deref(), &mut pdf, &mut job)?;
            total_sheets += made.sheets;
            if paper.is_null() {
                paper = made.paper;
            }
        } else {
            total_sheets += pdf.pages;
        }
        for w in std::mem::take(&mut pdf.warnings) {
            if pdf.of_settings.contains(&w) {
                warnings.of_setting(w);
            } else {
                warnings.found(w);
            }
        }
        // None of the job's pages has ink on a plate that prints.
        if pdf.pages == 0 {
            continue;
        }
        let command = craft_print::command_preview(&job).map_err(|e| bad("file.print", e.to_string()))?;
        total_pages += pdf.pages;
        total_bytes += pdf.bytes.len();
        out = json!({"printer": job.printer, "copies": job.copies, "command": command});
        titles.push(title);
        ready.push((pdf.bytes, job));
    }
    if ready.is_empty() && matches!(separation.pages, Pages::Plates | Pages::Proof) {
        return Err(bad("file.print", separation::NO_INK));
    }
    let mut submissions = Vec::new();
    if !dry {
        for (pdf, job) in &ready {
            match submit(pdf, job) {
                Ok(receipt) => submissions.push(json!({"title": job.title, "receipt": receipt})),
                Err(error) if submissions.is_empty() => return Err(bad("file.print", error.to_string())),
                Err(error) => {
                    return Err(bad(
                        "file.print",
                        format!("The spooler acknowledged {} of {} jobs before an error: {error}", submissions.len(), ready.len()),
                    ));
                }
            }
        }
    }
    if replaced > 0 {
        warnings.of_setting(format!("Graphics are replaced by frames: {replaced} graphics"));
    }
    if dry && send != SendData::None {
        warnings.of_settings(send.warning());
    }
    if bitmap.is_some() {
        let spots = if base_job.grayscale { "grey" } else { "RGB" };
        warnings.of_setting(format!("Print as Bitmap: pages are printed as pictures; text is not selectable and spot colours are {spots}"));
    }
    let Pictures { bitmap_pages, plate_pages, .. } = pictures;
    if separation.pages == Pages::Overprint {
        warnings.of_setting("Simulate Overprint: pages are printed as pictures");
    }
    if let Some(warning) = groups::size_warning(ready.iter().map(|(pdf, _)| pdf.len()).max().unwrap_or(0), ready.len()) {
        warnings.found(warning);
    }
    out["graphics"] = json!({"sendData": send.id(), "replaced": replaced});
    out["fonts"] = json!({"mode": fonts.id(), "subsetFallbacks": subset_fallbacks});
    out["proof"] = json!(separation.pages == Pages::Proof);
    out["separations"] = match separation.pages {
        Pages::Composite | Pages::Overprint => Value::Null,
        Pages::Plates | Pages::Proof => json!({
            "dpi": separation.dpi,
            "pages": plate_pages,
            "flip": separation.film.flip_id(),
            "negative": separation.film.negative,
            "output": if separation.pages == Pages::Proof { "proof" } else { "plates" },
        }),
    };
    out["bitmap"] = bitmap.map_or(Value::Null, |dpi| json!({"dpi": dpi, "pages": bitmap_pages}));
    out["pages"] = json!(total_pages);
    out["sheets"] = json!(total_sheets);
    out["paper"] = paper;
    out["skippedBlank"] = json!(jobs.skipped_blank.iter().map(|&page| selection::position(d, page)).collect::<Vec<_>>());
    out["sizes"] = json!(jobs.sizes);
    out["bytes"] = json!(total_bytes);
    out["warnings"] = json!(export::capped_keeping(warnings.all, &warnings.of_settings));
    out["settingWarnings"] = json!(warnings.of_settings);
    out["jobs"] = json!(titles);
    out["submissions"] = json!(submissions);
    out["colour"] = colors.describe(&s.doc()?.doc);
    Ok(export::with_skipped(out, jobs.skipped_hidden))
}

/// What a print warns of, each text once.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Warnings {
    all: Vec<String>,
    /// The lines of `all`, to find one in: a document can give thousands.
    listed: std::collections::HashSet<String>,
    /// Those that only say what the job's settings do, or what they ask of the user; the others are about what came of
    /// the job. The Summary has those it can tell without making the pages: not the objects with soft effects, the
    /// regions the flattener rasterised and the placed PDFs with hidden layers.
    of_settings: Vec<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Warnings {
    fn found(&mut self, warning: impl Into<String>) {
        let warning = warning.into();
        if self.listed.insert(warning.clone()) {
            self.all.push(warning);
        }
    }

    fn of_setting(&mut self, warning: impl Into<String>) {
        let warning = warning.into();
        if !self.of_settings.contains(&warning) {
            self.of_settings.push(warning.clone());
        }
        self.found(warning);
    }

    fn of_settings<W: Into<String>>(&mut self, warnings: impl IntoIterator<Item = W>) {
        warnings.into_iter().for_each(|warning| self.of_setting(warning));
    }
}

/// Makes a job's pages into the pictures it asks for, and notes what it did for each page.
#[cfg(not(target_arch = "wasm32"))]
struct Pictures<'a> {
    doc: &'a Document,
    maker: PlateMaker<'a>,
    /// The resolution of Print as Bitmap.
    bitmap: Option<f64>,
    spreads: bool,
    dry: bool,
    /// The job's page each page of its PDF was made of, when the pages are plates.
    sources: Option<Vec<usize>>,
    bitmap_pages: Vec<Value>,
    plate_pages: Vec<Value>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Pictures<'_> {
    /// What makes a print's pictures hold less.
    fn smaller(&self) -> &'static str {
        match self.maker.settings.pages {
            Pages::Plates => "lower `plateResolution`, or print fewer pages or fewer inks at a time",
            Pages::Proof | Pages::Overprint => "lower `plateResolution`, or print fewer pages at a time",
            Pages::Composite if self.bitmap.is_some() => "lower `bitmapResolution`, or print fewer pages at a time",
            Pages::Composite => "print fewer pages at a time",
        }
    }

    /// Replaces the pages of `pdf`, which are the document's `printed` ones (0-based; all without a
    /// list), where `job` prints pictures. `pdf` has no pages left when no plate of them prints.
    fn convert(
        &mut self,
        pdf: &mut designcraft_pdf::ExportReport,
        job: &mut craft_print::Job,
        printed: Option<Vec<usize>>,
    ) -> std::result::Result<(), String> {
        let film = self.maker.settings.film;
        let printed = printed.unwrap_or_else(|| (0..self.doc.page_count()).collect());
        let names = || -> Vec<String> {
            let name = |sheet: &Vec<usize>| sheet.iter().map(|&page| self.doc.page_name(page)).collect::<Vec<_>>().join("–");
            groups::sheets(self.doc, &printed, self.spreads).iter().map(name).collect()
        };
        if self.maker.settings.pages != Pages::Composite {
            let opts = PdfOptions { pages: Some(printed.clone()), ..self.maker.opts.clone() };
            let sheets = page_sheets(self.doc, &opts).map_err(|e| e.to_string())?;
            let made = self.maker.make(&pdf.bytes, &job.title, &names(), &sheets)?;
            pdf.bytes = made.pdf.unwrap_or_default();
            pdf.pages = made.pages;
            self.sources = Some(made.sources);
            pdf.warnings.extend(made.warnings);
            self.plate_pages.extend(made.reports);
        } else if let Some(dpi) = self.bitmap {
            let names = names();
            let done = bitmap::convert(&pdf.bytes, &job.title, dpi, job.grayscale.then_some(film), &names, self.maker.budget)?;
            pdf.bytes = done.pdf;
            for (page, drawn) in names.into_iter().zip(done.dpi) {
                if drawn < dpi - 0.5 {
                    pdf.warnings.push(format!("page {page} printed at {drawn:.0} dpi, not {dpi:.0}: the page is too large at that resolution"));
                }
                self.bitmap_pages.push(json!({"page": page, "dpi": drawn.round()}));
            }
        } else if job.grayscale && !self.dry {
            pdf.bytes = grayscale::convert(&pdf.bytes, &job.title, film, &names(), self.maker.budget)?;
        } else {
            return Ok(());
        }
        // The pages are neutral now: the driver's grayscale request must not make the job refuse.
        job.grey_pages = job.grayscale;
        Ok(())
    }
}
