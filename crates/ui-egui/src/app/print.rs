//! File › Print's submission runs on a thread of its own (#3819), so the window keeps pumping
//! messages — and so the print driver's own dialog gets them. What this module holds is the watch
//! on that submission: the poll that reports it, and the quit that must not drop it.

use std::time::Duration;

use super::{DesignApp, Value};
use crate::dialogs;

/// How often the poll looks again while the spooler is still sending: the submission has no
/// interface of its own to ask for a frame.
const POLL: Duration = Duration::from_millis(150);

/// The accepted Print dialog submission and the draft it can safely retry.
pub(crate) struct Watch {
    /// The Print dialog's settings, kept so a refused print reopens it with the spooler's reason.
    /// A retry is only offered for this document and only if nothing was accepted.
    pub(crate) dialog: Option<dialogs::Dialog>,
    /// The engine's private dialog job id.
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

impl DesignApp {
    /// Watch the submission the Print dialog started, so its outcome is reported
    /// where the person can see it. `dialog` is the Print dialog it was accepted from, which a
    /// refusal reopens. `false` when the answer names no job to watch.
    pub(crate) fn watch_print(&mut self, answer: &Value, mut dialog: Option<dialogs::Dialog>) -> bool {
        let Some(id) = answer["id"].as_u64().filter(|_| answer["pending"].as_bool() == Some(true)) else { return false };
        if let Some(d) = dialog.as_mut() {
            d.document = self.session.active().map(|st| (st.uid, st.identity_epoch));
        }
        match self.printing.as_mut() {
            Some(watch) if watch.id == id => {
                if dialog.is_some() {
                    watch.dialog = dialog;
                }
            }
            _ => self.printing = Some(Watch { dialog, id }),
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
        let progress = self.session.dialog_print_progress(id).ok_or_else(|| "the print's result is no longer available".to_owned());
        match self.take_print_progress(id, progress) {
            Progress::Pending => ctx.request_repaint_after(POLL),
            Progress::Shown => ctx.request_repaint(),
            Progress::Idle => {}
        }
    }

    /// Take what the print worker reported about job `id`: its pages, the spooler's refusal (which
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
                self.status_error("Print", e);
                return Progress::Shown;
            }
        };
        if progress["id"].as_u64() != Some(id) {
            // No job at all, or another one's: this print's outcome is not in the answer, so it is
            // not reported as if it were, and the slot is not waited on any further.
            self.printing = None;
            self.status_error("Print", "the print's result is no longer available");
            return Progress::Shown;
        }
        if progress["pending"].as_bool() == Some(true) {
            return Progress::Pending;
        }
        let Some(watch) = self.printing.take() else { return Progress::Idle };
        if let Some(error) = progress["error"].as_str() {
            let active = self.session.active().map(|d| (d.uid, d.identity_epoch));
            let retry = watch.dialog.filter(|d| progress["sent"].as_u64() == Some(0) && active.is_some() && d.document == active);
            self.report_print_refusal(retry, error);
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
    /// they were, or in the status bar if another dialog is up or the document is no longer active.
    fn report_print_refusal(&mut self, dialog: Option<dialogs::Dialog>, error: &str) {
        match dialog {
            Some(mut d) if self.ui.dialog.is_none() => {
                d.fields.insert("status".into(), Value::String(error.to_owned()));
                self.ui.dialog = Some(d);
            }
            _ => self.status_error("Print", error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        app.run("file.new", json!({})).unwrap();
        assert!(app.watch_print(&json!({"id": 7, "pending": true}), Some(dialogs::Dialog::new("print", json!({"copies": "2"})))));
        let progress = json!({"id": 7, "pending": false, "sent": 0, "total": 1, "pages": 1, "printer": "Office", "error": "printer offline"});
        assert_eq!(app.take_print_progress(7, Ok(progress.clone())), Progress::Shown, "the reopened dialog must be painted");
        let d = app.ui.dialog.as_ref().expect("the Print dialog reopens with the reason");
        assert_eq!(d.id, "print");
        assert_eq!(d.s("status"), "printer offline");
        assert_eq!(d.s("copies"), "2", "the dialog keeps what the person chose");
        // With no saved dialog to reopen the reason goes to the status bar.
        let mut app = watching(7);
        app.take_print_progress(7, Ok(progress));
        assert!(app.ui.dialog.is_none());
        assert_eq!(app.ui.status, "Print: printer offline");
    }

    #[test]
    fn a_partial_or_old_document_print_does_not_reopen_the_retry_dialog() {
        for (sent, switch_document) in [(1, false), (0, true)] {
            let mut app = watching(7);
            app.run("file.new", json!({})).unwrap();
            assert!(app.watch_print(&json!({"id": 7, "pending": true}), Some(dialogs::Dialog::new("print", json!({"copies": "2"})))));
            if switch_document {
                app.run("file.new", json!({})).unwrap();
            }
            let progress = json!({"id": 7, "pending": false, "sent": sent, "total": 2, "error": "printer offline"});
            assert_eq!(app.take_print_progress(7, Ok(progress)), Progress::Shown);
            assert!(app.ui.dialog.is_none());
            assert_eq!(app.ui.status, "Print: printer offline");
        }
    }

    #[test]
    fn print_retry_refuses_a_switch_after_reopening_and_can_retry_on_the_original_document() {
        let _serial = designcraft_engine::cmd::print_testing::serialize();
        let mut app = watching(7);
        app.run("file.new", json!({"pages": 1})).unwrap();
        app.run("file.new", json!({"pages": 2})).unwrap();
        app.run("file.activate", json!({"index": 0})).unwrap();
        let draft = dialogs::Dialog::new("print", json!({"printer": "Office", "copies": 2}));
        assert!(app.watch_print(&json!({"id": 7, "pending": true}), Some(draft)));
        assert_eq!(
            app.take_print_progress(7, Ok(json!({"id": 7, "pending": false, "sent": 0, "total": 1, "error": "printer offline"}))),
            Progress::Shown
        );
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("status"), "printer offline");
        // Switching via control is possible even with the modal up. Do not send the other
        // document to Office or consume the saved settings while it is active.
        app.run("file.activate", json!({"index": 1})).unwrap();
        let held = designcraft_engine::cmd::print_testing::hold_next_print();
        let error = dialogs::confirm_from_window(&mut app).unwrap_err();
        assert!(error.contains("no longer active"), "{error}");
        assert!(app.printing.is_none());
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("printer"), "Office");
        app.run("file.activate", json!({"index": 0})).unwrap();
        let retry = dialogs::confirm_from_window(&mut app).unwrap();
        assert_eq!(retry["pending"], true);
        assert_eq!(retry["pages"], 1, "submit the original document, not the two-page other document");
        assert_eq!(retry["printer"], "Office");
        assert_eq!(retry["copies"], 2);
        assert!(held.wait_until_held() && !held.ran_here());
        held.release();
        assert!(app.session.wait_for_print(Duration::from_secs(10)));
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
}
