//! Which pages and which parent the Pages panel has selected.

use designcraft_doc::SpreadId;

use crate::DesignApp;

fn page_id_at(doc: &designcraft_doc::Document, abs: usize) -> Option<designcraft_doc::PageId> {
    doc.page(abs).map(|p| p.id)
}

fn page_index_of(doc: &designcraft_doc::Document, id: designcraft_doc::PageId) -> Option<usize> {
    doc.pages().find(|(_, _, p)| p.id == id).map(|(abs, _, _)| abs)
}

fn page_survives(st: &designcraft_engine::DocState, removal_seq: u64, id: designcraft_doc::PageId) -> bool {
    removal_seq >= st.page_removed_floor && st.page_removed_at.get(&id).is_none_or(|&seq| seq <= removal_seq)
}

/// Drops stale selection entries once the active document, identity epoch, or selected page IDs leave the live document.
pub(crate) fn reconcile_selection(app: &mut DesignApp) {
    let Some(st) = app.session.active() else {
        app.ui.pages_selection = None;
        return;
    };
    let Some(sel) = app.ui.pages_selection.as_mut() else {
        return;
    };
    if sel.uid != st.uid || sel.identity_epoch != st.identity_epoch {
        app.ui.pages_selection = None;
        return;
    }
    if sel.pages.is_empty() {
        sel.anchor = None;
        sel.removal_seq = st.page_removal_seq;
        sel.checked_revision = st.revision;
        return;
    }
    if sel.checked_revision == st.revision && sel.removal_seq == st.page_removal_seq {
        return;
    }
    let live: std::collections::HashSet<designcraft_doc::PageId> = st.doc.pages().map(|(_, _, p)| p.id).collect();
    let seq = sel.removal_seq;
    sel.pages.retain(|id| live.contains(id) && page_survives(st, seq, *id));
    if sel.anchor.is_some_and(|id| !live.contains(&id) || !page_survives(st, seq, id)) {
        sel.anchor = None;
    }
    if sel.pages.is_empty() {
        app.ui.pages_selection = None;
    } else {
        sel.removal_seq = st.page_removal_seq;
        sel.checked_revision = st.revision;
    }
}

/// Explicit document-page selection for the active document:
/// - `Some(vec![])` when explicitly cleared (toggling off the last selected page or picking a parent), and while parents are
///   edited with no page picked, whatever left it so: no page is the current one then for a page command to act on,
/// - `Some(indices)` (sorted, deduplicated) when at least one selected page still exists,
/// - `None` when, with the pages in view, there is no selection for this document or every selected page was deleted.
pub(crate) fn explicit_selection(app: &DesignApp, doc: &designcraft_doc::Document) -> Option<Vec<usize>> {
    let st = app.session.active()?;
    picked_pages(app, st, doc).or_else(|| st.editing_parents.then(Vec::new))
}

/// Whether no page is there for a page command to act on: parents are edited, and no page is picked.
pub(super) fn no_page(app: &DesignApp, doc: &designcraft_doc::Document) -> bool {
    app.session.active().is_some_and(|st| st.editing_parents) && explicit_selection(app, doc).is_none_or(|pages| pages.is_empty())
}

/// The page selection as it was left: `None` when there is none for this document or its pages were all deleted.
fn picked_pages(app: &DesignApp, st: &designcraft_engine::DocState, doc: &designcraft_doc::Document) -> Option<Vec<usize>> {
    let sel = app.ui.pages_selection.as_ref().filter(|s| s.uid == st.uid && s.identity_epoch == st.identity_epoch)?;
    if sel.pages.is_empty() {
        return Some(Vec::new());
    }
    let wanted: std::collections::HashSet<designcraft_doc::PageId> =
        sel.pages.iter().copied().filter(|&id| page_survives(st, sel.removal_seq, id)).collect();
    if wanted.is_empty() {
        return None;
    }
    let indices: Vec<usize> = doc.pages().filter_map(|(abs, _, p)| wanted.contains(&p.id).then_some(abs)).collect();
    if indices.is_empty() { None } else { Some(indices) }
}

/// Selected 0-based page indices in the Pages panel; falls back to `[cur]` when no explicit
/// selection is active (unless editing parents).
pub(in crate::panels) fn selected_pages(app: &DesignApp, doc: &designcraft_doc::Document, cur: usize, editing_parents: bool) -> Vec<usize> {
    if let Some(indices) = explicit_selection(app, doc) {
        return indices;
    }
    if !editing_parents && cur < doc.page_count() { vec![cur] } else { Vec::new() }
}

fn live_selection_ids(
    app: &DesignApp,
    doc: &designcraft_doc::Document,
    st: &designcraft_engine::DocState,
    cur: usize,
    editing_parents: bool,
) -> Vec<designcraft_doc::PageId> {
    if let Some(sel) = app.ui.pages_selection.as_ref().filter(|s| s.uid == st.uid && s.identity_epoch == st.identity_epoch) {
        if sel.pages.is_empty() {
            return Vec::new();
        }
        let wanted: std::collections::HashSet<designcraft_doc::PageId> =
            sel.pages.iter().copied().filter(|&id| page_survives(st, sel.removal_seq, id)).collect();
        if !wanted.is_empty() {
            let live: Vec<_> = doc.pages().filter_map(|(_, _, p)| wanted.contains(&p.id).then_some(p.id)).collect();
            if !live.is_empty() {
                return live;
            }
        }
    }
    if !editing_parents { page_id_at(doc, cur).into_iter().collect() } else { Vec::new() }
}

fn resolve_anchor(
    app: &DesignApp,
    doc: &designcraft_doc::Document,
    st: &designcraft_engine::DocState,
    cur: usize,
    editing_parents: bool,
) -> Option<usize> {
    if let Some(sel) = app.ui.pages_selection.as_ref().filter(|s| s.uid == st.uid && s.identity_epoch == st.identity_epoch) {
        if sel.pages.is_empty() {
            return None;
        }
        if let Some(idx) = sel.anchor.filter(|&id| page_survives(st, sel.removal_seq, id)).and_then(|id| page_index_of(doc, id)) {
            return Some(idx);
        }
        let wanted: std::collections::HashSet<designcraft_doc::PageId> =
            sel.pages.iter().copied().filter(|&id| page_survives(st, sel.removal_seq, id)).collect();
        if !wanted.is_empty() && doc.pages().any(|(_, _, p)| wanted.contains(&p.id)) {
            return None;
        }
    }
    (!editing_parents && cur < doc.page_count()).then_some(cur)
}

pub(in crate::panels) fn select_single_page(app: &mut DesignApp, doc: &designcraft_doc::Document, abs: usize) {
    let Some((uid, identity_epoch, removal_seq, checked_revision)) =
        app.session.active().map(|st| (st.uid, st.identity_epoch, st.page_removal_seq, st.revision))
    else {
        return;
    };
    let Some(id) = page_id_at(doc, abs) else { return };
    app.ui.pages_selection =
        Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages: vec![id], anchor: Some(id) });
}

/// Selects the pages `ids`; a range extends from the first.
pub(super) fn select_pages(app: &mut DesignApp, ids: Vec<designcraft_doc::PageId>) {
    let Some((uid, identity_epoch, removal_seq, checked_revision)) =
        app.session.active().map(|st| (st.uid, st.identity_epoch, st.page_removal_seq, st.revision))
    else {
        return;
    };
    let anchor = ids.first().copied();
    app.ui.pages_selection = Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages: ids, anchor });
}

pub(in crate::panels) fn select_page_range(
    app: &mut DesignApp,
    doc: &designcraft_doc::Document,
    cur: usize,
    abs: usize,
    additive: bool,
    editing_parents: bool,
) {
    let Some(clicked_id) = page_id_at(doc, abs) else { return };
    let (uid, identity_epoch, removal_seq, checked_revision, pages, anchor) = {
        let Some(st) = app.session.active() else { return };
        let anchor_abs = resolve_anchor(app, doc, st, cur, editing_parents).unwrap_or(abs);
        let (lo, hi) = (anchor_abs.min(abs), anchor_abs.max(abs));
        let range_ids: Vec<_> = (lo..=hi).filter_map(|i| page_id_at(doc, i)).collect();
        let pages = if additive {
            let mut out = live_selection_ids(app, doc, st, cur, editing_parents);
            let mut seen: std::collections::HashSet<designcraft_doc::PageId> = out.iter().copied().collect();
            for id in range_ids {
                if seen.insert(id) {
                    out.push(id);
                }
            }
            out
        } else {
            range_ids
        };
        let anchor = page_id_at(doc, anchor_abs).or(Some(clicked_id));
        (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, pages, anchor)
    };
    app.ui.pages_selection = Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages, anchor });
}

pub(in crate::panels) fn toggle_page_selection(app: &mut DesignApp, doc: &designcraft_doc::Document, cur: usize, abs: usize, editing_parents: bool) {
    let Some(id) = page_id_at(doc, abs) else { return };
    let (uid, identity_epoch, removal_seq, checked_revision, pages, anchor) = {
        let Some(st) = app.session.active() else { return };
        let mut pages = live_selection_ids(app, doc, st, cur, editing_parents);
        match pages.iter().position(|held| *held == id) {
            Some(pos) => {
                pages.remove(pos);
            }
            None => {
                pages.push(id);
            }
        }
        let anchor = if pages.is_empty() { None } else { Some(id) };
        (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, pages, anchor)
    };
    app.ui.pages_selection = Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages, anchor });
}

pub(in crate::panels) fn select_spread_pages(
    app: &mut DesignApp,
    doc: &designcraft_doc::Document,
    (first, len): (usize, usize),
    (shift, cmd): (bool, bool),
    (cur, editing_parents): (usize, bool),
) {
    if len == 0 {
        return;
    }
    let last = first.saturating_add(len).saturating_sub(1);
    let (uid, identity_epoch, removal_seq, checked_revision, pages, anchor) = {
        let Some(st) = app.session.active() else { return };
        if shift {
            let anchor_abs = resolve_anchor(app, doc, st, cur, editing_parents).unwrap_or(first);
            let (lo, hi) = (anchor_abs.min(first), anchor_abs.max(last));
            let range_ids: Vec<_> = (lo..=hi).filter_map(|i| page_id_at(doc, i)).collect();
            let pages = if cmd {
                let mut out = live_selection_ids(app, doc, st, cur, editing_parents);
                for id in range_ids {
                    if !out.contains(&id) {
                        out.push(id);
                    }
                }
                out
            } else {
                range_ids
            };
            let anchor = page_id_at(doc, anchor_abs);
            (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, pages, anchor)
        } else {
            let spread_ids: Vec<_> = (first..=last).filter_map(|i| page_id_at(doc, i)).collect();
            if cmd {
                let mut out = live_selection_ids(app, doc, st, cur, editing_parents);
                let all_in = !spread_ids.is_empty() && spread_ids.iter().all(|id| out.contains(id));
                if all_in {
                    out.retain(|id| !spread_ids.contains(id));
                } else {
                    for id in &spread_ids {
                        if !out.contains(id) {
                            out.push(*id);
                        }
                    }
                }
                let anchor = if out.is_empty() { None } else { spread_ids.first().copied() };
                (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, out, anchor)
            } else {
                let anchor = spread_ids.first().copied();
                (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, spread_ids, anchor)
            }
        }
    };
    app.ui.pages_selection = Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages, anchor });
}

/// The parent selected in the parents list, when it belongs to the active document.
pub(crate) fn selected_parent(app: &DesignApp) -> Option<SpreadId> {
    let uid = app.session.active()?.uid;
    app.ui.pages_selected_parent.filter(|(u, _)| *u == uid).map(|(_, id)| id)
}

/// Clear all explicitly selected document pages (recording an empty selection so actions do not fall back to `cur`).
pub(in crate::panels) fn clear_page_selection(app: &mut DesignApp) {
    if let Some((uid, identity_epoch, removal_seq, checked_revision)) =
        app.session.active().map(|st| (st.uid, st.identity_epoch, st.page_removal_seq, st.revision))
    {
        app.ui.pages_selection =
            Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages: Vec::new(), anchor: None });
    }
}

/// Lets go of what is selected in the panel, so that it shows the current page, or the current parent, as selected
/// ([`selected_pages`], [`follow_parent`]) and goes on doing so when another becomes the current one.
pub(crate) fn select_current(app: &mut DesignApp) {
    app.ui.pages_selection = None;
    if app.session.active().is_some_and(|st| !st.editing_parents) {
        app.ui.pages_selected_parent = None;
    }
}

/// Pick parent `id` (None: none) of the active document in the parents list. A named parent clears the page selection, and
/// while parents are edited it is the current one.
pub(crate) fn select_parent(app: &mut DesignApp, id: Option<SpreadId>) {
    match id {
        Some(id) => {
            select_parent_row(app, id);
            crate::canvas::keep_parent(app, id);
        }
        None => app.ui.pages_selected_parent = None,
    }
}

/// Select the row of parent `id`, which clears the page selection.
pub(crate) fn select_parent_row(app: &mut DesignApp, id: SpreadId) {
    app.ui.pages_selected_parent = app.session.active().map(|st| (st.uid, id));
    if app.ui.pages_selected_parent.is_some() {
        clear_page_selection(app);
    }
}

/// Keeps the parents list in step with Edit Parents. While parents are edited and no pages are selected, the current
/// parent's row is the selected one, so that it still is after they are left. Leaving them without a page picked leaves
/// the page selection unset, so that the page commands act on the current page.
pub(crate) fn follow_parent(app: &mut DesignApp) {
    // The current parent is the focused pane's: drawing the other pane, which runs this too, changes no row.
    let Some(st) = app.session.active().filter(|_| app.pane == app.focus_pane) else { return };
    let uid = st.uid;
    let picked = explicit_selection(app, &st.doc);
    if !st.editing_parents {
        if app.ui.pages_parents_edited == Some(uid) {
            app.ui.pages_parents_edited = None;
            if picked.is_some_and(|pages| pages.is_empty()) {
                app.ui.pages_selection = None;
            }
        }
        return;
    }
    let row = target_parent(app, &st.doc);
    app.ui.pages_parents_edited = Some(uid);
    if picked.is_none_or(|pages| pages.is_empty())
        && let Some(id) = row
        && selected_parent(app) != Some(id)
    {
        select_parent_row(app, id);
    }
}

/// The parent the panel's parent commands act on, whose row is selected: while parents are edited the current one, else
/// the one picked in the list.
pub(crate) fn target_parent(app: &DesignApp, doc: &designcraft_doc::Document) -> Option<SpreadId> {
    let current = app.session.active().filter(|st| st.editing_parents).and_then(|_| crate::canvas::current_parent(app));
    current.and_then(|i| doc.parents.get(i)).map(|p| p.id).or_else(|| selected_parent(app).filter(|id| doc.parent_index(*id).is_some()))
}
