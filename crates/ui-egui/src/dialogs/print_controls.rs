//! What the Print dialog keeps of the printers outside its fields: the spooler's answers, and the settings of a Windows
//! driver.

#[cfg(windows)]
use designcraft_engine::cmd::print_windows_margins;
use designcraft_engine::cmd::{PrintPaper, print_paper_size};

use super::Dialog;
use super::print_dialog::setup::PaperChoice;
#[cfg(windows)]
use super::print_dialog::{plain, print_params};
#[cfg(windows)]
use crate::DesignApp;
#[cfg(windows)]
use serde_json::json;

/// What the dialog knows of the paper the job prints on.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PaperDraft {
    /// `None`: not known, or not yet. Its margins are `None` in the same two cases.
    pub(super) paper: Option<PrintPaper>,
    /// The printer has yet to answer about the paper or its margins.
    pub(super) waiting: bool,
    /// The printer could not say which paper it has, or was set up in its own dialog, which doesn't say. The job may print on a
    /// paper that isn't known here.
    pub(super) unread: bool,
}

impl PaperDraft {
    /// Whether the job may find a paper where there is none here.
    pub(super) fn open(&self) -> bool {
        self.paper.is_none() && (self.waiting || self.unread)
    }
}

/// The paper that `choice` names on the printer of the draft `d`, as far as the printer has said. A custom size has none here:
/// it depends on the pages, and `file.printLayout` works it out.
pub(super) fn paper(d: &Dialog, choice: &PaperChoice) -> PaperDraft {
    match choice {
        PaperChoice::Custom => return PaperDraft::default(),
        PaperChoice::Named(id) => return named_paper(d, id),
        PaperChoice::Printer | PaperChoice::Media(_) => {}
    }
    #[cfg(unix)]
    {
        d.print_queue.paper(choice)
    }
    #[cfg(windows)]
    {
        d.print_driver.paper()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = d;
        PaperDraft::default()
    }
}

/// The named size `id`, with the margins the printer says it has on it.
fn named_paper(d: &Dialog, id: &str) -> PaperDraft {
    let Some((name, width, height)) = print_paper_size(id) else { return PaperDraft::default() };
    #[cfg(unix)]
    let (margins, waiting) = {
        let known = d.print_queue.paper(&PaperChoice::Named(id.to_owned()));
        (known.paper.and_then(|paper| paper.margins_on([width, height])), known.waiting)
    };
    #[cfg(windows)]
    let (margins, waiting) = d.print_driver.margins([width, height]);
    #[cfg(not(any(unix, windows)))]
    let (margins, waiting) = {
        let _ = d;
        (None, false)
    };
    PaperDraft { paper: Some(PrintPaper { width, height, label: Some(name.to_owned()), margins }), waiting, unread: false }
}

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
    pub(super) fn poll(&mut self, ctx: &egui::Context, printer: &str, ask: impl FnOnce(&str) -> Option<T> + Send + 'static) -> bool {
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
    #[cfg(unix)]
    pub(super) papers: fn(&str) -> Option<Papers>,
    /// The unprintable margins (left, top, right, bottom; points) of a queue's paper with this key, width and height.
    #[cfg(unix)]
    pub(super) margins: fn(&str, &str, (f64, f64)) -> Option<Option<[f64; 4]>>,
    /// The options of a queue's driver that no other setting of the dialog is for.
    #[cfg(unix)]
    pub(super) options: fn(&str) -> Option<Vec<craft_print::PrinterOption>>,
    /// The papers of a queue, with their margins.
    #[cfg(windows)]
    pub(super) catalog: fn(&str) -> Option<craft_print::WindowsPaperCatalog>,
}

impl Spooler {
    const SYSTEM: Self = Self {
        printers: system_printers,
        #[cfg(unix)]
        papers: system_papers,
        #[cfg(unix)]
        margins: system_margins,
        #[cfg(unix)]
        options: system_options,
        #[cfg(windows)]
        catalog: craft_print::windows_paper_catalog,
    };

    /// A spooler without printers, so no test depends on the queues of the machine it runs on.
    const EMPTY: Self = Self {
        printers: |_| Some(Printers { names: Vec::new(), default: None }),
        #[cfg(unix)]
        papers: |_| Some(Papers { names: Vec::new(), sizes: Vec::new(), default: None }),
        #[cfg(unix)]
        margins: |_, _, _| Some(None),
        #[cfg(unix)]
        options: |_| Some(Vec::new()),
        #[cfg(windows)]
        catalog: |_| Some(craft_print::WindowsPaperCatalog::default()),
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
fn system_papers(printer: &str) -> Option<Papers> {
    let papers = Papers::of(printer);
    (!papers.names.is_empty() || scheduler_answers()).then_some(papers)
}

#[cfg(unix)]
fn system_margins(printer: &str, media: &str, (width, height): (f64, f64)) -> Option<Option<[f64; 4]>> {
    let margins = craft_print::cups::paper_margins(printer, media, width, height);
    Some(margins.map(|[left, bottom, right, top]| [left, top, right, bottom]))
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

/// The papers of a CUPS queue.
#[cfg(unix)]
#[derive(Clone, Debug, Default)]
pub(super) struct Papers {
    /// (key, label) of each.
    names: Vec<(String, String)>,
    /// Width and height of each in points, in the same order.
    sizes: Vec<(f64, f64)>,
    /// The key of the queue's default one.
    default: Option<String>,
}

#[cfg(unix)]
impl Papers {
    fn of(printer: &str) -> Self {
        let catalog = craft_print::cups::media_catalog(printer);
        let sizes = catalog.sizes.iter().map(|size| (size.width, size.height)).collect();
        Self { names: catalog.sizes.into_iter().map(|size| (size.key, size.label)).collect(), sizes, default: catalog.default }
    }

    /// Adds a paper of `size`, labelled by its key; the first one is the default.
    #[cfg(test)]
    pub(super) fn add(&mut self, key: &str, size: (f64, f64)) {
        self.names.push((key.to_owned(), key.to_owned()));
        self.sizes.push(size);
        self.default.get_or_insert_with(|| key.to_owned());
    }

    /// The paper `choice` names, or the default one, and its key; none for a size the queue doesn't have. Its margins are not
    /// known here.
    fn chosen(&self, choice: &PaperChoice) -> Option<(&str, PrintPaper)> {
        let mut papers = self.names.iter().zip(&self.sizes);
        let ((key, label), (width, height)) = match choice {
            PaperChoice::Printer => papers.find(|((name, _), _)| Some(name) == self.default.as_ref())?,
            PaperChoice::Media(key) => papers.find(|((name, _), _)| name == key)?,
            PaperChoice::Named(id) => {
                let (name, width, height) = print_paper_size(id)?;
                // A queue may list a paper lying on its side.
                let any = Some([0.0; 4]);
                let near =
                    |size: &(f64, f64)| PrintPaper { width: size.0, height: size.1, label: None, margins: any }.margins_on([width, height]).is_some();
                let mut same = papers.filter(|(_, size)| near(size)).peekable();
                let first = same.peek().copied();
                same.find(|((key, label), _)| key.eq_ignore_ascii_case(name) || label.eq_ignore_ascii_case(name)).or(first)?
            }
            PaperChoice::Custom => return None,
        };
        Some((key.as_str(), PrintPaper { width: *width, height: *height, label: Some(label.clone()), margins: None }))
    }
}

/// What the chosen CUPS queue offers. The answers belong to one queue and may outlive the frame that asked for them.
#[cfg(unix)]
#[derive(Clone, Debug, Default)]
pub(super) struct QueueDraft {
    /// The queue the lookups are about; `None` before the first one.
    printer: Option<String>,
    papers: Lookup<Papers>,
    /// The unprintable margins (left, top, right, bottom; points) of the paper with this key, `None` when the queue doesn't
    /// say.
    margins: Option<(String, Lookup<Option<[f64; 4]>>)>,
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

    /// Asks for the margins of the paper `choice` names once the queue has named its papers, and takes the answer when it has
    /// come.
    pub(super) fn poll_margins(&mut self, ctx: &egui::Context, choice: &PaperChoice, spooler: &Spooler) {
        let (Some(printer), Some(papers)) = (&self.printer, self.papers.last()) else { return };
        let Some((key, paper)) = papers.chosen(choice) else { return };
        if self.margins.as_ref().is_none_or(|(asked, _)| asked != key) {
            self.margins = Some((key.to_owned(), Lookup::default()));
        }
        if let Some((key, margins)) = &mut self.margins {
            let (ask, media) = (spooler.margins, key.clone());
            margins.poll(ctx, printer, move |printer: &str| ask(printer, &media, (paper.width, paper.height)));
        }
    }

    /// The queue's paper that `choice` names, as far as the queue has answered.
    fn paper(&self, choice: &PaperChoice) -> PaperDraft {
        let Some(papers) = self.papers.last() else {
            return PaperDraft { paper: None, waiting: self.papers.loading(), unread: self.papers.failed() };
        };
        let Some((key, paper)) = papers.chosen(choice) else { return PaperDraft::default() };
        let asked = self.margins.as_ref().filter(|(asked, _)| asked == key).map(|(_, margins)| margins);
        let known = asked.and_then(Lookup::last).copied();
        let waiting = known.is_none() && !asked.is_some_and(Lookup::failed);
        PaperDraft { paper: Some(PrintPaper { margins: known.flatten(), ..paper }), waiting, unread: false }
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

    /// The answers of the queue `printer`: its driver's `options`, no papers.
    #[cfg(test)]
    pub(super) fn answered(printer: &str, options: Vec<craft_print::PrinterOption>) -> Self {
        let papers = Lookup::Answered(Papers::default());
        Self { printer: Some(printer.to_owned()), papers, margins: None, options: Lookup::Answered(own_options(options)) }
    }

    /// The queue `printer`, asked for its papers. The answer goes into the sender.
    #[cfg(test)]
    pub(super) fn asked(printer: &str) -> (Self, std::sync::mpsc::Sender<Option<Papers>>) {
        let (send, receive) = std::sync::mpsc::channel();
        let papers = Lookup::Waiting(std::sync::Arc::new(std::sync::Mutex::new(receive)), None);
        (Self { papers, ..Self::answered(printer, Vec::new()) }, send)
    }

    /// The queue offering one more paper, `width` × `height` points with `margins`; the first one is its default.
    #[cfg(test)]
    pub(super) fn offering(mut self, key: &str, size: (f64, f64), margins: [f64; 4]) -> Self {
        if let Lookup::Answered(papers) = &mut self.papers {
            papers.add(key, size);
        }
        self.margins = Some((key.to_owned(), Lookup::Answered(Some(margins))));
        self
    }

    /// The paper sizes of the queue as (key, label), none before it has answered.
    pub(super) fn papers(&self) -> &[(String, String)] {
        self.papers.last().map_or(&[], |papers| papers.names.as_slice())
    }

    /// Whether the queue has answered and doesn't offer the paper `key`.
    pub(super) fn lacks_paper(&self, key: &str) -> bool {
        matches!(&self.papers, Lookup::Answered(papers) if !papers.names.iter().any(|(offered, _)| offered == key))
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
        if let Some((_, margins)) = &mut self.margins {
            margins.again();
        }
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
    pub(super) requested: bool,
    pub(super) settings: Option<craft_print::DriverSettings>,
    pub(super) error: Option<String>,
    /// The papers of the queue of this name.
    papers: Option<(String, Lookup<craft_print::WindowsPaperCatalog>)>,
}

#[cfg(windows)]
impl DriverDraft {
    /// Asks for the papers of `printer` when it isn't the queue asked about, and takes the answer when it has come.
    pub(super) fn poll_papers(&mut self, ctx: &egui::Context, printer: &str, spooler: &Spooler) {
        // The system's default queue, chosen by no name, can't be asked.
        if printer.is_empty() {
            self.papers = None;
            return;
        }
        if self.papers.as_ref().is_none_or(|(asked, _)| asked != printer) {
            self.papers = Some((printer.to_owned(), Lookup::default()));
        }
        if let Some((_, papers)) = &mut self.papers {
            papers.poll(ctx, printer, spooler.catalog);
        }
    }

    /// The queue's papers, as far as the driver has answered, and whether it has yet to.
    fn catalog(&self) -> (Option<&craft_print::WindowsPaperCatalog>, bool) {
        let asked = self.papers.as_ref().map(|(_, asked)| asked);
        let known = asked.and_then(Lookup::last);
        (known, known.is_none() && asked.is_some_and(Lookup::loading))
    }

    /// The margins of a sheet of `size` points, and whether the driver has yet to answer. Settings accepted in the driver's own
    /// dialog don't change them: the job names its paper.
    fn margins(&self, size: [f64; 2]) -> (Option<[f64; 4]>, bool) {
        let (catalog, waiting) = self.catalog();
        (catalog.and_then(|catalog| print_windows_margins(catalog, size)).flatten(), waiting)
    }

    /// The queue's default paper, as far as the driver has answered. Settings accepted in the driver's own dialog may name
    /// another paper, which is not read from them: then it is not known.
    fn paper(&self) -> PaperDraft {
        if self.settings.is_some() {
            return PaperDraft { unread: true, ..PaperDraft::default() };
        }
        let (catalog, waiting) = self.catalog();
        let unread = catalog.is_none() && self.papers.as_ref().is_some_and(|(_, asked)| asked.failed());
        PaperDraft { paper: catalog.and_then(PrintPaper::default_in), waiting, unread }
    }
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
        assert!(paper(&d, &PaperChoice::Printer).open(), "the paper set in the driver's dialog isn't known");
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
