//! File › Print's submission runs on a thread of its own (#3819), so the window keeps pumping
//! messages — and so the print driver's own dialog gets them. What this module holds is the watch
//! on that submission: the poll that reports it, and the quit that must not drop it.

use std::time::Duration;

use super::{DesignApp, Value, json, now_ms};
use crate::dialogs;

/// How often the poll looks again while the spooler is still sending: the submission has no
/// interface of its own to ask for a frame.
const POLL: Duration = Duration::from_millis(150);

/// How long a quit waits for a print still sending before it goes on without it: the print driver's
/// own dialog may be waiting for a person, and quitting must not hang on it.
pub(crate) const QUIT_WAIT_MS: f64 = 30_000.0;

/// The last grace a quit gives a submission whose wait ran out: a bounded wait for the spooler to
/// take the pages before the process drops them.
const QUIT_GRACE: Duration = Duration::from_secs(1);

/// A print `file.print {background: true}` left sending, which `file.printProgress` reports.
pub(crate) struct Watch {
    /// The Print dialog's settings, kept so a refused print reopens it with the spooler's reason.
    /// `None` for a print the control channel (an agent, MCP) started: it has no dialog.
    pub(crate) dialog: Option<dialogs::Dialog>,
    /// The job `file.print` answered with, which `file.printProgress` is read by: an answer about
    /// another job is never taken for this print's.
    pub(crate) id: u64,
}

/// What the poll found, and whether the screen changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    /// Still sending: look again shortly.
    Pending,
    /// The outcome (pages, or the reason it was refused) is on screen: paint it.
    Shown,
    /// The answer said nothing to show.
    Idle,
}

/// What a quit asked while a print was still sending must do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuitPrint {
    /// Nothing a quit waits for: go on with the quit.
    Go,
    /// Still sending, within the bound: hold the window open and say so.
    Wait,
    /// Still sending after the bound: go on, saying the pages may not have gone.
    Abandon,
}

/// [`QuitPrint`] for a quit asked at `now` that has waited since `since` (`None`: this is the first
/// frame that asked) for a print that is still `sending` (#3819).
pub(crate) fn quit_print(sending: bool, since: Option<f64>, now: f64) -> QuitPrint {
    if !sending {
        return QuitPrint::Go;
    }
    if since.is_some_and(|since| now - since >= QUIT_WAIT_MS) { QuitPrint::Abandon } else { QuitPrint::Wait }
}

impl DesignApp {
    /// Watch the submission `file.print {background: true}` started, so its outcome is reported
    /// where the person can see it. `dialog` is the Print dialog it was accepted from, which a
    /// refusal reopens. `false` when the answer names no job to watch.
    pub(crate) fn watch_print(&mut self, answer: &Value, dialog: Option<dialogs::Dialog>) -> bool {
        let Some(id) = answer["id"].as_u64().filter(|_| answer["pending"].as_bool() == Some(true)) else { return false };
        match self.printing.as_mut() {
            Some(watch) => {
                watch.id = id;
                if dialog.is_some() {
                    watch.dialog = dialog;
                }
            }
            None => self.printing = Some(Watch { dialog, id }),
        }
        true
    }

    /// Report what the background submission File › Print started has done (#3819). Sending runs on
    /// a thread of its own so this window keeps answering — and so the print driver's own dialog
    /// gets its messages — while the spooler works; this says what was sent, and a refusal reopens
    /// the Print dialog with the spooler's reason, where a print refused before it was sent leaves
    /// it.
    pub(crate) fn poll_print(&mut self, ctx: &egui::Context) {
        let Some(id) = self.printing.as_ref().map(|watch| watch.id) else { return };
        // Read by id: this print's answer is taken once, and no other job's can be.
        let progress = self.session.execute("file.printProgress", &json!({"id": id})).map_err(|e| e.to_string());
        match self.take_print_progress(id, progress) {
            Progress::Pending => ctx.request_repaint_after(POLL),
            Progress::Shown => ctx.request_repaint(),
            Progress::Idle => {}
        }
    }

    /// Take what `file.printProgress` said about job `id`: its pages, the spooler's refusal (which
    /// reopens the Print dialog with the reason), or an error that stopped the question from being
    /// asked at all — which is reported and repainted, rather than leaving the dialog's settings
    /// held forever while nothing polls (#3819).
    pub(crate) fn take_print_progress(&mut self, id: u64, progress: Result<Value, String>) -> Progress {
        if self.printing.is_none() {
            return Progress::Idle;
        }
        let progress = match progress {
            Ok(v) => v,
            Err(e) => {
                self.printing = None;
                self.quit_print_since = None;
                self.status_error("Print", e);
                return Progress::Shown;
            }
        };
        if progress["id"].as_u64() != Some(id) {
            // No job at all, or another one's: this print's outcome is not in the answer, so it is
            // not reported as if it were, and the slot is not waited on any further.
            self.printing = None;
            self.quit_print_since = None;
            self.status_error("Print", "the print's result is no longer available");
            return Progress::Shown;
        }
        if progress["pending"].as_bool() == Some(true) {
            return Progress::Pending;
        }
        let Some(watch) = self.printing.take() else { return Progress::Idle };
        // This print is over, so a quit no longer waits on it: a later print waits on its own.
        self.quit_print_since = None;
        if let Some(error) = progress["error"].as_str() {
            self.report_print_refusal(watch.dialog, error);
            return Progress::Shown;
        }
        // A page count only from an answer that has one and whose jobs were sent: a count the answer
        // doesn't give is never shown as "Sent null page(s)" (#3819 review).
        let sent = progress["total"].as_u64().unwrap_or(0) > 0;
        if let Some(pages) = progress["pages"].as_u64().filter(|_| sent) {
            let printer = progress["printer"].as_str().unwrap_or_else(|| crate::i18n::tr(&self.ui.language, "the default printer"));
            let status = crate::i18n::tr(&self.ui.language, "Sent {count} page(s) to {printer}")
                .replace("{count}", &pages.to_string())
                .replace("{printer}", printer);
            self.status(status);
            return Progress::Shown;
        }
        Progress::Idle
    }

    /// Say why the print was refused: in the Print dialog that asked for it, with its settings as
    /// they were, or — when another dialog is up, or the print came from the control channel — in
    /// the status bar beside it.
    fn report_print_refusal(&mut self, dialog: Option<dialogs::Dialog>, error: &str) {
        match dialog {
            Some(mut d) if self.ui.dialog.is_none() => {
                d.fields.insert("status".into(), json!(error));
                self.ui.dialog = Some(d);
            }
            _ => self.status_error("Print", error),
        }
    }

    /// A quit asked while a print is still sending holds the window open until the spooler has the
    /// pages (#3819): `true` when the quit must wait this frame, with `CancelClose` sent and the
    /// reason in the status bar. `false` when it may go on — after a word that the pages may not
    /// have gone, if the wait ran out.
    pub(crate) fn print_holds_quit(&mut self, ctx: &egui::Context) -> bool {
        match quit_print(self.session.print_in_flight(), self.quit_print_since, now_ms()) {
            QuitPrint::Go => {
                self.quit_print_since = None;
                false
            }
            QuitPrint::Wait => {
                self.quit_print_since.get_or_insert(now_ms());
                // The close request that asked is this frame's only: keep the quit asked, so the
                // frame after the pages have gone finishes it without a second ⌘Q.
                self.quit_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                let sending = crate::i18n::tr(&self.ui.language, "Sending to the printer: the window closes when the spooler has the pages.");
                self.status(sending);
                ctx.request_repaint_after(POLL);
                true
            }
            QuitPrint::Abandon => {
                // The wait is over: one last bounded grace, then the quit goes on. A print that is
                // still inside the spooler may not have reached the printer, and the person is told
                // that rather than losing it without a word.
                if self.session.wait_for_print(QUIT_GRACE) {
                    // It returned in the grace: read its outcome (which also clears the slot) so
                    // the status bar says what was sent.
                    self.poll_print(ctx);
                } else {
                    let unsent = crate::i18n::tr(&self.ui.language, "Quit before the print finished: the pages may not have reached the printer.");
                    self.status(unsent);
                }
                // The wait is not restarted for this print: `quit_print_since` keeps its expiry, so
                // a close asked again while the same submission sends goes on at once. A print that
                // does return clears it (the `Go` above).
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app watching job `id` as the Print dialog's print would leave it.
    fn watching(id: u64) -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.printing = Some(Watch { dialog: None, id });
        app
    }

    /// The status line after a finished print says what was sent — three pages to the printer it
    /// names — and the answer is read once, so a second poll has nothing to report.
    #[test]
    fn a_finished_print_reports_the_pages_it_sent() {
        let mut app = watching(7);
        let progress = json!({"id": 7, "pending": false, "sent": 1, "total": 1, "pages": 3, "printer": "Office", "error": Value::Null});
        assert_eq!(app.take_print_progress(7, Ok(progress)), Progress::Shown);
        assert_eq!(app.ui.status, "Sent 3 page(s) to Office");
        assert!(app.printing.is_none(), "the answer was read");
        assert_eq!(app.take_print_progress(7, Ok(json!({"id": Value::Null}))), Progress::Idle);
        assert_eq!(app.ui.status, "Sent 3 page(s) to Office", "a print with no answer to report says nothing");
    }

    /// A page count the answer doesn't have is never shown as a count: the status line said "Sent
    /// null page(s) to the default printer" on an answer with no `pages`, which a person reads as a
    /// broken print (#3819 review).
    #[test]
    fn a_print_answer_without_a_page_count_never_says_null_pages() {
        let mut app = watching(7);
        let progress = json!({"id": 7, "pending": false, "sent": 1, "total": 1, "printer": Value::Null, "error": Value::Null});
        assert_eq!(app.take_print_progress(7, Ok(progress)), Progress::Idle, "nothing to show, and nothing false");
        assert_eq!(app.ui.status, "", "a count the answer doesn't give is not invented");
        assert!(app.printing.is_none(), "the answer was read");
        // And the engine's own empty answer for a slot with no job is not a page count either.
        let mut app = watching(7);
        let empty = json!({"id": Value::Null, "pending": false, "sent": 0, "total": 0, "pages": 0, "printer": Value::Null, "error": Value::Null});
        assert_eq!(app.take_print_progress(7, Ok(empty)), Progress::Shown);
        assert!(!app.ui.status.contains("null"), "{:?}", app.ui.status);
        assert_eq!(app.ui.status, "Print: the print's result is no longer available");
    }

    /// A print the spooler refused reopens the Print dialog that asked for it, with the reason and
    /// its settings as they were, so the person can change the printer and try again.
    #[test]
    fn a_refused_print_reopens_the_print_dialog_with_the_spoolers_reason() {
        let mut app = watching(7);
        app.printing = Some(Watch { dialog: Some(dialogs::Dialog::new("print", json!({"copies": "2"}))), id: 7 });
        let progress = json!({"id": 7, "pending": false, "sent": 0, "total": 1, "pages": 1, "printer": "Office", "error": "printer offline"});
        assert_eq!(app.take_print_progress(7, Ok(progress.clone())), Progress::Shown, "the reopened dialog must be painted");
        let d = app.ui.dialog.as_ref().expect("the Print dialog reopens with the reason");
        assert_eq!(d.id, "print");
        assert_eq!(d.s("status"), "printer offline");
        assert_eq!(d.s("copies"), "2", "the dialog keeps what the person chose");
        // With no dialog to reopen (a print the control channel started) the reason goes beside it.
        let mut app = watching(7);
        app.take_print_progress(7, Ok(progress));
        assert!(app.ui.dialog.is_none());
        assert_eq!(app.ui.status, "Print: printer offline");
    }

    /// A poll that cannot be answered is reported and repainted, instead of leaving the dialog's
    /// settings held forever with nothing asking again (#3819 review).
    #[test]
    fn a_print_progress_error_is_reported_rather_than_holding_the_slot() {
        let mut app = watching(7);
        assert_eq!(app.take_print_progress(7, Err("no such command".into())), Progress::Shown, "the report must be painted");
        assert_eq!(app.ui.status, "Print: no such command");
        assert!(app.printing.is_none(), "nothing is left waiting for an answer that cannot come");
    }

    /// A quit waits for a print still sending, and only a wait that outlasts its bound goes on
    /// without it — never on the first frame that asked (#3819).
    #[test]
    fn a_quit_waits_for_a_print_within_its_bound_and_then_gives_up() {
        assert_eq!(quit_print(false, None, 0.0), QuitPrint::Go, "nothing is sending");
        assert_eq!(quit_print(false, Some(0.0), QUIT_WAIT_MS * 2.0), QuitPrint::Go, "the print went on its own");
        assert_eq!(quit_print(true, None, 0.0), QuitPrint::Wait, "the frame that first asked does not give up");
        assert_eq!(quit_print(true, Some(0.0), QUIT_WAIT_MS - 1.0), QuitPrint::Wait);
        assert_eq!(quit_print(true, Some(0.0), QUIT_WAIT_MS), QuitPrint::Abandon, "the bound is a whole wait");
    }
}
