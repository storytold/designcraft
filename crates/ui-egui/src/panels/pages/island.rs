//! Spreads that don't shuffle: island spreads of several pages, and single pages kept on their own.

use designcraft_doc::{Document, Spread};

use super::spread_label;
use crate::DesignApp;

pub(super) fn is_island(sp: &Spread) -> bool {
    !sp.allow_shuffle && sp.pages.len() > 1
}

/// A document spread's label as the panel shows it.
pub(super) struct ShownLabel {
    pub text: String,
    /// Its accessible name, when that is not `text`.
    pub spoken: Option<String>,
}

/// The label of spread `si`: in brackets when the spread doesn't shuffle, however many pages it has.
pub(super) fn shown_label(app: &DesignApp, doc: &Document, si: usize) -> ShownLabel {
    let sp = doc.spreads.get(si);
    let pages = sp.map_or(0, |sp| sp.pages.len());
    let text = spread_label(app, doc, doc.first_page_of_spread(si), pages);
    if sp.is_none_or(|sp| sp.allow_shuffle) {
        return ShownLabel { text, spoken: None };
    }
    let tr = |text: &'static str| crate::i18n::tr(&app.ui.language, text);
    let spoken = if pages > 1 {
        tr("Island spread, pages {labels}").replace("{labels}", &text)
    } else {
        tr("Island spread, page {label}").replace("{label}", &text)
    };
    ShownLabel { text: format!("[{text}]"), spoken: Some(spoken) }
}
