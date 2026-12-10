//! File › Print: the pages go to a printer through the system print spooler (craft-print), as PDF.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::str_param;
use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

const MAX_DRIVER_OPTIONS: usize = 400;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "file.printers", "Printers", [], None, "{} → {printers: [names], default}", super::always, |_, _| Ok(printers())),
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
            query "file.printProgress",
            "Print Progress",
            [],
            None,
            "{id?} → {id, pending, sent, total, pages, printer, error} what `file.print {background: true}` has done: the submission runs on a thread of its own, so the interface asks this each frame while `pending`. Without `id` it only looks; with the job's `id` it reads the answer, and a finished job is then forgotten — until it is read, `file.print` refuses a new print, so a print's refusal or its pages are never thrown away unread. `id` is the job the answer describes, which is not the one asked about when they differ",
            super::always,
            print_progress
        ),
        cmd!(
            noundo "file.print",
            "Print…",
            ["File"],
            Some("Cmd+P"),
            "{printer?, copies?: 1, collate?: true, duplex?: \"default\"|\"off\"|\"longEdge\"|\"shortEdge\", scaling?: \"shrinkToFit\"|\"exact\", grayscale?: false, sequence?: \"all\"|\"odd\"|\"even\" (1-based page positions), reverseOrder?: false, driverOptions?: {ppdKey: value} (CUPS PPD options; refused on non-CUPS backends), pages?: \"1-3,5\", layouts?: [layout names] (their pages; instead of `pages`), separateJobs?: bool (a print job per layout, titled after it), dryRun?: bool (export and preview submission without printing), background?: bool (send on a thread of its own and answer `pending: true` and the job's `id` at once; file.printProgress reports the outcome — the UI uses this so the interface keeps pumping messages while the spooler waits), …the PDF settings of file.exportPdf (the PDF it writes is what prints)}; one print at a time, until file.printProgress has read a finished job's answer → {id?, printer, copies, pages, command, bytes, warnings, jobs, pending}",
            has_doc,
            print
        ),
    ]
}

fn printers() -> Value {
    let printers = craft_print::printers();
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

struct PageOrder {
    sequence: PageSequence,
    reverse_order: bool,
}

fn bool_opt(p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad("file.print", format!("`{key}` must be a boolean"))),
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
    fn parse(p: &Value) -> Result<Self> {
        let sequence = match p.get("sequence") {
            None | Some(Value::Null) => PageSequence::All,
            Some(Value::String(s)) => match s.as_str() {
                "all" => PageSequence::All,
                "odd" => PageSequence::Odd,
                "even" => PageSequence::Even,
                _ => return Err(bad("file.print", format!("unknown `sequence` `{s}` (all, odd, even)"))),
            },
            Some(_) => return Err(bad("file.print", "`sequence` must be a string (all, odd, even)")),
        };
        let reverse_order = bool_opt(p, "reverseOrder", false)?;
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

fn build_job(p: &Value, title: String, backend: Option<craft_print::Backend>) -> Result<craft_print::Job> {
    let copies = p.get("copies").and_then(Value::as_u64).unwrap_or(1).clamp(1, 999) as u32;
    let collate = bool_opt(p, "collate", true)?;
    let duplex = match p.get("duplex") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match s.as_str() {
            "default" => None,
            "off" => Some(craft_print::Duplex::Off),
            "longEdge" => Some(craft_print::Duplex::LongEdge),
            "shortEdge" => Some(craft_print::Duplex::ShortEdge),
            _ => return Err(bad("file.print", format!("unknown `duplex` `{s}` (default, off, longEdge, shortEdge)"))),
        },
        Some(_) => return Err(bad("file.print", "`duplex` must be a string (default, off, longEdge, shortEdge)")),
    };
    let scaling = match p.get("scaling") {
        None | Some(Value::Null) => craft_print::Scaling::ShrinkToFit,
        Some(Value::String(s)) => match s.as_str() {
            "shrinkToFit" => craft_print::Scaling::ShrinkToFit,
            "exact" => craft_print::Scaling::Exact,
            _ => return Err(bad("file.print", format!("unknown `scaling` `{s}` (shrinkToFit, exact)"))),
        },
        Some(_) => return Err(bad("file.print", "`scaling` must be a string (shrinkToFit, exact)")),
    };
    let grayscale = bool_opt(p, "grayscale", false)?;
    let options = match p.get("driverOptions") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) => {
            if map.len() > MAX_DRIVER_OPTIONS {
                return Err(bad("file.print", format!("too many `driverOptions` (max {MAX_DRIVER_OPTIONS})")));
            }
            if !map.is_empty() && backend != Some(craft_print::Backend::Cups) {
                return Err(bad("file.print", "`driverOptions` (CUPS PPD options) is only supported on CUPS backends"));
            }
            let base_args = if map.is_empty() { Vec::new() } else { craft_print::lp_args(&craft_print::Job::default()) };
            let mut opts: Vec<(String, String)> = Vec::with_capacity(map.len());
            for (key, value) in map {
                let Some(val) = value.as_str() else {
                    return Err(bad("file.print", format!("`driverOptions.{key}` must be a string")));
                };
                if craft_print::HANDLED_OPTIONS.iter().any(|h| h.eq_ignore_ascii_case(key)) {
                    return Err(bad("file.print", format!("`driverOptions` cannot set `{key}` (use the dedicated print option instead)")));
                }
                if opts.iter().any(|(seen, _)| seen.eq_ignore_ascii_case(key)) {
                    return Err(bad("file.print", format!("duplicate `driverOptions` key `{key}`")));
                }
                if !craft_print_accepts_driver_option(&base_args, key, val) {
                    return Err(bad("file.print", format!("invalid PPD option `{key}={val}`")));
                }
                opts.push((key.clone(), val.to_string()));
            }
            opts
        }
        Some(_) => return Err(bad("file.print", "`driverOptions` must be an object of PPD keyword strings")),
    };
    Ok(craft_print::Job {
        printer: str_param(p, "printer").map(str::to_string),
        copies,
        collate,
        duplex,
        scaling,
        grayscale,
        title,
        options,
        ..craft_print::Job::default()
    })
}

fn print(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        let page_count = s.doc()?.doc.page_count();
        let opts = super::export::options(p, page_count)?;
        let order = PageOrder::parse(p)?;
        order.apply(opts.pages.as_deref(), page_count)?;
        let _ = build_job(p, String::new(), craft_print::backend())?;
        Err(bad("file.print", "printing isn't available on the web: export a PDF and print it"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if bool_opt(p, "background", false)? {
            // An interface asks for this: it has to keep pumping messages while the spooler
            // (and the print driver's own dialog) waits, or the dialog never gets them (#3819).
            return print_in_background(s, p, craft_print::backend(), spool_submit);
        }
        print_with(s, p, spool_submit)
    }
}

/// A submission running on a thread of its own: what `file.print {background: true}` leaves
/// running, for `file.printProgress`.
///
/// `craft_print::submit` shows the print driver's own dialog (Windows' "Save Print Output As") and
/// waits for the spooler. Called on the interface thread it starves that dialog's message pump: the
/// dialog never appears and the window stops answering (designcraft#3819,
/// `/home/codex/work/ssd2/task-evidence/craft-print-mxdw-repro-20261210`). Sending from a thread of
/// its own leaves the interface pumping; the outcome comes back through [`print_progress`].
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
    /// What `file.print` answered with and `file.printProgress` reports, so the interface that
    /// started this print knows an answer is about this job and not one that replaced it.
    id: u64,
    /// The jobs the caller prepared, and how many of them reached the spooler.
    total: usize,
    sent: usize,
    /// The printer the jobs name (`None`: the system default) and the pages they hold, which
    /// `file.printProgress` reports for the status line.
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
                let (sent, error) = send_all(&ready, &mut submit);
                {
                    let mut state = worker.lock();
                    state.sent = sent;
                    state.error = error;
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

    /// The job's id, as `file.print` and `file.printProgress` report it.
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

#[cfg(not(target_arch = "wasm32"))]
fn print_with(
    s: &mut Session,
    p: &Value,
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error> + Send,
) -> Result<Value> {
    print_with_backend(s, p, craft_print::backend(), submit)
}

/// Send the prepared jobs and answer with their outcome, as `file.print` does for a caller that
/// runs no interface to poll from (the CLI, an agent). The sending still happens on a thread of its
/// own: never on the caller's, which may be the interface (see [`PrintJob`]).
#[cfg(not(target_arch = "wasm32"))]
fn print_with_backend(
    s: &mut Session,
    p: &Value,
    backend: Option<craft_print::Backend>,
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error> + Send,
) -> Result<Value> {
    // One print at a time: the jobs of one print are sent in turn, and a second print waits for the
    // one whose dialog is up. A dry run sends nothing, so it is never held up.
    if !dry_run(p) {
        refuse_while_printing(s)?;
    }
    let Prepared { result, ready } = prepare(s, p, backend)?;
    if ready.is_empty() {
        return Ok(result);
    }
    send_and_wait(ready, submit)?;
    Ok(result)
}

/// `file.print {background: true}`: prepare the jobs on this thread, send them on another, and
/// answer at once (`pending: true`) — [`print_progress`] reports what became of them.
#[cfg(not(target_arch = "wasm32"))]
fn print_in_background(
    s: &mut Session,
    p: &Value,
    backend: Option<craft_print::Backend>,
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error> + Send + 'static,
) -> Result<Value> {
    if !dry_run(p) {
        refuse_while_printing(s)?;
    }
    let Prepared { result, ready } = prepare(s, p, backend)?;
    if ready.is_empty() {
        return Ok(result);
    }
    let printer = result["printer"].as_str().map(str::to_string);
    let pages = result["pages"].as_u64().unwrap_or(0) as usize;
    let job = PrintJob::start(ready, printer, pages, submit)?;
    let mut out = result;
    out["pending"] = json!(true);
    // The caller reads this job's answer with `{"id": …}`, and no other job's answer can be taken
    // for it (#3819).
    out["id"] = json!(job.id());
    s.print_job = Some(job);
    Ok(out)
}

/// What `file.printProgress` answers: whether the submission is still in the spooler, how far it
/// got, and — once it has returned — why it was refused. Read with the job's id, a finished job is
/// forgotten; without one this only looks.
#[cfg(not(target_arch = "wasm32"))]
fn print_progress(s: &mut Session, p: &Value) -> Result<Value> {
    let Some(job) = s.print_job.as_ref().map(Arc::clone) else {
        // No print is in flight: an answer that names no job and reports no pages, so a reader that
        // asked about one never takes this for its own outcome (#3819).
        return Ok(json!({"id": Value::Null, "pending": false, "sent": 0, "total": 0, "pages": 0, "printer": Value::Null, "error": Value::Null}));
    };
    let (id, finished, error, mut out) = {
        let state = job.lock();
        let out = json!({
            "id": state.id,
            "pending": !state.finished,
            "sent": state.sent,
            "total": state.total,
            "pages": state.pages,
            "printer": state.printer.clone(),
        });
        (state.id, state.finished, state.error.clone(), out)
    };
    out["error"] = json!(error);
    // Read once, and only by the reader that names the job: the interface that started the print
    // asks with its id and gets its answer, while a peek (no id) or a stale reader (another id)
    // neither takes this print's outcome for its own nor empties the slot under it — the print that
    // replaced an unread answer would report it as its own (#3819).
    if finished && p.get("id").and_then(Value::as_u64) == Some(id) {
        s.print_job = None;
    }
    Ok(out)
}

#[cfg(target_arch = "wasm32")]
fn print_progress(_s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({"id": Value::Null, "pending": false, "sent": 0, "total": 0, "pages": 0, "printer": Value::Null, "error": Value::Null}))
}

/// Validate what `file.print` was given and export every job's PDF: the part of a print that must
/// happen before anything is sent, so a setting it refuses sends nothing.
#[cfg(not(target_arch = "wasm32"))]
fn prepare(s: &mut Session, p: &Value, backend: Option<craft_print::Backend>) -> Result<Prepared> {
    let d = &s.doc()?.doc;
    let page_count = d.page_count();
    let opts = super::export::options(p, page_count)?;
    let order = PageOrder::parse(p)?;
    let base_job = build_job(p, d.title.clone(), backend)?;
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
        let mut job = base_job.clone();
        job.title.clone_from(&title);
        // The PDF that Export PDF writes with these settings, on the job's pages.
        let mut params = p.clone();
        if let (Some(pages), Some(o)) = (&resolved_pages, params.as_object_mut()) {
            o.insert("pages".into(), json!(pages.iter().map(|p| p.saturating_add(1)).collect::<Vec<_>>()));
        }
        let pdf = super::export::pdf_export(s, &params)?;
        let command = craft_print::command_preview(&job).map_err(|e| bad("file.print", e.to_string()))?;
        total_pages += resolved_pages.as_ref().or(opts.pages.as_ref()).map_or(page_count, Vec::len);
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
    if dry_run(p) {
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
    Err(bad("file.print", format!("print job {id} has finished: read its answer with file.printProgress {{\"id\": {id}}} before printing again")))
}

/// Hand each job's PDF to `submit`, in order, stopping at the first refusal →
/// the number of jobs sent and the refusal's text.
#[cfg(not(target_arch = "wasm32"))]
fn send_all(
    ready: &[(Vec<u8>, craft_print::Job)],
    submit: &mut impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> (usize, Option<String>) {
    let mut sent = 0;
    for (pdf, job) in ready {
        // A panic in the spooler binding is this print's failure, not the caller's: it is reported
        // as the job's error, so nothing here waits on a dialog that stopped.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| submit(pdf, job)));
        match outcome {
            Ok(Ok(_)) => sent += 1,
            Ok(Err(e)) => return (sent, Some(e.to_string())),
            Err(payload) => return (sent, Some(crate::guard::panic_message(payload.as_ref()))),
        }
    }
    (sent, None)
}

/// [`send_all`] on a thread of its own, waited for: the caller keeps its own thread for the
/// interface, which is what the print driver's dialog needs pumping while the spooler works.
#[cfg(not(target_arch = "wasm32"))]
fn send_and_wait(
    ready: Vec<(Vec<u8>, craft_print::Job)>,
    mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error> + Send,
) -> Result<()> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("designcraft-print".into())
            .spawn_scoped(scope, move || send_all(&ready, &mut submit))
            .map_err(|e| bad("file.print", format!("the print job could not be started: {e}")))?;
        match worker.join() {
            Ok((_, None)) => Ok(()),
            Ok((_, Some(error))) => Err(bad("file.print", error)),
            // `send_all` catches a panic of `submit` itself; this one is the loop's own.
            Err(payload) => Err(bad("file.print", crate::guard::panic_message(payload.as_ref()))),
        }
    })
}

/// The system spooler's submission, or the one a test holds (see `testing`, which the app's own
/// tests use through the `testing` feature).
#[cfg(all(not(target_arch = "wasm32"), feature = "testing"))]
fn spool_submit(pdf: &[u8], job: &craft_print::Job) -> std::result::Result<String, craft_print::Error> {
    testing::submit_or_real(pdf, job, craft_print::submit)
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "testing")))]
fn spool_submit(pdf: &[u8], job: &craft_print::Job) -> std::result::Result<String, craft_print::Error> {
    craft_print::submit(pdf, job)
}

/// Handshakes for tests of the print path, in this crate and — with the `testing` feature — in the
/// app's: hold the next submission where it runs (on the print's own thread), so a test can drive
/// the interface while the spooler is still "sending", without printing anything.
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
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
        ran_here.store(std::thread::current().id() == holder, Ordering::SeqCst);
        // Held until the test has looked at the interface; a dropped handshake releases it too.
        let _ = entered.send(());
        let _ = go.recv();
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
            json!({"driverOptions": {"InputSlot": "Tray1", "inputslot": "Tray2"}}),
        ] {
            let res = print_with_backend(&mut s, &bad_params, Some(craft_print::Backend::Cups), |_, _| {
                panic!("invalid params must not spool: {bad_params}")
            });
            assert!(res.is_err(), "expected error for {bad_params}");
        }
        assert!(s.execute("file.printerOptions", &json!({})).is_err());
        assert!(s.execute("file.printerOptions", &json!({"printer": "  "})).is_err());
        let opts = s.execute("file.printerOptions", &json!({"printer": "NoSuchPrinter_Test"})).unwrap();
        assert_eq!(opts["printer"], "NoSuchPrinter_Test");
        assert!(opts["options"].is_array());
    }

    /// #3819: the submission runs on a thread of its own. `craft_print::submit` shows the print
    /// driver's own dialog and waits for the spooler; called on the interface thread it starves
    /// that dialog's message pump, so the dialog never appears and the window stops answering.
    /// The seam records the thread each submission is made on: a print that sends on the caller's
    /// thread fails here.
    #[test]
    fn print_sends_on_a_thread_of_its_own_never_the_callers() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let caller = std::thread::current().id();
        let sent_on = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = std::sync::Arc::clone(&sent_on);
        let r = print_with(&mut s, &json!({"printer": "Office"}), move |_pdf, _job| {
            record.lock().unwrap().push(std::thread::current().id());
            Ok("request id is Office-1".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 2);
        let sent_on = sent_on.lock().unwrap();
        assert_eq!(sent_on.len(), 1, "one job is sent");
        assert_ne!(
            sent_on[0], caller,
            "the spooler was called on the caller's thread: with an interface there the print driver's dialog cannot pump its messages (#3819)"
        );
    }

    /// `file.print {background: true}` answers at once with the job's id, while the submission
    /// still waits in the spooler, and `file.printProgress` reports the outcome the status line and
    /// the Print dialog then show: what was sent, how much of it, and — when it was refused — the
    /// spooler's text. Reading it with the id forgets it.
    #[test]
    fn background_print_answers_at_once_and_progress_reports_the_outcome() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        let (release, held) = std::sync::mpsc::channel();
        let held = std::sync::Arc::new(std::sync::Mutex::new(held));
        let submit_held = std::sync::Arc::clone(&held);
        let caller = std::thread::current().id();
        let sent_on = std::sync::Arc::new(std::sync::Mutex::new(None));
        let record = std::sync::Arc::clone(&sent_on);
        let r = print_in_background(&mut s, &json!({"printer": "Office"}), craft_print::backend(), move |_pdf, _job| {
            *record.lock().unwrap() = Some(std::thread::current().id());
            // Still in the spooler: the answer below must already have been given.
            submit_held.lock().unwrap().recv().unwrap();
            Ok("request id is Office-1".into())
        })
        .unwrap();
        assert_eq!(r["pending"], true);
        assert_eq!(r["pages"], 3);
        let id = r["id"].as_u64().expect("the answer names the job to read");
        // A peek while it sends names this job and stays pending.
        let progress = s.execute("file.printProgress", &json!({})).unwrap();
        assert_eq!(
            (progress["id"].as_u64(), progress["pending"].as_bool(), progress["total"].as_u64()),
            (Some(id), Some(true), Some(1)),
            "{progress}"
        );
        assert_eq!(progress["printer"], "Office");
        release.send(()).unwrap();
        let done = read_finished_print(&mut s, id);
        assert_eq!(done["pending"], false);
        assert_eq!((done["sent"].as_u64(), done["pages"].as_u64()), (Some(1), Some(3)));
        assert_eq!(done["printer"], "Office");
        assert!(done["error"].is_null(), "{done}");
        assert_ne!(*sent_on.lock().unwrap(), Some(caller), "the submission ran on the caller's thread (#3819)");
        // Forgotten, and an answer that names no job reports no pages to count.
        let after = s.execute("file.printProgress", &json!({})).unwrap();
        assert_eq!((after["id"].is_null(), after["pending"].as_bool(), after["pages"].as_u64()), (true, Some(false), Some(0)), "{after}");
        assert!(s.print_job.is_none());
    }

    /// A submission refused by the spooler reports the text the refused-on-the-caller print always
    /// reported, through the poll, and the job is forgotten once it has been read.
    #[test]
    fn background_print_reports_the_spoolers_refusal() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r =
            print_in_background(&mut s, &json!({}), craft_print::backend(), |_pdf, _job| Err(craft_print::Error::Spool("printer offline".into())))
                .unwrap();
        let id = r["id"].as_u64().unwrap();
        let done = read_finished_print(&mut s, id);
        assert_eq!(done["error"], "printer offline");
        assert_eq!(done["sent"], 0, "a refusal sends nothing");
        assert_eq!(done["pending"], false);
        assert!(s.print_job.is_none());
    }

    /// A finished job's answer is not replaceable: until it has been read (with its id), a print in
    /// either mode is refused — the old answer would otherwise be thrown away unread, and its
    /// printer and pages reported as the new print's — and the read clears the slot, so the next
    /// print starts cleanly. A peek, or a read that names another job, does not clear it (#3819).
    #[test]
    fn a_finished_prints_answer_is_kept_until_it_is_read() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r = print_in_background(&mut s, &json!({}), craft_print::backend(), |_, _| Ok("request id is Office-1".into())).unwrap();
        let id = r["id"].as_u64().unwrap();
        // The submission finishes on its own; its answer waits to be read.
        let job = s.print_job.as_ref().map(std::sync::Arc::clone).expect("the job is in the slot");
        assert!(job.wait(std::time::Duration::from_secs(30)), "the submission returned");
        let peek = s.execute("file.printProgress", &json!({})).unwrap();
        assert_eq!((peek["id"].as_u64(), peek["pending"].as_bool(), peek["sent"].as_u64()), (Some(id), Some(false), Some(1)), "{peek}");
        // Neither mode starts another print: the seam panics rather than sending, so a regression
        // cannot print from a test run.
        for refused in [
            print_in_background(&mut s, &json!({}), craft_print::backend(), |_, _| panic!("a print must not replace an unread answer")),
            print_with(&mut s, &json!({}), |_, _| panic!("a print must not replace an unread answer")),
        ] {
            let error = refused.unwrap_err().to_string();
            assert!(error.contains("has finished"), "{error}");
            assert!(error.contains(&format!("{{\"id\": {id}}}")), "the refusal says which job to read: {error}");
        }
        // A dry run sends nothing, so the unread answer does not hold it up.
        assert_eq!(s.execute("file.print", &json!({"dryRun": true})).unwrap()["pages"], 1);
        // An answer read by another job's id is not this job's: it neither reports its own outcome
        // nor takes the unread answer away.
        let other = s.execute("file.printProgress", &json!({"id": id + 1})).unwrap();
        assert_eq!(other["id"].as_u64(), Some(id), "the answer describes the job in the slot, not the one asked about");
        assert!(s.print_job.is_some(), "a reader that names another job does not empty the slot");
        // Reading it with its id clears it.
        let read = s.execute("file.printProgress", &json!({"id": id})).unwrap();
        assert_eq!(read["sent"].as_u64(), Some(1));
        assert!(s.print_job.is_none());
        let again = print_with(&mut s, &json!({}), |_, _| Ok("request id is Office-2".into())).unwrap();
        assert_eq!(again["pages"], 1, "the read cleared the slot, so the next print starts");
    }

    /// A quit must not drop a submission that is still inside the spooler, and must not hang on a
    /// print driver's dialog nobody answers: the wait is bounded in both directions (#3819).
    #[test]
    fn a_print_in_flight_can_be_waited_for_with_a_bound() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let (release, held) = std::sync::mpsc::channel();
        let held = std::sync::Arc::new(std::sync::Mutex::new(held));
        let submit_held = std::sync::Arc::clone(&held);
        print_in_background(&mut s, &json!({}), craft_print::backend(), move |_pdf, _job| {
            submit_held.lock().unwrap().recv().unwrap();
            Ok("request id is Office-1".into())
        })
        .unwrap();
        let job = s.print_job.as_ref().map(std::sync::Arc::clone).expect("the job is in the slot");
        assert!(s.print_in_flight(), "the submission is still in the spooler");
        assert!(!s.wait_for_print(std::time::Duration::from_millis(20)), "a submission still sending is not waited for forever");
        assert!(!job.wait(std::time::Duration::from_millis(20)), "the same bound on the job itself");
        assert!(s.print_in_flight(), "it is still sending");
        release.send(()).unwrap();
        assert!(s.wait_for_print(std::time::Duration::from_secs(30)), "the submission returned, so a quit waiting for it may go on");
        assert!(!s.print_in_flight());
        assert!(s.wait_for_print(std::time::Duration::ZERO), "with nothing to wait for, the wait is over at once");
    }

    /// One print at a time: a second print is refused while the first is still in the spooler, in
    /// either mode, and a dry run (which sends nothing) is not held up.
    #[test]
    fn print_refuses_a_second_job_while_one_is_running() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let (release, held) = std::sync::mpsc::channel();
        let held = std::sync::Arc::new(std::sync::Mutex::new(held));
        let submit_held = std::sync::Arc::clone(&held);
        print_in_background(&mut s, &json!({}), craft_print::backend(), move |_pdf, _job| {
            submit_held.lock().unwrap().recv().unwrap();
            Ok("request id is Office-1".into())
        })
        .unwrap();
        // Neither mode starts another submission while the first is in the spooler: the seam
        // panics rather than sending, so a regression cannot print from a test run.
        for refused in [
            print_in_background(&mut s, &json!({}), craft_print::backend(), |_, _| panic!("a second job must not be sent")),
            print_with(&mut s, &json!({}), |_, _| panic!("a second job must not be sent")),
        ] {
            let error = refused.unwrap_err().to_string();
            assert!(error.contains("already running"), "{error}");
        }
        // A dry run exports and answers without sending, so the running job does not hold it up.
        let dry = s.execute("file.print", &json!({"dryRun": true})).unwrap();
        assert_eq!(dry["pages"], 1);
        release.send(()).unwrap();
        let job = s.print_job.as_ref().map(std::sync::Arc::clone).expect("the job is in the slot");
        assert!(job.wait(std::time::Duration::from_secs(30)), "the submission returned");
        assert_eq!(read_finished_print(&mut s, job.id())["sent"], 1);
    }

    /// Wait for job `id` to finish — through the same bounded wait a quit uses — and read its
    /// answer, which forgets it.
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    fn read_finished_print(s: &mut Session, id: u64) -> Value {
        let job = s.print_job.as_ref().map(std::sync::Arc::clone).expect("the job is in the slot");
        assert!(job.wait(std::time::Duration::from_secs(30)), "the print job never finished");
        let v = s.execute("file.printProgress", &json!({"id": id})).unwrap();
        assert_eq!(v["id"].as_u64(), Some(id));
        v
    }

    #[test]
    fn print_submits_the_selected_export_and_reports_refusal() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        // A fixed creation date: both exports would otherwise take the clock's second.
        let params = json!({"printer": "Office (east)", "copies": 2, "pages": "2-3", "marks": true, "bleed": true, "created": 1_700_000_000});
        let expected = super::super::export::pdf_export(&s, &params).unwrap().bytes;
        let r = print_with(&mut s, &params, |pdf, job| {
            // The production export options and full bytes reach the shared spooler boundary.
            assert_eq!(pdf, expected);
            assert!(pdf.starts_with(b"%PDF-"));
            assert_eq!(job.printer.as_deref(), Some("Office (east)"));
            assert_eq!(job.copies, 2);
            assert_eq!(job.duplex, None);
            assert!(!job.grayscale);
            assert_eq!(job.scaling, craft_print::Scaling::ShrinkToFit);
            assert!(!job.title.is_empty());
            Ok("request id is Office-1".into())
        })
        .unwrap();
        assert_eq!(r["pages"], 2);
        let refusal = print_with(&mut s, &params, |_, _| Err(craft_print::Error::Spool("printer offline".into()))).unwrap_err();
        assert!(refusal.to_string().contains("printer offline"));
        print_with(&mut s, &json!({"dryRun": true}), |_, _| panic!("dry runs must not spool")).unwrap();
        assert!(print_with(&mut s, &json!({"pages": "9"}), |_, _| panic!("invalid ranges must not spool")).is_err());
        assert!(print_with(&mut s, &json!({"created": "today"}), |_, _| panic!("an invalid date must not spool")).is_err());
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
        let params = json!({"standard": "x4"});
        // The creation date is in whole seconds: an attempt can straddle a second boundary.
        let mut matched = false;
        for _ in 0..3 {
            let exported = s.execute("file.exportPdf", &params).unwrap();
            let mut printed = Vec::new();
            let r = print_with(&mut s, &params, |pdf, _| {
                printed = pdf.to_vec();
                Ok("request id is Office-1".into())
            })
            .unwrap();
            assert_eq!(r["warnings"], exported["warnings"]);
            assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("soft effects")), "{r}");
            if printed == super::super::file::base64_decode(exported["base64"].as_str().unwrap()) {
                matched = true;
                break;
            }
        }
        assert!(matched, "File › Print spools Export PDF's bytes");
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
        assert!(print_with(&mut s, &json!({"layouts": ["Nope"]}), |_, _| panic!("unknown layouts must not spool")).is_err());
        assert!(print_with(&mut s, &json!({"layouts": "Wide"}), |_, _| panic!("bad layouts must not spool")).is_err());
    }
}
