//! What follows pages that were moved in the panel: they are selected, the first is the target, and the live region
//! says what became of them.

use designcraft_doc::{Document, PageId, Spread, SpreadRef};

use super::island::{is_island, shown_label};
use super::selection::{select_pages, select_parent};
use crate::DesignApp;

/// The absolute index and the spread of page `id`.
fn place(doc: &Document, id: PageId) -> Option<(usize, usize)> {
    doc.pages().find(|(_, _, page)| page.id == id).map(|(abs, si, _)| (abs, si))
}

fn home(doc: &Document, id: PageId) -> Option<&Spread> {
    doc.spread(SpreadRef::Doc(place(doc, id)?.1))
}

/// Settles the panel after a command moved `pages`, absolute indices in `was`, the document before it.
pub(super) fn settle_moved(app: &mut DesignApp, was: &Document, pages: &[usize]) {
    let ids: Vec<PageId> = pages.iter().filter_map(|abs| was.page(*abs)).map(|page| page.id).collect();
    let Some(first) = ids.first().copied() else { return };
    let Some(now) = app.session.active().map(|st| st.doc.clone()) else { return };
    let text = told(app, was, &now, &ids);
    select_parent(app, None);
    select_pages(app, ids);
    target(app, &now, first);
    if let Some(text) = text {
        app.status_announced(text);
    }
}

/// Makes page `id` the target, bringing it into view when it is out of it.
fn target(app: &mut DesignApp, doc: &Document, id: PageId) {
    // While parents are edited, the target is one of their pages.
    if app.session.active().is_none_or(|st| st.editing_parents) {
        return;
    }
    let Some((abs, si)) = place(doc, id) else { return };
    // A page the canvas doesn't draw can't be the target, and going to it would ask about its hidden spread.
    if doc.spreads.get(si).is_some_and(|sp| sp.hidden) && !crate::canvas::shows_hidden_spreads(app) {
        return;
    }
    crate::canvas::target_page(app, id);
    if crate::canvas::current_page(app) != Some(abs) {
        crate::canvas::go_to_page(app, abs);
    }
}

/// What to say of the pages `ids`, moved from their places in `was` to those in `now`: which spread they joined, or
/// that they are on their own after leaving an island. Nothing for pages that only changed places.
fn told(app: &DesignApp, was: &Document, now: &Document, ids: &[PageId]) -> Option<String> {
    let tr = |text: &'static str| crate::i18n::tr(&app.ui.language, text);
    let (_, si) = place(now, *ids.first()?)?;
    let sp = now.spread(SpreadRef::Doc(si))?;
    let came = ids.iter().filter(|id| home(was, **id).is_some_and(|old| old.id != sp.id)).count();
    if is_island(sp) && came > 0 {
        let text = if came == 1 { tr("Added 1 page to spread {label}") } else { tr("Added {n} pages to spread {label}") };
        return Some(text.replace("{n}", &came.to_string()).replace("{label}", &shown_label(app, now, si).text));
    }
    let freed = |id: &&PageId| home(was, **id).is_some_and(is_island) && home(now, **id).is_some_and(|sp| !sp.allow_shuffle && sp.pages.len() == 1);
    let alone: Vec<PageId> = ids.iter().filter(freed).copied().collect();
    // A page that leaves a hidden spread is shown.
    let shown = |id: &PageId| home(was, *id).is_some_and(|sp| sp.hidden) && home(now, *id).is_some_and(|sp| !sp.hidden);
    match alone.as_slice() {
        [] => None,
        [id] => Some(
            tr(if shown(id) { "Page {name} is now on its own and visible" } else { "Page {name} is now on its own" })
                .replace("{name}", &app.session.page_label(place(now, *id)?.0)),
        ),
        _ => Some(
            tr(if alone.iter().any(shown) { "{n} pages are now on their own and visible" } else { "{n} pages are now on their own" })
                .replace("{n}", &alone.len().to_string()),
        ),
    }
}
