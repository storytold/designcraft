//! File › Print: the pages go to a printer through the system print spooler (craft-print), as PDF.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "testing")))]
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::str_param;
use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

#[cfg(not(target_arch = "wasm32"))]
mod grayscale;

const MAX_DRIVER_OPTIONS: usize = 400;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "file.printers", "Printers", [], None, "{} → {printers: [names], default}", super::always, |_, _| Ok(printers())),
        #[cfg(unix)]
        cmd!(query "file.printerMedia", "Printer Paper Sizes", [], None, "{printer} → {sizes: [{key, label}], default}", super::always, |_, p| {
            let printer = str_param(p, "printer").ok_or_else(|| bad("file.printerMedia", "choose a printer"))?;
            let catalog = craft_print::cups::media_catalog(printer);
            Ok(json!({"sizes": catalog.sizes.iter().map(|size| json!({"key": size.key, "label": size.label})).collect::<Vec<_>>(), "default": catalog.default}))
        }),
        cmd!(
            query "file.printerOptions",
            "Printer Options",
            [],
            None,
            "{printer: name} → {printer, options: [{key, label, group, default, choices: [{value, label}]}]} (CUPS PPD job options; empty on other platforms)",
            super::always,
            printer_options
        ),
        cmd!(
            noundo "file.print",
            "Print…",
            ["File"],
            Some("Cmd+P"),
            "{printer?, copies?: 1, collate?: true, duplex?: \"default\"|\"off\"|\"longEdge\"|\"shortEdge\", scaling?: \"shrinkToFit\"|\"exact\", grayscale?: false (convert pages to Rec.709 gray and request monochrome), media?: a paper key from file.printerMedia for the selected CUPS queue, sequence?: \"all\"|\"odd\"|\"even\" (1-based page positions; cannot be combined with `spreads`), reverseOrder?: false, driverOptions?: {ppdKey: value} (CUPS PPD options; refused on non-CUPS backends), pages?: \"1-3,5\", pageNumbering?: absolute|section (as file.exportPdf; the Print dialog sends section unless absolute page numbers are on), layouts?: [layout names] (their pages; instead of `pages`), separateJobs?: bool (a print job per layout, titled after it), dryRun?: bool (export and preview submission without printing or grayscale conversion), preset?: name (a built-in PDF preset, as file.exportPdf), useDocumentSettings?: bool (the print settings stored with the document, see document.outputSettings, under the keys given here; not with preset), …the PDF settings of file.exportPdf (the PDF it writes is what prints)} → {printer, copies, pages, command, bytes, warnings, jobs, submissions: [{title, receipt}]}",
            has_doc,
            print
        ),
    ]
}

fn printers() -> Value {
    let printers = craft_print::printer_queues();
    let default = printers.iter().find(|p| p.default).map(|p| p.name.clone());
    let names: Vec<_> = printers.into_iter().map(|p| p.name).collect();
    json!({"printers": names, "default": default})
}

fn printer_options(_s: &mut Session, p: &Value) -> Result<Value> {
    let printer = str_param(p, "printer")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("file.printerOptions", "`printer` must be a non-empty printer name"))?;
    let options: Vec<Value> = craft_print::printer_options(printer)
        .into_iter()
        .map(|opt| {
            let choices: Vec<Value> = opt.choices.into_iter().map(|(value, label)| json!({"value": value, "label": label})).collect();
            json!({
                "key": opt.key,
                "label": opt.label,
                "group": opt.group,
                "default": opt.default,
                "choices": choices,
            })
        })
        .collect();
    Ok(json!({"printer": printer, "options": options}))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageSequence {
    All,
    Odd,
    Even,
}

impl PageSequence {
    fn matches(self, zero_based_page: usize) -> bool {
        match self {
            Self::All => true,
            Self::Odd => zero_based_page.is_multiple_of(2),
            Self::Even => !zero_based_page.is_multiple_of(2),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Odd => "odd",
            Self::Even => "even",
        }
    }
}

pub(crate) struct PageOrder {
    sequence: PageSequence,
    reverse_order: bool,
}

pub(super) fn bool_opt(id: &str, p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(id, format!("`{key}` must be a boolean"))),
    }
}

/// Validates a CUPS PPD option through `craft-print`'s own `lp_args` filter so the keyword
/// grammar stays in one place (`craft-print`'s `is_ppd_keyword` is private).
fn craft_print_accepts_driver_option(base_args: &[String], key: &str, value: &str) -> bool {
    let probe = craft_print::Job { options: vec![(key.to_string(), value.to_string())], ..craft_print::Job::default() };
    let expected = format!("{key}={value}");
    let base_count = base_args.iter().filter(|arg| *arg == &expected).count();
    let probe_count = craft_print::lp_args(&probe).into_iter().filter(|arg| arg == &expected).count();
    probe_count > base_count
}

impl PageOrder {
    pub(crate) fn parse(id: &str, p: &Value, spreads: bool) -> Result<Self> {
        let sequence = match p.get("sequence") {
            None | Some(Value::Null) => PageSequence::All,
            Some(Value::String(s)) => match s.as_str() {
                "all" => PageSequence::All,
                "odd" => PageSequence::Odd,
                "even" => PageSequence::Even,
                _ => return Err(bad(id, format!("unknown `sequence` `{s}` (all, odd, even)"))),
            },
            Some(_) => return Err(bad(id, "`sequence` must be a string (all, odd, even)")),
        };
        if spreads && sequence != PageSequence::All {
            return Err(bad(id, format!("`sequence` \"{}\" cannot be combined with `spreads`", sequence.label())));
        }
        let reverse_order = bool_opt(id, p, "reverseOrder", false)?;
        Ok(Self { sequence, reverse_order })
    }

    fn apply(&self, base: Option<&[usize]>, page_count: usize) -> Result<Option<Vec<usize>>> {
        if base.is_none() && self.sequence == PageSequence::All && !self.reverse_order {
            return Ok(None);
        }
        let mut pages: Vec<usize> = match base {
            Some(list) => list.iter().copied().filter(|&p| self.sequence.matches(p)).collect(),
            None => (0..page_count).filter(|&p| self.sequence.matches(p)).collect(),
        };
        if pages.is_empty() {
            return Err(bad("file.print", format!("no pages match `sequence` \"{}\"", self.sequence.label())));
        }
        if self.reverse_order {
            pages.reverse();
        }
        Ok(Some(pages))
    }
}

/// The job `p` asks for, as `id` (`file.print` or `file.printBooklet`) was asked.
pub(crate) fn build_job(id: &str, p: &Value, title: String, backend: Option<craft_print::Backend>) -> Result<craft_print::Job> {
    let copies = match p.get("copies") {
        None | Some(Value::Null) => 1,
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_f64().filter(|n| n.fract() == 0.0 && *n >= 0.0).map(|n| n as u64))
            .ok_or_else(|| bad(id, format!("`copies` must be a whole number, not {v}")))?
            .clamp(1, 999) as u32,
    };
    let collate = bool_opt(id, p, "collate", true)?;
    // The booklet's `duplex` takes `auto` too; it has been made a concrete value by now, so only the list says so.
    let duplex_values = if id == "file.printBooklet" { "default, auto, off, longEdge, shortEdge" } else { "default, off, longEdge, shortEdge" };
    let duplex = match p.get("duplex") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match s.as_str() {
            "default" => None,
            "off" => Some(craft_print::Duplex::Off),
            "longEdge" => Some(craft_print::Duplex::LongEdge),
            "shortEdge" => Some(craft_print::Duplex::ShortEdge),
            _ => return Err(bad(id, format!("unknown `duplex` `{s}` ({duplex_values})"))),
        },
        Some(_) => return Err(bad(id, format!("`duplex` must be a string ({duplex_values})"))),
    };
    let scaling = match p.get("scaling") {
        None | Some(Value::Null) => craft_print::Scaling::ShrinkToFit,
        Some(Value::String(s)) => match s.as_str() {
            "shrinkToFit" => craft_print::Scaling::ShrinkToFit,
            "exact" => craft_print::Scaling::Exact,
            _ => return Err(bad(id, format!("unknown `scaling` `{s}` (shrinkToFit, exact)"))),
        },
        Some(_) => return Err(bad(id, "`scaling` must be a string (shrinkToFit, exact)")),
    };
    let grayscale = bool_opt(id, p, "grayscale", false)?;
    let mut options = match p.get("driverOptions") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) => {
            if map.len() > MAX_DRIVER_OPTIONS {
                return Err(bad(id, format!("too many `driverOptions` (max {MAX_DRIVER_OPTIONS})")));
            }
            if !map.is_empty() && backend != Some(craft_print::Backend::Cups) {
                return Err(bad(id, "`driverOptions` (CUPS PPD options) is only supported on CUPS backends"));
            }
            let base_args = if map.is_empty() { Vec::new() } else { craft_print::lp_args(&craft_print::Job::default()) };
            let mut opts: Vec<(String, String)> = Vec::with_capacity(map.len());
            for (key, value) in map {
                let Some(val) = value.as_str() else {
                    return Err(bad(id, format!("`driverOptions.{key}` must be a string")));
                };
                if craft_print::HANDLED_OPTIONS.iter().any(|h| h.eq_ignore_ascii_case(key)) {
                    return Err(bad(id, format!("`driverOptions` cannot set `{key}` (use the dedicated print option instead)")));
                }
                if key.eq_ignore_ascii_case("media") {
                    return Err(bad(id, "`driverOptions` cannot set `media` (use the `media` paper option instead)"));
                }
                if opts.iter().any(|(seen, _)| seen.eq_ignore_ascii_case(key)) {
                    return Err(bad(id, format!("duplicate `driverOptions` key `{key}`")));
                }
                if !craft_print_accepts_driver_option(&base_args, key, val) {
                    return Err(bad(id, format!("invalid PPD option `{key}={val}`")));
                }
                opts.push((key.clone(), val.to_string()));
            }
            opts
        }
        Some(_) => return Err(bad(id, "`driverOptions` must be an object of PPD keyword strings")),
    };
    let printer = str_param(p, "printer").map(str::to_string);
    if let Some(media) = p.get("media").filter(|value| !value.is_null()) {
        let media = media.as_str().ok_or_else(|| bad(id, "`media` must be a paper key"))?;
        if backend != Some(craft_print::Backend::Cups) {
            return Err(bad(id, "explicit paper keys require a CUPS queue"));
        }
        if printer.as_deref().is_none_or(|name| name.trim().is_empty()) || media.is_empty() {
            return Err(bad(id, "choose a printer and one of its paper keys"));
        }
        options.push(("media".into(), media.into()));
    }
    Ok(craft_print::Job { printer, copies, collate, duplex, scaling, grayscale, title, options, ..craft_print::Job::default() })
}

/// The job the Print dialog's fields ask for, without looking up printers or exporting the document.
#[cfg(not(target_arch = "wasm32"))]
pub fn job_options(p: &Value) -> Result<craft_print::Job> {
    build_job("file.print", p, String::new(), craft_print::backend())
}

fn print(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        let p = &super::export::effective_params(s, "file.print", designcraft_doc::OutputKind::Print, p)?;
        let page_count = s.doc()?.doc.page_count();
        let opts = super::export::options(p, page_count)?;
        let order = PageOrder::parse("file.print", p, opts.spreads)?;
        order.apply(opts.pages.as_deref(), page_count)?;
        let _ = build_job("file.print", p, String::new(), craft_print::backend())?;
        Err(bad("file.print", "printing isn't available on the web: export a PDF and print it"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    print_with(s, p, spool_submit)
}

/// A desktop Print dialog submission; scripts and control never see this handle.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct PrintJob {
    state: Mutex<PrintState>,
    /// Signals that the submission has returned, so a caller that must not drop it with the process
    /// (a quit) waits for it instead of polling ([`PrintJob::wait`]).
    done: Condvar,
}

/// The id the next print starts with: unique in this process, so one job's answer is never taken
/// for another's.
#[cfg(not(target_arch = "wasm32"))]
static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct PrintState {
    /// Scopes the dialog's result to the job that it started.
    id: u64,
    /// The jobs the caller prepared, and how many of them reached the spooler.
    total: usize,
    sent: usize,
    /// Printer and page count for the dialog's terminal status.
    printer: Option<String>,
    pages: usize,
    /// The submission has returned; `error` says why it was refused.
    finished: bool,
    error: Option<String>,
}

/// A print ready to send: what `file.print` answers for it, and each job's PDF and settings in the
/// order they are sent (none at all for a dry run, which sends nothing).
#[cfg(not(target_arch = "wasm32"))]
struct Prepared {
    result: Value,
    ready: Vec<(Vec<u8>, craft_print::Job)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PrintJob {
    /// Send `ready` from a thread of its own.
    fn start(
        ready: Vec<(Vec<u8>, craft_print::Job)>,
        printer: Option<String>,
        pages: usize,
        mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error> + Send + 'static,
    ) -> Result<Arc<Self>> {
        let state = PrintState { id: NEXT_JOB.fetch_add(1, Ordering::Relaxed), total: ready.len(), printer, pages, ..PrintState::default() };
        let job = Arc::new(Self { state: Mutex::new(state), done: Condvar::new() });
        let worker = Arc::clone(&job);
        let _thread = std::thread::Builder::new()
            .name("designcraft-print".into())
            .spawn(move || {
                let (_, error) = send_all(&ready, &mut submit, |sent| worker.lock().sent = sent);
                {
                    let mut state = worker.lock();
                    state.error = error.map(|e| submission_error(state.sent, state.total, e));
                    state.finished = true;
                }
                // Whoever waits to leave (a quit) learns here that the spooler has the pages.
                worker.done.notify_all();
            })
            .map_err(|e| bad("file.print", format!("the print job could not be started: {e}")))?;
        Ok(job)
    }

    fn lock(&self) -> MutexGuard<'_, PrintState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The private Print dialog job ID.
    pub(crate) fn id(&self) -> u64 {
        self.lock().id
    }

    /// The submission has not returned yet.
    pub(crate) fn running(&self) -> bool {
        !self.lock().finished
    }

    /// Wait up to `timeout` for the submission to return: `true` when it has (the spooler took the
    /// pages, or refused them), `false` when it is still sending.
    ///
    /// There is no join point otherwise: the worker is a detached thread, so a process that quits
    /// while it is inside `craft_print::submit` drops the in-process submission, the driver's own
    /// dialog with it, and leaves the spooler a job it may hold truncated (#3819). A quit calls this
    /// so the pages are the spooler's before the process goes.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn wait(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut state = self.lock();
        loop {
            if state.finished {
                return true;
            }
            let left = timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                return false;
            }
            state = match self.done.wait_timeout(state, left) {
                Ok((state, _)) => state,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }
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
fn print_with(
    s: &mut Session,
    p: &Value,
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    print_with_backend(s, p, craft_print::backend(), submit)
}

/// Synchronous `file.print` for scripts, CLI and control, with the original receipt shape.
#[cfg(not(target_arch = "wasm32"))]
fn print_with_backend(
    s: &mut Session,
    p: &Value,
    backend: Option<craft_print::Backend>,
    mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    let Prepared { mut result, ready } = prepare(s, p, backend)?;
    let total = ready.len();
    let mut submissions = Vec::new();
    for (pdf, job) in &ready {
        match submit(pdf, job) {
            Ok(receipt) => submissions.push(json!({"title": job.title, "receipt": receipt})),
            Err(e) => return Err(bad("file.print", submission_error(submissions.len(), total, e.to_string()))),
        }
    }
    result["submissions"] = json!(submissions);
    Ok(result)
}

/// The Print dialog alone can ask for deferred spooler submission, through Rust, not JSON.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start_dialog_print(s: &mut Session, p: &Value) -> Result<Value> {
    print_in_background(s, p, craft_print::backend(), spool_submit)
}

#[cfg(not(target_arch = "wasm32"))]
fn print_in_background(
    s: &mut Session,
    p: &Value,
    backend: Option<craft_print::Backend>,
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error> + Send + 'static,
) -> Result<Value> {
    let Prepared { result, ready } = prepare(s, p, backend)?;
    if ready.is_empty() {
        return Ok(result);
    }
    let printer = result["printer"].as_str().map(str::to_string);
    let pages = result["pages"].as_u64().unwrap_or(0) as usize;
    let job = PrintJob::start(ready, printer, pages, submit)?;
    let mut out = result;
    out["pending"] = json!(true);
    // The dialog reads only this job's answer.
    out["id"] = json!(job.id());
    s.print_job = Some(job);
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
impl Session {
    /// Read the Print dialog's private submission state. Only the matching dialog can retire it.
    pub fn dialog_print_progress(&mut self, id: u64) -> Option<Value> {
        let job = self.print_job.as_ref()?;
        let (finished, progress) = {
            let state = job.lock();
            if state.id != id {
                return None;
            }
            (
                state.finished,
                json!({
                    "id": id, "pending": !state.finished, "sent": state.sent, "total": state.total,
                    "pages": state.pages, "printer": state.printer, "error": state.error,
                }),
            )
        };
        if finished {
            self.print_job = None;
        }
        Some(progress)
    }
}

/// Validate what `file.print` was given and export every job's PDF: the part of a print that must
/// happen before anything is sent, so a setting it refuses sends nothing.
#[cfg(not(target_arch = "wasm32"))]
fn prepare(s: &mut Session, p: &Value, backend: Option<craft_print::Backend>) -> Result<Prepared> {
    #[cfg(windows)]
    let driver_settings = s.active_mut().and_then(|active| active.staged_print_driver_settings.0.take());
    let dry = dry_run(p);
    if !dry {
        refuse_while_printing(s)?;
    }
    // After the staged settings are taken, so a refused `preset` consumes them too.
    let p = &super::export::effective_params(s, "file.print", designcraft_doc::OutputKind::Print, p)?;
    let d = &s.doc()?.doc;
    let page_count = d.page_count();
    let opts = super::export::options(p, page_count)?;
    let order = PageOrder::parse("file.print", p, opts.spreads)?;
    let base_job = build_job("file.print", p, d.title.clone(), backend)?;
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
    // Layouts: their pages, in one job or a job each (`None`: the pages `p` names).
    let jobs: Vec<(String, Option<Vec<usize>>)> = match p.get("layouts") {
        None | Some(Value::Null) => vec![(d.title.clone(), None)],
        Some(v) => {
            let names: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| bad("file.print", "`layouts` is a list of layout names"))?;
            let groups = super::export_batch::layout_pages("file.print", d, &names)?;
            if p.get("separateJobs").and_then(Value::as_bool).unwrap_or(false) {
                groups.into_iter().map(|(name, pages)| (format!("{} - {name}", d.title), Some(pages))).collect()
            } else {
                vec![(d.title.clone(), Some(groups.into_iter().flat_map(|(_, p)| p).collect()))]
            }
        }
    };
    let mut out = Value::Null;
    let (mut total_pages, mut total_bytes) = (0usize, 0usize);
    let (mut titles, mut warnings) = (Vec::new(), Vec::<String>::new());
    // Every job's PDF first, so a failing one sends nothing.
    let mut ready = Vec::new();
    for (title, pages) in jobs {
        let base_pages = pages.as_deref().or(opts.pages.as_deref());
        let resolved_pages = order.apply(base_pages, page_count)?;
        let mut job = craft_print::Job { title: title.clone(), ..base_job.clone() };
        // The PDF that Export PDF writes with these settings, on the job's pages.
        let mut params = p.clone();
        if let (Some(pages), Some(o)) = (&resolved_pages, params.as_object_mut()) {
            o.insert("pages".into(), json!(pages.iter().map(|p| p.saturating_add(1)).collect::<Vec<_>>()));
        }
        let mut pdf = super::export::pdf_export(s, &params)?;
        if job.grayscale && !dry {
            pdf.bytes = grayscale::convert(&pdf.bytes, &title).map_err(|error| bad("file.print", error.to_string()))?;
            // The pages are neutral now: the driver's grayscale request must not make the job refuse.
            job.grey_pages = true;
        }
        let command = craft_print::command_preview(&job).map_err(|e| bad("file.print", e.to_string()))?;
        total_pages += pdf.pages;
        total_bytes += pdf.bytes.len();
        for w in pdf.warnings {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        out = json!({"printer": job.printer, "copies": job.copies, "command": command});
        titles.push(title);
        ready.push((pdf.bytes, job));
    }
    out["pages"] = json!(total_pages);
    out["bytes"] = json!(total_bytes);
    out["warnings"] = json!(warnings);
    out["jobs"] = json!(titles);
    out["submissions"] = json!([]);
    if dry {
        // The PDFs were exported for what the answer reports; a dry run sends no job.
        ready.clear();
    }
    Ok(Prepared { result: out, ready })
}

#[cfg(not(target_arch = "wasm32"))]
fn dry_run(p: &Value) -> bool {
    p.get("dryRun").and_then(Value::as_bool).unwrap_or(false)
}

/// Refuse a print while another one holds the slot: while it sends — the two would take each other's
/// OK clicks in the driver's dialog, and the spooler would get both as one indistinguishable pair —
/// and while it has finished but nobody has read its answer, which the print that replaced it would
/// report as its own (#3819).
#[cfg(not(target_arch = "wasm32"))]
fn refuse_while_printing(s: &Session) -> Result<()> {
    let Some(job) = s.print_job.as_ref() else { return Ok(()) };
    if job.running() {
        return Err(bad("file.print", "a print job is already running"));
    }
    let id = job.id();
    Err(bad("file.print", format!("print job {id} has finished; its result is still being reported")))
}

/// Hand each PDF to the spooler in order, reporting progress after each success and stopping at the first refusal.
#[cfg(not(target_arch = "wasm32"))]
fn send_all(
    ready: &[(Vec<u8>, craft_print::Job)],
    submit: &mut impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
    mut progress: impl FnMut(usize),
) -> (Vec<Value>, Option<String>) {
    let mut submitted = Vec::new();
    for (pdf, job) in ready {
        // A panic in the spooler binding is this print's failure, not the caller's: it is reported
        // as the job's error, so nothing here waits on a dialog that stopped.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| submit(pdf, job)));
        match outcome {
            Ok(Ok(receipt)) => {
                submitted.push(json!({"title": job.title, "receipt": receipt}));
                progress(submitted.len());
            }
            Ok(Err(e)) => return (submitted, Some(e.to_string())),
            Err(payload) => return (submitted, Some(crate::guard::panic_message(payload.as_ref()))),
        }
    }
    (submitted, None)
}

#[cfg(not(target_arch = "wasm32"))]
fn submission_error(sent: usize, total: usize, error: String) -> String {
    if sent == 0 { error } else { format!("The spooler acknowledged {sent} of {total} jobs before an error: {error}") }
}

/// The system spooler's submission, or the one a test holds (see `testing`, which the app's own
/// tests use through the `testing` feature).
#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "testing")))]
fn spool_submit(pdf: &[u8], job: &craft_print::Job) -> std::result::Result<String, craft_print::Error> {
    testing::submit_or_real(pdf, job, craft_print::submit)
}

#[cfg(all(not(target_arch = "wasm32"), not(any(test, feature = "testing"))))]
fn spool_submit(pdf: &[u8], job: &craft_print::Job) -> std::result::Result<String, craft_print::Error> {
    craft_print::submit(pdf, job)
}

/// Handshakes for tests of the print path, in this crate and — with the `testing` feature — in the
/// app's: hold the next submission where it runs (on the print's own thread), so a test can drive
/// the interface while the spooler is still "sending", without printing anything.
#[cfg(all(any(test, feature = "testing"), not(target_arch = "wasm32")))]
pub mod testing {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::ThreadId;

    use craft_print::{Error, Job};

    static GATE: Mutex<Option<Gate>> = Mutex::new(None);

    struct Gate {
        holder: ThreadId,
        entered: Sender<()>,
        go: Receiver<()>,
        ran_here: Arc<AtomicBool>,
    }

    /// The tests that hold the one gate take this first, so two never hold it at once (cargo runs a
    /// binary's tests on several threads).
    pub fn serialize() -> std::sync::MutexGuard<'static, ()> {
        static TESTS: Mutex<()> = Mutex::new(());
        TESTS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next submission, held at its start until this is released or dropped.
    pub struct HeldPrint {
        entered: Receiver<()>,
        go: Option<Sender<()>>,
        ran_here: Arc<AtomicBool>,
    }

    /// Hold the next submission: it waits before it reaches the spooler, so no printer is asked for
    /// anything, and [`HeldPrint::release`] lets it answer as a spooler that took the job does.
    pub fn hold_next_print() -> HeldPrint {
        let (entered, entered_rx) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        let ran_here = Arc::new(AtomicBool::new(false));
        let gate = Gate { holder: std::thread::current().id(), entered, go: go_rx, ran_here: Arc::clone(&ran_here) };
        *GATE.lock().unwrap_or_else(PoisonError::into_inner) = Some(gate);
        HeldPrint { entered: entered_rx, go: Some(go), ran_here }
    }

    impl HeldPrint {
        /// The held submission ran on the thread that asked for it: the interface thread, which is
        /// the bug this seam exists to catch.
        pub fn ran_here(&self) -> bool {
            self.ran_here.load(Ordering::SeqCst)
        }

        /// Wait (bounded) until the submission has reached the gate: `false` when it never started, so a
        /// test fails with a message instead of hanging the suite.
        pub fn wait_until_held(&self) -> bool {
            self.entered.recv_timeout(std::time::Duration::from_secs(20)).is_ok()
        }

        /// Let the held submission go on.
        pub fn release(mut self) {
            if let Some(go) = self.go.take() {
                let _ = go.send(());
            }
        }
    }

    impl Drop for HeldPrint {
        fn drop(&mut self) {
            // A gate no print reached is removed, so it cannot hold a later test's print.
            let mut slot = GATE.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.as_ref().is_some_and(|gate| Arc::ptr_eq(&gate.ran_here, &self.ran_here)) {
                *slot = None;
            }
        }
    }

    /// The submission `file.print` makes: the held one when a test holds it, otherwise `real`.
    pub fn submit_or_real(pdf: &[u8], job: &Job, real: impl FnOnce(&[u8], &Job) -> Result<String, Error>) -> Result<String, Error> {
        let Some(Gate { holder, entered, go, ran_here }) = GATE.lock().unwrap_or_else(PoisonError::into_inner).take() else {
            return real(pdf, job);
        };
        let same_thread = std::thread::current().id() == holder;
        ran_here.store(same_thread, Ordering::SeqCst);
        let _ = entered.send(());
        // Let the test fail rather than deadlocking if the UI itself reaches the spooler.
        if !same_thread {
            let _ = go.recv_timeout(std::time::Duration::from_secs(30));
        }
        Ok("request id is held-1".into())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn print_builds_the_spool_command() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let r = s.execute("file.print", &json!({"printer": "Office", "copies": 2, "pages": "2-3", "dryRun": true})).unwrap();
        assert_eq!(r["pages"], 2);
        assert_eq!(r["submissions"], json!([]));
        let command: Vec<&str> = r["command"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        if craft_print::backend() == Some(craft_print::Backend::Cups) {
            assert_eq!(&command[..5], ["lp", "-d", "Office", "-n", "2"]);
            assert!(command.contains(&"print-scaling=auto-fit"));
            assert!(!command.iter().any(|a| a.starts_with("sides=")));
        } else {
            assert_eq!(
                command,
                [
                    "xps-print",
                    "printer=Office",
                    "copies=2",
                    "collate=true",
                    "duplex=(queue default)",
                    "scaling=shrink-to-fit",
                    "color=(driver default)"
                ]
            );
        }
        assert!(r["bytes"].as_u64().unwrap() > 500);
        assert!(s.execute("file.print", &json!({"pages": "9", "dryRun": true})).is_err());
        assert!(s.execute("file.printers", &json!({})).unwrap()["printers"].is_array());
    }

    #[test]
    fn print_forwards_job_options_and_driver_options() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let params = json!({
            "printer": "Press",
            "copies": 3,
            "collate": false,
            "duplex": "shortEdge",
            "scaling": "exact",
            "grayscale": true,
            "marks": {"crop": true, "bleed": false, "pageInfo": true, "weight": 0.5, "offset": 8.0},
            "bleed": true
        });
        let r = print_with(&mut s, &params, |pdf, job| {
            assert!(pdf.starts_with(b"%PDF-"));
            assert_eq!(job.printer.as_deref(), Some("Press"));
            assert_eq!(job.copies, 3);
            assert!(!job.collate);
            assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge));
            assert_eq!(job.scaling, craft_print::Scaling::Exact);
            assert!(job.grayscale);
            assert!(job.options.is_empty());
            Ok("ok".into())
        })
        .unwrap();
        let command: Vec<&str> = r["command"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        if craft_print::backend() == Some(craft_print::Backend::Cups) {
            assert!(command.contains(&"collate=false"));
            assert!(command.contains(&"sides=two-sided-short-edge"));
            assert!(command.contains(&"fit-to-page=false"));
            assert!(command.contains(&"print-color-mode=monochrome"));
        } else {
            assert!(command.contains(&"collate=false"));
            assert!(command.contains(&"duplex=short-edge"));
            assert!(command.contains(&"scaling=exact"));
            assert!(command.contains(&"color=grayscale"));
        }

        // CUPS PPD options forward through `job.options` into `lp_args` on CUPS backends.
        let cups_params = json!({
            "printer": "Press",
            "driverOptions": {"InputSlot": "Tray2", "MediaType": "Glossy"}
        });
        let mut captured_lp = Vec::new();
        print_with_backend(&mut s, &cups_params, Some(craft_print::Backend::Cups), |_pdf, job| {
            assert_eq!(job.options, vec![("InputSlot".to_string(), "Tray2".to_string()), ("MediaType".to_string(), "Glossy".to_string())]);
            captured_lp = craft_print::lp_args(job);
            Ok("ok".into())
        })
        .unwrap();
        assert!(captured_lp.iter().any(|a| a == "InputSlot=Tray2"));
        assert!(captured_lp.iter().any(|a| a == "MediaType=Glossy"));
    }

    #[test]
    fn print_refuses_driver_options_on_non_cups_backends() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let with_ppd = json!({"printer": "Office", "driverOptions": {"InputSlot": "Tray2"}});
        for backend in [Some(craft_print::Backend::WindowsPdf), None] {
            let err = print_with_backend(&mut s, &with_ppd, backend, |_, _| panic!("non-CUPS backend must refuse driverOptions before submission"))
                .unwrap_err()
                .to_string();
            assert!(err.contains("CUPS"), "expected explicit CUPS-only error, got: {err}");

            // Ordinary jobs (omitted or empty `driverOptions`) remain accepted.
            for ordinary in [
                json!({"printer": "Office", "copies": 2, "collate": false, "duplex": "longEdge", "scaling": "exact", "grayscale": true}),
                json!({"printer": "Office", "driverOptions": {}}),
            ] {
                let r = print_with_backend(&mut s, &ordinary, backend, |_pdf, job| {
                    assert!(job.options.is_empty());
                    Ok("ok".into())
                })
                .unwrap();
                assert_eq!(r["pages"], 2);
            }
        }
    }

    #[test]
    fn print_filters_sequence_and_reverses_page_order() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
        // Give each page a distinct size so the emitted PDF MediaBox order proves the sequence.
        s.edit(|d, _| {
            for (i, height) in [200.0, 300.0, 400.0, 500.0].into_iter().enumerate() {
                std::sync::Arc::make_mut(&mut d.spreads[i]).pages[0].height = height;
            }
            Ok(Value::Null)
        })
        .unwrap();
        let mut heights = Vec::new();
        let r = print_with(&mut s, &json!({"sequence": "even", "reverseOrder": true}), |pdf, _| {
            heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
            Ok("ok".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 2);
        assert_eq!(heights, [500, 300], "even pages (2, 4) reversed to [4, 2]");

        heights.clear();
        let r = print_with(&mut s, &json!({"pages": "1-3", "sequence": "odd"}), |pdf, _| {
            heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
            Ok("ok".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 2);
        assert_eq!(heights, [200, 400], "odd pages in 1-3 are [1, 3]");
    }

    #[test]
    fn print_rejects_invalid_options_before_spooling() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let too_long = "a".repeat(65);
        for bad_params in [
            json!({"duplex": "flip"}),
            json!({"duplex": 1}),
            json!({"scaling": "stretch"}),
            json!({"collate": "yes"}),
            json!({"grayscale": 1}),
            json!({"sequence": "prime"}),
            json!({"sequence": "even"}),
            json!({"reverseOrder": "true"}),
            json!({"driverOptions": ["Tray1"]}),
            json!({"driverOptions": {"InputSlot": 2}}),
            json!({"driverOptions": {"bad key": "Tray1"}}),
            json!({"driverOptions": {"": "Tray1"}}),
            json!({"driverOptions": {"InputSlot": ""}}),
            json!({"driverOptions": {"AP_D_InputSlot": ""}}),
            json!({"driverOptions": {"InputSlot": too_long}}),
            json!({"driverOptions": {"InputSlot": "Tray=1"}}),
            json!({"driverOptions": {"Duplex": "DuplexNoTumble"}}),
            json!({"driverOptions": {"pagesize": "A4"}}),
            json!({"driverOptions": {"media": "A4"}}),
            json!({"driverOptions": {"InputSlot": "Tray1", "inputslot": "Tray2"}}),
        ] {
            let mut attempted = false;
            let res = print_with_backend(&mut s, &bad_params, Some(craft_print::Backend::Cups), |_, _| {
                attempted = true;
                Ok("unexpected".into())
            });
            assert!(res.is_err(), "expected error for {bad_params}");
            assert!(!attempted, "invalid params reached the spooler: {bad_params}");
        }
        assert!(s.execute("file.printerOptions", &json!({})).is_err());
        assert!(s.execute("file.printerOptions", &json!({"printer": "  "})).is_err());
        let opts = s.execute("file.printerOptions", &json!({"printer": "NoSuchPrinter_Test"})).unwrap();
        assert_eq!(opts["printer"], "NoSuchPrinter_Test");
        assert!(opts["options"].is_array());
    }

    #[test]
    fn script_print_is_synchronous_and_has_no_background_command() {
        let _serial = testing::serialize();
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let held = testing::hold_next_print();
        let plan = [crate::script::Step { command: "file.print".into(), params: json!({"printer": "Office"}) }];
        let report = s.run_script(&plan);
        assert!(report.failed.is_none(), "{:?}", report.failed);
        assert!(held.wait_until_held() && held.ran_here(), "script submission ran to completion on its caller");
        assert_eq!(report.results[0]["submissions"][0]["receipt"], "request id is held-1");
        assert!(report.results[0].get("pending").is_none());
        assert!(s.print_job.is_none());
        assert!(crate::find_command("file.printProgress").is_none());
        assert!(crate::check_params("file.print", &json!({"background": true})).is_err());
    }

    #[test]
    fn dialog_print_reports_the_first_job_while_the_second_is_held_then_refused() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let (entered, wait) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel();
        let mut sent = 0;
        let ready = ["First", "Second"]
            .into_iter()
            .map(|title| (vec![], build_job("file.print", &json!({"printer": "Office"}), title.into(), craft_print::backend()).unwrap()))
            .collect();
        let job = PrintJob::start(ready, Some("Office".into()), 2, move |_, _| {
            sent += 1;
            if sent == 1 {
                return Ok("first".into());
            }
            let _ = entered.send(());
            let _ = held.recv_timeout(Duration::from_secs(10));
            Err(craft_print::Error::Spool("printer offline".into()))
        })
        .unwrap();
        let id = job.id();
        s.print_job = Some(Arc::clone(&job));
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(s.dialog_print_progress(id + 1).is_none());
        let pending = s.dialog_print_progress(id).unwrap();
        assert_eq!(pending["pending"], true);
        assert_eq!(pending["sent"], 1);
        let conflict = print_with(&mut s, &json!({}), |_, _| panic!("a new job must not be sent yet")).unwrap_err();
        assert!(conflict.to_string().contains("already running"));
        release.send(()).unwrap();
        assert!(job.wait(Duration::from_secs(10)));
        let failed = s.dialog_print_progress(id).unwrap();
        assert_eq!(failed["sent"], 1);
        assert!(failed["error"].as_str().unwrap().contains("acknowledged 1 of 2 jobs"));
        assert!(s.dialog_print_progress(id).is_none());
    }

    #[test]
    fn print_submits_the_selected_export_and_reports_refusal() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        // A fixed creation date: both exports would otherwise take the clock's second.
        let params = json!({"printer": "Office (east)", "copies": 2, "collate": false, "duplex": "shortEdge",
            "pages": "2-3", "marks": true, "bleed": true, "created": 1_700_000_000});
        let expected = super::super::export::pdf_export(&s, &params).unwrap().bytes;
        let r = print_with(&mut s, &params, |pdf, job| {
            // The production export options and full bytes reach the shared spooler boundary.
            assert_eq!(pdf, expected);
            assert!(pdf.starts_with(b"%PDF-"));
            assert_eq!(job.printer.as_deref(), Some("Office (east)"));
            assert_eq!(job.copies, 2);
            assert!(!job.collate);
            assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge));
            assert!(!job.grayscale);
            assert_eq!(job.scaling, craft_print::Scaling::ShrinkToFit);
            assert!(!job.title.is_empty());
            Ok("request id is Office-1".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 2);
        assert_eq!(r["submissions"].as_array().unwrap().len(), 1);
        assert_eq!(r["submissions"][0]["receipt"], "request id is Office-1");
        let refusal = print_with(&mut s, &params, |_, _| Err(craft_print::Error::Spool("printer offline".into()))).unwrap_err();
        assert!(refusal.to_string().contains("printer offline"));
        print_with(&mut s, &json!({"dryRun": true}), |_, _| panic!("dry runs must not spool")).unwrap();
        assert!(print_with(&mut s, &json!({"pages": "9"}), |_, _| panic!("invalid ranges must not spool")).is_err());
        assert!(print_with(&mut s, &json!({"created": "today"}), |_, _| panic!("an invalid date must not spool")).is_err());
        assert!(print_with(&mut s, &json!({"duplex": "both"}), |_, _| panic!("an invalid duplex mode must not spool")).is_err());
        assert!(print_with(&mut s, &json!({"grayscale": "yes"}), |_, _| panic!("an invalid color mode must not spool")).is_err());
    }

    #[test]
    fn grayscale_spools_neutral_art_and_keeps_the_driver_hint() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 1})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [10, 10, 160, 100]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
        for grayscale in [false, true] {
            print_with(&mut s, &json!({"grayscale": grayscale}), |pdf, job| {
                assert_eq!(job.grayscale, grayscale);
                assert_eq!(designcraft_render::pdf_page_sizes(pdf).unwrap(), [(180.0, 120.0)]);
                let page = designcraft_render::render_pdf_page_checked(pdf, 0, 200).unwrap();
                let art = page.data().iter().filter(|p| p.a == 255 && p.r < 220);
                assert!(art.clone().count() > 400, "the printed swatch is visible");
                assert_eq!(art.clone().all(|p| p.r == p.g && p.g == p.b), grayscale);
                Ok("request id is Office-1".into())
            })
            .unwrap();
        }
    }

    /// File › Print spools the PDF that File › Export PDF writes with the same settings: soft
    /// effects as images, CMYK print color, the same warnings.
    #[test]
    fn print_spools_what_export_pdf_writes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
        s.execute("object.dropShadow", &json!({"ids": [id], "on": true, "distance": 8, "size": 6})).unwrap();
        // A fixed creation date: each export would otherwise take the clock's second.
        let params = json!({"standard": "x4", "created": 0});
        let exported = s.execute("file.exportPdf", &params).unwrap();
        let mut printed = Vec::new();
        let r = print_with(&mut s, &params, |pdf, _| {
            printed = pdf.to_vec();
            Ok("request id is Office-1".into())
        })
        .unwrap();
        assert_eq!(r["warnings"], exported["warnings"]);
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("soft effects")), "{r}");
        let exported = super::super::file::base64_decode(exported["base64"].as_str().unwrap());
        assert!(printed == exported, "File › Print spools Export PDF's bytes");
    }

    #[cfg(windows)]
    #[test]
    fn driver_properties_are_used_once_and_only_for_the_chosen_queue() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        // A DEVMODE header with a fixed size and no vendor data. The test stops at the spooler boundary.
        let mut bytes = vec![0; 220];
        bytes[68..70].copy_from_slice(&220u16.to_le_bytes());
        let dev_mode = craft_print::rgb::DevMode::from_bytes(bytes).unwrap();
        let settings = craft_print::DriverSettings::new("Office", dev_mode);
        let chosen = json!({"printer": "Office", "pages": "2"});
        s.stage_print_driver_settings(Some(settings.clone()));
        // The responsive print worker owns a document snapshot, while the UI clears its slot.
        let mut worker = Session::new();
        worker.add_document(s.doc().unwrap().clone());
        s.stage_print_driver_settings(None);
        let printed = print_with(&mut worker, &chosen, |_, job| {
            assert_eq!(job.driver_settings.as_ref(), Some(&settings));
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(printed["pages"], 1);
        print_with(&mut worker, &chosen, |_, job| {
            assert!(job.driver_settings.is_none(), "a second command must not inherit the first job's settings");
            Ok(String::new())
        })
        .unwrap();

        s.stage_print_driver_settings(Some(settings.clone()));
        print_with(&mut s, &json!({"printer": "Other office"}), |_, job| {
            assert!(job.driver_settings.is_none(), "the settings belong to another queue");
            Ok(String::new())
        })
        .unwrap();

        s.stage_print_driver_settings(Some(settings));
        assert!(print_with(&mut s, &json!({"duplex": "bad"}), |_, _| panic!("the invalid job must not spool")).is_err());
        assert!(s.doc().unwrap().staged_print_driver_settings.0.is_none(), "even an early refusal consumes the staged settings");
    }

    #[test]
    fn print_paper_key_needs_a_named_cups_queue_that_offers_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        // A paper key is only for a CUPS queue, and the queue must be named.
        let not_cups = print_with_backend(&mut s, &json!({"printer": "Office", "media": "A4"}), None, |_, _| {
            panic!("a paper key must not spool on a non-CUPS backend")
        });
        assert!(not_cups.is_err());
        for params in [json!({"media": "A4"}), json!({"printer": "NoSuchPrinter_Test", "media": ""})] {
            let res = print_with_backend(&mut s, &params, Some(craft_print::Backend::Cups), |_, _| {
                panic!("a paper key without a named queue must not spool: {params}")
            });
            assert!(res.is_err(), "expected error for {params}");
        }
        #[cfg(unix)]
        {
            // The queue has to advertise the key: this name is not a queue, so it advertises none.
            assert!(s.execute("file.printerMedia", &json!({})).is_err());
            let sizes = s.execute("file.printerMedia", &json!({"printer": "NoSuchPrinter_Test"})).unwrap();
            assert!(sizes["sizes"].is_array());
            let res =
                print_with_backend(&mut s, &json!({"printer": "NoSuchPrinter_Test", "media": "A4"}), Some(craft_print::Backend::Cups), |_, _| {
                    panic!("a paper the queue does not advertise must not spool")
                });
            assert!(res.is_err());
        }
    }

    #[test]
    fn print_layouts_together_or_as_a_job_each() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "title": "Mag"})).unwrap();
        s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
        let mut sent = Vec::new();
        let r = print_with(&mut s, &json!({"layouts": ["Wide"]}), |pdf, job| {
            sent.push((designcraft_render::pdf_page_count(pdf), job.title.clone()));
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(r["pages"], 2);
        assert_eq!(sent, [(Some(2), "Mag".to_string())]);
        sent.clear();
        let r = print_with(&mut s, &json!({"layouts": [], "separateJobs": true}), |pdf, job| {
            sent.push((designcraft_render::pdf_page_count(pdf), job.title.clone()));
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(r["jobs"], json!(["Mag - Layout 1", "Mag - Wide"]));
        assert_eq!(sent, [(Some(2), "Mag - Layout 1".to_string()), (Some(2), "Mag - Wide".to_string())]);
        let mut calls = 0;
        let partial = print_with(&mut s, &json!({"layouts": [], "separateJobs": true}), |_, _| {
            calls += 1;
            if calls == 1 { Ok("job-1".into()) } else { Err(craft_print::Error::Spool("driver disconnected".into())) }
        })
        .unwrap_err();
        assert!(partial.to_string().contains("acknowledged 1 of 2 jobs"));
        assert!(partial.to_string().contains("driver disconnected"));
        assert!(print_with(&mut s, &json!({"layouts": ["Nope"]}), |_, _| panic!("unknown layouts must not spool")).is_err());
        assert!(print_with(&mut s, &json!({"layouts": "Wide"}), |_, _| panic!("bad layouts must not spool")).is_err());
    }

    #[test]
    fn print_spreads_rejects_odd_even_sequence_and_counts_sheets() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
        // Give each spread a distinct height so the emitted PDF proves both sheet count and spread order.
        s.edit(|d, _| {
            for (i, height) in [200.0, 300.0, 400.0].into_iter().enumerate() {
                for page in &mut std::sync::Arc::make_mut(&mut d.spreads[i]).pages {
                    page.height = height;
                }
            }
            Ok(Value::Null)
        })
        .unwrap();

        for seq in ["odd", "even"] {
            let err = print_with(&mut s, &json!({"spreads": true, "sequence": seq}), |_, _| panic!("odd/even sequence with spreads must not spool"))
                .unwrap_err()
                .to_string();
            assert!(err.contains("spreads") && err.contains("sequence"), "expected spreads+sequence error, got: {err}");
        }

        let mut heights = Vec::new();
        let r = print_with(&mut s, &json!({"spreads": true}), |pdf, _| {
            heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
            Ok("ok".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 3, "4 facing pages print as 3 spreads");
        assert_eq!(heights, [200, 300, 400]);

        heights.clear();
        let r = print_with(&mut s, &json!({"pages": "2-3", "spreads": true}), |pdf, _| {
            heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
            Ok("ok".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 1, "facing pages 2-3 print as 1 spread");
        assert_eq!(heights, [300]);

        heights.clear();
        let r = print_with(&mut s, &json!({"spreads": true, "reverseOrder": true}), |pdf, _| {
            heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
            Ok("ok".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 3);
        assert_eq!(heights, [400, 300, 200], "reversed spreads keep spread order");
    }
}
