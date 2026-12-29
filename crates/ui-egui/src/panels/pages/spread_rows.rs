//! The menu rows that act on spreads: shuffling, joining, splitting and hiding.

use designcraft_doc::build::MAX_SPREAD_PAGES;
use designcraft_doc::{Document, PageSide, Spread};
use serde_json::{Value, json};

use super::menu::{Act, Checked, MenuEntry};
use super::moved::settle_moved;
use crate::DesignApp;

/// What one of these rows does. Pages and spreads are 0-based.
#[derive(Clone)]
pub(super) enum SpreadAct {
    /// Allow Document Pages to Shuffle.
    DocumentShuffle(bool),
    /// Allow Selected Spread to Shuffle.
    Shuffle {
        spreads: Vec<usize>,
        allow: bool,
    },
    /// Add to Previous Spread and Add to Next Spread: `at` as `layout.pages.toSpread` takes it.
    Join {
        page: usize,
        spread: usize,
        at: Option<usize>,
    },
    SplitPage(usize),
    SplitSpread(usize),
    Visibility {
        spreads: Vec<usize>,
        hidden: bool,
    },
    ShowHidden,
}

impl SpreadAct {
    /// Does it. `was` is the document as it is.
    pub(super) fn run(self, app: &mut DesignApp, was: &Document) {
        match self {
            SpreadAct::DocumentShuffle(allow) => {
                let done = app.run("layout.documentShuffle", json!({"allow": allow})).ok();
                if let Some(n) = done.filter(|_| allow).and_then(|done| done.get("regrouped").and_then(Value::as_u64)) {
                    let text = crate::i18n::tr(&app.ui.language, "Pages redistributed: {n} spreads changed.").replace("{n}", &n.to_string());
                    app.status_announced(text);
                }
            }
            SpreadAct::Shuffle { spreads, allow } => {
                let _ = app.run("layout.spreadShuffle", json!({"spreads": spreads, "allow": allow}));
            }
            SpreadAct::Join { page, spread, at } => {
                let page_number = page.saturating_add(1);
                let params = match at {
                    Some(at) => json!({"page": page_number, "spread": spread, "at": at}),
                    None => json!({"page": page_number, "spread": spread}),
                };
                if app.run("layout.pages.toSpread", params).is_ok() {
                    settle_moved(app, was, &[page]);
                }
            }
            SpreadAct::SplitPage(page) => {
                if app.run("layout.pages.splitPage", json!({"page": page.saturating_add(1)})).is_ok() {
                    settle_moved(app, was, &[page]);
                }
            }
            SpreadAct::SplitSpread(si) => {
                let _ = app.run("layout.pages.splitSpread", json!({"spread": si}));
            }
            SpreadAct::Visibility { spreads, hidden } => {
                let _ = app.run("layout.spreadVisibility", json!({"spreads": spreads, "hidden": hidden}));
            }
            SpreadAct::ShowHidden => {
                let _ = app.run("view.showHiddenSpreads", json!({}));
            }
        }
    }
}

/// The rows for page `abs` of spread `si`; shuffling and hiding act on `spreads`, those of the pages `pages`. A row that
/// can't run is disabled, with the reason as its hint.
pub(super) fn spread_rows(app: &DesignApp, doc: &Document, (pages, spreads): (&[usize], &[usize]), (abs, si): (usize, usize)) -> Vec<MenuEntry> {
    let tr = |text: &str| crate::i18n::tr(&app.ui.language, text).to_owned();
    let Some(sp) = doc.spreads.get(si) else { return Vec::new() };
    let checked = |label: &str, check: Checked, refusal: Option<&str>, act: SpreadAct| MenuEntry::Item {
        label: tr(label),
        enabled: refusal.is_none(),
        check: Some(check),
        hint: refusal.map(tr),
        act: Act::Spread(act),
    };
    let row = |label: &str, hint: Option<&str>, refusal: Option<&str>, act: SpreadAct| MenuEntry::Item {
        label: tr(label),
        enabled: refusal.is_none(),
        check: None,
        hint: refusal.or(hint).map(tr),
        act: Act::Spread(act),
    };
    let up_to = Some("Spreads of up to 10 pages");
    let (previous, next) = (si.checked_sub(1), si.saturating_add(1));
    let document = doc.settings.shuffle_pages;
    let shuffle = shuffle_state(doc, spreads);
    vec![
        checked("Allow Document Pages to Shuffle", Checked::from(document), None, SpreadAct::DocumentShuffle(!document)),
        checked(
            "Allow Selected Spread to Shuffle",
            shuffle,
            shuffle_refusal(doc, pages, spreads),
            SpreadAct::Shuffle { spreads: spreads.to_vec(), allow: shuffle != Checked::On },
        ),
        row(
            "Add to Previous Spread",
            up_to,
            join_refusal(previous.and_then(|to| doc.spreads.get(to)), "This is the first spread"),
            SpreadAct::Join { page: abs, spread: previous.unwrap_or(0), at: None },
        ),
        row(
            "Add to Next Spread",
            up_to,
            join_refusal(doc.spreads.get(next), "This is the last spread"),
            SpreadAct::Join { page: abs, spread: next, at: Some(0) },
        ),
        row("Split Page from Spread", None, split_page_refusal(doc, sp, abs), SpreadAct::SplitPage(abs)),
        row("Split Spread into Single Pages", Some("Keeps facing pages and each page's side"), split_spread_refusal(sp), SpreadAct::SplitSpread(si)),
        row("Hide Spread", None, hide_refusal(doc, spreads), SpreadAct::Visibility { spreads: spreads.to_vec(), hidden: true }),
        row("Unhide Spread", None, unhide_refusal(doc, spreads), SpreadAct::Visibility { spreads: spreads.to_vec(), hidden: false }),
        checked("Show Hidden Spreads", Checked::from(crate::canvas::shows_hidden_spreads(app)), None, SpreadAct::ShowHidden),
    ]
}

fn shuffle_state(doc: &Document, spreads: &[usize]) -> Checked {
    let shuffles = |si: &usize| doc.spreads.get(*si).is_none_or(|sp| sp.allow_shuffle);
    if spreads.iter().all(shuffles) {
        Checked::On
    } else if spreads.iter().any(shuffles) {
        Checked::Mixed
    } else {
        Checked::Off
    }
}

/// Why the shuffling of `spreads` can't change: `pages` leaves out a page of one of them.
fn shuffle_refusal(doc: &Document, pages: &[usize], spreads: &[usize]) -> Option<&'static str> {
    let whole = |si: &usize| {
        let first = doc.first_page_of_spread(*si);
        doc.spreads.get(*si).is_some_and(|sp| (first..first.saturating_add(sp.pages.len())).all(|abs| pages.contains(&abs)))
    };
    (!spreads.iter().all(whole)).then_some("Select a whole spread: click its page numbers")
}

/// Why no page can be added to `target`; `missing` when there is no such spread.
fn join_refusal(target: Option<&std::sync::Arc<Spread>>, missing: &'static str) -> Option<&'static str> {
    match target {
        None => Some(missing),
        Some(sp) => (sp.pages.len() >= MAX_SPREAD_PAGES).then_some("That spread already has 10 pages"),
    }
}

const ONE_PAGE: &str = "The spread has one page only";
const SINGLE_SIDED: &str = "Only facing pages can be split";

fn split_page_refusal(doc: &Document, sp: &Spread, abs: usize) -> Option<&'static str> {
    if sp.pages.len() < 2 {
        Some(ONE_PAGE)
    } else if sp.allow_shuffle {
        Some("Turn off Allow Selected Spread to Shuffle first")
    } else {
        doc.page(abs).is_none_or(|page| page.side == PageSide::Single).then_some(SINGLE_SIDED)
    }
}

fn split_spread_refusal(sp: &Spread) -> Option<&'static str> {
    if sp.pages.len() < 2 {
        return Some(ONE_PAGE);
    }
    sp.pages.iter().any(|page| page.side == PageSide::Single).then_some(SINGLE_SIDED)
}

fn hide_refusal(doc: &Document, spreads: &[usize]) -> Option<&'static str> {
    let visible = |si: &usize| doc.spreads.get(*si).is_some_and(|sp| !sp.hidden);
    if !spreads.iter().any(visible) {
        Some("No visible spread is selected")
    } else if doc.spreads.iter().enumerate().all(|(si, sp)| sp.hidden || spreads.contains(&si)) {
        Some("At least one spread must stay visible")
    } else {
        None
    }
}

fn unhide_refusal(doc: &Document, spreads: &[usize]) -> Option<&'static str> {
    let hidden = |si: &usize| doc.spreads.get(*si).is_some_and(|sp| sp.hidden);
    (!spreads.iter().any(hidden)).then_some("No hidden spread is selected")
}
