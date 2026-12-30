//! What the Print dialog keeps of the printers outside its fields: the spooler's answers, and the settings of a Windows
//! driver.

#[cfg(windows)]
use super::Dialog;
#[cfg(windows)]
use super::print_dialog::{plain, print_params};
#[cfg(windows)]
use crate::DesignApp;
#[cfg(windows)]
use serde_json::json;

/// A question to the spooler, asked on a thread of its own: it may wait for a printer on the network. The last answer
/// holds until the next one, also when there is none.
#[derive(Clone, Debug)]
pub(super) enum Lookup<T> {
    NotAsked(Option<T>),
    Waiting(std::sync::Arc<std::sync::Mutex<std::sync::mpsc::Receiver<Option<T>>>>, Option<T>),
    Answered(T),
    /// The spooler could not say.
    Failed(Option<T>),
}

impl<T> Default for Lookup<T> {
    fn default() -> Self {
        Self::NotAsked(None)
    }
}

impl<T: Send + 'static> Lookup<T> {
    /// Asks `ask` about `printer` unless that was done, and takes the answer once it is there. Returns whether the lookup
    /// ended in this call. The answer wakes the window.
    pub(super) fn poll(&mut self, ctx: &egui::Context, printer: &str, ask: fn(&str) -> Option<T>) -> bool {
        use std::sync::mpsc::TryRecvError;

        if matches!(self, Self::NotAsked(_)) {
            let last = self.take_last();
            let (send, receive) = std::sync::mpsc::channel();
            let (repaint, printer) = (ctx.clone(), printer.to_owned());
            let work = move || {
                let _ = send.send(ask(&printer));
                repaint.request_repaint();
            };
            if cfg!(any(test, target_arch = "wasm32")) {
                // The browser has no threads and no spooler; a test gets its answers in a known pass.
                work();
            } else {
                // A thread that doesn't start drops its sender, which reads as no answer.
                let _ = std::thread::Builder::new().name("print-queue".into()).spawn(work);
            }
            *self = Self::Waiting(std::sync::Arc::new(std::sync::Mutex::new(receive)), last);
        }
        let Self::Waiting(response, _) = self else { return false };
        let answer = match response.lock().map(|response| response.try_recv()) {
            Ok(Err(TryRecvError::Empty)) => return false,
            Ok(Ok(answer)) => answer,
            _ => None,
        };
        let last = self.take_last();
        *self = answer.map_or(Self::Failed(last), Self::Answered);
        true
    }

    /// Asks again at the next [`poll`](Self::poll).
    pub(super) fn again(&mut self) {
        *self = Self::NotAsked(self.take_last());
    }

    fn take_last(&mut self) -> Option<T> {
        match std::mem::take(self) {
            Self::NotAsked(last) | Self::Waiting(_, last) | Self::Failed(last) => last,
            Self::Answered(answer) => Some(answer),
        }
    }

    /// The last answer.
    pub(super) fn last(&self) -> Option<&T> {
        match self {
            Self::NotAsked(last) | Self::Waiting(_, last) | Self::Failed(last) => last.as_ref(),
            Self::Answered(answer) => Some(answer),
        }
    }

    pub(super) fn loading(&self) -> bool {
        matches!(self, Self::Waiting(..))
    }

    pub(super) fn failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }
}

/// The system's printers.
#[derive(Clone, Debug, Default)]
pub(super) struct Printers {
    pub(super) names: Vec<String>,
    pub(super) default: Option<String>,
}

/// The questions the dialog asks the print spooler. Each gives `None` when the spooler could not say, which is not the same
/// as having nothing to offer.
#[derive(Clone, Copy)]
pub(super) struct Spooler {
    /// The printers; the argument is not used.
    pub(super) printers: fn(&str) -> Option<Printers>,
    /// The paper sizes of a queue, as (key, label).
    #[cfg(unix)]
    pub(super) papers: fn(&str) -> Option<Vec<(String, String)>>,
    /// The options of a queue's driver that no other setting of the dialog is for.
    #[cfg(unix)]
    pub(super) options: fn(&str) -> Option<Vec<craft_print::PrinterOption>>,
}

impl Spooler {
    const SYSTEM: Self = Self {
        printers: system_printers,
        #[cfg(unix)]
        papers: system_papers,
        #[cfg(unix)]
        options: system_options,
    };

    /// A spooler without printers, so no test depends on the queues of the machine it runs on.
    const EMPTY: Self = Self {
        printers: |_| Some(Printers { names: Vec::new(), default: None }),
        #[cfg(unix)]
        papers: |_| Some(Vec::new()),
        #[cfg(unix)]
        options: |_| Some(Vec::new()),
    };
}

impl Default for Spooler {
    fn default() -> Self {
        if cfg!(test) { Self::EMPTY } else { Self::SYSTEM }
    }
}

/// Whether the scheduler answers at all. craft-print's lookups give an empty list both for nothing to list and for no
/// answer, so an empty one is checked with this.
#[cfg(unix)]
fn scheduler_answers() -> bool {
    craft_print::cups::configured_servers().is_ok_and(|servers| scheduler_answers_at(&servers))
}

/// CUPS refuses the list of printers with "not found" when it has none; `queues_at` takes that for the answer it is.
#[cfg(unix)]
fn scheduler_answers_at(servers: &[craft_print::cups::Server]) -> bool {
    craft_print::cups::queues_at(servers, false).is_ok()
}

/// Windows and the browser have no second way to ask.
#[cfg(not(unix))]
fn scheduler_answers() -> bool {
    true
}

fn system_printers(_: &str) -> Option<Printers> {
    let queues = craft_print::printer_queues();
    if queues.is_empty() && !scheduler_answers() {
        return None;
    }
    let default = queues.iter().find(|queue| queue.default).map(|queue| queue.name.clone());
    Some(Printers { names: queues.into_iter().map(|queue| queue.name).collect(), default })
}

#[cfg(unix)]
fn system_papers(printer: &str) -> Option<Vec<(String, String)>> {
    let sizes = craft_print::cups::media_catalog(printer).sizes;
    (!sizes.is_empty() || scheduler_answers()).then(|| sizes.into_iter().map(|size| (size.key, size.label)).collect())
}

#[cfg(unix)]
fn system_options(printer: &str) -> Option<Vec<craft_print::PrinterOption>> {
    let options = craft_print::printer_options(printer);
    (!options.is_empty() || scheduler_answers()).then(|| own_options(options))
}

/// The lookup of the printers, and whether Refresh asked for it.
#[derive(Clone, Debug, Default)]
pub(super) struct PrinterDraft {
    pub(super) list: Lookup<Printers>,
    refreshed: bool,
}

impl PrinterDraft {
    /// The answer that came in this call, `None` inside for no answer, and whether Refresh asked for it.
    pub(super) fn poll(&mut self, ctx: &egui::Context, spooler: &Spooler) -> Option<(Option<Printers>, bool)> {
        if !self.list.poll(ctx, "", spooler.printers) {
            return None;
        }
        let answer = if self.list.failed() { None } else { self.list.last().cloned() };
        Some((answer, std::mem::take(&mut self.refreshed)))
    }

    pub(super) fn refresh(&mut self) {
        self.list.again();
        self.refreshed = true;
    }
}

/// What the chosen CUPS queue offers. The answers belong to one queue and may outlive the frame that asked for them.
#[cfg(unix)]
#[derive(Clone, Debug, Default)]
pub(super) struct QueueDraft {
    /// The queue the lookups are about; `None` before the first one.
    printer: Option<String>,
    papers: Lookup<Vec<(String, String)>>,
    options: Lookup<Vec<craft_print::PrinterOption>>,
}

/// What the dialog says when the papers of a queue could not be read, an i18n key.
#[cfg(unix)]
pub(super) const PAPERS_FAILED: &str = "The printer's paper sizes could not be read.";
/// The same for its options.
#[cfg(unix)]
pub(super) const OPTIONS_FAILED: &str = "The printer's options could not be read.";

#[cfg(unix)]
impl QueueDraft {
    /// Takes the answers that have come, and asks about `printer` when it isn't the queue asked about. Returns what to say
    /// about lookups that failed in this call, as i18n keys.
    pub(super) fn poll(&mut self, ctx: &egui::Context, printer: &str, spooler: &Spooler) -> Vec<&'static str> {
        if self.printer.as_deref() != Some(printer) {
            *self = Self { printer: Some(printer.to_owned()), ..Self::default() };
        }
        let mut said = Vec::new();
        // The system's default queue, chosen by no name, can't be asked.
        if printer.is_empty() {
            return said;
        }
        if self.papers.poll(ctx, printer, spooler.papers) && self.papers.failed() {
            said.push(PAPERS_FAILED);
        }
        if self.options.poll(ctx, printer, spooler.options) && self.options.failed() {
            said.push(OPTIONS_FAILED);
        }
        said
    }

    /// The driver options of the queue, none before it has answered.
    pub(super) fn options(&self) -> &[craft_print::PrinterOption] {
        self.options.last().map_or(&[], Vec::as_slice)
    }

    pub(super) fn options_loading(&self) -> bool {
        self.options.loading()
    }

    pub(super) fn options_failed(&self) -> bool {
        self.options.failed()
    }

    pub(super) fn ask_options_again(&mut self) {
        self.options.again();
    }

    /// The paper sizes of the queue as (key, label), none before it has answered.
    pub(super) fn papers(&self) -> &[(String, String)] {
        self.papers.last().map_or(&[], Vec::as_slice)
    }

    /// Whether the queue has answered and doesn't offer the paper `key`.
    pub(super) fn lacks_paper(&self, key: &str) -> bool {
        matches!(&self.papers, Lookup::Answered(papers) if !papers.iter().any(|(offered, _)| offered == key))
    }

    pub(super) fn papers_failed(&self) -> bool {
        self.papers.failed()
    }

    pub(super) fn ask_papers_again(&mut self) {
        self.papers.again();
    }

    /// Asks for everything again; the answers so far hold until then.
    pub(super) fn again(&mut self) {
        self.papers.again();
        self.options.again();
    }

    /// The answers of the queue `printer`: its driver's `options`, no papers.
    #[cfg(test)]
    pub(super) fn answered(printer: &str, options: Vec<craft_print::PrinterOption>) -> Self {
        Self { printer: Some(printer.to_owned()), papers: Lookup::Answered(Vec::new()), options: Lookup::Answered(own_options(options)) }
    }
}

/// The driver options that are choices of their own: the ones with a setting elsewhere in the dialog (paper, two-sided,
/// collation, scaling) are left to it, as `file.print` refuses them in `driverOptions`.
#[cfg(unix)]
fn own_options(options: Vec<craft_print::PrinterOption>) -> Vec<craft_print::PrinterOption> {
    let elsewhere =
        |key: &str| key.eq_ignore_ascii_case("media") || craft_print::HANDLED_OPTIONS.iter().any(|handled| handled.eq_ignore_ascii_case(key));
    options.into_iter().filter(|option| !option.choices.is_empty() && !elsewhere(&option.key)).collect()
}

/// Native driver data may contain private options. It stays out of dialog JSON and Debug text.
#[cfg(windows)]
#[derive(Clone, Default)]
pub(super) struct DriverDraft {
    requested: bool,
    pub(super) settings: Option<craft_print::DriverSettings>,
    pub(super) error: Option<String>,
}

#[cfg(windows)]
impl std::fmt::Debug for DriverDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverDraft").field("configured", &self.settings.is_some()).finish_non_exhaustive()
    }
}

/// Open the dialog outside the egui layout pass, owned by the native window.
#[cfg(windows)]
pub(crate) fn show_driver_dialog(app: &mut DesignApp, parent: Option<isize>) {
    let Some(dialog) = app.ui.dialog.as_mut().filter(|dialog| dialog.id == super::print_dialog::ID) else { return };
    if !std::mem::take(&mut dialog.print_driver.requested) {
        return;
    }
    if let Err(error) = apply_driver_properties(dialog, |job| craft_print::driver_settings_dialog_choices(job, parent)) {
        dialog.fields.insert("status".into(), json!(error));
        dialog.announce_status = true;
        app.status(error);
    }
}

#[cfg(windows)]
fn apply_driver_properties(
    dialog: &mut Dialog,
    properties: impl FnOnce(&mut craft_print::Job) -> Result<Option<craft_print::DriverChoices>, craft_print::Error>,
) -> Result<(), String> {
    let mut job = designcraft_engine::cmd::print_job_options(&print_params(dialog)).map_err(|error| plain(&error.to_string()).to_owned())?;
    let Some(printer) = job.printer.as_deref() else { return Ok(()) };
    job.driver_settings = dialog.print_driver.settings.clone().filter(|settings| settings.printer() == printer);
    match properties(&mut job) {
        Ok(Some(choices)) => {
            if let Some(grayscale) = choices.grayscale {
                // A driver set to colour only takes grey away: it doesn't choose between RGB and CMYK.
                if grayscale {
                    dialog.fields.insert("colorMode".into(), json!("gray"));
                } else if dialog.s("colorMode") == "gray" {
                    dialog.fields.insert("colorMode".into(), json!("unchanged"));
                }
            }
            if let Some(binding) = choices.duplex {
                let value = match binding {
                    craft_print::Duplex::Off => "off",
                    craft_print::Duplex::LongEdge => "longEdge",
                    craft_print::Duplex::ShortEdge => "shortEdge",
                };
                dialog.fields.insert("duplex".into(), json!(value));
            }
            dialog.print_driver.settings = job.driver_settings;
            dialog.print_driver.error = None;
            super::print_dialog::edited(dialog);
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(error) => {
            let error = error.to_string();
            dialog.fields.insert("status".into(), json!(error));
            dialog.print_driver.error = Some(error.clone());
            Err(error)
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use craft_print::{DriverChoices, DriverSettings};

    fn mode() -> craft_print::rgb::DevMode {
        let mut bytes = vec![0; 224];
        bytes[68..70].copy_from_slice(&220u16.to_le_bytes());
        bytes[70..72].copy_from_slice(&4u16.to_le_bytes());
        bytes[220..].copy_from_slice(&[1, 2, 3, 4]);
        craft_print::rgb::DevMode::from_bytes(bytes).unwrap()
    }

    #[test]
    fn driver_properties_keep_choices_and_private_settings_on_the_selected_job() {
        let mut d = Dialog::new("print", json!({"printer":"Office","duplex":"longEdge","colorMode":"unchanged"}));
        let accepted = DriverSettings::new("Office", mode());
        apply_driver_properties(&mut d, |job| {
            assert_eq!(job.printer.as_deref(), Some("Office"));
            job.driver_settings = Some(accepted.clone());
            Ok(Some(DriverChoices { grayscale: Some(true), duplex: Some(craft_print::Duplex::ShortEdge) }))
        })
        .unwrap();
        apply_driver_properties(&mut d, |job| {
            assert!(job.grayscale);
            assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge));
            assert_eq!(job.driver_settings, Some(accepted.clone()));
            Ok(None)
        })
        .unwrap();
        assert_eq!(d.print_driver.settings, Some(accepted));
        assert_eq!(d.s("duplex"), "shortEdge");
        assert_eq!(d.s("colorMode"), "gray");
        d.set_field("printer", json!("Second"));
        assert!(d.print_driver.settings.is_none());
    }

    #[test]
    fn driver_properties_refusal_keeps_print_open_until_retry_or_queue_switch() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let mut d = super::super::print_dialog::draft(&mut app, json!({"printer":"Office","pages":"1-2"}));
        let fail = |_: &mut craft_print::Job| Err(craft_print::Error::Spool("driver settings unavailable".into()));
        let why = apply_driver_properties(&mut d, fail).unwrap_err();
        apply_driver_properties(&mut d, |_| Ok(None)).unwrap();
        app.ui.dialog = Some(d);
        assert_eq!(crate::dialogs::confirm(&mut app).unwrap_err(), why);
        let d = app.ui.dialog.as_mut().unwrap();
        assert_eq!(d.s("pages"), "1-2");
        assert_eq!(d.s("status"), why);
        apply_driver_properties(d, |job| {
            job.driver_settings = Some(DriverSettings::new("Office", mode()));
            Ok(Some(DriverChoices::default()))
        })
        .unwrap();
        assert!(d.print_driver.error.is_none());
        assert_eq!(d.print_driver.settings.as_ref().unwrap().printer(), "Office");
        assert!(apply_driver_properties(d, fail).is_err());
        d.set_field("printer", json!("Second"));
        assert!(d.print_driver.error.is_none() && d.print_driver.settings.is_none());
    }
}

#[cfg(test)]
#[cfg(unix)]
mod scheduler_tests {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixListener;

    use super::*;

    /// Whether a scheduler counts as answering when it replies to every request with this IPP status, or with nothing.
    fn answers(status: Option<u16>) -> bool {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("cups.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut part = [0; 4096];
                // The request's attributes end with the byte 3.
                while request.last() != Some(&3) {
                    let read = stream.read(&mut part).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&part[..read]);
                }
                if let Some(status) = status {
                    let sent = request.windows(4).position(|end| end == b"\r\n\r\n").unwrap() + 4;
                    let mut body = vec![1, 1];
                    body.extend(status.to_be_bytes());
                    // The number of the request, and the group of the reply's own attributes.
                    body.extend(&request[sent + 4..sent + 8]);
                    body.push(1);
                    for (tag, name, value) in [(0x47, "attributes-charset", "utf-8"), (0x48, "attributes-natural-language", "en")] {
                        body.push(tag);
                        for text in [name, value] {
                            body.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
                            body.extend(text.as_bytes());
                        }
                    }
                    body.push(3);
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    stream.write_all(&[head.as_bytes(), &body].concat()).unwrap();
                }
            }
        });
        scheduler_answers_at(&[craft_print::cups::Server::Unix(socket)])
    }

    #[test]
    fn a_scheduler_without_printers_is_not_one_that_does_not_answer() {
        assert!(answers(Some(0x0406)), "CUPS says \"not found\" when it has no printers");
        assert!(answers(Some(0)));
        assert!(!answers(Some(0x0502)), "service unavailable");
        assert!(!answers(None));
    }
}
