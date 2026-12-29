//! `file.print`: the PDF of each job, then its submission to the spooler.

use designcraft_doc::Document;
use designcraft_pdf::PdfOptions;
use serde_json::Value;
#[cfg(not(target_arch = "wasm32"))]
use serde_json::json;

#[cfg(not(target_arch = "wasm32"))]
use super::graphics::{Fonts, SendData};
#[cfg(not(target_arch = "wasm32"))]
use super::grayscale;
use super::{PageOrder, bitmap, build_job, color, groups};
use crate::cmd::{bad, export, export_batch};
use crate::{Result, Session};

pub(super) fn print(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        let p = &export::effective_params(s, "file.print", designcraft_doc::OutputKind::Print, p)?;
        let p = &color::ColorPlan::parse("file.print", p)?.apply(p);
        let d = &s.doc()?.doc;
        let opts = export::options(p, d.page_count())?;
        let order = PageOrder::parse("file.print", p, opts.spreads)?;
        let job = build_job("file.print", p, String::new(), craft_print::backend())?;
        check(p, &job)?;
        visible_jobs(d, p, &opts, &order)?;
        Err(bad("file.print", "printing isn't available on the web: export a PDF and print it"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    print_with(s, p, craft_print::submit)
}

/// Checks the keys that depend on the rest of `job`, and gives the resolution to print pages as
/// bitmaps at and the most pages a job may hold, if set.
pub(super) fn check(p: &Value, job: &craft_print::Job) -> Result<(Option<f64>, Option<usize>)> {
    let bitmap = bitmap::resolution("file.print", p)?;
    if bitmap.is_some() {
        bitmap::check_mode("file.print", color::ColorMode::resolve("file.print", p)?)?;
    }
    let per_job = groups::pages_per_job("file.print", p)?;
    groups::check_copies("file.print", per_job, job)?;
    Ok((bitmap, per_job))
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
    mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    #[cfg(windows)]
    let driver_settings = s.active_mut().and_then(|active| active.staged_print_driver_settings.0.take());
    // After the staged settings are taken, so a refused `preset` consumes them too.
    let p = &export::effective_params(s, "file.print", designcraft_doc::OutputKind::Print, p)?;
    let colors = color::ColorPlan::parse("file.print", p)?;
    let p = &colors.apply(p);
    let d = &s.doc()?.doc;
    let page_count = d.page_count();
    let opts = export::options(p, page_count)?;
    let order = PageOrder::parse("file.print", p, opts.spreads)?;
    let base_job = build_job("file.print", p, d.title.clone(), backend)?;
    let (send, fonts) = (SendData::parse("file.print", p)?, Fonts::parse("file.print", p)?);
    let (bitmap, per_job) = check(p, &base_job)?;
    #[cfg(unix)]
    if let Some((_, requested)) = base_job.options.iter().find(|(key, _)| key == "media")
        && let Some(printer) = &base_job.printer
        && !craft_print::cups::media_catalog(printer).sizes.iter().any(|paper| paper.key == *requested)
    {
        return Err(bad("file.print", "the selected printer does not advertise this paper"));
    }
    #[cfg(windows)]
    let base_job = {
        let driver_settings = driver_settings.filter(|settings| base_job.printer.as_deref() == Some(settings.printer()));
        craft_print::Job { driver_settings, ..base_job }
    };
    // In groups of `pagesPerJob`.
    let (jobs, skipped_hidden) = visible_jobs(d, p, &opts, &order)?;
    let mut parts: Vec<_> = jobs.into_iter().flat_map(|(title, pages)| groups::split(d, title, pages, per_job, opts.spreads)).collect();
    groups::tell_apart(&mut parts);
    let dry = p.get("dryRun").and_then(Value::as_bool).unwrap_or(false);
    let mut out = Value::Null;
    let (mut total_pages, mut total_bytes) = (0usize, 0usize);
    let (mut titles, mut warnings) = (Vec::new(), Warnings::default());
    for warning in colors.warnings() {
        warnings.of_setting(warning);
    }
    // Every job's PDF first, so a failing one sends nothing.
    let mut ready = Vec::new();
    let mut replaced = 0;
    let mut subset_fallbacks = Vec::new();
    let mut bitmap_pages = Vec::new();
    for (title, resolved_pages) in parts {
        let mut job = craft_print::Job { title: title.clone(), ..base_job.clone() };
        // The PDF that Export PDF writes with these settings, on the job's pages, in the job's colours.
        let mut params = p.clone();
        if let (Some(pages), Some(o)) = (&resolved_pages, params.as_object_mut()) {
            o.insert("pages".into(), json!(pages.iter().map(|p| p.saturating_add(1)).collect::<Vec<_>>()));
        }
        let mut pdf = colors.export(s, &params)?;
        if send == SendData::None {
            let opts = export::options(&params, page_count)?;
            replaced += designcraft_pdf::drawn_graphics(d, &s.cache, &opts).map_err(|e| bad("file.print", e.to_string()))?;
        }
        for font in pdf.subset_fallbacks {
            if !subset_fallbacks.contains(&font) {
                subset_fallbacks.push(font);
            }
        }
        if let Some(dpi) = bitmap {
            let done = bitmap::convert(&pdf.bytes, &title, dpi, job.grayscale).map_err(|error| bad("file.print", error.to_string()))?;
            pdf.bytes = done.pdf;
            job.grey_pages = job.grayscale;
            let printed = resolved_pages.clone().unwrap_or_else(|| (0..page_count).collect());
            for (sheet, drawn) in groups::sheets(d, &printed, opts.spreads).iter().zip(done.dpi) {
                let page = sheet.iter().map(|&page| d.page_name(page)).collect::<Vec<_>>().join("–");
                if drawn < dpi - 0.5 {
                    pdf.warnings.push(format!("page {page} printed at {drawn:.0} dpi, not {dpi:.0}: the page is too large at that resolution"));
                }
                bitmap_pages.push(json!({"page": page, "dpi": drawn.round()}));
            }
        } else if job.grayscale && !dry {
            pdf.bytes = grayscale::convert(&pdf.bytes, &title).map_err(|error| bad("file.print", error.to_string()))?;
            // The pages are neutral now: the driver's grayscale request must not make the job refuse.
            job.grey_pages = true;
        }
        let command = craft_print::command_preview(&job).map_err(|e| bad("file.print", e.to_string()))?;
        total_pages += pdf.pages;
        total_bytes += pdf.bytes.len();
        for w in pdf.warnings {
            if pdf.of_settings.contains(&w) {
                warnings.of_setting(w);
            } else {
                warnings.found(w);
            }
        }
        out = json!({"printer": job.printer, "copies": job.copies, "command": command});
        titles.push(title);
        ready.push((pdf.bytes, job));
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
    if dry
        && send != SendData::None
        && let Some(warning) = send.warning()
    {
        warnings.of_setting(warning);
    }
    if bitmap.is_some() {
        let spots = if base_job.grayscale { "grey" } else { "RGB" };
        warnings.of_setting(format!("Print as Bitmap: pages are printed as pictures; text is not selectable and spot colours are {spots}"));
        if opts.standard != designcraft_pdf::Standard::None {
            warnings.of_setting(bitmap::STANDARD_LOST);
        }
    }
    if let Some(warning) = groups::size_warning(ready.iter().map(|(pdf, _)| pdf.len()).max().unwrap_or(0), ready.len()) {
        warnings.found(warning);
    }
    out["graphics"] = json!({"sendData": send.id(), "replaced": replaced});
    out["fonts"] = json!({"mode": fonts.id(), "subsetFallbacks": subset_fallbacks});
    out["bitmap"] = bitmap.map_or(Value::Null, |dpi| json!({"dpi": dpi, "pages": bitmap_pages}));
    out["pages"] = json!(total_pages);
    out["bytes"] = json!(total_bytes);
    out["warnings"] = json!(warnings.all);
    out["settingWarnings"] = json!(warnings.of_settings);
    out["jobs"] = json!(titles);
    out["submissions"] = json!(submissions);
    out["colour"] = colors.describe(&s.doc()?.doc);
    Ok(export::with_skipped(out, skipped_hidden))
}

/// What a print warns of, each text once.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Warnings {
    all: Vec<String>,
    /// Those that only say what the job's settings do, or what they ask of the user. The settings themselves and the
    /// Summary say it before the job; the others are about what came of it.
    of_settings: Vec<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Warnings {
    fn found(&mut self, warning: impl Into<String>) {
        let warning = warning.into();
        if !self.all.contains(&warning) {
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
}

/// Jobs by title, with their 0-based pages (`None`: every page the parameters name).
type JobList = Vec<(String, Option<Vec<usize>>)>;

/// The jobs `p` asks for with their pages in print order, and how many pages were left out because their spread is
/// hidden. A layout with none left, or none that `sequence` takes, is no job; a print without a job is refused.
pub(super) fn visible_jobs(d: &Document, p: &Value, opts: &PdfOptions, order: &PageOrder) -> Result<(JobList, usize)> {
    let (jobs, skipped) = jobs(d, p, opts)?;
    let jobs: JobList = jobs
        .into_iter()
        .map(|(title, pages)| (title, order.job_pages(d, pages.as_deref())))
        .filter(|(_, pages)| pages.as_ref().is_none_or(|pages| !pages.is_empty()))
        .collect();
    if jobs.is_empty() { Err(order.no_match()) } else { Ok((jobs, skipped)) }
}

/// Each job's title and its 0-based pages (`None`: every page), and how many pages on hidden spreads they leave out,
/// as the exports do. `layouts` prints their pages, in one job or a job each.
fn jobs(d: &Document, p: &Value, opts: &PdfOptions) -> Result<(JobList, usize)> {
    let Some(v) = p.get("layouts").filter(|v| !v.is_null()) else {
        let (pages, skipped) = export::without_hidden("file.print", d, opts.pages.clone())?;
        return Ok((vec![(d.title.clone(), pages)], skipped));
    };
    let names: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| bad("file.print", "`layouts` is a list of layout names"))?;
    // The parameter is named before the layout, whose name could be another parameter's.
    if let Some(gone) = names.iter().find(|name| !d.layouts().iter().any(|l| l.name == **name)) {
        return Err(bad("file.print", format!("`layouts`: no layout `{gone}`")));
    }
    let (groups, skipped) = export_batch::shown_layouts("file.print", d, export_batch::layout_pages("file.print", d, &names)?)?;
    let jobs = if p.get("separateJobs").and_then(Value::as_bool).unwrap_or(false) {
        groups.into_iter().map(|(name, pages)| (format!("{} - {name}", d.title), Some(pages))).collect()
    } else {
        vec![(d.title.clone(), Some(groups.into_iter().flat_map(|(_, p)| p).collect()))]
    };
    Ok((jobs, skipped))
}
