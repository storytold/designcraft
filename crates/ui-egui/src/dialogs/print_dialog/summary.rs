//! Print › Summary: what the job would run with, read from `file.printSummary` each time it shows.

use craft_ui::patterns::form_dialogs::Param;
use serde_json::Value;

use super::setup::{paper_choice, papers};
use super::{SectionSpec, add_paper, job_params, plain, same_document};
use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::dialogs::print_controls::paper;

const ID: &str = "summary";

pub(super) const SECTION: SectionSpec = SectionSpec::new(ID, "Summary", rows);

fn rows(app: &mut DesignApp, d: &Dialog) -> Vec<Param> {
    // The other sections' rows are made every pass too; the summary is read only while it shows.
    if d.s("section") != ID {
        return Vec::new();
    }
    if let Err(why) = same_document(app, d) {
        return vec![Param::content_line("summary.error", crate::i18n::tr(&app.ui.language, &why).to_owned())];
    }
    let mut params = job_params(app, d);
    add_paper(&paper(d, &paper_choice(d)), &mut params);
    let summary = match app.session.execute("file.printSummary", &params) {
        Ok(summary) => summary,
        // The job would be refused for the same reason.
        Err(why) => return vec![Param::content_line("summary.error", plain(&why.to_string()).to_owned())],
    };
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut rows = Vec::new();
    for group in list(&summary["groups"]) {
        rows.push(Param::section(tr(&text(&group["label"]))));
        for line in list(&group["lines"]) {
            let (key, value) = (text(&line["key"]), text(&line["value"]));
            // The engine names a queue's own paper by its key; the queue's list has its label.
            let paper = if key == "media" { papers(d).iter().find(|(paper, _)| *paper == value) } else { None };
            let shown = match paper {
                Some((_, label)) => label.clone(),
                // A name is no text of ours, whatever it reads like.
                None if line["name"] == true => value,
                None => tr(&value),
            };
            rows.push(Param::read_only_text(format!("summary.{key}"), tr(&text(&line["label"])), shown));
        }
    }
    let warnings = list(&summary["warnings"]);
    if !warnings.is_empty() {
        rows.push(Param::section(tr("Warnings")));
    }
    for (at, warning) in warnings.iter().enumerate() {
        rows.push(Param::content_line(format!("summary.warning{at}"), format!("{} {}", tr("Warning:"), tr(&text(warning)))));
    }
    rows
}
